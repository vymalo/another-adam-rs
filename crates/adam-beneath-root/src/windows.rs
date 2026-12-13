//! The Windows calls: a directory held by handle, and what is opened or changed beneath it.
//!
//! This is the only module of the crate with `unsafe`. Each block says what it relies on. The
//! calls are in this file (the opens), in `change` (create, rename, remove) and in `list`
//! (reading a directory). The Windows behaviour is *unverified* until the tests of this crate
//! have run on a Windows runner (CI job `windows-test`); the junction and symlink tests of slice 4
//! have.

#![allow(unsafe_code)]

mod change;
mod list;
mod volume;

pub use list::Entry;

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
    FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
};
use windows_sys::Win32::Foundation::{
    HANDLE, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_APPEND_DATA, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, GetFinalPathNameByHandleW,
    SYNCHRONIZE, VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

use crate::{ComponentError, OpenError, check_component};

pub use change::FileId;
pub use change::file_id;
pub use volume::{VolumeSpace, allocated_size, file_id_at, volume_space};

/// What a directory handle is opened for: listing it, reading its attributes, and waiting on it.
const ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
/// What a directory is opened for when names are made in it (a file, a directory, a rename into it).
const WRITE_ACCESS: u32 = ACCESS | FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY;
/// Others may read, write and delete beside this handle: a run replaces directories while the server
/// holds one, and a handle that blocked that would be a way to stop a run.
const SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
/// Every open here is synchronous, so `std` can read and write the handle, and does not follow a
/// reparse point: the object opened is the link itself.
const OPTIONS: u32 = FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT;

/// How [`Dir::open_file`] opens a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileMode {
    /// A file that is there, for reading. A directory is `NotFile`, a reparse point `ReparsePoint`.
    Read,
    /// A file that is not there, for writing (`FILE_CREATE`). Something of that name, a link
    /// included, is `AlreadyExists`: a link is in the way and is not followed.
    CreateNew,
}

/// What one `NtCreateFile` asks for.
#[derive(Clone, Copy)]
struct Request {
    access: u32,
    disposition: u32,
    options: u32,
}

/// A directory held open, and what is opened beneath it.
///
/// The handle names the directory, not its path: a rename of the path afterwards does not move it.
#[derive(Debug)]
pub struct Dir {
    file: File,
    /// The final path of the directory (`\\?\C:\...`), as the system resolved it when it was opened.
    path: PathBuf,
    /// What the handle was opened for, and so what its children are opened for.
    access: u32,
}

impl Dir {
    /// Open `path`, an existing directory. Links in `path` are followed: it is the operator's, and
    /// its final path is what the children are checked against.
    ///
    /// # Errors
    ///
    /// When `path` cannot be opened, or is not a directory.
    pub fn open_root(path: &Path) -> io::Result<Self> {
        Self::open_root_with(path, ACCESS)
    }

    /// [`open_root`](Self::open_root) for a directory that names are made in
    /// ([`create_dir`](Self::create_dir), [`open_file`](Self::open_file) with
    /// [`FileMode::CreateNew`], [`rename`](Self::rename)): it is also opened for adding files and
    /// directories. A directory is opened this way only when it is going to be changed, so a
    /// directory that cannot be (a read-only checkout) is still opened by `open_root`.
    ///
    /// # Errors
    ///
    /// As [`open_root`](Self::open_root).
    pub fn open_root_writable(path: &Path) -> io::Result<Self> {
        Self::open_root_with(path, WRITE_ACCESS)
    }

    fn open_root_with(path: &Path, access: u32) -> io::Result<Self> {
        let file = OpenOptions::new()
            .access_mode(access)
            .share_mode(SHARE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the root is not a directory",
            ));
        }
        let path = final_path(&file)?;
        Ok(Self { file, path, access })
    }

    /// Another handle of the same directory (`DuplicateHandle`). It shares the position of a
    /// listing with this one: [`read_dir`](Self::read_dir) reads through a handle of its own.
    ///
    /// # Errors
    ///
    /// When the handle cannot be duplicated.
    pub fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            file: self.file.try_clone()?,
            path: self.path.clone(),
            access: self.access,
        })
    }

    /// The final path of the directory, as the system resolves it.
    #[must_use]
    pub fn final_path(&self) -> &Path {
        &self.path
    }

    /// The directory itself as a file, to read its attributes or its [`file_id`].
    #[must_use]
    pub fn as_file(&self) -> &File {
        &self.file
    }

    /// Open the directory `name` beneath this one: relative to this handle (`NtCreateFile` with a
    /// `RootDirectory`), so the name is one component and nothing resolves it from a drive.
    ///
    /// The open does not follow a reparse point (`FILE_OPEN_REPARSE_POINT`), then the attributes of
    /// the handle are read: a reparse point of any kind is refused, and so is anything that is not a
    /// directory. Last, the final path of the opened object must be exactly one component below the
    /// final path of this directory, so an object that is somewhere else is refused whatever led to
    /// it.
    ///
    /// # Errors
    ///
    /// [`OpenError`] saying which rule refused it.
    pub fn open_child(&self, name: &OsStr) -> Result<Self, OpenError> {
        let open = |access| {
            self.open_raw(
                name,
                Request {
                    access,
                    disposition: FILE_OPEN,
                    options: FILE_DIRECTORY_FILE | OPTIONS,
                },
            )
        };
        // A directory that does not allow adding names is still opened to be read: the change that
        // needs it fails when it is made.
        let (file, access) = match open(self.access) {
            Err(OpenError::System(e))
                if e.kind() == io::ErrorKind::PermissionDenied && self.access != ACCESS =>
            {
                (open(ACCESS)?, ACCESS)
            }
            opened => (opened?, self.access),
        };
        let attributes = attributes(&file)?;
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(OpenError::ReparsePoint);
        }
        if attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(OpenError::NotDirectory);
        }
        let path = self.beneath(&file)?;
        Ok(Self { file, path, access })
    }

    /// Open the file `name` beneath this directory, as `mode` says, without following a link.
    ///
    /// A reparse point of any kind is `ReparsePoint` and a directory is `NotFile`. The file is
    /// opened with the same sharing as a directory, so it can be renamed over or deleted while it
    /// is open, as on Unix. A created file has the default ACL of this directory.
    ///
    /// # Errors
    ///
    /// [`OpenError`] saying which rule refused it. [`FileMode::CreateNew`] on a name that is there
    /// is `System` with the kind `AlreadyExists`.
    pub fn open_file(&self, name: &OsStr, mode: FileMode) -> Result<File, OpenError> {
        let request = match mode {
            FileMode::Read => Request {
                access: FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                disposition: FILE_OPEN,
                options: OPTIONS,
            },
            FileMode::CreateNew => Request {
                access: FILE_WRITE_DATA
                    | FILE_APPEND_DATA
                    | FILE_READ_ATTRIBUTES
                    | FILE_WRITE_ATTRIBUTES
                    | SYNCHRONIZE,
                disposition: FILE_CREATE,
                options: windows_sys::Wdk::Storage::FileSystem::FILE_NON_DIRECTORY_FILE | OPTIONS,
            },
        };
        let file = match self.open_raw(name, request) {
            // The system says "access denied" for a create over a link or a directory that is
            // there. Whatever the cause, a name that is there is what the caller must be told.
            Err(OpenError::System(e))
                if mode == FileMode::CreateNew && e.kind() != io::ErrorKind::AlreadyExists =>
            {
                return Err(match self.open_entry(name, false) {
                    Ok(_) => OpenError::System(io::ErrorKind::AlreadyExists.into()),
                    Err(_) => OpenError::System(e),
                });
            }
            opened => opened?,
        };
        let attributes = attributes(&file)?;
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(OpenError::ReparsePoint);
        }
        if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            return Err(OpenError::NotFile);
        }
        self.beneath(&file)?;
        Ok(file)
    }

    /// Open `name` beneath this directory whatever it is: a file, a directory or a reparse point,
    /// which is opened itself and not followed. For its attributes (`read` false) or to read it
    /// (`read` true; a directory handle reads nothing). The caller says what it is from the
    /// attributes of the file ([`attributes_of`]).
    ///
    /// # Errors
    ///
    /// [`OpenError`]: `Outside` when the opened object is not directly below this directory.
    pub fn open_entry(&self, name: &OsStr, read: bool) -> Result<File, OpenError> {
        let file = self.open_raw(
            name,
            Request {
                access: if read { FILE_READ_DATA } else { 0 } | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                disposition: FILE_OPEN,
                options: OPTIONS,
            },
        )?;
        // A reparse point is the link itself, named by this directory and one component: it is
        // reported and not followed, and its final path is not what it leads to.
        if attributes(&file)? & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            self.beneath(&file)?;
        }
        Ok(file)
    }

    /// One `NtCreateFile` of `name` relative to this directory. The name is checked first; nothing
    /// else is.
    fn open_raw(&self, name: &OsStr, request: Request) -> Result<File, OpenError> {
        check_component(name)?;
        let name = name.to_str().ok_or(ComponentError::NotUnicode)?;
        let wide: Vec<u16> = name.encode_utf16().collect();
        self.nt_open(&wide, request)
    }

    /// This directory opened again, as a handle of its own (an empty name relative to the handle).
    fn reopen(&self) -> Result<File, OpenError> {
        self.nt_open(
            &[],
            Request {
                access: ACCESS,
                disposition: FILE_OPEN,
                options: FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT,
            },
        )
    }

    /// `NtCreateFile` of the name `wide`, relative to this directory.
    fn nt_open(&self, wide: &[u16], request: Request) -> Result<File, OpenError> {
        // The callers bound the name to 255 units, so twice that fits a `u16`.
        let bytes = u16::try_from(wide.len() * 2).map_err(|_| ComponentError::TooLong)?;
        let object_name = UNICODE_STRING {
            Length: bytes,
            MaximumLength: bytes,
            Buffer: wide.as_ptr().cast_mut(),
        };
        let attributes = OBJECT_ATTRIBUTES {
            Length: u32::try_from(size_of::<OBJECT_ATTRIBUTES>()).unwrap_or(u32::MAX),
            RootDirectory: self.file.as_raw_handle() as HANDLE,
            ObjectName: &raw const object_name,
            Attributes: OBJ_CASE_INSENSITIVE,
            SecurityDescriptor: null(),
            SecurityQualityOfService: null(),
        };
        let mut status_block = IO_STATUS_BLOCK::default();
        let mut raw: HANDLE = null_mut();
        // SAFETY: every pointer is valid for the whole call. `attributes` points at `object_name`,
        // which points at `wide`; all three are locals that outlive it. The root handle is held
        // open by `self`. `raw` and `status_block` are written by the call. A null allocation size,
        // extended attribute buffer and security descriptor are allowed.
        let status = unsafe {
            NtCreateFile(
                &raw mut raw,
                request.access,
                &raw const attributes,
                &raw mut status_block,
                null(),
                FILE_ATTRIBUTE_NORMAL,
                SHARE,
                request.disposition,
                request.options,
                null(),
                0,
            )
        };
        if status < 0 {
            // The NTSTATUS is a failure: no handle came back.
            return Err(OpenError::System(status_error(status)));
        }
        // SAFETY: the call succeeded, so `raw` is a handle that this process owns and nothing else
        // closes; `OwnedHandle` closes it once.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw as RawHandle) };
        Ok(File::from(handle))
    }

    /// The final path of `file`, which must be exactly one component below this directory's.
    ///
    /// The directory's path is read from its handle now, not taken from the one it had when it was
    /// opened: a run can rename a directory that is held, and the handle follows it (as does what
    /// is opened relative to it). Comparing with the old path would refuse everything done in a
    /// directory that was moved, though it is the very directory that was opened.
    fn beneath(&self, file: &File) -> Result<PathBuf, OpenError> {
        let path = final_path(file).map_err(OpenError::System)?;
        let directory = final_path(&self.file).map_err(OpenError::System)?;
        if path.components().count() != directory.components().count() + 1
            || !path.starts_with(&directory)
        {
            return Err(OpenError::Outside);
        }
        Ok(path)
    }
}

/// The attributes of an open file or directory (`FILE_ATTRIBUTE_*`).
fn attributes(file: &File) -> Result<u32, OpenError> {
    attributes_of(file).map_err(OpenError::System)
}

/// The attributes of an open file or directory: `FILE_ATTRIBUTE_DIRECTORY` and
/// `FILE_ATTRIBUTE_REPARSE_POINT` say what it is.
///
/// # Errors
///
/// When the handle cannot be read (it was not opened with `FILE_READ_ATTRIBUTES`).
pub fn attributes_of(file: &File) -> io::Result<u32> {
    Ok(file.metadata()?.file_attributes())
}

/// The error of a failed `NT` call, as `io::Error` has it for the same failure of a Win32 call
/// (so `NotFound` and `AlreadyExists` are the kinds they are elsewhere).
fn status_error(status: i32) -> io::Error {
    // SAFETY: a pure function of the status, no pointer.
    let code = unsafe { RtlNtStatusToDosError(status) };
    // 317 is "no message for this status": say the status.
    if code == 0 || code == 317 {
        return io::Error::other(format!("NTSTATUS {status:#010x}"));
    }
    io::Error::from_raw_os_error(i32::try_from(code).unwrap_or(i32::MAX))
}

/// The final path of the object behind `file`, with its drive letter (`\\?\C:\...`).
fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 512];
    loop {
        let size = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        // SAFETY: the handle is open for as long as `file` is, and `buffer` is writable for `size`
        // units.
        let written = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle() as HANDLE,
                buffer.as_mut_ptr(),
                size,
                VOLUME_NAME_DOS,
            )
        };
        if written == 0 {
            return Err(io::Error::last_os_error());
        }
        let written = written as usize;
        if written < buffer.len() {
            buffer.truncate(written);
            return Ok(PathBuf::from(OsString::from_wide(&buffer)));
        }
        // Too small: `written` is the size needed, with the terminating NUL.
        buffer.resize(written + 1, 0);
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::io::{Read as _, Write as _};
    use std::process::Command;

    use super::*;

    /// A junction `link` to `target`, made with `mklink /J` (it needs no privilege). `cmd` reads a
    /// `/` in an argument as a switch, so the paths are given with `\` only.
    fn junction(target: &Path, link: &Path) {
        let backslashed = |p: &Path| p.to_string_lossy().replace('/', "\\");
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(backslashed(link))
            .arg(backslashed(target))
            .output()
            .expect("cmd runs");
        assert!(
            status.status.success(),
            "mklink /J: {} {}",
            String::from_utf8_lossy(&status.stdout),
            String::from_utf8_lossy(&status.stderr)
        );
    }

    fn volume() -> (tempfile::TempDir, Dir) {
        let tmp = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir_all(tmp.path().join("work/a/b")).expect("directories");
        std::fs::create_dir_all(tmp.path().join("elsewhere/inside")).expect("directories");
        std::fs::write(tmp.path().join("work/file"), "x").expect("a file");
        let root = Dir::open_root(&tmp.path().join("work")).expect("the root opens");
        (tmp, root)
    }

    #[test]
    fn a_plain_subdirectory_opens_and_its_child_opens_from_it() {
        let (_tmp, root) = volume();
        let a = root.open_child(OsStr::new("a")).expect("a opens");
        let b = a.open_child(OsStr::new("b")).expect("b opens");
        assert!(b.final_path().ends_with("a\\b"));
        // The name is matched without regard to case, as the volume does.
        root.open_child(OsStr::new("A")).expect("A opens");
    }

    #[test]
    fn a_held_directory_that_was_renamed_still_opens_its_children() {
        let (tmp, root) = volume();
        let a = root.open_child(OsStr::new("a")).expect("a opens");
        std::fs::rename(tmp.path().join("work/a"), tmp.path().join("work/a.away"))
            .expect("a is moved while it is held");
        // The handle follows the directory: its child is where the handle is, not where the path was.
        let b = a
            .open_child(OsStr::new("b"))
            .expect("b opens in the moved directory");
        assert!(b.final_path().ends_with("a.away\\b"));
        junction(&tmp.path().join("elsewhere"), &tmp.path().join("work/a"));
        a.open_child(OsStr::new("b"))
            .expect("a junction at the old name changes nothing");
    }

    #[test]
    fn a_junction_is_refused_at_the_end_and_on_the_way() {
        let (tmp, root) = volume();
        junction(&tmp.path().join("elsewhere"), &tmp.path().join("work/link"));
        assert!(matches!(
            root.open_child(OsStr::new("link")),
            Err(OpenError::ReparsePoint)
        ));
        // A junction in the middle: `a\hop` leads outside, and `a` itself is plain.
        junction(
            &tmp.path().join("elsewhere"),
            &tmp.path().join("work/a/hop"),
        );
        let a = root.open_child(OsStr::new("a")).expect("a opens");
        assert!(matches!(
            a.open_child(OsStr::new("hop")),
            Err(OpenError::ReparsePoint)
        ));
    }

    #[test]
    fn a_symlink_to_a_directory_is_refused() {
        let (tmp, root) = volume();
        // Creating a symlink needs the privilege or the developer mode; the runner has it.
        std::os::windows::fs::symlink_dir(
            tmp.path().join("elsewhere"),
            tmp.path().join("work/sym"),
        )
        .expect("a symlink is made (needs the symlink privilege)");
        assert!(matches!(
            root.open_child(OsStr::new("sym")),
            Err(OpenError::ReparsePoint)
        ));
    }

    #[test]
    fn a_directory_swapped_for_a_junction_is_refused_on_the_next_open() {
        let (tmp, root) = volume();
        drop(root.open_child(OsStr::new("a")).expect("a opens"));
        std::fs::remove_dir_all(tmp.path().join("work/a")).expect("a is removed");
        junction(&tmp.path().join("elsewhere"), &tmp.path().join("work/a"));
        assert!(matches!(
            root.open_child(OsStr::new("a")),
            Err(OpenError::ReparsePoint)
        ));
    }

    #[test]
    fn dots_separators_drives_and_streams_are_refused_before_any_open() {
        let (tmp, root) = volume();
        let outside = tmp.path().join("elsewhere");
        for name in [
            "..",
            ".",
            "",
            "..\\elsewhere",
            "a\\b",
            "a/b",
            "C:",
            "C:evil",
            "a:stream",
            "nul",
            "a.",
        ] {
            assert!(
                matches!(
                    root.open_child(OsStr::new(name)),
                    Err(OpenError::Component(_))
                ),
                "{name:?}"
            );
        }
        assert!(matches!(
            root.open_child(outside.as_os_str()),
            Err(OpenError::Component(_))
        ));
    }

    #[test]
    fn a_file_and_a_missing_name_are_not_directories() {
        let (_tmp, root) = volume();
        assert!(matches!(
            root.open_child(OsStr::new("file")),
            Err(OpenError::System(_))
        ));
        assert!(matches!(
            root.open_child(OsStr::new("missing")),
            Err(OpenError::System(_))
        ));
    }

    #[test]
    fn a_root_that_is_a_file_or_missing_cannot_be_opened() {
        let (tmp, _root) = volume();
        assert!(Dir::open_root(&tmp.path().join("work/file")).is_err());
        assert!(Dir::open_root(&tmp.path().join("missing")).is_err());
    }

    #[test]
    fn the_root_given_as_a_junction_is_followed() {
        let (tmp, _root) = volume();
        junction(&tmp.path().join("work"), &tmp.path().join("entry"));
        let root = Dir::open_root(&tmp.path().join("entry")).expect("a junction root opens");
        root.open_child(OsStr::new("a")).expect("a opens below it");
    }

    fn writable() -> (tempfile::TempDir, Dir) {
        let tmp = tempfile::tempdir().expect("a temp dir");
        std::fs::create_dir_all(tmp.path().join("work/a")).expect("directories");
        std::fs::create_dir_all(tmp.path().join("elsewhere")).expect("directories");
        std::fs::write(tmp.path().join("elsewhere/secret"), "s3cr3t").expect("a file");
        let root = Dir::open_root_writable(&tmp.path().join("work")).expect("the root opens");
        (tmp, root)
    }

    fn write_new(root: &Dir, name: &str, content: &str) {
        let mut file = root
            .open_file(OsStr::new(name), FileMode::CreateNew)
            .expect("the file is made");
        file.write_all(content.as_bytes()).expect("it is written");
    }

    fn read(root: &Dir, name: &str) -> String {
        let mut text = String::new();
        root.open_file(OsStr::new(name), FileMode::Read)
            .expect("the file opens")
            .read_to_string(&mut text)
            .expect("it is read");
        text
    }

    fn kind(result: Result<impl std::fmt::Debug, OpenError>) -> io::ErrorKind {
        match result.expect_err("it is refused") {
            OpenError::System(e) => e.kind(),
            other => panic!("not a system refusal: {other:?}"),
        }
    }

    #[test]
    fn a_plain_file_is_made_and_read_back_beneath_a_directory() {
        let (_tmp, root) = writable();
        write_new(&root, "f.txt", "hello\n");
        assert_eq!(read(&root, "f.txt"), "hello\n");
        // One level down, from the handle of the directory above.
        let a = root.open_child(OsStr::new("a")).expect("a opens");
        write_new(&a, "g.txt", "deep");
        assert_eq!(read(&a, "g.txt"), "deep");
        assert_eq!(
            std::fs::read_to_string(_tmp.path().join("work/a/g.txt")).expect("by path"),
            "deep"
        );
    }

    #[test]
    fn create_new_refuses_a_name_that_is_there_and_does_not_follow_a_link() {
        let (tmp, root) = writable();
        write_new(&root, "f.txt", "first");
        assert_eq!(
            kind(root.open_file(OsStr::new("f.txt"), FileMode::CreateNew)),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(read(&root, "f.txt"), "first");
        // A junction at the name is in the way, not followed: what it leads to is not written.
        junction(
            &tmp.path().join("elsewhere"),
            &tmp.path().join("work\\link"),
        );
        assert_eq!(
            kind(root.open_file(OsStr::new("link"), FileMode::CreateNew)),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("elsewhere/secret")).expect("untouched"),
            "s3cr3t"
        );
    }

    #[test]
    fn a_file_is_refused_through_a_link_at_the_end_and_on_the_way() {
        let (tmp, root) = writable();
        std::os::windows::fs::symlink_file(
            tmp.path().join("elsewhere/secret"),
            tmp.path().join("work/alias"),
        )
        .expect("a symlink is made (needs the symlink privilege)");
        junction(&tmp.path().join("elsewhere"), &tmp.path().join("work\\hop"));
        assert!(matches!(
            root.open_file(OsStr::new("alias"), FileMode::Read),
            Err(OpenError::ReparsePoint)
        ));
        // The junction as a name to open a file through: it is refused as a directory.
        assert!(matches!(
            root.open_child(OsStr::new("hop")),
            Err(OpenError::ReparsePoint)
        ));
        // A directory is not a file.
        assert!(matches!(
            root.open_file(OsStr::new("a"), FileMode::Read),
            Err(OpenError::NotFile)
        ));
    }

    #[test]
    fn a_file_name_that_leaves_the_directory_is_refused_before_any_open() {
        let (tmp, root) = writable();
        for name in [
            "..\\elsewhere\\secret",
            "../elsewhere/secret",
            "..",
            "C:secret",
            "f:stream",
            "nul",
            "f.",
        ] {
            for mode in [FileMode::Read, FileMode::CreateNew] {
                assert!(
                    matches!(
                        root.open_file(OsStr::new(name), mode),
                        Err(OpenError::Component(_))
                    ),
                    "{name:?} {mode:?}"
                );
            }
        }
        assert!(!tmp.path().join("elsewhere/f").exists());
    }

    #[test]
    fn a_rename_replaces_an_open_file_and_what_was_open_stays_readable() {
        let (_tmp, root) = writable();
        write_new(&root, "target", "old");
        write_new(&root, "tmp", "new");
        let mut held = root
            .open_file(OsStr::new("target"), FileMode::Read)
            .expect("the target is open");
        root.rename(OsStr::new("tmp"), OsStr::new("target"))
            .expect("the rename replaces an open file");
        assert_eq!(read(&root, "target"), "new");
        let mut old = String::new();
        held.read_to_string(&mut old).expect("the old handle reads");
        assert_eq!(old, "old");
        assert_eq!(
            kind(root.open_file(OsStr::new("tmp"), FileMode::Read)),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn a_rename_moves_a_link_itself_and_not_what_it_leads_to() {
        let (tmp, root) = writable();
        junction(
            &tmp.path().join("elsewhere"),
            &tmp.path().join("work\\link"),
        );
        root.rename(OsStr::new("link"), OsStr::new("moved"))
            .expect("the link is renamed");
        assert!(tmp.path().join("elsewhere/secret").exists());
        assert!(matches!(
            root.open_child(OsStr::new("moved")),
            Err(OpenError::ReparsePoint)
        ));
        // A name that leaves the directory is no target.
        assert!(matches!(
            root.rename(OsStr::new("moved"), OsStr::new("..\\moved")),
            Err(OpenError::Component(_))
        ));
    }

    #[test]
    fn a_file_a_link_and_an_empty_directory_are_removed_and_nothing_else() {
        let (tmp, root) = writable();
        write_new(&root, "f", "x");
        root.remove_file(OsStr::new("f")).expect("a file goes");
        assert!(!tmp.path().join("work/f").exists());

        junction(
            &tmp.path().join("elsewhere"),
            &tmp.path().join("work\\link"),
        );
        // A link is not a directory for `remove_dir`, and goes by `remove_file`: its target stays.
        assert!(matches!(
            root.remove_dir(OsStr::new("link")),
            Err(OpenError::NotDirectory)
        ));
        root.remove_file(OsStr::new("link")).expect("a link goes");
        assert!(tmp.path().join("elsewhere/secret").exists());

        // A directory is not a file; an empty one goes by `remove_dir`, a full one does not.
        assert!(matches!(
            root.remove_file(OsStr::new("a")),
            Err(OpenError::NotFile)
        ));
        std::fs::write(tmp.path().join("work/a/in"), "x").expect("a file");
        assert!(root.remove_dir(OsStr::new("a")).is_err());
        root.open_child(OsStr::new("a"))
            .expect("a opens")
            .remove_file(OsStr::new("in"))
            .expect("in goes");
        root.remove_dir(OsStr::new("a"))
            .expect("an empty directory goes");
        assert!(!tmp.path().join("work/a").exists());
    }

    #[test]
    fn a_file_that_is_open_is_removed_at_once() {
        let (tmp, root) = writable();
        write_new(&root, "f", "x");
        let _held = root
            .open_file(OsStr::new("f"), FileMode::Read)
            .expect("it is open");
        root.remove_file(OsStr::new("f"))
            .expect("an open file goes");
        assert!(!tmp.path().join("work/f").exists());
    }

    #[test]
    fn a_directory_is_made_once_and_a_link_at_its_name_is_not_followed() {
        let (tmp, root) = writable();
        root.create_dir(OsStr::new("made")).expect("made");
        assert!(tmp.path().join("work/made").is_dir());
        assert_eq!(
            kind(root.create_dir(OsStr::new("made"))),
            io::ErrorKind::AlreadyExists
        );
        junction(
            &tmp.path().join("elsewhere"),
            &tmp.path().join("work\\link"),
        );
        assert_eq!(
            kind(root.create_dir(OsStr::new("link"))),
            io::ErrorKind::AlreadyExists
        );
        assert!(matches!(
            root.create_dir(OsStr::new("..\\up")),
            Err(OpenError::Component(_))
        ));
    }

    #[test]
    fn a_listing_says_what_each_entry_is_and_follows_none() {
        let (tmp, root) = writable();
        write_new(&root, "f.txt", "abc");
        junction(
            &tmp.path().join("elsewhere"),
            &tmp.path().join("work\\link"),
        );
        let (mut entries, more) = root.read_dir(usize::MAX).expect("listed");
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        assert!(!more);
        let names: Vec<_> = entries.iter().map(|e| e.name.to_string_lossy()).collect();
        assert_eq!(names, ["a", "f.txt", "link"]);
        let by = |n: &str| entries.iter().find(|e| e.name == n).expect("listed");
        assert!(by("a").attributes & FILE_ATTRIBUTE_DIRECTORY != 0);
        assert!(by("a").attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0);
        assert!(by("link").attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0);
        assert_eq!(by("f.txt").size, 3);
        assert!(by("f.txt").modified > 0);

        let (some, more) = root.read_dir(2).expect("listed");
        assert_eq!(some.len(), 2);
        assert!(more);
        // Two listings at once do not share a position.
        let first = root.read_dir(usize::MAX).expect("listed").0.len();
        let second = root.read_dir(usize::MAX).expect("listed").0.len();
        assert_eq!((first, second), (3, 3));
    }

    #[test]
    fn an_entry_that_is_a_link_is_opened_itself() {
        let (tmp, root) = writable();
        junction(
            &tmp.path().join("elsewhere"),
            &tmp.path().join("work\\link"),
        );
        let link = root
            .open_entry(OsStr::new("link"), false)
            .expect("the link opens");
        assert!(attributes_of(&link).expect("attributes") & FILE_ATTRIBUTE_REPARSE_POINT != 0);
        assert_eq!(
            kind(root.open_entry(OsStr::new("missing"), false)),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn two_names_of_a_file_have_one_id_and_two_files_have_two() {
        let (tmp, root) = writable();
        write_new(&root, "one", "x");
        write_new(&root, "two", "x");
        std::fs::hard_link(tmp.path().join("work/one"), tmp.path().join("work/linked"))
            .expect("a hard link");
        let id = |name: &str| {
            file_id(&root.open_entry(OsStr::new(name), false).expect("opens")).expect("an id")
        };
        assert_eq!(id("one"), id("linked"));
        assert_ne!(id("one"), id("two"));
        assert_eq!(
            file_id(root.as_file()).expect("an id"),
            file_id(&root.try_clone().expect("a clone").file).expect("an id")
        );
    }

    #[test]
    fn a_volume_says_what_it_holds_and_a_missing_path_is_an_error() {
        let (tmp, _root) = volume();
        let space = volume_space(tmp.path()).expect("the volume is read");
        assert!(space.total > 0 && space.free <= space.total, "{space:?}");
        // A trailing backslash is the same directory.
        let again = volume_space(&tmp.path().join("work\\")).expect("the volume is read");
        assert_eq!(space.total, again.total);
        assert_eq!(
            volume_space(&tmp.path().join("missing"))
                .expect_err("a missing path")
                .kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn a_file_takes_what_the_volume_allocates_and_a_link_is_measured_itself() {
        let (tmp, _root) = volume();
        let big = tmp.path().join("work/big");
        std::fs::write(&big, vec![1u8; 100_000]).expect("a file");
        // At least what was written (rounded up to clusters on a volume that does not compress).
        assert!(allocated_size(&big).expect("a size") >= 100_000);
        assert_eq!(
            allocated_size(&tmp.path().join("work/missing"))
                .expect_err("a missing path")
                .kind(),
            io::ErrorKind::NotFound
        );
        // A junction to a directory is measured as the link, and does not read the directory.
        junction(&tmp.path().join("elsewhere"), &tmp.path().join("work/link"));
        std::fs::write(
            tmp.path().join("elsewhere/inside/blob"),
            vec![1u8; 1_000_000],
        )
        .expect("a file");
        assert!(allocated_size(&tmp.path().join("work/link")).expect("a size") < 1_000_000);
    }

    #[test]
    fn a_path_has_the_id_of_its_handle_and_a_link_is_followed() {
        let (tmp, root) = writable();
        write_new(&root, "one", "x");
        let by_handle =
            file_id(&root.open_entry(OsStr::new("one"), false).expect("opens")).expect("an id");
        assert_eq!(
            file_id_at(&tmp.path().join("work/one")).expect("an id"),
            by_handle
        );
        junction(&tmp.path().join("work"), &tmp.path().join("elsewhere/back"));
        assert_eq!(
            file_id_at(&tmp.path().join("elsewhere/back")).expect("an id"),
            file_id(root.as_file()).expect("an id")
        );
    }
}
