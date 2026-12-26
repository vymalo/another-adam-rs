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
//! A message of a project whose owner pays also brings the owner's **pledge**
//! ([`PromptStatement::pledge`], [`PROJECT_PLEDGE_HEADER`]): the statement the owner's device signed,
//! of the envelope's form. It belongs to its pair: a newer pair without one leaves the run without one,
//! so no call is charged to an owner whose project the message was not in.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};

/// The header that carries the person's envelope, the signature as it came.
pub const PROMPT_USER_SIGNATURE_HEADER: &str = "Prompt-User-Signature";

/// The header that carries the binding: the base64url CBOR preimage of the envelope's payload `p`,
/// as it came.
pub const PROMPT_BINDING_HEADER: &str = "Prompt-Binding";

/// The header that carries the pledge of the project's owner, as it came.
pub const PROJECT_PLEDGE_HEADER: &str = "Project-Pledge";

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
    /// What the binding covers, kept so that the run can pass the person's envelope on (ADR 0110, decision 3): only when the call that
    /// brought the pair carried it. Boxed: a run's nested futures each hold this value, and it is absent from most.
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<Box<PromptSource>>,
    /// The statement of the project's owner, who pays for the run: only in a project's chat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pledge: Option<String>,
}

/// The longest source kept: the message's `content` and the run's `forwardedProps` together, serialized. A larger one is refused,
/// never cut: a cut `content` would not hash to the binding.
pub const MAX_PROMPT_SOURCE_BYTES: usize = 128 * 1024;

/// What the person's binding covers beside the pair itself: the AG-UI message's `content` and the run's `forwardedProps`, verbatim. The
/// binding is the hash of the thread, the message and these (`p`), so an agent that passes the person's envelope to another agent
/// has to pass them too, unchanged, for the receiver to recompute `p`. Kept with the run, as the pair is, and never printed: `Debug`
/// says only that a value is there.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PromptSource {
    content: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    forwarded_props: Option<serde_json::Value>,
    /// The thread the binding names: what a call that passes the envelope on must name as its own `thread`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thread: Option<String>,
}

impl PromptSource {
    /// The `content` and the `forwardedProps`, verbatim.
    ///
    /// # Errors
    ///
    /// [`NotAPromptStatement::Source`] when the two together serialize to more than [`MAX_PROMPT_SOURCE_BYTES`].
    pub fn new(
        content: serde_json::Value,
        forwarded_props: Option<serde_json::Value>,
    ) -> Result<Self, NotAPromptStatement> {
        let size = serde_json::to_vec(&content).map_or(usize::MAX, |b| b.len())
            + forwarded_props
                .as_ref()
                .map_or(0, |p| serde_json::to_vec(p).map_or(usize::MAX, |b| b.len()));
        if size > MAX_PROMPT_SOURCE_BYTES {
            return Err(NotAPromptStatement::Source);
        }
        Ok(Self {
            content,
            forwarded_props,
            thread: None,
        })
    }

    /// The same source with the thread the binding names.
    #[must_use]
    pub fn with_thread(mut self, thread: impl Into<String>) -> Self {
        self.thread = Some(thread.into());
        self
    }

    /// The thread the binding names, when the call that brought the pair said it.
    pub fn thread(&self) -> Option<&str> {
        self.thread.as_deref()
    }

    /// The message's `content`, verbatim.
    pub fn content(&self) -> &serde_json::Value {
        &self.content
    }

    /// The run's `forwardedProps`, verbatim.
    pub fn forwarded_props(&self) -> Option<&serde_json::Value> {
        self.forwarded_props.as_ref()
    }
}

impl fmt::Debug for PromptSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PromptSource")
            .field("content", &"[REDACTED]")
            .field(
                "forwarded_props",
                &self.forwarded_props.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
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
        Ok(Self {
            user,
            binding,
            source: None,
            pledge: None,
        })
    }

    /// The same pair with what its binding covers, for the run to pass the person's envelope on.
    #[must_use]
    pub fn with_source(mut self, source: PromptSource) -> Self {
        self.source = Some(Box::new(source));
        self
    }

    /// What the binding covers, when the call that brought the pair carried it.
    pub fn source(&self) -> Option<&PromptSource> {
        self.source.as_deref()
    }

    /// The same pair with the pledge of the project's owner: every model call that carries the pair carries it.
    ///
    /// # Errors
    ///
    /// [`NotAPromptStatement::Pledge`] when it is not of the envelope's form and size. It is not quoted.
    pub fn with_pledge(mut self, pledge: impl Into<String>) -> Result<Self, NotAPromptStatement> {
        let pledge = pledge.into();
        if !is_envelope(&pledge) {
            return Err(NotAPromptStatement::Pledge);
        }
        self.pledge = Some(pledge);
        Ok(self)
    }

    /// The pledge of the project's owner, byte for byte as it came; `None` outside a project.
    pub fn pledge(&self) -> Option<&str> {
        self.pledge.as_deref()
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
            .field("source", &self.source.as_ref().map(|_| "[REDACTED]"))
            .field("pledge", &self.pledge.as_ref().map(|_| "[REDACTED]"))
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
            #[serde(default)]
            source: Option<PromptSource>,
            #[serde(default)]
            pledge: Option<String>,
        }
        let raw = Raw::deserialize(deserializer)?;
        let mut pair = Self::new(raw.user, raw.binding).map_err(serde::de::Error::custom)?;
        if let Some(pledge) = raw.pledge {
            pair = pair.with_pledge(pledge).map_err(serde::de::Error::custom)?;
        }
        // the source is checked as it is built, and a stored one is checked again
        match raw.source {
            Some(source) => PromptSource::new(source.content, source.forwarded_props)
                .map(|checked| match source.thread {
                    Some(thread) => checked.with_thread(thread),
                    None => checked,
                })
                .map(|source| pair.with_source(source))
                .map_err(serde::de::Error::custom),
            None => Ok(pair),
        }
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
    /// What the binding covers.
    #[error(
        "what the binding covers (content and forwardedProps) is over {MAX_PROMPT_SOURCE_BYTES} bytes"
    )]
    Source,
    /// The pledge of the project's owner.
    #[error(
        "the project owner's pledge is not a COSE_Sign1 (base64url) of at most \
         {MAX_PROMPT_SIGNATURE_BYTES} characters"
    )]
    Pledge,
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
    fn the_source_rides_with_the_pair_through_the_run_and_is_never_printed() {
        let source = PromptSource::new(
            serde_json::json!("my words"),
            Some(serde_json::json!({"mode": "plan"})),
        )
        .unwrap();
        let pair = PromptStatement::new(envelope(), BINDING)
            .unwrap()
            .with_source(source.clone());
        assert_eq!(pair.source(), Some(&source));
        // stored with the run and read back: the same
        let stored = serde_json::to_value(&pair).unwrap();
        assert_eq!(stored["source"]["content"], "my words");
        assert_eq!(stored["source"]["forwardedProps"]["mode"], "plan");
        let back: PromptStatement = serde_json::from_value(stored).unwrap();
        assert_eq!(back, pair);
        // a pair with no source stores none
        let bare =
            serde_json::to_value(PromptStatement::new(envelope(), BINDING).unwrap()).unwrap();
        assert!(bare.get("source").is_none());
        // nothing of it in a Debug
        let shown = format!("{pair:?}");
        assert!(
            !shown.contains("my words") && !shown.contains("plan"),
            "{shown}"
        );
    }

    #[test]
    fn a_source_over_the_bound_is_refused_and_never_cut() {
        let big = serde_json::json!("x".repeat(MAX_PROMPT_SOURCE_BYTES));
        assert_eq!(
            PromptSource::new(big, None).unwrap_err(),
            NotAPromptStatement::Source
        );
        assert!(PromptSource::new(serde_json::json!("ok"), None).is_ok());
    }

    #[test]
    fn the_pledge_rides_with_its_pair_and_is_checked_and_never_printed() {
        let pledge = prompt_signature([9; 8], Some(b"pledge"));
        let bare = PromptStatement::new(envelope(), BINDING).unwrap();
        assert_eq!(bare.pledge(), None);
        let pair = bare.clone().with_pledge(pledge.clone()).unwrap();
        assert_eq!(pair.pledge(), Some(pledge.as_str()));
        assert_ne!(pair, bare);
        let stored = serde_json::to_value(&pair).unwrap();
        assert_eq!(stored["pledge"], pledge.as_str());
        let back: PromptStatement = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(back, pair);
        assert!(!format!("{pair:?}").contains(&pledge));
        for bad in [
            "",
            "leaky pledge",
            &"A".repeat(MAX_PROMPT_SIGNATURE_BYTES + 4),
        ] {
            let err = bare.clone().with_pledge(bad).unwrap_err();
            assert_eq!(err, NotAPromptStatement::Pledge);
            assert!(!err.to_string().contains("leaky"), "{err}");
            let mut stored = stored.clone();
            stored["pledge"] = bad.into();
            assert!(serde_json::from_value::<PromptStatement>(stored).is_err());
        }
    }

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
