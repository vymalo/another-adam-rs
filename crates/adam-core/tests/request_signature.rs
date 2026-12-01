//! The request signature (`Turn-Signature`, ADR 0068 amended 2026-12-01) against adam's own test
//! vectors (`tests/vectors/`, test material only): the signer gives the exact strings, the encoder
//! the exact `external_aad` and `Sig_structure` for an Ed25519 and a P-256 key, the verifier accepts
//! them, and refuses a changed request and every message of a form adam does not write.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use adam_core::turn::testkit::Certified;
use adam_core::turn::{
    CertificateChain, CoseKid, Ed25519TurnKeys, KeyId, KeySet, ModelCall, REQUEST_MAX_AGE_SECS,
    REQUEST_MAX_SKEW_SECS, SignatureAlgorithm, SignatureType, TurnKeys, TurnSignatureError,
    cose_header, request_external_aad, request_signed_bytes, sign_detached, sign_request,
    sign_request_at, verify_detached, verify_request,
};
use secrecy::SecretString;

fn vectors() -> Value {
    serde_json::from_str(include_str!("vectors/turn-signatures.test-only.json")).unwrap()
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn eight(text: &str) -> [u8; 8] {
    hex(text).try_into().unwrap()
}

/// One honest case of the vectors.
struct Case {
    key: String,
    alg: i64,
    kid: [u8; 8],
    iat: u64,
    nonce: [u8; 8],
    run: String,
    method: String,
    path: String,
    query: Option<String>,
    body: String,
    prompt_nonce: Option<[u8; 8]>,
    protected: Vec<u8>,
    external_aad: Vec<u8>,
    sig_structure: Vec<u8>,
    turn_signature: String,
}

impl Case {
    fn read(id: &str) -> Self {
        let all = vectors();
        let v = all["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()
            .clone();
        let s = |value: &Value| value.as_str().unwrap().to_owned();
        let r = &v["request"];
        Self {
            key: s(&v["key"]),
            alg: v["alg"].as_i64().unwrap(),
            kid: eight(v["kid"].as_str().unwrap()),
            iat: v["iat"].as_u64().unwrap(),
            nonce: eight(v["nonce"].as_str().unwrap()),
            run: s(&r["run"]),
            method: s(&r["method"]),
            path: s(&r["path"]),
            query: r["query"].as_str().map(str::to_owned),
            body: s(&r["body"]),
            prompt_nonce: v["prompt_nonce"].as_str().map(eight),
            protected: hex(v["protected"].as_str().unwrap()),
            external_aad: hex(v["external_aad"].as_str().unwrap()),
            sig_structure: hex(v["sig_structure"].as_str().unwrap()),
            turn_signature: s(&v["turn_signature"]),
        }
    }

    fn call(&self) -> ModelCall<'_> {
        ModelCall {
            run: &self.run,
            method: &self.method,
            path: &self.path,
            query: self.query.as_deref(),
            body: self.body.as_bytes(),
            prompt_nonce: self.prompt_nonce,
        }
    }

    fn now(&self) -> i64 {
        i64::try_from(self.iat).unwrap()
    }
}

/// The certificates of `stem`, leaf first.
fn chain(stem: &str) -> CertificateChain {
    let der = vectors()["chains"][stem]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| STANDARD.decode(c.as_str().unwrap()).unwrap())
        .collect();
    CertificateChain::new(der).unwrap()
}

fn pem(stem: &str) -> SecretString {
    SecretString::from(match stem {
        "device-ed25519" => include_str!("vectors/keys/device-ed25519.test-only.key.pem"),
        "run-ed25519" => include_str!("vectors/keys/run-ed25519.test-only.key.pem"),
        other => panic!("no Ed25519 key {other}"),
    })
}

/// The Ed25519 key `stem`, named by its certificate chain.
fn certified(stem: &str) -> Certified {
    let chain = chain(stem);
    let inner =
        Ed25519TurnKeys::from_pkcs8_pem(&pem(stem), Some(chain.kid().clone()), None).unwrap();
    Certified::new(inner, chain)
}

#[tokio::test]
async fn each_ed25519_case_gives_the_exact_string() {
    for id in ["device", "cloud", "no-prompt"] {
        let case = Case::read(id);
        assert_eq!(case.alg, SignatureAlgorithm::Ed25519.cose(), "{id}");
        let keys = certified(&case.key);
        let chain = chain(&case.key);
        assert_eq!(
            chain.cose_kid().to_bytes(),
            case.kid,
            "{id}: the leaf's kid"
        );
        assert_eq!(
            CoseKid::of_certificate(&chain.certificates()[0]),
            chain.cose_kid()
        );

        assert_eq!(
            request_external_aad(SignatureAlgorithm::Ed25519, &case.call()),
            case.external_aad,
            "{id}: external_aad"
        );
        assert_eq!(
            request_signed_bytes(SignatureAlgorithm::Ed25519, &case.protected, &case.call()),
            case.sig_structure,
            "{id}: Sig_structure"
        );
        let signature = sign_request_at(&keys, &case.call(), case.iat, case.nonce)
            .await
            .unwrap();
        assert_eq!(signature, case.turn_signature, "{id}: the exact string");

        let header = cose_header(&signature).unwrap();
        assert_eq!(header.kid.to_bytes(), case.kid);
        assert_eq!(header.iat, case.iat);
        assert_eq!(header.nonce, case.nonce);
        assert_eq!(header.to_bytes(), case.protected);

        let set = keys.key_set().await.unwrap();
        let verified = verify_request(&set, &signature, &case.call(), case.now()).unwrap();
        assert_eq!(&verified.kid, chain.kid());
        assert_eq!(verified.cose_kid.to_bytes(), case.kid);
        assert_eq!((verified.iat, verified.nonce), (case.iat, case.nonce));
    }
}

/// adam signs with no P-256 key; what it encodes for one is the vector's, to the byte, and the
/// message reads as the form.
#[tokio::test]
async fn the_p256_case_signs_the_bytes_adam_builds() {
    let case = Case::read("p256");
    assert_eq!(case.alg, SignatureAlgorithm::P256.cose());
    assert_eq!(
        request_external_aad(SignatureAlgorithm::P256, &case.call()),
        case.external_aad
    );
    assert_eq!(
        request_signed_bytes(SignatureAlgorithm::P256, &case.protected, &case.call()),
        case.sig_structure
    );
    let header = cose_header(&case.turn_signature).unwrap();
    assert_eq!(header.kid, chain("p256").cose_kid());
    assert_eq!(header.to_bytes(), case.protected);
    // An Ed25519 key set does not hold it: the key is unknown, named by its 8 bytes in hex.
    let set = certified("device-ed25519").key_set().await.unwrap();
    assert_eq!(
        verify_request(&set, &case.turn_signature, &case.call(), case.now()),
        Err(TurnSignatureError::UnknownKey {
            kid: KeyId::new(header.kid.to_hex()).unwrap()
        })
    );
}

/// The verifier rebuilds `external_aad` from the request: a request that differs in any member
/// does not verify, and neither does a changed byte of the signature.
#[tokio::test]
async fn a_request_that_differs_from_the_one_signed_fails() {
    for id in ["device", "cloud"] {
        let case = Case::read(id);
        let keys = certified(&case.key);
        let set = keys.key_set().await.unwrap();
        let kid = chain(&case.key).kid().clone();
        let call = case.call();
        let signature = &case.turn_signature;
        let other_query = if call.query.is_some() {
            None
        } else {
            Some("x=1")
        };
        for (what, changed) in [
            (
                "body",
                ModelCall {
                    body: b"{}",
                    ..call
                },
            ),
            (
                "path",
                ModelCall {
                    path: "/v1/chat/completions",
                    ..call
                },
            ),
            (
                "query",
                ModelCall {
                    query: other_query,
                    ..call
                },
            ),
            (
                "empty query",
                ModelCall {
                    query: Some(""),
                    ..call
                },
            ),
            (
                "method",
                ModelCall {
                    method: "PUT",
                    ..call
                },
            ),
            (
                "run",
                ModelCall {
                    run: "run-test-9999",
                    ..call
                },
            ),
            (
                "prompt nonce",
                ModelCall {
                    prompt_nonce: Some([9; 8]),
                    ..call
                },
            ),
            (
                "no prompt",
                ModelCall {
                    prompt_nonce: None,
                    ..call
                },
            ),
        ] {
            assert_eq!(
                verify_request(&set, signature, &changed, case.now()),
                Err(TurnSignatureError::Invalid { kid: kid.clone() }),
                "{id}: {what}"
            );
        }

        let mut bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(signature)
            .unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let tampered = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        assert_eq!(
            verify_request(&set, &tampered, &call, case.now()),
            Err(TurnSignatureError::Invalid { kid: kid.clone() })
        );

        let now = case.now();
        verify_request(&set, signature, &call, now + REQUEST_MAX_AGE_SECS).unwrap();
        verify_request(&set, signature, &call, now - REQUEST_MAX_SKEW_SECS).unwrap();
        assert_eq!(
            verify_request(&set, signature, &call, now + REQUEST_MAX_AGE_SECS + 1),
            Err(TurnSignatureError::Expired)
        );
        assert_eq!(
            verify_request(&set, signature, &call, now - REQUEST_MAX_SKEW_SECS - 1),
            Err(TurnSignatureError::Expired)
        );

        assert!(matches!(
            verify_request(&KeySet::new(), signature, &call, now),
            Err(TurnSignatureError::UnknownKey { .. })
        ));
        let mut revoked = (*set).clone();
        revoked.revoke(kid.clone());
        assert_eq!(
            verify_request(&revoked, signature, &call, now),
            Err(TurnSignatureError::Revoked { kid })
        );
    }
}

/// Each refused message is signed validly by the device key over the `device` request; only its
/// form (or, for `R-alg`, the algorithm in its `external_aad`) is wrong.
#[tokio::test]
async fn every_refused_message_is_refused() {
    let case = Case::read("device");
    let set = certified("device-ed25519").key_set().await.unwrap();
    let kid = chain("device-ed25519").kid().clone();
    let all = vectors();
    let refused = all["refused"].as_array().unwrap();
    assert_eq!(refused.len(), 16);
    for r in refused {
        let id = r["id"].as_str().unwrap();
        let want = match r["expect"].as_str().unwrap() {
            "malformed" => TurnSignatureError::Malformed,
            "invalid" => TurnSignatureError::Invalid { kid: kid.clone() },
            other => panic!("{id}: no answer {other}"),
        };
        let signature = r["turn_signature"].as_str().unwrap();
        assert_eq!(
            verify_request(&set, signature, &case.call(), case.now()),
            Err(want),
            "{id}: {}",
            r["description"]
        );
    }
}

/// A key named by its id alone, with no certificate, is named by the first 8 bytes of the SHA-256
/// of the id's text, and its own key set finds it.
#[tokio::test]
async fn a_key_named_by_its_id_alone_is_found_by_its_8_byte_id() {
    let case = Case::read("device");
    let kid = KeyId::new("vault:turn-key#v1").unwrap();
    let keys =
        Ed25519TurnKeys::from_pkcs8_pem(&pem("device-ed25519"), Some(kid.clone()), None).unwrap();
    let signature = sign_request_at(&keys, &case.call(), case.iat, case.nonce)
        .await
        .unwrap();
    assert_eq!(
        cose_header(&signature).unwrap().kid,
        CoseKid::of_key_id(&kid)
    );
    let set = keys.key_set().await.unwrap();
    assert_eq!(set.by_cose_kid(&CoseKid::of_key_id(&kid)), Some(&kid));
    let verified = verify_request(&set, &signature, &case.call(), case.now()).unwrap();
    assert_eq!(verified.kid, kid);
}

/// Each signature now has its own 8-byte nonce, and each verifies.
#[tokio::test]
async fn each_signature_has_its_own_nonce() {
    let keys = <dyn TurnKeys>::ephemeral().unwrap();
    let set = keys.key_set().await.unwrap();
    let call = ModelCall {
        run: "run-1",
        method: "POST",
        path: "/v1/responses",
        query: None,
        body: b"{}",
        prompt_nonce: None,
    };
    let one = sign_request(&*keys, &call).await.unwrap();
    let two = sign_request(&*keys, &call).await.unwrap();
    assert_ne!(one, two);
    let now = jiff::Timestamp::now().as_second();
    let a = verify_request(&set, &one, &call, now).unwrap();
    let b = verify_request(&set, &two, &call, now).unwrap();
    assert_ne!(a.nonce, b.nonce);
    assert!(!format!("{call:?}").contains("{}"), "{call:?}");
}

/// A history signature and a request signature are two forms: neither reads as the other.
#[tokio::test]
async fn a_history_signature_is_never_a_request_signature() {
    let case = Case::read("device");
    let keys = certified("device-ed25519");
    let set = keys.key_set().await.unwrap();
    let jws = sign_detached(&keys, SignatureType::Request, b"x")
        .await
        .unwrap();
    assert_eq!(
        verify_request(&set, &jws, &case.call(), case.now()),
        Err(TurnSignatureError::Malformed)
    );
    assert_eq!(
        verify_detached(&set, SignatureType::Request, b"x", &case.turn_signature),
        Err(TurnSignatureError::Malformed)
    );
}

/// The acceptance window is 300 s back and 60 s ahead of the verifier's clock, to the second. (A
/// replay store's 10 minutes of retention is the verifier's, not an acceptance window.)
#[tokio::test]
async fn the_window_is_300_seconds_back_and_60_ahead() {
    assert_eq!(REQUEST_MAX_AGE_SECS, 300);
    assert_eq!(REQUEST_MAX_SKEW_SECS, 60);

    let case = Case::read("device");
    let keys = Ed25519TurnKeys::from_pkcs8_pem(
        &pem("device-ed25519"),
        Some(KeyId::new("vault:turn-key#v1").unwrap()),
        None,
    )
    .unwrap();
    let set = keys.key_set().await.unwrap();
    let call = case.call();
    let iat = i64::try_from(case.iat).unwrap();
    let signature = sign_request_at(&keys, &call, case.iat, case.nonce)
        .await
        .unwrap();
    let at = |now: i64| verify_request(&set, &signature, &call, now);

    // The verifier's clock is `iat + 300`: the signature is 300 s old.
    assert!(at(iat + 300).is_ok());
    assert_eq!(at(iat + 301), Err(TurnSignatureError::Expired));
    // The verifier's clock is `iat - 60`: the signature is 60 s ahead.
    assert!(at(iat - 60).is_ok());
    assert_eq!(at(iat - 61), Err(TurnSignatureError::Expired));
    // The middle, and a 10-minute-old signature, which the retention of a replay store is not a
    // reason to accept.
    assert!(at(iat).is_ok());
    assert_eq!(at(iat + 600), Err(TurnSignatureError::Expired));
}
