//! The signing transport of the generated client (ADR 0108): each call of `schema/a2a.cstack` is signed with the caller's own
//! leaf and sent on the compact signed wire, `application/vnd.another.cose+cbor-seq; v=1`.
//!
//! * A body of at most [`MESSAGE_MAX`] bytes is **a single message**: one `COSE_Sign1` that attaches the body.
//! * A larger body is **a stream**: item 0 (the signed configuration) and item 1 (the header) travel in the
//!   `Stream-Header` header, base64url, and the body is the head and then the signed, chained chunks.
//! * The claims name the method, the path of the request URL (no query) and the type of the body inside, which is what
//!   CrateStack's client set (`application/cbor`). The expiry is [`CALL_TTL`] from the signature, never past the leaf's
//!   end. Each attempt is signed again, with a new nonce.
//! * The answer is **the answer form**: item 0 is unsigned and says what the server chose ([`AnswerConfig`]); the rest is
//!   the service's own items, unchanged. [`SigningTransport`] reads item 0 with an [`AnswerDecoder`], gives the generated
//!   client the inner `Content-Type` that item 0 implies, and hands on the rest. A refusal that comes before any
//!   service (unsigned, unknown key, denied, replayed: 401) is not in the answer form; it passes unchanged.
//!
//! With no valid leaf the call fails and **nothing is sent**.
//!
//! ```no_run
//! # #[cfg(feature = "client")] {
//! use std::sync::Arc;
//! use adam_a2a::signed::{self, SigningTransport};
//! # fn run(holder: Arc<adam_leaf::LeafHolder>, http: reqwest::Client) {
//! let transport = SigningTransport::new(holder, http);
//! let client = signed::client("http://agent.internal:8080/".parse().unwrap(), transport);
//! let _procedures = client.procedures();
//! # }
//! # }
//! ```

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use adam_cose_stream::{
    AnswerConfig, AnswerDecoder, MediaType, Params, StreamConfig, encode_stream_with,
};
use adam_leaf::{CallSigner, LeafError, LeafHolder};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use cratestack::client_rust::{
    BodyStream, CborCodec, ClientConfig, CratestackClient, HttpTransport, HttpTransportError,
    RequestBody, TransportRequest, TransportResponse,
};
use futures::{Stream, StreamExt};
use http::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderName, HeaderValue};
use url::Url;

pub use crate::rpc::client::schema;

/// The longest body signed as a single message, bytes: above it the call is a stream.
pub const MESSAGE_MAX: usize = 4096;

/// The size of a chunk of a signed stream, bytes.
pub const STREAM_CHUNK: usize = 16 * 1024;

/// How long a signed call stays valid, from the moment it is signed. A call is sent at once.
pub const CALL_TTL: Duration = Duration::from_secs(60);

/// The most bytes of a request body the transport signs (the server's own limit for a body is the lower of its settings).
pub const BODY_MAX: usize = 16 * 1024 * 1024;

/// The header that carries the head of a signed stream.
pub const STREAM_HEADER: &str = "Stream-Header";

/// Where a transport gets the key that signs a call: the leaf the process holds now. A holder hands out a signer for the
/// current leaf, so a call after a renewal is signed with the new key.
pub trait SignerSource: Send + Sync + 'static {
    /// A signer over the current leaf.
    ///
    /// # Errors
    ///
    /// [`LeafError::NoLeaf`] before the first leaf, [`LeafError::Expired`] once it ended.
    fn signer(&self) -> Result<CallSigner, LeafError>;
}

impl SignerSource for LeafHolder {
    fn signer(&self) -> Result<CallSigner, LeafError> {
        LeafHolder::signer(self)
    }
}

impl SignerSource for CallSigner {
    fn signer(&self) -> Result<CallSigner, LeafError> {
        Ok(self.clone())
    }
}

impl<S: SignerSource + ?Sized> SignerSource for Arc<S> {
    fn signer(&self) -> Result<CallSigner, LeafError> {
        (**self).signer()
    }
}

/// The [`HttpTransport`] that signs each call with the caller's leaf and reads the answer form.
pub struct SigningTransport {
    signer: Box<dyn SignerSource>,
    http: reqwest::Client,
    ttl: Duration,
}

impl std::fmt::Debug for SigningTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningTransport")
            .field("ttl", &self.ttl)
            .finish_non_exhaustive()
    }
}

impl SigningTransport {
    /// A transport that signs with the leaf `signer` holds, and sends with `http` (which must follow no redirect).
    pub fn new(signer: impl SignerSource, http: reqwest::Client) -> Arc<Self> {
        Arc::new(Self {
            signer: Box::new(signer),
            http,
            ttl: CALL_TTL,
        })
    }

    /// A transport whose calls are valid for `ttl` from the signature (never past the leaf's end) instead of [`CALL_TTL`].
    pub fn with_ttl(signer: impl SignerSource, http: reqwest::Client, ttl: Duration) -> Arc<Self> {
        Arc::new(Self {
            signer: Box::new(signer),
            http,
            ttl,
        })
    }
}

fn unsigned(e: &LeafError) -> HttpTransportError {
    tracing::warn!(error = %e, "the process holds no valid leaf: the call is not sent");
    HttpTransportError::unsent("the process holds no valid leaf: the call is not sent unsigned")
}

/// A body read whole, for the signature: at most [`BODY_MAX`] bytes.
async fn collect(body: RequestBody) -> Result<Bytes, HttpTransportError> {
    match body {
        RequestBody::Full(bytes) if bytes.len() <= BODY_MAX => Ok(bytes),
        RequestBody::Full(_) => Err(HttpTransportError::unsent("the body is too large to sign")),
        other => {
            let mut stream = other.into_stream();
            let mut all = Vec::new();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                if all.len() + chunk.len() > BODY_MAX {
                    return Err(HttpTransportError::unsent("the body is too large to sign"));
                }
                all.extend_from_slice(&chunk);
            }
            Ok(Bytes::from(all))
        }
    }
}

#[async_trait]
impl HttpTransport for SigningTransport {
    async fn send(
        &self,
        request: TransportRequest,
    ) -> Result<TransportResponse, HttpTransportError> {
        let signer = self.signer.signer().map_err(|e| unsigned(&e))?;
        let TransportRequest {
            method,
            url,
            mut headers,
            body,
            ..
        } = request;
        let inner = headers
            .remove(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok().map(str::to_owned))
            .unwrap_or_else(|| "application/cbor".to_owned());
        headers.remove(CONTENT_LENGTH);
        let data = collect(body).await?;
        let single = data.len() <= MESSAGE_MAX;
        let params = Params {
            alg: signer.alg(),
            method: method.as_str(),
            path: url.path(),
            content_type: &inner,
            exp: signer.exp(self.ttl),
            config: StreamConfig::new(if single { MESSAGE_MAX } else { STREAM_CHUNK }),
        };
        let (media_type, wire) = if single {
            let message = signer
                .sign_message(&params, &data)
                .await
                .map_err(|e| unsigned(&e))?;
            (message.media_type, message.body)
        } else {
            let encoded = encode_stream_with(
                |to_be_signed: Vec<u8>| std::future::ready(signer.sign(&to_be_signed)),
                signer.kid(),
                CallSigner::nonce().map_err(|e| unsigned(&e))?,
                CallSigner::nonce().map_err(|e| unsigned(&e))?,
                &params,
                &data,
            )
            .await
            .map_err(|e| unsigned(&e))?;
            let header =
                HeaderValue::from_str(&URL_SAFE_NO_PAD.encode(&encoded.header)).map_err(|_| {
                    HttpTransportError::unsent("the stream header is not a header value")
                })?;
            headers.insert(HeaderName::from_static("stream-header"), header);
            (encoded.media_type, encoded.body)
        };
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_str(&media_type)
                .map_err(|_| HttpTransportError::unsent("the media type is not a header value"))?,
        );
        let response = self
            .http
            .request(method, url)
            .headers(headers)
            .body(wire)
            .send()
            .await
            .map_err(|e| {
                if e.is_connect() || e.is_builder() {
                    HttpTransportError::unsent("the agent cannot be reached")
                } else {
                    HttpTransportError::broken("the call broke before an answer came")
                }
            })?;
        let status = response.status();
        let mut headers = response.headers().clone();
        let is_answer = headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| MediaType::parse(ct).is_ok());
        let mut body: BodyStream = Box::pin(response.bytes_stream().map(|chunk| {
            chunk.map_err(|_| HttpTransportError::broken("the answer broke before its end"))
        }));
        if !is_answer {
            return Ok(TransportResponse::new(status, headers, body));
        }
        // Item 0 of an answer states what the server chose; the inner `Content-Type` follows from it.
        let mut decoder = AnswerDecoder::new();
        let mut first = Vec::new();
        let choice = loop {
            let Some(chunk) = body.next().await else {
                return Err(HttpTransportError::broken(
                    "the answer ended before its first item",
                ));
            };
            let chunk = chunk?;
            let pushed = decoder
                .push(&chunk)
                .map_err(|_| HttpTransportError::broken("the answer's first item is not valid"))?;
            if let Some(choice) = pushed.choice {
                first.extend_from_slice(pushed.body);
                break choice;
            }
        };
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static(choice.inner_content_type()),
        );
        headers.remove(CONTENT_LENGTH);
        let rest: BodyStream = Box::pin(Rest {
            first: (!first.is_empty()).then(|| Bytes::from(first)),
            body,
        });
        Ok(TransportResponse::new(status, headers, rest))
    }
}

/// What follows item 0 of an answer: the bytes the chunk of item 0 also held, then the rest of the body.
struct Rest {
    first: Option<Bytes>,
    body: BodyStream,
}

impl Stream for Rest {
    type Item = Result<Bytes, HttpTransportError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(first) = self.first.take() {
            return Poll::Ready(Some(Ok(first)));
        }
        self.body.as_mut().poll_next(cx)
    }
}

/// The generated client over `transport`: the calls of `schema/a2a.cstack` to the agent at `base_url`, signed.
pub fn client(base_url: Url, transport: Arc<SigningTransport>) -> schema::client::Client {
    let runtime =
        CratestackClient::from_transport(ClientConfig::new(base_url), CborCodec, transport);
    schema::client::Client::new(runtime)
}

/// The answer form's choice for a service's own content type, for a test of a server.
#[must_use]
pub fn answer_head(content_type: &str) -> Option<Vec<u8>> {
    AnswerConfig::from_inner_content_type(content_type)
        .map(|choice| adam_cose_stream::encode_answer_head(&choice))
}
