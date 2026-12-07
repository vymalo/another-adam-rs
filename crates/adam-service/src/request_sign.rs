//! [`LeafRequestSigner`]: the process's own leaf (ADR 0109) signing the requests to the thread tools (ADR 0108, decision 5).
//!
//! The orchestration layer's agents' listener takes a `Request-Signature` beside the per-thread token: a detached `COSE_Sign1` of use 4,
//! over the audience, the method, the path, the query and the SHA-256 of the body, made with a key whose sealed record the identity
//! provider keeps in its Redis. A leaf of kind `agent` has one (the provider seals it when it issues the leaf), so the leaf's key signs.
//! No signing proxy and no key outside the process: [`Signing`] hands out the [`CallSigner`] of the leaf held now, and a process with no
//! valid leaf signs nothing, so the request is not sent.

use adam_cose_stream::Alg;
use adam_mcp::{RequestSigner, SignError, SigningInput};
use adam_request_verify::cbor::{bytes, encode, int};
use adam_request_verify::cose::{aad, request_context, sha256, to_be_signed};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ciborium::Value;

use crate::leaf::Signing;

/// The kind of use of a COSE signature that a `Request-Signature` is (the contract's use 4).
const USE_REQUEST: i64 = 4;

/// A `Request-Signature` value for `input`, made with `sign` over the key `kid` of algorithm `alg`, at `iat` with `nonce`.
///
/// # Errors
///
/// [`SignError`] when `sign` fails.
pub fn request_signature(
    kid: &[u8],
    alg: Alg,
    sign: impl FnOnce(&[u8]) -> Result<Vec<u8>, String>,
    input: &SigningInput<'_>,
    iat: i64,
    nonce: [u8; 8],
) -> Result<String, SignError> {
    let failed = |what: &str| SignError(what.to_owned());
    let protected = encode(&Value::Map(vec![
        (int(4), bytes(kid)),
        (
            int(15),
            Value::Map(vec![(int(6), int(iat)), (int(7), bytes(&nonce))]),
        ),
    ]))
    .ok_or_else(|| failed("the protected header does not encode"))?;
    let context = aad(
        USE_REQUEST,
        alg.cose(),
        request_context(
            input.audience,
            input.method,
            input.path,
            input.query,
            &sha256(input.body),
        ),
    );
    let signature = sign(&to_be_signed(&protected, &context, &[])).map_err(SignError)?;
    let message = encode(&Value::Array(vec![
        bytes(&protected),
        Value::Map(Vec::new()),
        Value::Null,
        bytes(&signature),
    ]))
    .ok_or_else(|| failed("the message does not encode"))?;
    Ok(URL_SAFE_NO_PAD.encode(message))
}

/// The requests to the thread tools, signed with the leaf the process holds now.
#[derive(Clone, Debug)]
pub struct LeafRequestSigner {
    signing: Signing,
}

impl LeafRequestSigner {
    /// A signer over `signing`.
    #[must_use]
    pub fn new(signing: Signing) -> Self {
        Self { signing }
    }
}

impl RequestSigner for LeafRequestSigner {
    fn sign(&self, input: &SigningInput<'_>) -> Result<String, SignError> {
        // No leaf yet, or the last one ended: nothing is signed, and the request is not sent.
        let leaf = self
            .signing
            .holder()
            .signer()
            .map_err(|_| SignError("the process holds no valid leaf".into()))?;
        let iat = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_secs()).ok())
            .ok_or_else(|| SignError("the clock is before 1970".into()))?;
        let nonce = {
            let n =
                adam_leaf::CallSigner::nonce().map_err(|_| SignError("no randomness".into()))?;
            let mut short = [0u8; 8];
            short.copy_from_slice(&n[..8]);
            short
        };
        request_signature(
            &leaf.kid(),
            leaf.alg(),
            |tbs| leaf.sign(tbs).map_err(|e| e.to_string()),
            input,
            iat,
            nonce,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adam_request_verify::cose::Key;
    use adam_request_verify::sign::{Signer, seal};
    use adam_request_verify::testkit::{FixedClock, MemoryStore};
    use adam_request_verify::verify::{Limits, Plan, Policy, ReqView, Verifier};
    use ring::rand::SystemRandom;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    const NOW: i64 = 1_800_000_000;
    const KID: [u8; 8] = *b"\x01\x02\x03\x04\x05\x06\x07\x08";

    /// A key we hold: its record is what the identity provider would seal, and we sign with the same key.
    async fn rig() -> (Ed25519KeyPair, Verifier) {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let ours = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let signer = Signer::from_pkcs8(true, pkcs8.as_ref(), KID);
        let idp = Ed25519KeyPair::from_pkcs8(
            Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                .unwrap()
                .as_ref(),
        )
        .unwrap();
        let store = MemoryStore::new();
        let record = signer.record(
            "agent:another-agents/chat",
            "another-agents/chat",
            "agent",
            NOW - 100,
            NOW + 10_000,
        );
        store.put(&KID, &seal(&idp, &KID, &record)).await;
        let verifier = Verifier::new(
            store.clone(),
            store.clone(),
            store,
            FixedClock::at(NOW),
            Key {
                ed25519: true,
                public: idp.public_key().as_ref().to_vec(),
            },
            Limits::default(),
        );
        (ours, verifier)
    }

    fn input<'a>(body: &'a [u8]) -> SigningInput<'a> {
        SigningInput {
            audience: "https://aas.example:8082",
            method: "POST",
            path: "/thread-tools/t1/mcp",
            query: None,
            body,
        }
    }

    async fn admit(verifier: &Verifier, signature: &str, body: &[u8]) -> bool {
        let view = ReqView {
            method: "POST",
            addr: None,
            path: "/thread-tools/t1/mcp",
            query: None,
            request_signature: Some(signature),
            stream_header: None,
            content_type: None,
            has_body: true,
            content_length: None,
        };
        let policy = Policy {
            audience: "https://aas.example:8082",
            max_body: 1 << 20,
            max_stream: 1 << 20,
        };
        match verifier.admit(&view, &policy).await {
            Ok(Plan::Buffer(pending)) => pending.finish(verifier, body).await.is_ok(),
            _ => false,
        }
    }

    #[tokio::test]
    async fn a_signature_made_with_the_leafs_key_verifies_for_that_request_only() {
        let (key, verifier) = rig().await;
        let body = br#"{"jsonrpc":"2.0","method":"tools/list"}"#;
        let signature = request_signature(
            &KID,
            Alg::Ed25519,
            |tbs| Ok(key.sign(tbs).as_ref().to_vec()),
            &input(body),
            NOW,
            [9; 8],
        )
        .unwrap();
        assert!(admit(&verifier, &signature, body).await);
        // Another body is another hash: refused (and a replay of the first is refused too).
        assert!(!admit(&verifier, &signature, b"{}").await);
    }

    #[tokio::test]
    async fn a_failing_key_signs_nothing() {
        let result = request_signature(
            &KID,
            Alg::Ed25519,
            |_| Err("the leaf ended".to_owned()),
            &input(b"{}"),
            NOW,
            [9; 8],
        );
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn with_no_leaf_the_signer_signs_nothing() {
        let signing = Signing::new(adam_leaf::LeafHolder::new());
        let result = LeafRequestSigner::new(signing).sign(&input(b"{}"));
        assert!(result.is_err());
    }
}
