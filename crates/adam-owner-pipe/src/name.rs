//! The name of a pipe: `\\.\pipe\` and a name that is one path segment.

use std::ffi::OsStr;

/// What every local pipe name starts with.
pub const PIPE_PREFIX: &str = r"\\.\pipe\";

/// The longest pipe name Windows accepts after the prefix, in UTF-16 units.
const MAX_NAME: usize = 256;

/// Why a name is not a pipe name this crate creates.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum NameError {
    /// The name is not valid Unicode.
    #[error("the pipe name is not valid Unicode")]
    NotUnicode,
    /// The name does not start with `\\.\pipe\`: a remote pipe (`\\host\pipe\...`) or a file path.
    #[error(r"the pipe name does not start with \\.\pipe\")]
    NotLocal,
    /// Nothing follows the prefix, or the rest is too long.
    #[error("the pipe name is empty or longer than 256 characters")]
    BadLength,
    /// The rest holds a separator, so it is not one segment of the pipe namespace.
    #[error("the pipe name holds a path separator or a control character")]
    BadCharacter,
}

/// Check that `name` is `\\.\pipe\` and one segment.
///
/// The prefix is compared without regard to case. A name with a `\` or `/` after the prefix, or a
/// control character, is refused: a pipe is a flat namespace, and a name that is a path is a name
/// somebody meant to be somewhere else.
///
/// # Errors
///
/// [`NameError`] saying which rule the name breaks.
pub fn validate_name(name: &OsStr) -> Result<(), NameError> {
    let name = name.to_str().ok_or(NameError::NotUnicode)?;
    let rest = match name.get(..PIPE_PREFIX.len()) {
        Some(head) if head.eq_ignore_ascii_case(PIPE_PREFIX) => &name[PIPE_PREFIX.len()..],
        _ => return Err(NameError::NotLocal),
    };
    if rest.is_empty() || rest.encode_utf16().count() > MAX_NAME {
        return Err(NameError::BadLength);
    }
    if rest
        .chars()
        .any(|c| c == '\\' || c == '/' || c.is_control())
    {
        return Err(NameError::BadCharacter);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str) -> Result<(), NameError> {
        validate_name(OsStr::new(name))
    }

    #[test]
    fn a_local_pipe_with_one_segment_is_a_name() {
        assert_eq!(check(r"\\.\pipe\adam-git"), Ok(()));
        assert_eq!(check(r"\\.\PIPE\adam-git"), Ok(()));
    }

    #[test]
    fn a_remote_pipe_or_a_file_path_is_not() {
        assert_eq!(check(r"\\host\pipe\adam-git"), Err(NameError::NotLocal));
        assert_eq!(check(r"C:\adam-git"), Err(NameError::NotLocal));
        assert_eq!(check("/run/git/git.sock"), Err(NameError::NotLocal));
        assert_eq!(check(""), Err(NameError::NotLocal));
    }

    #[test]
    fn an_empty_or_long_rest_is_not() {
        assert_eq!(check(r"\\.\pipe\"), Err(NameError::BadLength));
        let long = format!(r"\\.\pipe\{}", "a".repeat(257));
        assert_eq!(check(&long), Err(NameError::BadLength));
        let longest = format!(r"\\.\pipe\{}", "a".repeat(256));
        assert_eq!(check(&longest), Ok(()));
    }

    #[test]
    fn a_separator_or_a_control_character_is_not() {
        assert_eq!(check(r"\\.\pipe\a\b"), Err(NameError::BadCharacter));
        assert_eq!(check(r"\\.\pipe\a/b"), Err(NameError::BadCharacter));
        assert_eq!(check("\\\\.\\pipe\\a\nb"), Err(NameError::BadCharacter));
        assert_eq!(check(r"\\.\pipe\..\x"), Err(NameError::BadCharacter));
    }

    #[test]
    fn a_multibyte_name_does_not_panic_on_the_prefix_cut() {
        assert_eq!(check("ééééééééé"), Err(NameError::NotLocal));
    }
}
