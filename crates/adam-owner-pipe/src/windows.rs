//! The Windows calls: the user's SID, the descriptor from its SDDL, the pipe made with it.
//!
//! This is the only module of the crate with `unsafe`. Each block says what it relies on. None of
//! it could be run where this was written (Linux), so the Windows behaviour is *unverified* until
//! the `windows` tests of this crate and of `adam-git-sandbox` have run on a Windows runner.

#![allow(unsafe_code)]

use std::ffi::{OsStr, c_void};
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::{FromRawHandle as _, OwnedHandle, RawHandle};
use std::ptr::null_mut;

use tokio::net::windows::named_pipe::{NamedPipeServer, PipeMode, ServerOptions};
use windows_sys::Win32::Foundation::{HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::{owner_only_sddl, validate_name};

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

/// The string form of the SID of the user of this process's token.
fn current_user_sid() -> io::Result<String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: `token` is a valid out pointer; the pseudo-handle of the process needs no closing.
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call returned a handle that this process owns; `OwnedHandle` closes it.
    let token = unsafe { OwnedHandle::from_raw_handle(token as RawHandle) };
    let raw = std::os::windows::io::AsRawHandle::as_raw_handle(&token) as HANDLE;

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

    #[test]
    fn a_name_that_is_not_a_pipe_is_refused_before_a_call() {
        let rule = OwnerOnly::current_user().unwrap();
        let e = rule.create(OsStr::new(r"C:\x"), true).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }
}
