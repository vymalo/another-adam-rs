//! The check of a call on `/rpc` (ADR 0108, slice W2): the compact signed wire only, through a [`CallVerifier`].
//!
//! `/rpc` takes one body form, `application/vnd.another.cose+cbor-seq; v=1`: a single message for a small body, a stream with
//! `Stream-Header` for a larger one. The layer in this module sits in front of the generated router:
//!
//! 1. it hands the call to the [`CallVerifier`], which opens the signed body and decides on the signer (a sealed record of
//!    the identity provider, the deny lists, the replay claim, the rate limits);
//! 2. a call that is not signed, is signed by an unknown or denied key, is old, or is a replay is refused **before the
//!    router sees it**, so no task exists (`401`; `415` for another wire, `413` too large, `429` over a limit, `503` when the
//!    store does not answer). The answer names no reason: the reason goes to the log;
//! 3. a call that passes goes on as plain CrateStack bytes (the inner content type and body) with the [`Signer`] in the
//!    request's extensions, which only this layer can set;
//! 4. the router's answer is written in the answer form: item 0, an unsigned `AnswerConfig` (`adam-cose-stream`)
//!    that states what the service sent, then the service's items, byte for byte. An answer whose type the form has no word
//!    for (a refusal the router wrote in another type) goes out as it is.
//!
//! Who the person is, is not decided here: see [`crate::identity`].

use std::sync::Arc;

use adam_cose_stream::{AnswerConfig, encode_answer_head};
use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::header::{CONTENT_LENGTH, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use futures::StreamExt;

/// The header that carries the head of a signed stream.
pub const STREAM_HEADER: HeaderName = HeaderName::from_static("stream-header");

/// Who signed a call: the record the identity provider sealed for the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    /// The record's kind: `orchestrator`, `agent`, `phone`, `desktop`, `web`, ...
    pub kind: String,
    /// The person (or the workload) the key belongs to.
    pub sub: String,
    /// The device (or the workload's name).
    pub device: String,
    /// The key id, in hex.
    pub kid: String,
}

/// A call that passed the check: the layer puts it in the request's extensions for the router's authentication.
#[derive(Clone, Debug)]
pub struct VerifiedCall {
    /// Who signed.
    pub signer: Signer,
}

/// Why a call is refused. The caller is told the class and nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Not signed, signed by a key that is unknown, denied, expired or not for this use, old, replayed, or broken.
    Unauthorized,
    /// A body that is not the signed wire.
    UnsupportedMediaType,
    /// Over the body limit.
    TooLarge,
    /// Over a rate limit.
    RateLimited,
    /// The store did not answer: the call is not admitted.
    Unavailable,
}

impl Refused {
    /// The status of the answer.
    #[must_use]
    pub const fn status(self) -> StatusCode {
        match self {
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::UnsupportedMediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    const fn code(self) -> &'static str {
        match self {
            Self::Unauthorized => "unauthorized",
            Self::UnsupportedMediaType => "unsupported_media_type",
            Self::TooLarge => "too_large",
            Self::RateLimited => "rate_limited",
            Self::Unavailable => "unavailable",
        }
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        let body = format!(r#"{{"error":"{}"}}"#, self.code());
        let mut response = Response::new(Body::from(body));
        *response.status_mut() = self.status();
        response
            .headers_mut()
            .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        response
    }
}

/// What a request says about itself, as the check sees it.
#[derive(Clone, Copy, Debug)]
pub struct CallHead<'a> {
    /// The method.
    pub method: &'a str,
    /// The path, as the server received it.
    pub path: &'a str,
    /// The query.
    pub query: Option<&'a str>,
    /// `Content-Type`.
    pub content_type: Option<&'a str>,
    /// `Stream-Header`, when the call is a stream.
    pub stream_header: Option<&'a str>,
    /// The declared length.
    pub content_length: Option<u64>,
}

/// A call that passed: who signed, and the signed content as the service behind it receives it.
#[derive(Debug)]
pub struct Verified {
    /// Who signed.
    pub signer: Signer,
    /// The type of the content inside the signature (`application/cbor` for a CrateStack call).
    pub content_type: String,
    /// The content, with the COSE framing removed.
    pub body: Bytes,
}

/// A person's prompt envelope that passed the check of its signature, its window and its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedPrompt {
    /// The person: the owner of the key that signed the envelope.
    pub sub: String,
    /// The kind of the key's record (`phone`, `desktop`, `web`, `webhook`).
    pub kind: String,
    /// What the envelope's payload `p` is the hash of.
    pub binding: PromptBinding,
}

/// The preimage of `p`: `[agent, content_sha256, msg, props_sha256, thread]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptBinding {
    /// The agent the message is for.
    pub agent: String,
    /// SHA-256 of the JCS form of the message's content.
    pub content_sha256: Vec<u8>,
    /// The message id.
    pub msg: String,
    /// SHA-256 of the JCS form of the message's forwarded props.
    pub props_sha256: Vec<u8>,
    /// The thread id.
    pub thread: String,
}

/// Why a person's prompt envelope is not accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptRefused {
    /// It does not parse, its payload is not the hash of the binding, its key is unknown, denied or not a prompt key, or
    /// its signature does not verify.
    Invalid,
    /// Older than the window, or from the future.
    Expired,
    /// The store did not answer.
    Unavailable,
}

/// The check of a signed call and of a person's envelope, over the identity provider's records (ADR 0108, 0110).
///
/// [`crate::RequestVerifier`] is the implementation over `adam-request-verify`; a test or another store gives its own.
#[async_trait]
pub trait CallVerifier: Send + Sync + 'static {
    /// Decide on a call and read its body.
    ///
    /// # Errors
    ///
    /// [`Refused`], the class of the answer. No state of the service has changed by then.
    async fn verify(&self, head: &CallHead<'_>, body: Body) -> Result<Verified, Refused>;

    /// Check a person's prompt envelope (`Prompt-User-Signature`, base64url) and its binding (`Prompt-Binding`, base64url):
    /// both parse, the payload is the hash of the binding, the window, a current and not denied `prompt` key of a person's
    /// device, and the signature for `audience`.
    ///
    /// # Errors
    ///
    /// [`PromptRefused`].
    async fn prompt(
        &self,
        envelope: &str,
        binding: &str,
        audience: &str,
    ) -> Result<VerifiedPrompt, PromptRefused>;

    /// The verifier's clock, seconds since the epoch: the window of a stamp is read against it.
    fn now(&self) -> i64;
}

/// The state of [`signed_wire`].
#[derive(Clone)]
pub(crate) struct Wire {
    pub(crate) verifier: Arc<dyn CallVerifier>,
}

/// The layer in front of the generated router: see the module.
pub(crate) async fn signed_wire(
    State(wire): State<Wire>,
    request: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let header = |name: &HeaderName| {
        let mut values = parts.headers.get_all(name).iter();
        match (values.next(), values.next()) {
            (Some(value), None) => value.to_str().ok().map(str::to_owned),
            _ => None,
        }
    };
    // A header repeated, or not text, is not a credential.
    let single = |name: HeaderName| -> Result<Option<String>, Refused> {
        match parts.headers.get_all(&name).iter().count() {
            0 => Ok(None),
            1 => header(&name).map(Some).ok_or(Refused::Unauthorized),
            _ => Err(Refused::Unauthorized),
        }
    };
    let (content_type, stream_header) = match (single(CONTENT_TYPE), single(STREAM_HEADER)) {
        (Ok(content_type), Ok(stream_header)) => (content_type, stream_header),
        _ => return Refused::Unauthorized.into_response(),
    };
    let content_length = parts
        .headers
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    let head = CallHead {
        method: parts.method.as_str(),
        path: parts.uri.path(),
        query: parts.uri.query(),
        content_type: content_type.as_deref(),
        stream_header: stream_header.as_deref(),
        content_length,
    };
    let verified = match wire.verifier.verify(&head, body).await {
        Ok(verified) => verified,
        Err(refused) => {
            tracing::info!(class = refused.code(), "a call to /rpc was refused");
            return refused.into_response();
        }
    };
    let Verified {
        signer,
        content_type,
        body,
    } = verified;
    let Ok(inner_type) = HeaderValue::from_str(&content_type) else {
        return Refused::Unauthorized.into_response();
    };
    // What the router sees: plain CrateStack bytes. The signature's own members are gone; so is any claim of who the caller is.
    parts.headers.remove(STREAM_HEADER);
    parts.headers.remove(CONTENT_LENGTH);
    parts.headers.insert(CONTENT_TYPE, inner_type);
    parts.extensions.insert(VerifiedCall { signer });
    let response = next.run(Request::from_parts(parts, Body::from(body))).await;
    answer_form(response)
}

/// The answer in the answer form: item 0 states what the service sent, then the service's items unchanged.
fn answer_form(response: Response) -> Response {
    let (mut parts, body) = response.into_parts();
    let Some(choice) = parts
        .headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(AnswerConfig::from_inner_content_type)
    else {
        return Response::from_parts(parts, body);
    };
    let head = Bytes::from(encode_answer_head(&choice));
    let items = futures::stream::once(async move { Ok::<_, axum::Error>(head) })
        .chain(body.into_data_stream());
    parts.headers.remove(CONTENT_LENGTH);
    parts.headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.another.cose+cbor-seq; v=1"),
    );
    Response::from_parts(parts, Body::from_stream(items))
}
