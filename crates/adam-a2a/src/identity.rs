//! Who the user of a call is (ADR 0110): the orchestrator's signed stamp, or the person's own envelope, by one setting.
//!
//! A call on `/rpc` is signed by a leaf whose record the identity provider sealed ([`crate::call`]). That says **who sent** the
//! call. This module says **for whom**, before any task exists:
//!
//! | `identity.mode` | the call is accepted when | the user is |
//! |---|---|---|
//! | `stamp` (the default) | the signer's record has kind `orchestrator`; the input's `caller` names a person; `thread` is there; `iat` is at most 300 s old and 60 s ahead | `caller.sub`. The envelope travels on to the model gateway unread |
//! | `envelope` | the person's envelope verifies against a current, not denied `prompt` key of the person; `p` recomputed from the message equals the binding; the envelope's `iat` is inside the gateway's window | the owner of the envelope's key. A `caller` that names another person is refused |
//!
//! **Only the orchestrator stamps.** A call signed by kind `agent` (another in-house agent) never carries a user of its own: it
//! is checked as in `envelope` mode, whatever the setting. In `stamp` mode a signer of any other kind is refused.
//!
//! The binding of an envelope is what the orchestrator signs for the person's AG-UI request: `p = SHA-256(CBOR[agent,
//! content_sha256, msg, props_sha256, thread])`. `agent` is the name the orchestrator knows this agent by (one of
//! `IDENTITY_AGENT_NAMES`, the card name by default), `thread` is the call's, `content_sha256` is the SHA-256 of the RFC 8785
//! form of the envelope's `content` (the person's AG-UI message content, verbatim) and `props_sha256` that of its
//! `forwardedProps` (`{}` when absent or null). `msg` is the AG-UI message id, which the agent has no copy of to compare.
//! A call that carries no message (`getTask`, ...) is checked for its thread and its agent only.

use std::sync::Arc;

use serde_json::Value;

use crate::call::{CallVerifier, PromptRefused, Signer};

/// How long a stamp is good for, seconds: the same window as a request's.
pub const STAMP_MAX_AGE_SECS: i64 = 300;
/// How far ahead of the clock a stamp's `iat` may be, seconds.
pub const STAMP_AHEAD_SECS: i64 = 60;

/// The kinds of record whose key may carry a call in `envelope` mode. A person's own device may call directly there; its
/// record's owner must then be the envelope's.
const DEVICE_KINDS: [&str; 4] = ["phone", "phone-direct", "desktop", "web"];

/// `identity.mode` (`IDENTITY_MODE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdentityMode {
    /// The user is the orchestrator's stamp.
    #[default]
    Stamp,
    /// The user is the owner of the person's envelope key.
    Envelope,
}

impl IdentityMode {
    /// The word of the setting.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stamp => "stamp",
            Self::Envelope => "envelope",
        }
    }
}

impl std::str::FromStr for IdentityMode {
    type Err = ();

    fn from_str(word: &str) -> Result<Self, ()> {
        match word.trim().to_ascii_lowercase().as_str() {
            "stamp" => Ok(Self::Stamp),
            "envelope" => Ok(Self::Envelope),
            _ => Err(()),
        }
    }
}

/// The person's envelope as the input carries it.
#[derive(Clone, Debug)]
pub struct EnvelopeRef<'a> {
    /// `user`: the envelope, base64url.
    pub user: &'a str,
    /// `binding`: the preimage of `p`, base64url.
    pub binding: &'a str,
    /// `content`: the person's AG-UI content, verbatim.
    pub content: Value,
    /// `forwardedProps`, verbatim.
    pub forwarded_props: Option<Value>,
}

/// The members every input starts with.
#[derive(Clone, Debug)]
pub struct Call<'a> {
    /// `caller.sub`: the person the orchestrator names (empty: none).
    pub stamp_sub: &'a str,
    /// `thread`.
    pub thread: &'a str,
    /// `iat`.
    pub iat: i64,
    /// `envelope`.
    pub envelope: Option<EnvelopeRef<'a>>,
    /// Whether the call carries a message (a send): the binding's content and props are then checked too.
    pub carries_message: bool,
}

/// Why a call is not accepted. It happens before a task exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IdentityRefused {
    /// Nothing says who the user is, or what says so is not good.
    #[error("{0}")]
    Unauthorized(&'static str),
    /// The call says who, and the agent does not accept it.
    #[error("{0}")]
    Forbidden(&'static str),
    /// The store that holds the person's keys did not answer.
    #[error("the person's keys cannot be read now")]
    Unavailable,
}

/// The rule of `identity.mode`.
#[derive(Clone)]
pub struct IdentityPolicy {
    mode: IdentityMode,
    prompt_audience: Option<String>,
    agents: Vec<String>,
    verifier: Arc<dyn CallVerifier>,
}

impl std::fmt::Debug for IdentityPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityPolicy")
            .field("mode", &self.mode)
            .field("agents", &self.agents)
            .finish_non_exhaustive()
    }
}

/// An id that may be a user, a thread or a message: text of 1 to 256 bytes with no control character.
fn usable(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
}

impl IdentityPolicy {
    /// The policy of `mode` for an agent known by `agents` (a name an envelope's binding must carry), over `verifier`.
    /// `prompt_audience` is what a person's envelope names: the API origin their device signed for; with none, no envelope is
    /// accepted.
    #[must_use]
    pub fn new(
        mode: IdentityMode,
        agents: impl IntoIterator<Item = impl Into<String>>,
        prompt_audience: Option<String>,
        verifier: Arc<dyn CallVerifier>,
    ) -> Self {
        Self {
            mode,
            prompt_audience,
            agents: agents.into_iter().map(Into::into).collect(),
            verifier,
        }
    }

    /// The check of calls this policy decides over.
    #[must_use]
    pub fn verifier(&self) -> &Arc<dyn CallVerifier> {
        &self.verifier
    }

    /// The mode.
    #[must_use]
    pub const fn mode(&self) -> IdentityMode {
        self.mode
    }

    /// The user of `call`, signed by `signer`.
    ///
    /// # Errors
    ///
    /// [`IdentityRefused`] when the call is not accepted.
    pub async fn user(&self, signer: &Signer, call: &Call<'_>) -> Result<String, IdentityRefused> {
        let kind = signer.kind.as_str();
        match (self.mode, kind) {
            (IdentityMode::Stamp, "orchestrator") => self.stamp(call),
            // Only the orchestrator stamps: another agent's call is an envelope call, whatever the setting.
            (_, "agent" | "orchestrator") => self.envelope(signer, call).await,
            (IdentityMode::Envelope, kind) if DEVICE_KINDS.contains(&kind) => {
                self.envelope(signer, call).await
            }
            _ => Err(IdentityRefused::Forbidden(
                "this agent does not accept calls signed by that kind of key",
            )),
        }
    }

    fn stamp(&self, call: &Call<'_>) -> Result<String, IdentityRefused> {
        if !usable(call.stamp_sub) || call.stamp_sub == crate::Caller::ANONYMOUS {
            return Err(IdentityRefused::Forbidden("the call names no person"));
        }
        if !usable(call.thread) {
            return Err(IdentityRefused::Forbidden("the call names no thread"));
        }
        let now = self.verifier.now();
        if call.iat < now.saturating_sub(STAMP_MAX_AGE_SECS)
            || call.iat > now.saturating_add(STAMP_AHEAD_SECS)
        {
            return Err(IdentityRefused::Forbidden("the stamp is out of its window"));
        }
        Ok(call.stamp_sub.to_owned())
    }

    async fn envelope(&self, signer: &Signer, call: &Call<'_>) -> Result<String, IdentityRefused> {
        let Some(envelope) = &call.envelope else {
            return Err(IdentityRefused::Unauthorized(
                "prompt_signature_required: the call carries no envelope of the person",
            ));
        };
        let Some(audience) = self.prompt_audience.as_deref() else {
            tracing::error!(
                "an envelope call came in and IDENTITY_PROMPT_AUDIENCE is not set: it cannot be checked"
            );
            return Err(IdentityRefused::Forbidden(
                "this agent does not check a person's envelope",
            ));
        };
        let prompt = self
            .verifier
            .prompt(envelope.user, envelope.binding, audience)
            .await
            .map_err(|refused| match refused {
                PromptRefused::Invalid => IdentityRefused::Forbidden(
                    "prompt_signature_invalid: the envelope is not valid",
                ),
                PromptRefused::Expired => {
                    IdentityRefused::Forbidden("prompt_expired: the envelope is out of its window")
                }
                PromptRefused::Unavailable => IdentityRefused::Unavailable,
            })?;
        let bound = &prompt.binding;
        if !self.agents.contains(&bound.agent) || bound.thread != call.thread {
            return Err(IdentityRefused::Forbidden(
                "prompt_signature_invalid: the envelope was signed for another agent or thread",
            ));
        }
        if call.carries_message
            && (bound.content_sha256 != hash(&envelope.content)
                || bound.props_sha256 != props_hash(envelope.forwarded_props.as_ref()))
        {
            return Err(IdentityRefused::Forbidden(
                "prompt_signature_invalid: the envelope does not match its content",
            ));
        }
        // A stamp, if there is one, must name the person the envelope names: two people are not one call.
        if !call.stamp_sub.is_empty() && call.stamp_sub != prompt.sub {
            return Err(IdentityRefused::Forbidden(
                "the stamp and the envelope name two people",
            ));
        }
        // A person's own device carries only its owner's call.
        if DEVICE_KINDS.contains(&signer.kind.as_str()) && signer.sub != prompt.sub {
            return Err(IdentityRefused::Forbidden(
                "the key that signed the call is not the envelope owner's",
            ));
        }
        if !usable(&prompt.sub) || prompt.sub == crate::Caller::ANONYMOUS {
            return Err(IdentityRefused::Forbidden(
                "prompt_signature_invalid: the envelope names no usable person",
            ));
        }
        Ok(prompt.sub)
    }
}

/// The hash of the run's `forwardedProps`: of `{}` when it is absent or null.
fn props_hash(props: Option<&Value>) -> Vec<u8> {
    match props {
        None | Some(Value::Null) => hash(&Value::Object(serde_json::Map::new())),
        Some(props) => hash(props),
    }
}

/// The SHA-256 of the RFC 8785 form of `value`.
pub fn hash(value: &Value) -> Vec<u8> {
    use sha2::Digest as _;
    sha2::Sha256::digest(crate::canonicalize(value)).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_modes_have_their_words() {
        assert_eq!("stamp".parse(), Ok(IdentityMode::Stamp));
        assert_eq!(" Envelope ".parse(), Ok(IdentityMode::Envelope));
        assert!("both".parse::<IdentityMode>().is_err());
        assert_eq!(IdentityMode::default().as_str(), "stamp");
    }

    #[test]
    fn absent_and_null_props_are_the_hash_of_an_empty_object() {
        let empty = hash(&serde_json::json!({}));
        assert_eq!(props_hash(None), empty);
        assert_eq!(props_hash(Some(&Value::Null)), empty);
        assert_ne!(props_hash(Some(&serde_json::json!({"a": 1}))), empty);
    }

    #[test]
    fn an_id_is_text_without_control_characters() {
        assert!(usable("user-1"));
        assert!(!usable(""));
        assert!(!usable("a\nb"));
        assert!(!usable(&"x".repeat(257)));
    }
}
