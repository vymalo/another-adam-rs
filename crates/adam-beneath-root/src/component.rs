//! The check of one name, before any call to the system. Pure Rust: it runs and is tested on every target.

use std::ffi::OsStr;

use crate::ComponentError;

/// The most UTF-16 units one name has on NTFS.
const MAX_UNITS: usize = 255;

/// Characters that never belong in one component: the separators, the colon (a drive or an alternate
/// data stream: `name:stream`) and the wildcards and quotes of the Win32 layer.
const FORBIDDEN: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

/// Accept `name` only if it is one plain name of a directory entry.
///
/// Refused: empty, `.` and `..`, a name with a separator, a colon (so no drive and no alternate data
/// stream), a control character or a wildcard, one that ends in a dot or a space, one that is
/// longer than 255 UTF-16 units, and a DOS device name (`CON`, `PRN`, `AUX`, `NUL`, `COM0` to
/// `COM9`, `LPT0` to `LPT9`, `CONIN$`, `CONOUT$`), with or without an extension.
///
/// The open itself names the entry to the kernel and does no Win32 path parsing, so none of these
/// would be reinterpreted by it. A command that is later given the path as text is: Win32 strips the
/// trailing dots and spaces and reads `NUL` as a device. That is why the check is stricter than the
/// open needs.
///
/// A short name (`PROGRA~1`) is accepted: it names the same entry in the same directory, so it
/// stays beneath it.
///
/// # Errors
///
/// [`ComponentError`] saying which rule the name breaks.
pub fn check_component(name: &OsStr) -> Result<(), ComponentError> {
    let name = name.to_str().ok_or(ComponentError::NotUnicode)?;
    if name.is_empty() {
        return Err(ComponentError::Empty);
    }
    if name == "." || name == ".." {
        return Err(ComponentError::Dot);
    }
    if name.encode_utf16().count() > MAX_UNITS {
        return Err(ComponentError::TooLong);
    }
    if name
        .chars()
        .any(|c| c.is_control() || FORBIDDEN.contains(&c))
    {
        return Err(ComponentError::Character);
    }
    if name.ends_with(['.', ' ']) {
        return Err(ComponentError::Trailing);
    }
    if is_device(name) {
        return Err(ComponentError::Reserved);
    }
    Ok(())
}

/// Whether the part of `name` before its first dot is a DOS device name.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let numbered = upper
                .strip_prefix("COM")
                .or_else(|| upper.strip_prefix("LPT"));
            numbered.is_some_and(|n| matches!(n.as_bytes(), [b'0'..=b'9']))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str) -> Result<(), ComponentError> {
        check_component(OsStr::new(name))
    }

    #[test]
    fn plain_names_are_accepted() {
        for name in [
            "slot", "run-1", "a b", ".git", "x.y.z", "PROGRA~1", "con1", "console", "COM10", "LPT",
            "nul_", "é",
        ] {
            assert_eq!(check(name), Ok(()), "{name}");
        }
    }

    #[test]
    fn dots_and_empty_are_refused() {
        assert_eq!(check(""), Err(ComponentError::Empty));
        assert_eq!(check("."), Err(ComponentError::Dot));
        assert_eq!(check(".."), Err(ComponentError::Dot));
    }

    #[test]
    fn a_separator_a_colon_a_wildcard_or_a_control_character_is_refused() {
        for name in [
            "a\\b",
            "a/b",
            "\\x",
            "C:",
            "C:x",
            "name:stream",
            "name::$DATA",
            "a*",
            "a?",
            "a\"b",
            "a<b",
            "a>b",
            "a|b",
            "a\0b",
            "a\nb",
            "a\u{7f}",
        ] {
            assert_eq!(check(name), Err(ComponentError::Character), "{name:?}");
        }
    }

    #[test]
    fn a_trailing_dot_or_space_is_refused() {
        for name in ["a.", "a ", "a. ", "a ."] {
            assert_eq!(check(name), Err(ComponentError::Trailing), "{name:?}");
        }
    }

    #[test]
    fn device_names_are_refused_in_any_case_and_with_an_extension() {
        for name in [
            "CON",
            "con",
            "Prn",
            "AUX",
            "nul",
            "NUL.txt",
            "nul.tar.gz",
            "COM1",
            "com9",
            "COM0",
            "LPT1",
            "lpt9.x",
            "CONIN$",
            "conout$",
            "NUL .txt",
        ] {
            assert_eq!(check(name), Err(ComponentError::Reserved), "{name:?}");
        }
    }

    #[test]
    fn a_name_of_255_units_is_accepted_and_256_is_not() {
        assert_eq!(check(&"a".repeat(255)), Ok(()));
        assert_eq!(check(&"a".repeat(256)), Err(ComponentError::TooLong));
        // Two UTF-16 units each.
        assert_eq!(check(&"\u{1F600}".repeat(127)), Ok(()));
        assert_eq!(
            check(&"\u{1F600}".repeat(128)),
            Err(ComponentError::TooLong)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_unicode_is_refused() {
        use std::os::unix::ffi::OsStrExt as _;
        // Unix only: a name with a byte that is not UTF-8 can be built here; on Windows the same case is an unpaired surrogate.
        assert_eq!(
            check_component(OsStr::from_bytes(b"a\xffb")),
            Err(ComponentError::NotUnicode)
        );
    }
}
