//! The prompt statement of a run and the person's envelope (`prompt-statement/v1`, [ADR 0077]):
//! two signed values a client sends with a message, which every model call of the run carries to
//! the injector in front of the model as headers ([`InjectedRun`](crate::InjectedRun)).
//!
//! adam checks that each is a signature of a bounded size, a compact JWS or an untagged
//! `COSE_Sign1` as base64url, keeps them with the run, and sends them byte for byte. Whoever
//! verifies a signature is in front of the model, not here. The one thing adam reads for its
//! request signature is the prompt's 8-byte nonce ([`PromptStatement::prompt_nonce`]): the nonce in
//! the protected header of the statement, or, on a device with no statement, of the envelope; only a
//! COSE signature has one ([ADR 0068], *Amended 2026-12-01*). Neither value is ever printed: `Debug`
//! says only whether a value is there, and no error quotes one.
//!
//! [ADR 0077]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0077-a-model-call-carries-the-prompt-statement-and-the-persons-envelope.md
//! [ADR 0068]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

/// The header that carries the prompt statement, the signature as it came.
pub const PROMPT_STATEMENT_HEADER: &str = "Prompt-Statement";

/// The header that carries the person's envelope, the signature as it came. Absent when the
/// message carried none.
pub const PROMPT_USER_SIGNATURE_HEADER: &str = "Prompt-User-Signature";

/// The longest signature kept, in bytes, for each of the two values. A longer one is refused, never cut:
/// a header of that size passes the proxies a model endpoint sits behind, and a statement is a
/// signature over a prompt, not the prompt.
pub const MAX_PROMPT_SIGNATURE_BYTES: usize = 8 * 1024;

/// The prompt statement of a run and, when the message carried one, the person's envelope: each a
/// signature of at most [`MAX_PROMPT_SIGNATURE_BYTES`] bytes, either a compact JWS (RFC 7515 §7.1)
/// or an untagged `COSE_Sign1` (RFC 9052) as base64url without padding, of the form
/// [`adam_core::turn::cose_header`] reads. A device, which has no orchestrator to state the prompt,
/// sends the envelope alone ([`envelope`](Self::envelope)); at least one of the two is always
/// there.
///
/// Built only through [`new`](Self::new) (deserializing checks the same), so a value of this type
/// is always safe to put in a header: base64url segments joined by dots. Its `Debug` holds no
/// value.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct PromptStatement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    statement: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user: Option<String>,
}

impl PromptStatement {
    /// The statement `statement` and the envelope `user`, when each is a signature of at most
    /// [`MAX_PROMPT_SIGNATURE_BYTES`] bytes (see the type).
    ///
    /// # Errors
    ///
    /// [`NotAPromptStatement`] naming which of the two is not one. It quotes neither.
    pub fn new(
        statement: impl Into<String>,
        user: Option<String>,
    ) -> Result<Self, NotAPromptStatement> {
        Self::from_parts(Some(statement.into()), user)
    }

    /// The person's envelope `user` alone, with no statement: a device's (the shared
    /// prompt-signature contract's device path), when it is a signature of at most
    /// [`MAX_PROMPT_SIGNATURE_BYTES`] bytes (see the type).
    ///
    /// # Errors
    ///
    /// [`NotAPromptStatement::User`]. It does not quote the value.
    pub fn envelope(user: impl Into<String>) -> Result<Self, NotAPromptStatement> {
        Self::from_parts(None, Some(user.into()))
    }

    /// The statement and the envelope, each optional, and not both absent.
    ///
    /// # Errors
    ///
    /// [`NotAPromptStatement`] naming which is not a signature of either form, or
    /// [`NotAPromptStatement::Neither`].
    pub fn from_parts(
        statement: Option<String>,
        user: Option<String>,
    ) -> Result<Self, NotAPromptStatement> {
        if statement
            .as_deref()
            .is_some_and(|s| !is_prompt_signature(s))
        {
            return Err(NotAPromptStatement::Statement);
        }
        if user
            .as_deref()
            .is_some_and(|user| !is_prompt_signature(user))
        {
            return Err(NotAPromptStatement::User);
        }
        if statement.is_none() && user.is_none() {
            return Err(NotAPromptStatement::Neither);
        }
        Ok(Self { statement, user })
    }

    /// The statement, byte for byte as it came; `None` for a device's envelope alone.
    pub fn statement(&self) -> Option<&str> {
        self.statement.as_deref()
    }

    /// The 8-byte nonce of the prompt a request signature binds: the nonce in the protected header
    /// of the statement when there is one, else of the envelope ([`adam_core::turn::cose_header`]).
    ///
    /// # Errors
    ///
    /// [`NoPromptId`] when that value is a compact JWS, which carries no such nonce. It quotes
    /// nothing.
    pub fn prompt_nonce(&self) -> Result<[u8; 8], NoPromptId> {
        let value = self
            .statement
            .as_deref()
            .or(self.user.as_deref())
            .ok_or(NoPromptId)?;
        adam_core::turn::cose_header(value)
            .map(|header| header.nonce)
            .map_err(|_| NoPromptId)
    }

    /// The person the statement is for: `sub`, a member of a JWS statement's attached payload, as
    /// a non-empty string. A COSE statement does not carry the person (its verifier knows it) and
    /// answers [`NoPerson`].
    ///
    /// A device sends the person's envelope alone ([`envelope`](Self::envelope)), which names no
    /// person a certificate can carry: it answers [`NoPerson`]. Nothing is verified here: `sub` is
    /// the value the statement carries, and whether it is the person's is the verifier's check.
    ///
    /// # Errors
    ///
    /// [`NoPerson`] when there is no statement, it is a COSE one, or its payload has no non-empty
    /// string `sub`. It quotes nothing.
    pub fn person(&self) -> Result<String, NoPerson> {
        let statement = self.statement.as_deref().ok_or(NoPerson)?;
        statement
            .split('.')
            .nth(1)
            .and_then(base64url_decode)
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|value| value.get("sub")?.as_str().map(str::to_owned))
            .filter(|person| !person.is_empty())
            .ok_or(NoPerson)
    }

    /// The person's envelope, byte for byte as it came; `None` when the message carried none.
    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }
}

impl fmt::Debug for PromptStatement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PromptStatement")
            .field("statement", &self.statement.as_ref().map(|_| "[REDACTED]"))
            .field("user", &self.user.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

impl<'de> Deserialize<'de> for PromptStatement {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(default)]
            statement: Option<String>,
            #[serde(default)]
            user: Option<String>,
        }
        let raw = Raw::deserialize(deserializer)?;
        Self::from_parts(raw.statement, raw.user).map_err(serde::de::Error::custom)
    }
}

/// Which of the two values is not a signature of at most [`MAX_PROMPT_SIGNATURE_BYTES`] bytes, a
/// compact JWS or a `COSE_Sign1` as base64url. The message names the value, never its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotAPromptStatement {
    /// The statement.
    #[error(
        "the prompt statement is not a compact JWS (three base64url segments joined by dots) or a \
         COSE_Sign1 (base64url) of at most {MAX_PROMPT_SIGNATURE_BYTES} bytes"
    )]
    Statement,
    /// The person's envelope.
    #[error(
        "the person's envelope is not a compact JWS (three base64url segments joined by dots) or a \
         COSE_Sign1 (base64url) of at most {MAX_PROMPT_SIGNATURE_BYTES} bytes"
    )]
    User,
    /// Neither a statement nor an envelope.
    #[error("a prompt statement holds a statement, the person's envelope, or both")]
    Neither,
}

/// A prompt statement with no 8-byte nonce to bind ([`PromptStatement::prompt_nonce`]): the
/// statement, or the envelope when there is no statement, is a compact JWS, not a `COSE_Sign1`. It
/// quotes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "the prompt statement carries no 8-byte nonce: the statement (or, without one, the envelope) \
     is not a COSE_Sign1"
)]
pub struct NoPromptId;

/// A prompt statement that names no person ([`PromptStatement::person`]): there is no statement (a
/// device's envelope alone), or its payload has no non-empty string `sub`. It quotes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the prompt statement names no person (the statement's `sub`)")]
pub struct NoPerson;

/// Whether `value` is a prompt signature adam keeps: a compact JWS ([`is_compact_jws`]), or a
/// `COSE_Sign1` of the form [`adam_core::turn::cose_header`] reads, of at most
/// [`MAX_PROMPT_SIGNATURE_BYTES`] bytes. No signature is checked.
fn is_prompt_signature(value: &str) -> bool {
    is_compact_jws(value)
        || (value.len() <= MAX_PROMPT_SIGNATURE_BYTES
            && adam_core::turn::cose_header(value).is_ok())
}

/// RFC 4648 §5 without padding, the alphabet [`is_compact_jws`] admits.
fn base64url_decode(text: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text)
        .ok()
}

/// Whether `jws` is the compact serialization of a JWS: `header.payload.signature`, each segment
/// base64url without padding (RFC 7515 §2 and §7.1), the header and the signature not empty (the
/// payload may be, for a detached payload, RFC 7515 Appendix F), at most [`MAX_PROMPT_SIGNATURE_BYTES`]
/// bytes. Nothing is decoded and no signature is checked.
fn is_compact_jws(jws: &str) -> bool {
    if jws.len() > MAX_PROMPT_SIGNATURE_BYTES {
        return false;
    }
    let segments: Vec<&str> = jws.split('.').collect();
    let [header, payload, signature] = segments.as_slice() else {
        return false;
    };
    let base64url = |segment: &str| {
        segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    };
    !header.is_empty()
        && !signature.is_empty()
        && base64url(header)
        && base64url(payload)
        && base64url(signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JWS: &str = "eyJhbGciOiJFZERTQSJ9.eyJwIjoiaGkifQ.c2lnbmF0dXJl";

    #[test]
    fn a_compact_jws_is_kept_as_it_came() {
        let both = PromptStatement::new(JWS, Some(format!("{JWS}x"))).unwrap();
        assert_eq!(both.statement(), Some(JWS));
        assert_eq!(both.user(), Some(format!("{JWS}x").as_str()));
        assert_eq!(PromptStatement::new(JWS, None).unwrap().user(), None);
        // A detached payload is a compact JWS too.
        assert!(PromptStatement::new("eyJh..c2ln", None).is_ok());
    }

    #[test]
    fn anything_else_is_refused_and_named_without_its_content() {
        for bad in [
            "",
            "a.b",
            "a.b.c.d",
            ".b.c",
            "a.b.",
            "a.b=.c",
            "a.b.c\r\nX-Evil: 1",
            "a b.c.d",
            "é.b.c",
        ] {
            let err = PromptStatement::new(bad, None).unwrap_err();
            assert_eq!(err, NotAPromptStatement::Statement, "{bad:?}");
            if !bad.is_empty() {
                assert!(!err.to_string().contains(bad), "{err}");
            }
            assert_eq!(
                PromptStatement::new(JWS, Some(bad.to_owned())).unwrap_err(),
                NotAPromptStatement::User,
                "{bad:?}"
            );
        }
        let long = format!("{}.b.c", "a".repeat(MAX_PROMPT_SIGNATURE_BYTES));
        assert!(PromptStatement::new(long, None).is_err());
        let edge = format!("{}.b.c", "a".repeat(MAX_PROMPT_SIGNATURE_BYTES - 4));
        assert_eq!(edge.len(), MAX_PROMPT_SIGNATURE_BYTES);
        assert!(PromptStatement::new(edge, None).is_ok());
    }

    #[test]
    fn debug_holds_no_value() {
        let both = PromptStatement::new(JWS, Some(JWS.to_owned())).unwrap();
        let shown = format!("{both:?}");
        assert!(!shown.contains("eyJ"), "{shown}");
        assert!(shown.contains("REDACTED"), "{shown}");
    }

    #[test]
    fn it_round_trips_and_deserializing_checks_it() {
        let both = PromptStatement::new(JWS, Some(JWS.to_owned())).unwrap();
        let json = serde_json::to_value(&both).unwrap();
        assert_eq!(json, serde_json::json!({"statement": JWS, "user": JWS}));
        assert_eq!(
            serde_json::from_value::<PromptStatement>(json).unwrap(),
            both
        );
        let only = serde_json::to_value(PromptStatement::new(JWS, None).unwrap()).unwrap();
        assert_eq!(only, serde_json::json!({"statement": JWS}));
        let err = serde_json::from_value::<PromptStatement>(serde_json::json!({"statement": "x"}))
            .unwrap_err();
        assert!(!err.to_string().contains("\"x\""), "{err}");
    }

    /// A statement whose attached payload is `payload`, the rest shaped like a compact JWS.
    fn statement_of(payload: serde_json::Value) -> String {
        use base64::Engine as _;
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&payload).unwrap());
        format!("eyJhbGciOiJFZERTQSJ9.{payload}.c2lnbmF0dXJl")
    }

    #[test]
    fn the_person_is_the_statements_sub() {
        let statement = statement_of(serde_json::json!({"jti": "jti-1", "sub": "person-1"}));
        let parsed = PromptStatement::new(statement, None).unwrap();
        assert_eq!(parsed.person(), Ok("person-1".to_owned()));
    }

    #[test]
    fn a_cose_value_is_kept_and_its_nonce_is_the_prompts() {
        use adam_core::turn::testkit::prompt_signature;
        let statement = prompt_signature([1; 8], Some(b"facts"));
        let envelope = prompt_signature([2; 8], Some(b"p"));
        let both = PromptStatement::new(statement.clone(), Some(envelope.clone())).unwrap();
        assert_eq!(both.statement(), Some(statement.as_str()));
        assert_eq!(both.prompt_nonce(), Ok([1; 8]));
        let device = PromptStatement::envelope(envelope).unwrap();
        assert_eq!(device.prompt_nonce(), Ok([2; 8]));
        // A COSE statement names no person: its verifier knows the person, the statement does not.
        assert_eq!(both.person(), Err(NoPerson));
        // A JWS carries no 8-byte nonce: nothing to bind.
        let jws = PromptStatement::new(JWS, Some(prompt_signature([3; 8], None))).unwrap();
        assert_eq!(jws.prompt_nonce(), Err(NoPromptId));
        assert!(!NoPromptId.to_string().contains("eyJ"));
    }

    #[test]
    fn a_value_that_is_neither_form_is_refused() {
        use base64::Engine as _;
        let b64 = |bytes: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        let good = adam_core::turn::testkit::prompt_signature([1; 8], None);
        for bad in [
            b64(b"not cbor"),
            b64(&[0x84, 0x40, 0xa0, 0xf6, 0x40]),
            format!("{good}="),
            format!("{good}A"),
        ] {
            assert_eq!(
                PromptStatement::new(bad.clone(), None).unwrap_err(),
                NotAPromptStatement::Statement,
                "{bad}"
            );
        }
        let long = format!("{}{good}", "A".repeat(MAX_PROMPT_SIGNATURE_BYTES));
        assert!(PromptStatement::new(long, None).is_err());
    }

    #[test]
    fn a_device_envelope_names_no_person() {
        let envelope =
            PromptStatement::envelope(statement_of(serde_json::json!({"nonce": "n"}))).unwrap();
        assert_eq!(envelope.person(), Err(NoPerson));
    }

    #[test]
    fn a_missing_or_blank_sub_names_no_person_and_no_value_is_quoted() {
        for payload in [
            serde_json::json!({"jti": "jti-1"}),
            serde_json::json!({"jti": "jti-1", "sub": ""}),
            serde_json::json!({"jti": "jti-1", "sub": 7}),
            serde_json::json!({"jti": "jti-1", "sub": null}),
            serde_json::json!([1, 2]),
            serde_json::json!("sub"),
        ] {
            let parsed = PromptStatement::new(statement_of(payload.clone()), None).unwrap();
            let err = parsed.person().unwrap_err();
            assert_eq!(err, NoPerson, "{payload}");
            assert!(!err.to_string().contains("person-1"), "{err}");
            assert!(!format!("{err:?}").contains("person-1"), "{err:?}");
        }
        // A payload that is not JSON at all.
        let parsed = PromptStatement::new("eyJhbGciOiJFZERTQSJ9.bm90IGpzb24.c2ln", None).unwrap();
        assert_eq!(parsed.person(), Err(NoPerson));
    }
}
