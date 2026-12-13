//! What a volume has left, what a file takes on it, and what names a path's object.

use std::fs::{File, OpenOptions};
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::path::Path;
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileStandardInfo,
    GetDiskFreeSpaceExW, GetFileInformationByHandleEx,
};

use super::change::{FileId, file_id};

/// What a volume holds, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeSpace {
    /// Free for the calling user: the quota of the user's account is already taken off.
    pub free: u64,
    /// The size of the volume, as far as the calling user's quota lets it be seen.
    pub total: u64,
}

/// The space of the volume that `path` is on (`GetDiskFreeSpaceExW`). `path` is a directory, or
/// any name on it that exists.
///
/// # Errors
///
/// What the system says: `path` does not exist, or the volume cannot be read.
pub fn volume_space(path: &Path) -> io::Result<VolumeSpace> {
    // The call wants a directory, and a trailing backslash is required for a UNC share.
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path holds a NUL",
        ));
    }
    if wide.last() != Some(&u16::from(b'\\')) {
        wide.push(u16::from(b'\\'));
    }
    wide.push(0);
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: `wide` is NUL-terminated and outlives the call; `free` and `total` are writable
    // `u64`s; the third argument may be null.
    let done =
        unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &raw mut free, &raw mut total, null_mut()) };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(VolumeSpace { free, total })
}

/// `path` opened for its attributes only, without following a link at the end.
fn open_attributes(path: &Path, follow: bool) -> io::Result<File> {
    let mut flags = FILE_FLAG_BACKUP_SEMANTICS;
    if !follow {
        flags |= FILE_FLAG_OPEN_REPARSE_POINT;
    }
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(flags)
        .open(path)
}

/// The bytes the object at `path` takes on its volume (`AllocationSize`): what a sparse or a
/// compressed file holds, not its length. A link at the end is measured as itself, not followed.
///
/// # Errors
///
/// What the system says when `path` cannot be opened for its attributes or read.
pub fn allocated_size(path: &Path) -> io::Result<u64> {
    let file = open_attributes(path, false)?;
    let mut info = FILE_STANDARD_INFO::default();
    // SAFETY: the handle is open for as long as `file` is; `info` is writable for the size given.
    let done = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as HANDLE,
            FileStandardInfo,
            (&raw mut info).cast(),
            u32::try_from(size_of::<FILE_STANDARD_INFO>()).unwrap_or(u32::MAX),
        )
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(u64::try_from(info.AllocationSize).unwrap_or(0))
}

/// The [`FileId`] of the object at `path`, a link at the end followed, as `stat` does on Unix. It
/// is for a path the operator chose; a name beneath a held directory is read by
/// [`file_id`] on the handle the open gave.
///
/// # Errors
///
/// When `path` cannot be opened for its attributes, or the volume has no file ids.
pub fn file_id_at(path: &Path) -> io::Result<FileId> {
    file_id(&open_attributes(path, true)?)
}
