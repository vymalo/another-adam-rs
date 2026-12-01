//! The COSE form of a request signature: an untagged `COSE_Sign1` (RFC 9052 §4.2) over deterministic
//! CBOR (`crate::cbor`), sent as base64url without padding.
//!
//! ```text
//! [ protected, {}, null or payload, signature ]
//! protected = << {4: kid, 15: {6: iat, 7: nonce}} >>
//! ```
//!
//! The protected header holds exactly the key's 8-byte id ([`CoseKid`], label 4) and the CWT Claims
//! of RFC 9597 (label 15) with `iat` (6, an unsigned integer, seconds) and an 8-byte `nonce` (7).
//! There is no `alg`: the key's type gives it ([`SignatureAlgorithm`]), and the verifier puts it in
//! the `external_aad` it rebuilds. The unprotected header is always the empty map; the signature is
//! 64 bytes.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

use super::{KeyId, TurnSignatureError};
use crate::cbor::{self, Item};

/// The bytes of a [`CoseKid`].
pub const COSE_KID_LEN: usize = 8;

/// The bytes of the nonce in a COSE signature's protected header.
pub const COSE_NONCE_LEN: usize = 8;

/// The protected header's label of the key id (RFC 9052 §3.1).
const LABEL_KID: u64 = 4;
/// The protected header's label of the CWT Claims (RFC 9597).
const LABEL_CLAIMS: u64 = 15;
/// The CWT claim `iat` (RFC 8392 §3.1.6).
const CLAIM_IAT: u64 = 6;
/// The CWT claim `cti`, used as the nonce (RFC 8392 §3.1.7).
const CLAIM_NONCE: u64 = 7;

/// The 8-byte key id a COSE signature names its key by: the first 8 bytes of the SHA-256 of the
/// signing certificate's DER ([`of_certificate`](Self::of_certificate)). Not a secret.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CoseKid([u8; COSE_KID_LEN]);

impl CoseKid {
    /// The id `bytes`.
    pub const fn from_bytes(bytes: [u8; COSE_KID_LEN]) -> Self {
        Self(bytes)
    }

    /// Its bytes.
    pub const fn to_bytes(&self) -> [u8; COSE_KID_LEN] {
        self.0
    }

    /// The id of the certificate `der`: the first 8 bytes of its SHA-256.
    pub fn of_certificate(der: &[u8]) -> Self {
        Self::first_eight(&Sha256::digest(der))
    }

    /// The id of a key no certificate names, only the key id `kid` ([`KeyIdentity::Id`](super::KeyIdentity::Id)):
    /// the first 8 bytes of the SHA-256 of the id's text. adam's own rule: a verifier that finds
    /// keys by their certificate knows no such key, and refuses its signatures as an unknown key.
    pub fn of_key_id(kid: &KeyId) -> Self {
        Self::first_eight(&Sha256::digest(kid.as_str().as_bytes()))
    }

    fn first_eight(digest: &[u8]) -> Self {
        let mut bytes = [0_u8; COSE_KID_LEN];
        bytes.copy_from_slice(&digest[..COSE_KID_LEN]);
        Self(bytes)
    }

    /// The id as 16 lowercase hex digits.
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl fmt::Debug for CoseKid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CoseKid({})", self.to_hex())
    }
}

impl fmt::Display for CoseKid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// The algorithm of a key, as the fully specified COSE identifiers of RFC 9864 name it. It comes
/// from the key's type, never from the wire, and goes into the signed `external_aad`.
///
/// Closed on purpose: each is one key type, and a new one must fail to compile where the
/// identifier is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SignatureAlgorithm {
    /// Ed25519 (`-19`). Every key adam signs with is one: [`TurnKeys::sign`](super::TurnKeys::sign)
    /// gives Ed25519 signatures.
    Ed25519,
    /// ECDSA over P-256 with SHA-256 (`-9`), the signature the 64 bytes `r || s`. adam signs with no
    /// such key; the identifier is here so that what it encodes covers both key types a verifier
    /// accepts.
    P256,
}

impl SignatureAlgorithm {
    /// Its COSE identifier (RFC 9864): `-19` or `-9`.
    pub const fn cose(self) -> i64 {
        match self {
            Self::Ed25519 => -19,
            Self::P256 => -9,
        }
    }
}

/// The protected header of a COSE signature: `{4: kid, 15: {6: iat, 7: nonce}}`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CoseHeader {
    /// The signing key's id.
    pub kid: CoseKid,
    /// When it was signed, in seconds since the epoch.
    pub iat: u64,
    /// Its nonce: with `kid` and `iat`, what a replay store keys on.
    pub nonce: [u8; COSE_NONCE_LEN],
}

impl fmt::Debug for CoseHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoseHeader")
            .field("kid", &self.kid)
            .field("iat", &self.iat)
            .finish_non_exhaustive()
    }
}

impl CoseHeader {
    /// The deterministic CBOR of the header: the bytes of the message's protected bucket.
    pub fn to_bytes(&self) -> Vec<u8> {
        cbor::encode(&Item::Map(vec![
            (Item::Uint(LABEL_KID), Item::bytes(&self.kid.to_bytes())),
            (
                Item::Uint(LABEL_CLAIMS),
                Item::Map(vec![
                    (Item::Uint(CLAIM_IAT), Item::Uint(self.iat)),
                    (Item::Uint(CLAIM_NONCE), Item::bytes(&self.nonce)),
                ]),
            ),
        ]))
    }

    /// The header the bytes `protected` hold, when they are exactly that map in deterministic CBOR.
    fn read(protected: &[u8]) -> Option<Self> {
        let Item::Map(entries) = cbor::decode(protected)? else {
            return None;
        };
        // Exactly labels 4 and 15, in that order (the decoder has checked the order): an explicit
        // `alg` (1), even the right one, or any other label is refused.
        let [
            (Item::Uint(LABEL_KID), Item::Bytes(kid)),
            (Item::Uint(LABEL_CLAIMS), Item::Map(claims)),
        ] = entries.as_slice()
        else {
            return None;
        };
        let [
            (Item::Uint(CLAIM_IAT), Item::Uint(iat)),
            (Item::Uint(CLAIM_NONCE), Item::Bytes(nonce)),
        ] = claims.as_slice()
        else {
            return None;
        };
        Some(Self {
            kid: CoseKid::from_bytes(kid.as_slice().try_into().ok()?),
            iat: *iat,
            nonce: nonce.as_slice().try_into().ok()?,
        })
    }
}

/// A `COSE_Sign1` read in the form adam writes.
#[derive(Clone)]
pub(crate) struct CoseSign1 {
    pub(crate) header: CoseHeader,
    /// The protected bucket's bytes, as they came: what is signed.
    pub(crate) protected: Vec<u8>,
    /// The attached payload; `None` when detached (`null`).
    pub(crate) payload: Option<Vec<u8>>,
    pub(crate) signature: [u8; 64],
}

impl CoseSign1 {
    /// The message `encoded` (base64url without padding) holds, when it is an untagged `COSE_Sign1`
    /// of the form adam writes, in deterministic CBOR: the exact protected header, an empty
    /// unprotected map, a payload that is a byte string or `null`, a 64-byte signature.
    pub(crate) fn read(encoded: &str) -> Result<Self, TurnSignatureError> {
        let bytes = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| TurnSignatureError::Malformed)?;
        // One encoding only: the text is the bytes' own base64url.
        if URL_SAFE_NO_PAD.encode(&bytes) != encoded {
            return Err(TurnSignatureError::Malformed);
        }
        // A tag in front (18, `COSE_Sign1_Tagged`) is refused by the decoder, as is any other.
        let Some(Item::Array(parts)) = cbor::decode(&bytes) else {
            return Err(TurnSignatureError::Malformed);
        };
        let [
            Item::Bytes(protected),
            Item::Map(unprotected),
            payload,
            Item::Bytes(signature),
        ] = parts.as_slice()
        else {
            return Err(TurnSignatureError::Malformed);
        };
        if !unprotected.is_empty() {
            return Err(TurnSignatureError::Malformed);
        }
        let payload = match payload {
            Item::Null => None,
            Item::Bytes(payload) => Some(payload.clone()),
            _ => return Err(TurnSignatureError::Malformed),
        };
        let header = CoseHeader::read(protected).ok_or(TurnSignatureError::Malformed)?;
        let signature = <[u8; 64]>::try_from(signature.as_slice())
            .map_err(|_| TurnSignatureError::Malformed)?;
        Ok(Self {
            header,
            protected: protected.clone(),
            payload,
            signature,
        })
    }

    /// The base64url of `[protected, {}, payload or null, signature]`.
    pub(crate) fn write(protected: &[u8], payload: Option<&[u8]>, signature: &[u8; 64]) -> String {
        URL_SAFE_NO_PAD.encode(cbor::encode(&Item::Array(vec![
            Item::bytes(protected),
            Item::Map(vec![]),
            payload.map_or(Item::Null, Item::bytes),
            Item::bytes(signature),
        ])))
    }
}

/// The protected header of the `COSE_Sign1` `message` (base64url without padding), when the whole
/// message is of the form adam writes and verifiers read: the exact header, the empty unprotected
/// map, a byte string or `null` as the payload, a 64-byte signature, deterministic CBOR, no tag.
/// Nothing is verified: no key is looked up and no signature checked.
///
/// adam reads a prompt signature's nonce with it ([`ModelCall::prompt_nonce`](super::ModelCall)).
///
/// # Errors
///
/// [`TurnSignatureError::Malformed`] for anything else.
pub fn cose_header(message: &str) -> Result<CoseHeader, TurnSignatureError> {
    CoseSign1::read(message).map(|m| m.header)
}

/// The RFC 9052 `Sig_structure` of a `COSE_Sign1`, the bytes that are signed:
/// `["Signature1", protected, external_aad, payload]`, the payload `h''` when detached.
pub(crate) fn sig_structure(protected: &[u8], external_aad: &[u8], payload: &[u8]) -> Vec<u8> {
    cbor::encode(&Item::Array(vec![
        Item::text("Signature1"),
        Item::bytes(protected),
        Item::bytes(external_aad),
        Item::bytes(payload),
    ]))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn header() -> CoseHeader {
        CoseHeader {
            kid: CoseKid::from_bytes([0xaa; 8]),
            iat: 1_795_000_000,
            nonce: [0x5a; 8],
        }
    }

    #[test]
    fn the_header_is_the_exact_map() {
        let bytes = header().to_bytes();
        // a2 04 48 <kid> 0f a2 06 1a <iat> 07 48 <nonce>
        assert_eq!(bytes.len(), 29);
        assert_eq!(&bytes[..3], &[0xa2, 0x04, 0x48]);
        assert_eq!(&bytes[11..15], &[0x0f, 0xa2, 0x06, 0x1a]);
        assert_eq!(&bytes[19..21], &[0x07, 0x48]);
        assert_eq!(CoseHeader::read(&bytes), Some(header()));
    }

    #[test]
    fn a_message_round_trips_detached_and_attached() {
        let protected = header().to_bytes();
        for payload in [None, Some(&b"payload"[..])] {
            let text = CoseSign1::write(&protected, payload, &[7; 64]);
            let read = CoseSign1::read(&text).unwrap();
            assert_eq!(read.header, header());
            assert_eq!(read.protected, protected);
            assert_eq!(read.payload.as_deref(), payload);
            assert_eq!(read.signature, [7; 64]);
            assert_eq!(cose_header(&text).unwrap(), header());
        }
    }

    #[test]
    fn the_kid_of_a_certificate_is_its_digests_first_eight_bytes() {
        let kid = CoseKid::of_certificate(b"der");
        assert_eq!(kid.to_bytes(), Sha256::digest(b"der")[..8]);
        assert_eq!(kid.to_hex().len(), 16);
        assert_eq!(format!("{kid:?}"), format!("CoseKid({})", kid.to_hex()));
    }

    #[test]
    fn the_debug_of_a_header_holds_no_nonce() {
        assert!(!format!("{:?}", header()).contains("nonce"));
    }
}
