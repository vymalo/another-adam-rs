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
//! The binding of an envelope is `[agent, content_sha256, msg, props_sha256, thread]`. For a send, `agent` is this agent's name,
//! `msg` the message's id, `thread` the call's, `content_sha256` the SHA-256 of the RFC 8785 form of the message's `parts` as
//! sent, and `props_sha256` that of the message's `metadata` without its `prompt-statement/v1` entry (`{}` when it has none).
//! A call that carries no message (`getTask`, ...) is checked for its thread and its agent.

use std::sync::Arc;

use serde_json::Value;

use crate::call::{CallVerifier, PromptRefused, Signer};
use crate::extensions::PROMPT_STATEMENT_EXTENSION;

/// How long a stamp is good for, seconds: the same window as a request's.
pub const STAMP_MAX_AGE_SECS: i64 = 300;
/// How far ahead of the clock a stamp's `iat` may be, seconds.
pub const STAMP_AHEAD_SECS: i64 = 60;

/// The kinds of record whose key may carry a call in `envelope` mode. A person's own device may call directly there; its
/// record's owner must then be the envelope's.
const DEVICE_KINDS: [&str; 3] = ["phone", "desktop", "web"];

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

/// The message of a send, as the binding of an envelope reads it.
#[derive(Clone, Debug)]
pub struct Sent {
    /// `messageId`.
    pub message_id: String,
    /// `parts`, as the JSON the A2A binding writes.
    pub parts: Value,
    /// `metadata`, if any.
    pub metadata: Option<Value>,
}

/// The members every input starts with, and the message of a send.
#[derive(Clone, Debug)]
pub struct Call<'a> {
    /// `caller.sub`: the person the orchestrator names (empty: none).
    pub stamp_sub: &'a str,
    /// `thread`.
    pub thread: &'a str,
    /// `iat`.
    pub iat: i64,
    /// `envelope`: the person's prompt (`user`) and its binding.
    pub envelope: Option<(&'a str, &'a str)>,
    /// The message, for a send.
    pub sent: Option<Sent>,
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
    agent: String,
    verifier: Arc<dyn CallVerifier>,
}

impl std::fmt::Debug for IdentityPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityPolicy")
            .field("mode", &self.mode)
            .field("agent", &self.agent)
            .finish_non_exhaustive()
    }
}

/// An id that may be a user, a thread or a message: text of 1 to 256 bytes with no control character.
fn usable(id: &str) -> bool {
    !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
}

impl IdentityPolicy {
    /// The policy of `mode` for the agent named `agent` (the name an envelope's binding must carry), over `verifier`.
    /// `prompt_audience` is what a person's envelope names: the API origin their device signed for; with none, no envelope is
    /// accepted.
    #[must_use]
    pub fn new(
        mode: IdentityMode,
        agent: impl Into<String>,
        prompt_audience: Option<String>,
        verifier: Arc<dyn CallVerifier>,
    ) -> Self {
        Self {
            mode,
            prompt_audience,
            agent: agent.into(),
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
        let Some((user, binding)) = call.envelope else {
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
            .prompt(user, binding, audience)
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
        if bound.agent != self.agent || bound.thread != call.thread {
            return Err(IdentityRefused::Forbidden(
                "prompt_signature_invalid: the envelope was signed for another agent or thread",
            ));
        }
        if let Some(sent) = &call.sent
            && (bound.msg != sent.message_id
                || bound.content_sha256 != hash(&sent.parts)
                || bound.props_sha256 != hash(&props(sent.metadata.as_ref())))
        {
            return Err(IdentityRefused::Forbidden(
                "prompt_signature_invalid: the envelope does not match the message",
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

/// The message's props: its `metadata` without the entry of `prompt-statement/v1` (which is the envelope itself), `{}` for none.
fn props(metadata: Option<&Value>) -> Value {
    match metadata {
        Some(Value::Object(map)) => Value::Object(
            map.iter()
                .filter(|(name, _)| name.as_str() != PROMPT_STATEMENT_EXTENSION)
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect(),
        ),
        _ => Value::Object(serde_json::Map::new()),
    }
}

/// The SHA-256 of the RFC 8785 form of `value`.
fn hash(value: &Value) -> Vec<u8> {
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
    fn the_props_leave_out_the_envelope() {
        let metadata = serde_json::json!({PROMPT_STATEMENT_EXTENSION: {"user": "u"}, "a": 1});
        assert_eq!(props(Some(&metadata)), serde_json::json!({"a": 1}));
        assert_eq!(props(None), serde_json::json!({}));
    }

    #[test]
    fn an_id_is_text_without_control_characters() {
        assert!(usable("user-1"));
        assert!(!usable(""));
        assert!(!usable("a\nb"));
        assert!(!usable(&"x".repeat(257)));
    }
}
