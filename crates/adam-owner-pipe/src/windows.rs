//! The Windows calls: the user's SID, the descriptor from its SDDL, the pipe made with it.
//!
//! This is the only module of the crate with `unsafe`. Each block says what it relies on. None of
//! it could be run where this was written (Linux), so the Windows behaviour is *unverified* until
//! the `windows` tests of this crate and of `adam-git-sandbox` have run on a Windows runner.

#![allow(unsafe_code)]

use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle, RawHandle};
use std::ptr::null_mut;

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, PipeMode, ServerOptions,
};
use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    SE_FILE_OBJECT, SetSecurityInfo,
};
use windows_sys::Win32::Security::{
    ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetTokenInformation,
    PROTECTED_DACL_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, GetFileInformationByHandle, GetFinalPathNameByHandleW, READ_CONTROL,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WRITE_DAC,
};
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::SidError;
use crate::owner::same_account;
use crate::sddl::is_user_sid;
use crate::{
    ExpectedOwner, WrongServer, owner_only_directory_sddl, owner_only_sddl, validate_name,
};

/// Makes the instances of one pipe, each with a DACL that lets only the user who made this value
/// open it.
#[derive(Debug, Clone)]
pub struct OwnerOnly {
    sddl: String,
}

impl OwnerOnly {
    /// The rule for the user this process runs as.
    ///
    /// # Errors
    ///
    /// The error of the Windows call that failed.
    pub fn current_user() -> io::Result<Self> {
        let sid = current_user_sid()?;
        let sddl = owner_only_sddl(&sid).map_err(io::Error::other)?;
        Ok(Self { sddl })
    }

    /// Make an instance of the pipe `name` (`\\.\pipe\...`).
    ///
    /// With `first` the call fails when the name is taken: another process (of another user, or
    /// one that started earlier) has made an instance of it, so this process is not the one that
    /// owns the name. Make the first instance with `first`, and the ones after it without. The
    /// pipe refuses clients on other machines, and its handle is not inherited by a child process.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] for a name that [`validate_name`] refuses; otherwise the
    /// error of the Windows call, which is `PermissionDenied` for a taken name.
    pub fn create(&self, name: &OsStr, first: bool) -> io::Result<NamedPipeServer> {
        validate_name(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let descriptor = Descriptor::from_sddl(&self.sddl)?;
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: u32::try_from(size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(u32::MAX),
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        let mut options = ServerOptions::new();
        options
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .pipe_mode(PipeMode::Byte);
        // SAFETY: `attributes` is a valid SECURITY_ATTRIBUTES for the whole call, and its
        // descriptor (owned by `descriptor`, freed after the call) is valid and self-relative.
        // The call copies the descriptor into the pipe; it keeps no pointer to either.
        unsafe {
            options.create_with_security_attributes_raw(
                name,
                std::ptr::from_mut(&mut attributes).cast::<c_void>(),
            )
        }
    }
}

/// A security descriptor made by Windows, freed on drop.
struct Descriptor(*mut c_void);

impl Descriptor {
    fn from_sddl(sddl: &str) -> io::Result<Self> {
        let wide: Vec<u16> = OsStr::new(sddl).encode_wide().chain(Some(0)).collect();
        let mut descriptor: *mut c_void = null_mut();
        // SAFETY: `wide` is NUL-terminated and outlives the call; `descriptor` is a valid out
        // pointer; the size out pointer may be null.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(descriptor))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the pointer came from ConvertStringSecurityDescriptorToSecurityDescriptorW,
        // which documents LocalFree as the way to release it, and is freed once.
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// Make the directory held by `directory` usable by the user of this process only.
///
/// The directory gets a protected DACL (nothing is inherited from its parent) with one entry: all
/// access for the SID of the user of the process token, inherited by the files and directories made
/// in it later and by the ones in it now. There is no entry for the system, the administrators or
/// `Everyone`. An administrator can still take ownership and change the DACL, as on any object.
///
/// The handle is not changed: it is reopened for `WRITE_DAC` and `READ_CONTROL`, without following a
/// reparse point, so a handle held for reading is enough, and the object changed is the one the
/// handle names, whatever is renamed into its path meanwhile. If the DACL cannot be set the
/// directory keeps the one it had and the error is returned.
///
/// # Errors
///
/// The error of the Windows call that failed; `PermissionDenied` when the caller may not change
/// the DACL.
pub fn make_directory_private(directory: &File) -> io::Result<()> {
    let sddl = owner_only_directory_sddl(&current_user_sid()?).map_err(io::Error::other)?;
    let descriptor = Descriptor::from_sddl(&sddl)?;
    let mut present = 0i32;
    let mut defaulted = 0i32;
    let mut dacl: *mut ACL = null_mut();
    // SAFETY: `descriptor.0` is a valid self-relative descriptor made above; the three out pointers
    // are valid. `dacl` points into the descriptor, which lives until the end of this function.
    let ok =
        unsafe { GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if present == 0 || dacl.is_null() {
        // A null DACL would give everybody access: never apply it.
        return Err(io::Error::other("the descriptor has no DACL"));
    }
    let reopened = reopen_for_dacl(directory)?;
    // SAFETY: the handle is valid and has WRITE_DAC; `dacl` is a valid ACL inside `descriptor`;
    // the owner, group and SACL pointers are null and not selected by the flags. The call copies
    // the ACL; it keeps no pointer to it.
    let status = unsafe {
        SetSecurityInfo(
            reopened.as_raw_handle() as HANDLE,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            dacl,
            null_mut(),
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(
            i32::try_from(status).unwrap_or(i32::MAX),
        ));
    }
    Ok(())
}

/// The directory held by `directory`, opened again for `WRITE_DAC` and `READ_CONTROL`.
///
/// The held handle may not carry those rights and `ReOpenFile` does not give them, so the directory
/// is opened by its final path, without following a reparse point. What was opened is then checked
/// to be the held object (same volume and file index) and not a link: a directory renamed away or a
/// junction put in its place meanwhile is refused, never changed.
fn reopen_for_dacl(directory: &File) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt as _;

    let mut buffer = vec![0u16; 1024];
    let path = loop {
        // SAFETY: the handle belongs to `directory`; `buffer` is writable for its length.
        let n = unsafe {
            GetFinalPathNameByHandleW(
                directory.as_raw_handle() as HANDLE,
                buffer.as_mut_ptr(),
                u32::try_from(buffer.len()).unwrap_or(u32::MAX),
                0,
            )
        } as usize;
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if n < buffer.len() {
            break std::ffi::OsString::from_wide(&buffer[..n]);
        }
        buffer.resize(n + 1, 0);
    };
    let reopened = std::fs::OpenOptions::new()
        .access_mode(WRITE_DAC | READ_CONTROL | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(&path)?;
    if file_index(directory)? != file_index(&reopened)? {
        return Err(io::Error::other(
            "the directory was replaced while it was changed",
        ));
    }
    Ok(reopened)
}

/// The volume serial and file index of the object `file` names.
fn file_index(file: &File) -> io::Result<(u32, u32, u32)> {
    // SAFETY: an all-zero BY_HANDLE_FILE_INFORMATION is valid plain data.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle belongs to `file`; `info` is a valid out pointer.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as HANDLE, &mut info) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("the directory is a link"));
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

/// The string form of the SID of the user of this process's token.
fn current_user_sid() -> io::Result<String> {
    // SAFETY: the pseudo-handle of the process needs no closing and is valid for the call.
    token_user_sid_of_process(unsafe { GetCurrentProcess() })
}

/// The string form of the SID of the user of the token of `process`, a handle with at least
/// `PROCESS_QUERY_LIMITED_INFORMATION`.
fn token_user_sid_of_process(process: HANDLE) -> io::Result<String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: `process` is a valid process handle held by the caller; `token` is a valid out pointer.
    let ok = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call returned a handle that this process owns; `OwnedHandle` closes it.
    let token = unsafe { OwnedHandle::from_raw_handle(token as RawHandle) };
    let raw = token.as_raw_handle() as HANDLE;

    let mut needed = 0u32;
    // SAFETY: a size query: a null buffer of length 0 and a valid out pointer. It fails with
    // ERROR_INSUFFICIENT_BUFFER and sets `needed`.
    unsafe { GetTokenInformation(raw, TokenUser, null_mut(), 0, &mut needed) };
    if needed == 0 {
        return Err(io::Error::last_os_error());
    }
    // 8-byte units: TOKEN_USER holds a pointer, so the buffer must be aligned for it.
    let mut buffer = vec![0u64; usize::try_from(needed).unwrap_or(0).div_ceil(8)];
    let length = u32::try_from(buffer.len() * 8).unwrap_or(u32::MAX);
    // SAFETY: `buffer` is writable for `length` bytes and 8-aligned.
    let ok = unsafe {
        GetTokenInformation(
            raw,
            TokenUser,
            buffer.as_mut_ptr().cast::<c_void>(),
            length,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call filled `buffer` with a TOKEN_USER, whose SID points inside the buffer.
    let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text: *mut u16 = null_mut();
    // SAFETY: `sid` is valid as above; `text` is a valid out pointer.
    let ok = unsafe { ConvertSidToStringSidW(sid, &mut text) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: on success `text` is a NUL-terminated UTF-16 string made by Windows; it is read to
    // its end, copied, and freed once with LocalFree as documented.
    let sid = unsafe {
        let mut len = 0usize;
        while *text.add(len) != 0 {
            len += 1;
        }
        let owned = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast::<c_void>());
        owned
    };
    Ok(sid)
}

/// The SID of the account of the process that made the server end of `client`.
fn server_account(client: &NamedPipeClient) -> io::Result<String> {
    let mut pid = 0u32;
    // SAFETY: the handle belongs to `client`, which the caller holds for the call; `pid` is a
    // valid out pointer.
    let ok = unsafe { GetNamedPipeServerProcessId(client.as_raw_handle() as HANDLE, &mut pid) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a plain call with a process id; it returns a handle this process owns or null.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call returned a handle that this process owns; `OwnedHandle` closes it.
    let process = unsafe { OwnedHandle::from_raw_handle(process as RawHandle) };
    token_user_sid_of_process(process.as_raw_handle() as HANDLE)
}

/// Open the pipe `name` as a client, and check who made the server end before anything is written.
///
/// The pipe is opened with the *identification* impersonation level, so the server can learn who
/// the client is and cannot act as it. Then the process that holds the server end is found
/// (`GetNamedPipeServerProcessId`), and the SID of the user of its token is compared with
/// `expected`. A server of another account, a server that cannot be examined (a process this user
/// may not query, such as one that runs elevated or as the system), and a pipe that is not a
/// local pipe all fail closed: the handle is dropped and the caller has sent nothing.
///
/// A process that made the pipe and exited is no server, and a handle to it fails to read; the
/// process id of a live server cannot be reused while the pipe is connected to it.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidInput`] for a name that [`validate_name`] refuses or an expected SID that
/// is not one. [`io::ErrorKind::PermissionDenied`] carrying a [`WrongServer`] when the server's
/// account is not `expected` or cannot be read. Otherwise the error of the open, which includes
/// `ERROR_PIPE_BUSY` (the caller may try again).
pub fn open_client(name: &OsStr, expected: &ExpectedOwner) -> io::Result<NamedPipeClient> {
    validate_name(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let expected = match expected {
        ExpectedOwner::CurrentUser => current_user_sid()?,
        ExpectedOwner::Sid(sid) if is_user_sid(sid) => sid.clone(),
        ExpectedOwner::Sid(_) => {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, SidError));
        }
    };
    let mut options = ClientOptions::new();
    options.security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION);
    let client = options.open(name)?;
    match server_account(&client) {
        Ok(found) if same_account(&expected, &found) => Ok(client),
        _ => Err(io::Error::new(io::ErrorKind::PermissionDenied, WrongServer)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::windows::named_pipe::ClientOptions;

    fn name(tag: &str) -> std::ffi::OsString {
        format!(
            r"\\.\pipe\adam-owner-pipe-test-{}-{tag}",
            std::process::id()
        )
        .into()
    }

    #[test]
    fn the_current_user_has_a_sid() {
        let sid = current_user_sid().unwrap();
        assert!(sid.starts_with("S-1-"), "{sid}");
    }

    #[tokio::test]
    async fn the_owner_connects() {
        let rule = OwnerOnly::current_user().unwrap();
        let n = name("owner");
        let server = rule.create(&n, true).unwrap();
        let client = ClientOptions::new().open(&n).unwrap();
        server.connect().await.unwrap();
        drop(client);
    }

    #[tokio::test]
    async fn a_second_first_instance_is_refused() {
        let rule = OwnerOnly::current_user().unwrap();
        let n = name("squat");
        let _first = rule.create(&n, true).unwrap();
        assert!(rule.create(&n, true).is_err());
        assert!(rule.create(&n, false).is_ok());
    }

    #[tokio::test]
    async fn the_client_accepts_a_server_of_its_own_account() {
        let rule = OwnerOnly::current_user().unwrap();
        // One server instance serves one client, so each try has its own pipe.
        let n = name("same-user");
        let server = rule.create(&n, true).unwrap();
        let client = open_client(&n, &ExpectedOwner::CurrentUser).unwrap();
        server.connect().await.unwrap();
        drop(client);
        let n = name("same-sid");
        let _server = rule.create(&n, true).unwrap();
        let me = current_user_sid().unwrap();
        assert!(open_client(&n, &ExpectedOwner::Sid(me)).is_ok());
    }

    #[tokio::test]
    async fn the_client_refuses_a_server_of_another_account() {
        let rule = OwnerOnly::current_user().unwrap();
        let n = name("other");
        let _server = rule.create(&n, true).unwrap();
        // The local system account: the account of the test is never it.
        let e = open_client(&n, &ExpectedOwner::Sid("S-1-5-18".to_owned())).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
        assert!(e.get_ref().is_some_and(|inner| inner.is::<WrongServer>()));
    }

    #[test]
    fn an_expected_account_that_is_not_a_sid_is_refused_before_a_call() {
        let e = open_client(
            OsStr::new(r"\\.\pipe\never-opened"),
            &ExpectedOwner::Sid("everyone".to_owned()),
        )
        .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_private_directory_has_one_inherited_entry_and_still_works_for_its_owner() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("d");
        std::fs::create_dir(&dir).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&dir)
            .unwrap();
        make_directory_private(&held).unwrap();
        // The owner still reads, lists and writes there, and what it makes inherits the rule.
        std::fs::write(dir.join("f"), b"x").unwrap();
        assert_eq!(std::fs::read(dir.join("f")).unwrap(), b"x");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // The rule is idempotent.
        make_directory_private(&held).unwrap();
        // The DACL is protected. Windows splits the one inheritable entry in two when it stores it: one
        // for the directory and one that only its children inherit. Both are for the same account,
        // which it may print as an alias (`LA` for the local administrator): so no entry names the
        // system, the administrators group, `Everyone`, authenticated or built-in users.
        let text = dacl_text(&dir);
        assert!(text.starts_with("D:P"), "{text}");
        let entries = text.matches('(').count();
        assert!((1..=2).contains(&entries), "{text}");
        if entries == 2 {
            // The split form: the first entry is the directory's own, the second is inherit-only.
            assert!(text.contains("OICIIO"), "{text}");
            assert!(
                !text.split('(').nth(1).unwrap_or("").contains("IO;"),
                "{text}"
            );
        }
        assert_eq!(
            text.matches("(A;").count(),
            entries,
            "only allow entries: {text}"
        );
        let accounts: Vec<&str> = text
            .split('(')
            .skip(1)
            .map(|ace| ace.trim_end_matches(')').rsplit(';').next().unwrap_or(""))
            .collect();
        assert!(
            accounts.windows(2).all(|w| w[0] == w[1]),
            "one account: {text}"
        );
        for other in ["WD", "SY", "BA", "AU", "BU", "IU"] {
            assert!(!accounts.contains(&other), "{other} in {text}");
        }
    }

    /// The SDDL of the DACL of `path`, through `icacls`-free Win32 calls.
    fn dacl_text(path: &std::path::Path) -> String {
        use windows_sys::Win32::Security::Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut descriptor: *mut c_void = null_mut();
        // SAFETY: `wide` is NUL-terminated; the out pointers are valid; the result is freed below.
        let status = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(status, 0);
        let mut text: *mut u16 = null_mut();
        // SAFETY: `descriptor` is valid as above; `text` is a valid out pointer.
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                null_mut(),
            )
        };
        assert_ne!(ok, 0);
        // SAFETY: NUL-terminated UTF-16 made by Windows, copied and freed once.
        unsafe {
            let mut len = 0usize;
            while *text.add(len) != 0 {
                len += 1;
            }
            let owned = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast::<c_void>());
            LocalFree(descriptor);
            owned
        }
    }

    #[test]
    fn a_name_that_is_not_a_pipe_is_refused_before_a_call() {
        let rule = OwnerOnly::current_user().unwrap();
        let e = rule.create(OsStr::new(r"C:\x"), true).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }
}
