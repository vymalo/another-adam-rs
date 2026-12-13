//! Why a name or an open is refused.

use std::io;

/// Why a name is not one plain component of a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ComponentError {
    /// The name is empty.
    #[error("the name is empty")]
    Empty,
    /// The name is `.` or `..`.
    #[error("the name is `.` or `..`")]
    Dot,
    /// The name is longer than 255 UTF-16 units, the limit of one name on NTFS.
    #[error("the name is longer than 255 UTF-16 units")]
    TooLong,
    /// The name is not valid Unicode.
    #[error("the name is not valid Unicode")]
    NotUnicode,
    /// The name has a path separator, a drive or stream colon, a control character or a wildcard.
    #[error("the name has a character that is not allowed in one component")]
    Character,
    /// The name ends in a dot or a space, which the Win32 layer strips.
    #[error("the name ends in a dot or a space")]
    Trailing,
    /// The name is a DOS device name (`CON`, `NUL`, `COM1` ...), with or without an extension.
    #[error("the name is a reserved device name")]
    Reserved,
}

/// Why a directory could not be opened beneath another.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    /// The name is not one plain component.
    #[error(transparent)]
    Component(#[from] ComponentError),
    /// The object is a reparse point: a symlink, a junction, a mount point or another.
    #[error("the object is a reparse point")]
    ReparsePoint,
    /// The object is not a directory.
    #[error("the object is not a directory")]
    NotDirectory,
    /// The object is a directory, where a file is wanted.
    #[error("the object is a directory, not a file")]
    NotFile,
    /// The opened object's final path is not one level below the directory it was opened from.
    #[error("the opened object is not directly below the directory it was opened from")]
    Outside,
    /// The system refused: the status of the open, or the error of a later call.
    #[error("the system refused the open: {0}")]
    System(#[source] io::Error),
}
