//! Making, renaming and removing a name beneath a held directory, and what names an object.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::ptr::{addr_of_mut, copy_nonoverlapping, null_mut};

use windows_sys::Wdk::Storage::FileSystem::{FILE_CREATE, FILE_DIRECTORY_FILE, FILE_OPEN};
use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_FLAG_DELETE,
    FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    FILE_DISPOSITION_INFO_EX, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO,
    FileDispositionInfoEx, FileIdInfo, FileRenameInfoEx, GetFileInformationByHandleEx, SYNCHRONIZE,
    SetFileInformationByHandle,
};

use super::{Dir, OPTIONS, Request, attributes, final_path};
use crate::{ComponentError, OpenError, check_component};

/// `FILE_RENAME_FLAG_REPLACE_IF_EXISTS`: a name that is there is replaced.
const RENAME_REPLACE: u32 = 0x1;
/// `FILE_RENAME_FLAG_POSIX_SEMANTICS`: the target is replaced even when it is open (it must be open
/// with `FILE_SHARE_DELETE`), as `rename` does on Unix.
const RENAME_POSIX: u32 = 0x2;
/// `FILE_RENAME_FLAG_IGNORE_READONLY_ATTRIBUTE`: a read-only target is replaced.
const RENAME_IGNORE_READONLY: u32 = 0x40;

/// What names an object on its volume: the volume's serial number and the object's file id.
///
/// Two names of one file (hard links) have one id; two files have two. It is the Windows equal of the
/// device and the inode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId {
    volume: u64,
    file: u128,
}

/// The [`FileId`] of an open file or directory (`GetFileInformationByHandleEx` with `FileIdInfo`).
///
/// # Errors
///
/// When the handle cannot be read, or the volume has no file ids.
pub fn file_id(file: &File) -> io::Result<FileId> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the handle is open for as long as `file` is; `info` is writable for the size given.
    let done = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as HANDLE,
            FileIdInfo,
            (&raw mut info).cast(),
            u32::try_from(size_of::<FILE_ID_INFO>()).unwrap_or(u32::MAX),
        )
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(FileId {
        volume: info.VolumeSerialNumber,
        file: u128::from_le_bytes(info.FileId.Identifier),
    })
}

impl Dir {
    /// Make the directory `name` beneath this one (`FILE_CREATE`). It has the default ACL of this
    /// directory.
    ///
    /// # Errors
    ///
    /// [`OpenError`]; a name that is there (a link too, which is not followed) is `System` with the
    /// kind `AlreadyExists`.
    pub fn create_dir(&self, name: &OsStr) -> Result<(), OpenError> {
        // The handle is not wanted: the directory is opened again by `open_child`, which checks it.
        drop(self.open_raw(
            name,
            Request {
                access: FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                disposition: FILE_CREATE,
                options: FILE_DIRECTORY_FILE | OPTIONS,
            },
        )?);
        Ok(())
    }

    /// Rename `from` to `to`, both beneath this directory, replacing what is at `to`.
    ///
    /// `from` is opened without following a link, so a link is renamed and not what it leads to. The
    /// rename is `FileRenameInfoEx` with `REPLACE_IF_EXISTS | POSIX_SEMANTICS`: an open file at `to` is replaced (and stays readable through its handle), and `to`
    /// is never looked up from a drive. A directory at `to` is refused by the system. It needs an
    /// NTFS volume.
    ///
    /// # Errors
    ///
    /// [`OpenError`]: a name that is not one plain component, `Outside`, or the system's refusal.
    pub fn rename(&self, from: &OsStr, to: &OsStr) -> Result<(), OpenError> {
        check_component(to)?;
        let to: Vec<u16> = to
            .to_str()
            .ok_or(ComponentError::NotUnicode)?
            .encode_utf16()
            .collect();
        let source = self.open_raw(
            from,
            Request {
                access: DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                disposition: FILE_OPEN,
                options: OPTIONS,
            },
        )?;
        if attributes(&source)? & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            self.beneath(&source)?;
        }
        // `RootDirectory` is refused by `SetFileInformationByHandle` (`ERROR_INVALID_PARAMETER`, seen
        // on a runner): the target is the full path of this directory and the name. The directory's
        // path is read from its handle now, and the renamed object is checked afterwards.
        let directory = final_path(&self.file).map_err(OpenError::System)?;
        let mut target: Vec<u16> = directory.as_os_str().encode_wide().collect();
        target.push(u16::from(b'\\'));
        target.extend_from_slice(&to);
        let name_bytes = target.len() * 2;
        let total = size_of::<FILE_RENAME_INFO>() + name_bytes;
        // 8-byte units: the structure holds a handle, which wants 8-byte alignment.
        let mut buffer = vec![0u64; total.div_ceil(8)];
        let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: `buffer` is zeroed, 8-byte aligned and `total` bytes long, which is the structure
        // with room for `target.len()` units from `FileName` on (the structure holds one already).
        // The fields are written through the pointer, then the name is copied into the room after
        // it. `source` is an open handle. A null `RootDirectory` means the name is a full path.
        let done = unsafe {
            (*info).Anonymous.Flags = RENAME_REPLACE | RENAME_POSIX | RENAME_IGNORE_READONLY;
            (*info).RootDirectory = null_mut();
            (*info).FileNameLength = u32::try_from(name_bytes).unwrap_or(u32::MAX);
            copy_nonoverlapping(
                target.as_ptr(),
                addr_of_mut!((*info).FileName).cast::<u16>(),
                target.len(),
            );
            SetFileInformationByHandle(
                source.as_raw_handle() as HANDLE,
                FileRenameInfoEx,
                info.cast(),
                u32::try_from(total).unwrap_or(u32::MAX),
            )
        };
        if done == 0 {
            return Err(OpenError::System(io::Error::last_os_error()));
        }
        // The directory was named by path for the call: if it was swapped meanwhile, the object
        // landed somewhere else. Say so (it is not undone: a rename back could be led as well).
        // (A link's final path may name its target, so it is not compared.)
        if attributes(&source)? & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            self.beneath(&source)?;
        }
        Ok(())
    }

    /// Remove the file or the link `name`: a link is removed and not what it leads to. A directory
    /// that is not a link is `NotFile`.
    ///
    /// # Errors
    ///
    /// [`OpenError`].
    pub fn remove_file(&self, name: &OsStr) -> Result<(), OpenError> {
        self.remove(name, false)
    }

    /// Remove the empty directory `name`. A link is `NotDirectory`: it is not a directory.
    ///
    /// # Errors
    ///
    /// [`OpenError`]; a directory that is not empty is `System`.
    pub fn remove_dir(&self, name: &OsStr) -> Result<(), OpenError> {
        self.remove(name, true)
    }

    /// Delete `name` with POSIX semantics: the name goes at once, even while a handle is open on it
    /// (it is opened with `FILE_SHARE_DELETE`), as `unlink` does.
    fn remove(&self, name: &OsStr, directory: bool) -> Result<(), OpenError> {
        let file = self.open_raw(
            name,
            Request {
                access: DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                disposition: FILE_OPEN,
                options: OPTIONS,
            },
        )?;
        let attributes = attributes(&file)?;
        let link = attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
        let is_directory = attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
        if directory && (link || !is_directory) {
            return Err(OpenError::NotDirectory);
        }
        if !directory && is_directory && !link {
            return Err(OpenError::NotFile);
        }
        if !link {
            self.beneath(&file)?;
        }
        let info = FILE_DISPOSITION_INFO_EX {
            Flags: FILE_DISPOSITION_FLAG_DELETE
                | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
                | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
        };
        // SAFETY: the handle is open for as long as `file` is, and was opened with `DELETE`; `info`
        // is a structure of the size given.
        let done = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle() as HANDLE,
                FileDispositionInfoEx,
                (&raw const info).cast(),
                u32::try_from(size_of::<FILE_DISPOSITION_INFO_EX>()).unwrap_or(u32::MAX),
            )
        };
        if done == 0 {
            return Err(OpenError::System(io::Error::last_os_error()));
        }
        Ok(())
    }
}
