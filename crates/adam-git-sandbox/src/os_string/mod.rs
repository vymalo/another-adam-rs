//! Operating-system strings on the wire.
//!
//! A [`WireStr`](crate::protocol::WireStr) is text when it is valid Unicode, and the bytes the
//! operating system holds in base64 when it is not. What "the bytes" are depends on the platform,
//! so this module has one implementation per platform ([`unix`], [`windows`]), as the
//! [`transport`](crate::transport) has:
//!
//! | Target | A string the system holds | Crosses as |
//! |---|---|---|
//! | Unix | any bytes without a NUL | the bytes, unchanged: text if UTF-8, else `{"b64": ...}` |
//! | Windows | UTF-16 code units | text if valid Unicode; **refused** if it holds an unpaired surrogate |
//!
//! Windows never invents bytes. It could carry an unpaired surrogate as WTF-8, but a Unix peer would
//! then read ill-formed UTF-8 as a name of its own, and one string would mean two things on the two
//! ends. A Windows end therefore accepts the `b64` form only when the bytes are UTF-8, and refuses
//! the rest ([`NotUnicode`]). The Unix encoding is a wire value and is pinned by a golden test in
//! [`protocol`](crate::protocol).

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::{contains_nul, from_raw_bytes, into_raw_bytes};
#[cfg(windows)]
pub(crate) use windows::{contains_nul, from_raw_bytes, into_raw_bytes};

/// A string that this platform cannot carry on the wire: it is not valid Unicode (Windows), or the
/// bytes of a `b64` form are not UTF-8 (Windows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a string that is not valid Unicode cannot cross the wire on this platform")]
pub(crate) struct NotUnicode;

/// The `b64` bytes of a peer, as a string, when this platform carries only valid Unicode: the bytes
/// must be UTF-8. Pure, so that it is tested on every target.
#[cfg(any(windows, test))]
pub(crate) fn unicode_from_raw_bytes(raw: Vec<u8>) -> Result<std::ffi::OsString, NotUnicode> {
    String::from_utf8(raw)
        .map(std::ffi::OsString::from)
        .map_err(|_| NotUnicode)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    #[test]
    fn a_platform_of_unicode_takes_utf8_bytes_and_refuses_the_rest() {
        assert_eq!(
            unicode_from_raw_bytes("héllo".as_bytes().to_vec()),
            Ok(OsString::from("héllo"))
        );
        assert_eq!(unicode_from_raw_bytes(Vec::new()), Ok(OsString::new()));
        for bad in [
            vec![b'a', 0xff, 0xfe, b'z'],
            // A UTF-16 surrogate (U+D800) written as UTF-8 is ill-formed: WTF-8 is refused too.
            vec![0xed, 0xa0, 0x80],
            // Cut in the middle of a character.
            vec![0xc3],
        ] {
            assert_eq!(unicode_from_raw_bytes(bad), Err(NotUnicode));
        }
    }
}
