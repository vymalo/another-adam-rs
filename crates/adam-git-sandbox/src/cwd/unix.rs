//! The directory check on Unix: `openat` with `O_NOFOLLOW`, one component at a time, from a held
//! descriptor.

use std::ffi::OsStr;
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;

use rustix::fs::{Mode, OFlags};

/// A directory held open by its descriptor.
pub(super) type Held = OwnedFd;

/// Open `path`, an absolute path of an existing directory (links in it are followed).
pub(super) fn open_root(path: &Path) -> io::Result<Held> {
    Ok(rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}

/// Whether `part` can be one component. Any name of a `Path` on Unix can: it holds no separator
/// and no NUL, and `.` and `..` are components of their own kind, refused by the caller.
pub(super) fn is_plain_name(_part: &OsStr) -> bool {
    true
}

/// Open the directory `part` beneath `from`, refusing a link (`O_NOFOLLOW`).
pub(super) fn open_child(from: &Held, part: &OsStr) -> io::Result<Held> {
    Ok(rustix::fs::openat(
        from,
        part,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}
