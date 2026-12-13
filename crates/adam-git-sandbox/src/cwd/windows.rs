//! The directory check on Windows: a "beneath a root" open from a held directory handle
//! (`adam-beneath-root`, which holds the `unsafe`), refusing a reparse point (a symlink, a junction,
//! a mount point) at every component.

use std::ffi::OsStr;
use std::io;
use std::path::Path;

use adam_beneath_root::{Dir, check_component};

/// A directory held open by its handle.
pub(super) type Held = Dir;

/// Open `path`, an absolute path of an existing directory (links in it are followed).
pub(super) fn open_root(path: &Path) -> io::Result<Held> {
    Dir::open_root(path)
}

/// Whether `part` can be one component: no separator, drive, stream, wildcard, device name or
/// trailing dot (see `adam_beneath_root::check_component`).
pub(super) fn is_plain_name(part: &OsStr) -> bool {
    check_component(part).is_ok()
}

/// Open the directory `part` beneath `from`, refusing every reparse point.
pub(super) fn open_child(from: &Held, part: &OsStr) -> io::Result<Held> {
    from.open_child(part).map_err(io::Error::other)
}
