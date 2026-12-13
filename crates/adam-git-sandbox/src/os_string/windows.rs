//! Windows: a string is UTF-16, and the wire carries valid Unicode only.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt as _;

use super::{NotUnicode, unicode_from_raw_bytes};

/// A string that is not valid Unicode has no bytes to send: it is refused. (Valid Unicode never
/// gets here; it crosses as text.)
pub(crate) fn into_raw_bytes(_raw: OsString) -> Result<Vec<u8>, NotUnicode> {
    Err(NotUnicode)
}

/// The string of the bytes of a `b64` form: the bytes must be UTF-8.
pub(crate) fn from_raw_bytes(raw: Vec<u8>) -> Result<OsString, NotUnicode> {
    unicode_from_raw_bytes(raw)
}

/// Whether `value` holds a NUL unit, which no program receives in an argument or a variable.
pub(crate) fn contains_nul(value: &OsStr) -> bool {
    value.encode_wide().any(|unit| unit == 0)
}

#[cfg(test)]
mod tests {
    use std::os::windows::ffi::OsStringExt as _;

    use super::*;

    fn unpaired_surrogate() -> OsString {
        OsString::from_wide(&[u16::from(b'a'), 0xD800, u16::from(b'z')])
    }

    #[test]
    fn a_string_with_an_unpaired_surrogate_has_no_bytes_to_send() {
        let raw = unpaired_surrogate();
        assert!(raw.clone().into_string().is_err(), "it is not Unicode");
        assert_eq!(into_raw_bytes(raw), Err(NotUnicode));
    }

    #[test]
    fn bytes_that_are_not_utf8_are_refused() {
        assert_eq!(from_raw_bytes(vec![b'a', 0xff]), Err(NotUnicode));
        assert_eq!(
            from_raw_bytes("é".as_bytes().to_vec()),
            Ok(OsString::from("é"))
        );
    }

    #[test]
    fn a_nul_is_found_even_beside_a_surrogate() {
        assert!(contains_nul(&OsString::from_wide(&[0xD800, 0])));
        assert!(!contains_nul(&unpaired_surrogate()));
    }
}
