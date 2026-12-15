//! [`RequestVerifier`]: the [`CallVerifier`] over `adam-request-verify` (ADR 0108 and 0110).
//!
//! The decision is the model gateway's and the edge's, with the identity provider's sealed records and deny lists in its Redis
//! and this process's own replay claims under a prefix of its own. This module only adapts it: the order of the checks, the
//! limits and the sealed records are the crate's.

use std::sync::Arc;

use adam_request_verify::cbor::text;
use adam_request_verify::cose::{self, Binding, MAX_BINDING, USE_PROMPT, sha256};
use adam_request_verify::error::Reason;
use adam_request_verify::verify::{Identity, Plan, Policy, ReqView, Verifier};
use async_trait::async_trait;
use axum::body::{Body, Bytes};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures::StreamExt;

use crate::call::{
    CallHead, CallVerifier, PromptBinding, PromptRefused, Refused, Signer, Verified, VerifiedPrompt,
};

/// The kinds of key that may sign a prompt envelope: a closed list, as the record's `kind` is a word of the identity provider.
const PROMPT_KINDS: [&str; 5] = ["phone", "phone-direct", "desktop", "web", "webhook"];
/// The longest `Prompt-User-Signature` read (base64url characters). An envelope is about 180.
const MAX_ENVELOPE_B64: usize = 1024;
/// The longest `Prompt-Binding` read (base64url characters): [`MAX_BINDING`] bytes.
const MAX_BINDING_B64: usize = MAX_BINDING.div_ceil(3) * 4;
/// How far ahead of the clock an envelope's `iat` may be, seconds (the gateway's).
const PROMPT_IAT_AHEAD_SECS: i64 = 60;

/// The largest body a call may have, bytes, unless `with_max_body` says another.
pub const MAX_BODY: u64 = 10 * 1024 * 1024;

/// The check of a signed call over an `adam-request-verify` [`Verifier`].
#[derive(Clone)]
pub struct RequestVerifier {
    verifier: Arc<Verifier>,
    max_body: u64,
}

impl std::fmt::Debug for RequestVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestVerifier")
            .field("max_body", &self.max_body)
            .finish_non_exhaustive()
    }
}

impl RequestVerifier {
    /// The check over `verifier`, with bodies of at most `MAX_BODY` (10 MiB) bytes.
    #[must_use]
    pub fn new(verifier: Verifier) -> Self {
        Self {
            verifier: Arc::new(verifier),
            max_body: MAX_BODY,
        }
    }

    /// The same, with bodies (a message, or the whole content of a stream) of at most `max_body` bytes.
    #[must_use]
    pub fn with_max_body(mut self, max_body: u64) -> Self {
        self.max_body = max_body;
        self
    }

    /// Whether the store the records are read from answers (the readiness of `/rpc`).
    pub async fn ready(&self) -> bool {
        self.verifier.ready().await
    }
}

/// The class of the answer for a reason. The reason itself goes to the log.
fn refused(reason: Reason) -> Refused {
    tracing::info!(reason = reason.as_str(), "a signed call was refused");
    match reason {
        Reason::UnsupportedMediaType => Refused::UnsupportedMediaType,
        Reason::TooLarge | Reason::Oversize => Refused::TooLarge,
        Reason::RateLimited(_) => Refused::RateLimited,
        Reason::Unavailable | Reason::Timeout | Reason::Saturated => Refused::Unavailable,
        _ => Refused::Unauthorized,
    }
}

fn signer(identity: Identity) -> Signer {
    Signer {
        kind: identity.kind,
        sub: identity.sub,
        device: identity.device,
        kid: identity.kid,
    }
}

#[async_trait]
impl CallVerifier for RequestVerifier {
    async fn verify(&self, head: &CallHead<'_>, body: Body) -> Result<Verified, Refused> {
        let view = ReqView {
            method: head.method,
            addr: None,
            path: head.path,
            query: head.query,
            // Only a signed body is a credential on `/rpc`: a `Request-Signature` is not read.
            request_signature: None,
            stream_header: head.stream_header,
            content_type: head.content_type,
            has_body: true,
            content_length: head.content_length,
        };
        let policy = Policy {
            audience: "",
            max_body: self.max_body,
            max_stream: self.max_body,
        };
        match self.verifier.admit(&view, &policy).await.map_err(refused)? {
            Plan::Message(pending) => {
                let max = usize::try_from(pending.max).unwrap_or(usize::MAX);
                let bytes = axum::body::to_bytes(body, max)
                    .await
                    .map_err(|_| Refused::TooLarge)?;
                let message = pending
                    .finish(&self.verifier, &bytes)
                    .await
                    .map_err(refused)?;
                Ok(Verified {
                    signer: signer(message.identity),
                    content_type: message.content_type,
                    body: Bytes::from(message.body),
                })
            }
            Plan::Stream(plan) => {
                let mut stream = plan.body;
                let mut content = Vec::new();
                let mut frames = body.into_data_stream();
                while let Some(frame) = frames.next().await {
                    let data = frame.map_err(|_| refused(Reason::Truncated))?;
                    for chunk in stream.push(&data).map_err(|e| refused(Reason::from(e)))? {
                        content.extend_from_slice(&chunk);
                    }
                }
                stream.finish().map_err(|e| refused(Reason::from(e)))?;
                Ok(Verified {
                    signer: signer(plan.identity),
                    content_type: plan.content_type,
                    body: Bytes::from(content),
                })
            }
            // A request signature is not what this route takes.
            Plan::Done(_) | Plan::Buffer(_) => Err(Refused::Unauthorized),
        }
    }

    async fn prompt(
        &self,
        envelope: &str,
        binding: &str,
        audience: &str,
    ) -> Result<VerifiedPrompt, PromptRefused> {
        if envelope.len() > MAX_ENVELOPE_B64 || binding.len() > MAX_BINDING_B64 {
            return Err(PromptRefused::Invalid);
        }
        let (Ok(envelope), Ok(binding)) = (
            URL_SAFE_NO_PAD.decode(envelope),
            URL_SAFE_NO_PAD.decode(binding),
        ) else {
            return Err(PromptRefused::Invalid);
        };
        let msg = cose::parse(&envelope, true).map_err(|_| PromptRefused::Invalid)?;
        let bound = Binding::parse(&binding).map_err(|_| PromptRefused::Invalid)?;
        if msg.payload.as_deref() != Some(sha256(&binding).as_slice()) {
            return Err(PromptRefused::Invalid);
        }
        let now = self.verifier.now();
        if msg.iat > now.saturating_add(PROMPT_IAT_AHEAD_SECS)
            || msg.iat < now.saturating_sub(self.verifier.limits().iat_past)
        {
            return Err(PromptRefused::Expired);
        }
        let record = self
            .verifier
            .prompt_record(&msg.kid, &PROMPT_KINDS)
            .await
            .map_err(|reason| {
                tracing::info!(reason = reason.as_str(), "a prompt envelope was refused");
                match reason {
                    Reason::Unavailable | Reason::Timeout | Reason::Saturated => {
                        PromptRefused::Unavailable
                    }
                    // A certificate that ran out inside the envelope's window is an old envelope.
                    Reason::Expired => PromptRefused::Expired,
                    _ => PromptRefused::Invalid,
                }
            })?;
        msg.verify(&record.key, USE_PROMPT, vec![text(audience)])
            .map_err(|reason| {
                tracing::info!(reason = reason.as_str(), "a prompt envelope was refused");
                PromptRefused::Invalid
            })?;
        Ok(VerifiedPrompt {
            sub: record.sub.clone(),
            kind: record.kind.clone(),
            binding: PromptBinding {
                agent: bound.agent,
                content_sha256: bound.content_sha256,
                msg: bound.msg,
                props_sha256: bound.props_sha256,
                thread: bound.thread,
            },
        })
    }

    fn now(&self) -> i64 {
        self.verifier.now()
    }
}
