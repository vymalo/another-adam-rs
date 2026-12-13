//! Reading a held directory, without its path.

use std::ffi::OsString;
use std::io;
use std::mem::offset_of;
use std::os::windows::ffi::OsStringExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle, RawHandle};
use std::ptr::{addr_of, null, null_mut};
use std::slice;

use windows_sys::Wdk::Storage::FileSystem::{
    FILE_DIRECTORY_INFORMATION, FileDirectoryInformation, NtQueryDirectoryFile,
};
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, STATUS_NO_MORE_FILES};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, ReOpenFile};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

use super::{ACCESS, Dir, SHARE, status_error};

/// `STATUS_NO_SUCH_FILE`: the first query of a directory found no entry.
const STATUS_NO_SUCH_FILE: i32 = 0xC000_000F_u32 as i32;
/// Eight-byte units of the buffer a query writes into: 64 KiB.
const BUFFER_UNITS: usize = 8 * 1024;

/// One entry of a directory, as the listing says what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The name, one component.
    pub name: OsString,
    /// The `FILE_ATTRIBUTE_*` bits: `FILE_ATTRIBUTE_DIRECTORY` and `FILE_ATTRIBUTE_REPARSE_POINT`
    /// say what it is. A link is listed as it is, not followed.
    pub attributes: u32,
    /// The size in bytes (`EndOfFile`); that of a directory is not meaningful.
    pub size: u64,
    /// The time of the last write, as a `FILETIME`: 100 ns since 1601-01-01 UTC.
    pub modified: u64,
}

impl Dir {
    /// The entries of this directory (`.` and `..` left out), in the order the volume gives them:
    /// the first `max` of them, and whether there were more (`max` of `usize::MAX` reads all).
    ///
    /// The directory is read through a new handle of it (`ReOpenFile`), so two listings at once do
    /// not share a position. Nothing is looked up by path.
    ///
    /// # Errors
    ///
    /// When the directory cannot be reopened or read.
    pub fn read_dir(&self, max: usize) -> io::Result<(Vec<Entry>, bool)> {
        // SAFETY: the handle is open for as long as `self` is. The call returns a new handle or
        // `INVALID_HANDLE_VALUE`, and takes no pointer.
        let raw = unsafe {
            ReOpenFile(
                self.file.as_raw_handle() as HANDLE,
                ACCESS,
                SHARE,
                FILE_FLAG_BACKUP_SEMANTICS,
            )
        };
        if raw == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a handle that this process owns and nothing else closes.
        let reopened = unsafe { OwnedHandle::from_raw_handle(raw as RawHandle) };

        let mut entries = Vec::new();
        let mut buffer = vec![0u64; BUFFER_UNITS];
        let length = u32::try_from(buffer.len() * 8).unwrap_or(u32::MAX);
        let mut restart = true;
        loop {
            let mut status_block = IO_STATUS_BLOCK::default();
            // SAFETY: `reopened` is open; `buffer` is writable for `length` bytes and 8-byte aligned,
            // which `FILE_DIRECTORY_INFORMATION` needs; `status_block` is written by the call. No
            // event, routine or name pattern is given.
            let status = unsafe {
                NtQueryDirectoryFile(
                    reopened.as_raw_handle() as HANDLE,
                    null_mut(),
                    None,
                    null(),
                    &raw mut status_block,
                    buffer.as_mut_ptr().cast(),
                    length,
                    FileDirectoryInformation,
                    false,
                    null(),
                    restart,
                )
            };
            restart = false;
            if status == STATUS_NO_MORE_FILES || status == STATUS_NO_SUCH_FILE {
                return Ok((entries, false));
            }
            if status < 0 {
                return Err(status_error(status));
            }
            let written = status_block.Information.min(buffer.len() * 8);
            let base = buffer.as_ptr().cast::<u8>();
            let mut offset = 0usize;
            loop {
                let name_at = offset + offset_of!(FILE_DIRECTORY_INFORMATION, FileName);
                if name_at > written {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "a directory listing is cut short",
                    ));
                }
                // SAFETY: `offset` is 0 or the sum of the `NextEntryOffset`s of the entries before,
                // each of which the system writes as a multiple of 8, so the pointer is aligned. The
                // fixed part of the entry, up to `FileName`, is inside the `written` bytes (checked
                // above). The fields are read through the pointer, so no reference to the whole
                // structure (whose last array runs on into the name) is made.
                let (next, attributes, size, modified, name_bytes) = unsafe {
                    let entry = base.add(offset).cast::<FILE_DIRECTORY_INFORMATION>();
                    (
                        addr_of!((*entry).NextEntryOffset).read(),
                        addr_of!((*entry).FileAttributes).read(),
                        addr_of!((*entry).EndOfFile).read(),
                        addr_of!((*entry).LastWriteTime).read(),
                        addr_of!((*entry).FileNameLength).read(),
                    )
                };
                let name_units = name_bytes as usize / 2;
                if name_at + name_units * 2 > written {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "a directory listing is cut short",
                    ));
                }
                // SAFETY: the name is `FileNameLength` bytes from `FileName` on, inside the `written`
                // bytes (checked above), and 2-byte aligned (an 8-byte aligned entry, a 64-byte header).
                let name =
                    unsafe { slice::from_raw_parts(base.add(name_at).cast::<u16>(), name_units) };
                let dots =
                    |n: &[u16]| n == [u16::from(b'.')] || n == [u16::from(b'.'), u16::from(b'.')];
                if !dots(name) {
                    if entries.len() >= max {
                        return Ok((entries, true));
                    }
                    entries.push(Entry {
                        name: OsString::from_wide(name),
                        attributes,
                        size: u64::try_from(size).unwrap_or(0),
                        modified: u64::try_from(modified).unwrap_or(0),
                    });
                }
                if next == 0 {
                    break;
                }
                offset += next as usize;
            }
        }
    }
}
