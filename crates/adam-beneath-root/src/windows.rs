//! The Windows calls: a directory held by handle, and a directory opened beneath it.
//!
//! This is the only module of the crate with `unsafe`. Each block says what it relies on. None of
//! it could be run where this was written (Linux), so the Windows behaviour is *unverified* until
//! the tests of this crate have run on a Windows runner (CI job `windows-test`).

#![allow(unsafe_code)]

use std::ffi::OsString;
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
    FILE_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT,
    NtCreateFile,
};
use windows_sys::Win32::Foundation::{HANDLE, OBJ_CASE_INSENSITIVE, UNICODE_STRING};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, GetFinalPathNameByHandleW, SYNCHRONIZE, VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

use crate::{ComponentError, OpenError, check_component};

/// What a directory handle is opened for: listing it, reading its attributes, and waiting on it.
const ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
/// Others may read, write and delete beside this handle: a run replaces directories while the server
/// holds one, and a handle that blocked that would be a way to stop a run.
const SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

/// A directory held open, and what is opened beneath it.
///
/// The handle names the directory, not its path: a rename of the path afterwards does not move it.
#[derive(Debug)]
pub struct Dir {
    file: File,
    /// The final path of the directory (`\\?\C:\...`), as the system resolves it.
    path: PathBuf,
}

impl Dir {
    /// Open `path`, an existing directory. Links in `path` are followed: it is the operator's, and
    /// its final path is what the children are checked against.
    ///
    /// # Errors
    ///
    /// When `path` cannot be opened, or is not a directory.
    pub fn open_root(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .access_mode(ACCESS)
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
        Ok(Self { file, path })
    }

    /// The final path of the directory, as the system resolves it.
    #[must_use]
    pub fn final_path(&self) -> &Path {
        &self.path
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
    pub fn open_child(&self, name: &std::ffi::OsStr) -> Result<Self, OpenError> {
        check_component(name)?;
        let name = name.to_str().ok_or(ComponentError::NotUnicode)?;
        let wide: Vec<u16> = name.encode_utf16().collect();
        // `check_component` bounds the name to 255 units, so twice that fits a `u16`.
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
                ACCESS,
                &raw const attributes,
                &raw mut status_block,
                null(),
                0,
                SHARE,
                FILE_OPEN,
                FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                null(),
                0,
            )
        };
        if status < 0 {
            // The NTSTATUS is a failure: no handle came back. Its value is the only thing to report.
            return Err(OpenError::System(io::Error::other(format!(
                "NTSTATUS {status:#010x}"
            ))));
        }
        // SAFETY: the call succeeded, so `raw` is a handle that this process owns and nothing else
        // closes; `OwnedHandle` closes it once.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw as RawHandle) };
        let file = File::from(handle);

        let attributes = file
            .metadata()
            .map_err(OpenError::System)?
            .file_attributes();
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(OpenError::ReparsePoint);
        }
        if attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(OpenError::NotDirectory);
        }
        let path = final_path(&file).map_err(OpenError::System)?;
        if path.components().count() != self.path.components().count() + 1
            || !path.starts_with(&self.path)
        {
            return Err(OpenError::Outside);
        }
        Ok(Self { file, path })
    }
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
}
