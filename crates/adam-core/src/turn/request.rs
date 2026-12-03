//! The request signature: adam's signature of **one model request** as it sends it, carried in the
//! header [`TURN_SIGNATURE_HEADER`] ([ADR 0068], *Amended 2026-12-01 (the request signature as
//! COSE)*).
//!
//! It is a detached `COSE_Sign1` ([`cose_header`](super::cose_header)): the protected header
//! `{4: kid, 15: {6: iat, 7: nonce}}`, an empty unprotected header, the payload `null`, and a
//! 64-byte signature over the RFC 9052 `Sig_structure`
//!
//! ```text
//! ["Signature1", protected, external_aad, h'']
//! external_aad = [1, 3, alg, run, method, path, query or null, sha256(body), prompt_nonce]
//! ```
//!
//! `1` is the format's version and `3` its use (a turn signature). `alg` is the key's (`-19` for
//! Ed25519, `-9` for P-256), never sent. The verifier rebuilds `external_aad` from the request, so
//! the message carries only the header and the signature.
//!
//! [ADR 0068]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md

use std::fmt;

use sha2::{Digest, Sha256};

use super::cose::{
    COSE_NONCE_LEN, CoseHeader, CoseKid, CoseSign1, SignatureAlgorithm, sig_structure,
};
use super::form::{MAX_SIGNATURE_LEN, TurnSignatureError};
use super::{KeyId, KeySet, Signature, TurnKeyError, TurnKeys};
use crate::cbor::{self, Item};

/// The header a signed model request carries its signature in.
pub const TURN_SIGNATURE_HEADER: &str = "Turn-Signature";

/// The bytes of a request signature's nonce.
pub const REQUEST_NONCE_LEN: usize = COSE_NONCE_LEN;

/// How old a request signature's `iat` may be, in seconds, when it is verified: 300 s before the
/// verifier's clock. This is the acceptance window, not the replay store's retention (10 minutes).
pub const REQUEST_MAX_AGE_SECS: i64 = 300;

/// How far ahead of the verifier's clock a request signature's `iat` may be, in seconds.
pub const REQUEST_MAX_SKEW_SECS: i64 = 60;

/// The first member of `external_aad`: the format's version.
const FORMAT_VERSION: u64 = 1;

/// The second member of `external_aad`: the use, a turn signature.
const USE_TURN: u64 = 3;

/// One model request as adam sends it: what a request signature covers.
///
/// `Debug` shows the run, the method, the path and the body's length: never the body, which
/// holds the prompt, nor the query.
#[derive(Clone, Copy)]
pub struct ModelCall<'a> {
    /// The root run the request belongs to: the value of `X-Run-Id` beside it.
    pub run: &'a str,
    /// The HTTP method, upper case (`POST`).
    pub method: &'a str,
    /// The path as sent (`/v1/responses`), without the query.
    pub path: &'a str,
    /// The query as sent, without its `?`; `None` when the request target has no `?`.
    pub query: Option<&'a str>,
    /// The body's exact bytes.
    pub body: &'a [u8],
    /// The 8-byte nonce of the prompt signature the request belongs to: the statement's, or on a
    /// device the person's envelope's. `None` when the run has neither, written as CBOR `null`
    /// (adam's choice: a verifier that requires a prompt refuses such a call for the missing
    /// prompt header).
    pub prompt_nonce: Option<[u8; COSE_NONCE_LEN]>,
}

impl fmt::Debug for ModelCall<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModelCall")
            .field("run", &self.run)
            .field("method", &self.method)
            .field("path", &self.path)
            .field("query", &self.query.map(|_| "[set]"))
            .field("body_len", &self.body.len())
            .field("prompt_nonce", &self.prompt_nonce.map(|_| "[set]"))
            .finish()
    }
}

/// The SHA-256 of `body`: the `external_aad`'s eighth member.
pub fn body_sha256(body: &[u8]) -> [u8; 32] {
    Sha256::digest(body).into()
}

/// The deterministic CBOR of a request signature's `external_aad` for `call` under a key of `alg`:
/// `[1, 3, alg, run, method, path, query or null, sha256(body), prompt_nonce or null]`.
pub fn request_external_aad(alg: SignatureAlgorithm, call: &ModelCall<'_>) -> Vec<u8> {
    cbor::encode(&Item::Array(vec![
        Item::Uint(FORMAT_VERSION),
        Item::Uint(USE_TURN),
        Item::int(alg.cose()),
        Item::text(call.run),
        Item::text(call.method),
        Item::text(call.path),
        call.query.map_or(Item::Null, Item::text),
        Item::bytes(&body_sha256(call.body)),
        call.prompt_nonce.map_or(Item::Null, |n| Item::bytes(&n)),
    ]))
}

/// The bytes a request signature signs: the `Sig_structure` `["Signature1", protected,
/// external_aad, h'']` of `call` under the protected header `protected` and a key of `alg`.
pub fn request_signed_bytes(
    alg: SignatureAlgorithm,
    protected: &[u8],
    call: &ModelCall<'_>,
) -> Vec<u8> {
    sig_structure(protected, &request_external_aad(alg, call), &[])
}

/// Sign `request` with the current key of `keys`, now, with a new random nonce: the value of the
/// [`TURN_SIGNATURE_HEADER`]. Each attempt of a request is signed anew.
///
/// # Errors
///
/// [`TurnKeyError`] from the keys, and [`TurnKeyError::Unavailable`] when the system gives no
/// random numbers or the clock is before 1970.
pub async fn sign_request(
    keys: &(impl TurnKeys + ?Sized),
    request: &ModelCall<'_>,
) -> Result<String, TurnKeyError> {
    let mut nonce = [0_u8; REQUEST_NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|_| TurnKeyError::Unavailable("no randomness".into()))?;
    let iat = u64::try_from(jiff::Timestamp::now().as_second())
        .map_err(|_| TurnKeyError::Unavailable("the clock is before 1970".into()))?;
    sign_request_at(keys, request, iat, nonce).await
}

/// [`sign_request`] with a given `iat` (seconds since the epoch) and `nonce`: for a test vector,
/// never for a real request (a repeated nonce is a replay).
///
/// The key is named by [`KeyIdentity::cose_kid`](super::KeyIdentity::cose_kid); the algorithm is
/// Ed25519, the only kind of key [`TurnKeys`] signs with. No certificate travels with it.
///
/// # Errors
///
/// [`TurnKeyError`] from the keys.
pub async fn sign_request_at(
    keys: &(impl TurnKeys + ?Sized),
    request: &ModelCall<'_>,
    iat: u64,
    nonce: [u8; REQUEST_NONCE_LEN],
) -> Result<String, TurnKeyError> {
    let current = keys.current().await?;
    let protected = CoseHeader {
        kid: current.identity.cose_kid(),
        iat,
        nonce,
    }
    .to_bytes();
    let signed = request_signed_bytes(SignatureAlgorithm::Ed25519, &protected, request);
    let signature = keys.sign(current.kid(), &signed).await?;
    Ok(CoseSign1::write(&protected, None, &signature.to_bytes()))
}

/// What a verified request signature says beyond the request it covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedRequest {
    /// The key that made it, as the key set names it.
    pub kid: KeyId,
    /// The 8-byte id the signature named the key by.
    pub cose_kid: CoseKid,
    /// When adam signed, in seconds since the epoch.
    pub iat: u64,
    /// Its nonce: with the key and `iat`, what a replay store remembers.
    pub nonce: [u8; REQUEST_NONCE_LEN],
}

/// Verify that `signature` is adam's signature of `request` by a key of `set`, at `now` (seconds
/// since the epoch): the form, then the key ([`KeySet::by_cose_kid`]), then the signature over the
/// `Sig_structure` rebuilt from `request` (Ed25519, the key set's only kind), then `iat` within
/// [`REQUEST_MAX_AGE_SECS`] before and [`REQUEST_MAX_SKEW_SECS`] after `now`. A replay store is
/// the verifier's, not this function's.
///
/// # Errors
///
/// [`TurnSignatureError`]: `Malformed` for anything but the form adam writes (not base64url without
/// padding, a tag in front, not deterministic CBOR, an attached payload, a non-empty unprotected
/// header, a protected header that is not exactly `{4: kid, 15: {6: iat, 7: nonce}}`, an explicit
/// `alg`, a `kid` or nonce that is not 8 bytes, a signature that is not 64 bytes), `TooLong`,
/// `UnknownKey` (named by the 8-byte id in hex) and `Revoked`, `Invalid` for a request that
/// differs from the one signed in any member, and `Expired`.
pub fn verify_request(
    set: &KeySet,
    signature: &str,
    request: &ModelCall<'_>,
    now: i64,
) -> Result<VerifiedRequest, TurnSignatureError> {
    if signature.len() > MAX_SIGNATURE_LEN {
        return Err(TurnSignatureError::TooLong);
    }
    let message = CoseSign1::read(signature)?;
    if message.payload.is_some() {
        return Err(TurnSignatureError::Malformed);
    }
    let header = message.header;
    let Some(kid) = set.by_cose_kid(&header.kid).cloned() else {
        return Err(TurnSignatureError::UnknownKey {
            kid: KeyId::new(header.kid.to_hex()).map_err(|_| TurnSignatureError::Malformed)?,
        });
    };
    if set.is_revoked(&kid) {
        return Err(TurnSignatureError::Revoked { kid });
    }
    let Some(key) = set.key(&kid) else {
        return Err(TurnSignatureError::UnknownKey { kid });
    };
    let signed = request_signed_bytes(SignatureAlgorithm::Ed25519, &message.protected, request);
    if !key.verifies(&signed, &Signature::from_bytes(message.signature)) {
        return Err(TurnSignatureError::Invalid { kid });
    }
    let iat = i64::try_from(header.iat).map_err(|_| TurnSignatureError::Expired)?;
    if iat < now.saturating_sub(REQUEST_MAX_AGE_SECS)
        || iat > now.saturating_add(REQUEST_MAX_SKEW_SECS)
    {
        return Err(TurnSignatureError::Expired);
    }
    Ok(VerifiedRequest {
        kid,
        cose_kid: header.kid,
        iat: header.iat,
        nonce: header.nonce,
    })
}
