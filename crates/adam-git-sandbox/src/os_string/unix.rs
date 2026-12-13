//! Unix: a string is its bytes, and the wire carries them unchanged.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};

use super::NotUnicode;

/// The bytes of a string that is not valid UTF-8, for the `b64` form.
pub(crate) fn into_raw_bytes(raw: OsString) -> Result<Vec<u8>, NotUnicode> {
    Ok(raw.into_vec())
}

/// The string of the bytes of a `b64` form: every byte sequence is a string on Unix.
pub(crate) fn from_raw_bytes(raw: Vec<u8>) -> Result<OsString, NotUnicode> {
    Ok(OsString::from_vec(raw))
}

/// Whether `value` holds a NUL byte, which no program receives in an argument or a variable.
pub(crate) fn contains_nul(value: &OsStr) -> bool {
    value.as_bytes().contains(&0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_sequence_is_a_string_and_back() {
        let raw = vec![b'a', 0xff, 0xfe, b'z'];
        let string = from_raw_bytes(raw.clone()).unwrap();
        assert_eq!(into_raw_bytes(string).unwrap(), raw);
    }

    #[test]
    fn a_nul_is_found_anywhere() {
        assert!(contains_nul(OsStr::from_bytes(b"a\0b")));
        assert!(contains_nul(OsStr::from_bytes(&[0xff, 0])));
        assert!(!contains_nul(OsStr::from_bytes(&[0xff, b'a'])));
    }
}
