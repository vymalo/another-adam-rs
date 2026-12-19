//! A name as bytes and bytes as a name (ADR 0114).
//!
//! The file tools sort, page and escape paths by their bytes, because a name need not be UTF-8
//! (`list_files`, `find`, `grep`). On Unix a name is those bytes. On Windows it is a sequence of
//! 16-bit units, kept as WTF-8 by the standard library: the bytes of that form are what the tools
//! sort and page, and they are turned back into a name by reading them as UTF-8.
//!
//! The one case that does not make the round trip is a name with an unpaired surrogate, which
//! NTFS allows and nothing creates in practice. Its bytes read back as another name, which is not
//! on disk, so the tool reports the file as gone and never opens a different one.

use std::borrow::Cow;
use std::ffi::OsStr;

/// The bytes of a name: its own on Unix, its WTF-8 form on Windows.
#[cfg(unix)]
pub fn bytes(name: &OsStr) -> Cow<'_, [u8]> {
    use std::os::unix::ffi::OsStrExt as _;
    Cow::Borrowed(name.as_bytes())
}

/// The bytes of a name: its own on Unix, its WTF-8 form on Windows.
#[cfg(windows)]
pub fn bytes(name: &OsStr) -> Cow<'_, [u8]> {
    Cow::Borrowed(name.as_encoded_bytes())
}

/// The bytes of a relative path, as the tools show it: parts joined with `/`. On Windows a path
/// holds `\` between its parts, and a name never holds one, so each is turned into `/`.
#[cfg(unix)]
#[must_use]
pub fn path_bytes(path: &OsStr) -> Vec<u8> {
    bytes(path).into_owned()
}

/// See the Unix twin.
#[cfg(windows)]
#[must_use]
pub fn path_bytes(path: &OsStr) -> Vec<u8> {
    let mut bytes = bytes(path).into_owned();
    for b in &mut bytes {
        if *b == b'\\' {
            *b = b'/';
        }
    }
    bytes
}

/// The name those bytes make.
#[cfg(unix)]
pub fn os_str(bytes: &[u8]) -> Cow<'_, OsStr> {
    use std::os::unix::ffi::OsStrExt as _;
    Cow::Borrowed(OsStr::from_bytes(bytes))
}

/// The name those bytes make.
#[cfg(windows)]
pub fn os_str(bytes: &[u8]) -> Cow<'_, OsStr> {
    match String::from_utf8_lossy(bytes) {
        Cow::Borrowed(text) => Cow::Borrowed(OsStr::new(text)),
        Cow::Owned(text) => Cow::Owned(text.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_utf8_name_makes_the_round_trip() {
        let name = OsStr::new("src/dir/ünï.rs");
        assert_eq!(&*os_str(&bytes(name)), name);
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_utf8_makes_the_round_trip_on_unix() {
        let raw: &[u8] = b"bad-\xff.txt";
        assert_eq!(&*bytes(&os_str(raw)), raw);
    }

    #[test]
    fn a_path_is_shown_with_slashes_on_both_systems() {
        let path: std::path::PathBuf = ["notes", "deep", "more.md"].iter().collect();
        assert_eq!(path_bytes(path.as_os_str()), b"notes/deep/more.md");
    }

    #[cfg(windows)]
    #[test]
    fn bytes_that_are_not_utf8_never_name_the_file_they_came_from_on_windows() {
        let name = os_str(b"bad-\xff.txt");
        assert_ne!(bytes(&name).as_ref(), b"bad-\xff.txt");
    }
}
