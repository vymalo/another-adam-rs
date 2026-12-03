//! The person's envelope and its binding for a run (`prompt-statement/v1`, ADR 0104): two values a
//! client sends with a message, which every model call of the run carries to the gateway in front of
//! the model as headers ([`InjectedRun`](crate::InjectedRun)).
//!
//! * `user` is the person's signed envelope, an untagged `COSE_Sign1` as base64url
//!   ([`PROMPT_USER_SIGNATURE_HEADER`]).
//! * `binding` is the base64url CBOR preimage of the envelope's payload `p`, what the person's
//!   device hashed to make it ([`PROMPT_BINDING_HEADER`]). The gateway checks that its SHA-256 is
//!   `p`, so the thread and the message the envelope covers are readable there.
//!
//! adam checks the shape of each value and its size, keeps the pair with the run, and sends it byte
//! for byte. Whoever verifies a signature is in front of the model, not here. Neither value is ever
//! printed: `Debug` says only that a value is there, and no error quotes one. A newer message's pair
//! replaces the old one for the later calls of the run.
//!

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

/// The header that carries the person's envelope, the signature as it came.
pub const PROMPT_USER_SIGNATURE_HEADER: &str = "Prompt-User-Signature";

/// The header that carries the binding: the base64url CBOR preimage of the envelope's payload `p`,
/// as it came.
pub const PROMPT_BINDING_HEADER: &str = "Prompt-Binding";

/// The longest envelope kept, in characters of its base64url text. A longer one is refused, never
/// cut: a gateway that checks envelopes reads none longer, and a real one is about 200.
pub const MAX_PROMPT_SIGNATURE_BYTES: usize = 1024;

/// The longest binding kept, in characters of its base64url text: 1 KiB once decoded. A longer one
/// is refused, never cut.
pub const MAX_PROMPT_BINDING_BYTES: usize = 1024_usize.div_ceil(3) * 4;

/// The person's envelope and its binding, one pair for a run: the envelope an untagged `COSE_Sign1`
/// (RFC 9052) as base64url without padding of at most [`MAX_PROMPT_SIGNATURE_BYTES`] characters, of the
/// form [`adam_core::turn::cose_header`] reads, and the binding base64url without padding of at most
/// [`MAX_PROMPT_BINDING_BYTES`] characters.
///
/// Built only through [`new`](Self::new) (deserializing checks the same), so a value of this type
/// is always safe to put in a header. Its `Debug` holds no value.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct PromptStatement {
    user: String,
    binding: String,
}

impl PromptStatement {
    /// The envelope `user` and its `binding`.
    ///
    /// # Errors
    ///
    /// [`NotAPromptStatement`] naming which of the two is not what it should be. It quotes neither.
    pub fn new(
        user: impl Into<String>,
        binding: impl Into<String>,
    ) -> Result<Self, NotAPromptStatement> {
        let (user, binding) = (user.into(), binding.into());
        if !is_envelope(&user) {
            return Err(NotAPromptStatement::User);
        }
        if !is_binding(&binding) {
            return Err(NotAPromptStatement::Binding);
        }
        Ok(Self { user, binding })
    }

    /// The person's envelope, byte for byte as it came.
    pub fn user(&self) -> &str {
        &self.user
    }

    /// The binding, byte for byte as it came.
    pub fn binding(&self) -> &str {
        &self.binding
    }
}

impl fmt::Debug for PromptStatement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PromptStatement")
            .field("user", &"[REDACTED]")
            .field("binding", &"[REDACTED]")
            .finish()
    }
}

impl<'de> Deserialize<'de> for PromptStatement {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw {
            user: String,
            binding: String,
        }
        let raw = Raw::deserialize(deserializer)?;
        Self::new(raw.user, raw.binding).map_err(serde::de::Error::custom)
    }
}

/// Which of the two values is not what it should be. The message names the value, never its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotAPromptStatement {
    /// The person's envelope.
    #[error(
        "the person's envelope is not a COSE_Sign1 (base64url) of at most \
         {MAX_PROMPT_SIGNATURE_BYTES} characters"
    )]
    User,
    /// The binding.
    #[error(
        "the prompt binding is not base64url without padding of 1 to {MAX_PROMPT_BINDING_BYTES} characters"
    )]
    Binding,
}

/// Whether `value` is an envelope adam keeps: a `COSE_Sign1` of the form
/// [`adam_core::turn::cose_header`] reads, of at most [`MAX_PROMPT_SIGNATURE_BYTES`] characters. No
/// signature is checked.
fn is_envelope(value: &str) -> bool {
    value.len() <= MAX_PROMPT_SIGNATURE_BYTES && adam_core::turn::cose_header(value).is_ok()
}

/// Whether `value` is a binding adam keeps: 1 to [`MAX_PROMPT_BINDING_BYTES`] characters of base64url
/// without padding that decode. Nothing in it is read.
fn is_binding(value: &str) -> bool {
    use base64::Engine as _;
    !value.is_empty()
        && value.len() <= MAX_PROMPT_BINDING_BYTES
        && base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(value)
            .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use adam_core::turn::testkit::prompt_signature;

    fn envelope() -> String {
        prompt_signature([1; 8], Some(b"p"))
    }

    const BINDING: &str = "hGFhYWJj";

    #[test]
    fn a_pair_is_kept_as_it_came() {
        let pair = PromptStatement::new(envelope(), BINDING).unwrap();
        assert_eq!(pair.user(), envelope());
        assert_eq!(pair.binding(), BINDING);
    }

    #[test]
    fn anything_else_is_refused_and_named_without_its_content() {
        let long = "A".repeat(MAX_PROMPT_BINDING_BYTES + 4);
        let edge = "A".repeat(MAX_PROMPT_BINDING_BYTES);
        for bad in ["", "a=", "a b", "é", "a\r\nX-Evil: 1", long.as_str()] {
            let err = PromptStatement::new(envelope(), bad).unwrap_err();
            assert_eq!(err, NotAPromptStatement::Binding, "{bad:?}");
            if !bad.is_empty() {
                assert!(!err.to_string().contains(bad), "{err}");
            }
        }
        assert!(PromptStatement::new(envelope(), edge).is_ok());
        for bad in [
            "",
            "eyJhbGciOiJFZERTQSJ9.eyJwIjoiaGkifQ.c2lnbmF0dXJl",
            "not cose",
            &format!("{}A", envelope()),
            &format!("{}{}", "A".repeat(MAX_PROMPT_SIGNATURE_BYTES), envelope()),
        ] {
            let err = PromptStatement::new(bad, BINDING).unwrap_err();
            assert_eq!(err, NotAPromptStatement::User, "{bad:?}");
            if !bad.is_empty() {
                assert!(!err.to_string().contains(bad), "{err}");
            }
        }
    }

    #[test]
    fn debug_holds_no_value() {
        let shown = format!("{:?}", PromptStatement::new(envelope(), BINDING).unwrap());
        assert!(
            !shown.contains(BINDING) && !shown.contains(&envelope()),
            "{shown}"
        );
        assert!(shown.contains("REDACTED"), "{shown}");
    }

    #[test]
    fn it_round_trips_and_deserializing_checks_it() {
        let pair = PromptStatement::new(envelope(), BINDING).unwrap();
        let json = serde_json::to_value(&pair).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"user": envelope(), "binding": BINDING})
        );
        assert_eq!(
            serde_json::from_value::<PromptStatement>(json).unwrap(),
            pair
        );
        // The old shape (a statement, no binding) is no longer one.
        let old = serde_json::json!({"statement": "x", "user": envelope()});
        let err = serde_json::from_value::<PromptStatement>(old).unwrap_err();
        assert!(!err.to_string().contains("\"x\""), "{err}");
        assert!(
            serde_json::from_value::<PromptStatement>(serde_json::json!({"user": envelope()}))
                .is_err()
        );
    }
}
