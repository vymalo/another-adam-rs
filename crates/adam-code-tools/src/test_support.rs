//! What the unit tests of this crate share across platforms (ADR 0114 slice 11).

use std::path::Path;

/// A symbolic link `link` that reads `target`, the text a link holds: relative to the link's
/// directory, or absolute. On Windows the kind of link follows what `target` is, a relative target
/// is written with `\`, and making a link needs the symlink privilege, which a CI runner has;
/// nothing in the code under test needs it.
#[cfg(unix)]
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// See the Unix twin.
#[cfg(windows)]
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    let (target, link) = (target.as_ref(), link.as_ref());
    let resolved = link
        .parent()
        .map_or_else(|| target.to_path_buf(), |parent| parent.join(target));
    // Windows reads a relative target with `\` only.
    let text = target.to_string_lossy().replace('/', "\\");
    if resolved.is_dir() {
        std::os::windows::fs::symlink_dir(text, link)
    } else {
        std::os::windows::fs::symlink_file(text, link)
    }
}

/// What tells one file from another, as the platform has it: the inode on Unix, the file id on
/// Windows. A new file at the same path has another one.
#[cfg(unix)]
pub type Identity = u64;

/// See the Unix twin.
#[cfg(windows)]
pub type Identity = adam_beneath_root::FileId;

/// The [`Identity`] of the file at `path`.
#[cfg(unix)]
pub fn identity(path: &Path) -> Identity {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path).unwrap().ino()
}

/// See the Unix twin.
#[cfg(windows)]
pub fn identity(path: &Path) -> Identity {
    adam_beneath_root::file_id_at(path).unwrap()
}

/// What a read says of a link that leaves the worktree: on Unix it leads outside; on Windows no link is
/// read at all (`SlotDir` is built that way: it fails closed), so every link says this.
#[cfg(unix)]
pub const LINK_READ_REFUSED: &str = "outside the worktree";

/// See the Unix twin.
#[cfg(windows)]
pub const LINK_READ_REFUSED: &str = "reading a symbolic link is not supported on Windows";
