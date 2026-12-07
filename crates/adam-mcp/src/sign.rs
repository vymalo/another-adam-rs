//! Signing every request of an HTTP server's connection (adam ADR 0108, ADR 0109): a [`RequestSigner`] gives each request a
//! `Request-Signature` header, a detached signature over the audience, the method, the path, the query and the SHA-256 of the body.
//!
//! The thread-tools endpoint of the orchestration layer takes it beside the per-thread token: the token says what the call may do, the
//! signature says which agent makes it. The signing is the deployment's ([`RequestSigner`]), over the agent's own leaf; this module
//! only puts it on each request: the POST that carries a JSON-RPC message, the GET that opens a stream and the DELETE that closes a
//! session.

use std::collections::HashMap;
use std::sync::Arc;

use futures::stream::BoxStream;
use reqwest::header::{HeaderName, HeaderValue};
use rmcp::model::ClientJsonRpcMessage;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClient, StreamableHttpError, StreamableHttpPostResponse,
    StreamableHttpResponseLimits,
};
use sse_stream::{Error as SseError, Sse};
use url::Url;

/// The header that carries the signature.
pub const SIGNATURE_HEADER: &str = "request-signature";

/// What a signature covers: one request, as it goes out.
#[derive(Debug, Clone, Copy)]
pub struct SigningInput<'a> {
    /// The request's origin, `scheme://host[:port]`: the audience the signature is made for.
    pub audience: &'a str,
    /// `GET`, `POST` or `DELETE`.
    pub method: &'a str,
    /// The path, as sent.
    pub path: &'a str,
    /// The query, if any, as sent.
    pub query: Option<&'a str>,
    /// The body, as sent (empty for a `GET` and a `DELETE`).
    pub body: &'a [u8],
}

/// Why a request could not be signed. Carries nothing that could leak.
#[derive(Debug, thiserror::Error)]
#[error("the request could not be signed: {0}")]
pub struct SignError(pub String);

/// The signature of a request: the value of `Request-Signature`, base64url. The deployment implements it over the process's own leaf.
pub trait RequestSigner: Send + Sync + 'static {
    /// The `Request-Signature` for `input`.
    ///
    /// # Errors
    ///
    /// [`SignError`] when there is no valid leaf (the request is then not sent).
    fn sign(&self, input: &SigningInput<'_>) -> Result<String, SignError>;
}

/// A `reqwest` client whose every request is signed.
#[derive(Clone)]
pub(crate) struct SigningClient {
    pub(crate) inner: reqwest::Client,
    pub(crate) signer: Arc<dyn RequestSigner>,
}

type Failure = StreamableHttpError<reqwest::Error>;

impl SigningClient {
    /// `headers` with the signature of the request to `uri` with `body` added.
    fn signed(
        &self,
        method: &str,
        uri: &str,
        body: &[u8],
        mut headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<HashMap<HeaderName, HeaderValue>, Failure> {
        let url = Url::parse(uri).map_err(|_| {
            Failure::UnexpectedServerResponse("the server's URL is not a URL".into())
        })?;
        let origin = url.origin().ascii_serialization();
        let value = self
            .signer
            .sign(&SigningInput {
                audience: &origin,
                method,
                path: url.path(),
                query: url.query(),
                body,
            })
            .map_err(|e| Failure::UnexpectedServerResponse(e.to_string().into()))?;
        let mut value = HeaderValue::from_str(&value).map_err(|_| {
            Failure::UnexpectedServerResponse("the signature is not a header value".into())
        })?;
        value.set_sensitive(true);
        headers.insert(HeaderName::from_static(SIGNATURE_HEADER), value);
        Ok(headers)
    }

    /// The body the transport sends for `message`: `reqwest`'s own JSON, byte for byte.
    fn body_of(message: &ClientJsonRpcMessage) -> Result<Vec<u8>, Failure> {
        Ok(serde_json::to_vec(message)?)
    }
}

impl StreamableHttpClient for SigningClient {
    type Error = reqwest::Error;

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, Failure> {
        let headers = self.signed("POST", &uri, &Self::body_of(&message)?, custom_headers)?;
        self.inner
            .post_message(uri, message, session_id, auth_header, headers)
            .await
    }

    async fn post_message_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<StreamableHttpPostResponse, Failure> {
        let headers = self.signed("POST", &uri, &Self::body_of(&message)?, custom_headers)?;
        self.inner
            .post_message_with_max_sse_event_size(
                uri,
                message,
                session_id,
                auth_header,
                headers,
                max_sse_event_size,
            )
            .await
    }

    async fn post_message_with_response_limits(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        limits: StreamableHttpResponseLimits,
    ) -> Result<StreamableHttpPostResponse, Failure> {
        let headers = self.signed("POST", &uri, &Self::body_of(&message)?, custom_headers)?;
        self.inner
            .post_message_with_response_limits(
                uri,
                message,
                session_id,
                auth_header,
                headers,
                limits,
            )
            .await
    }

    async fn delete_session(
        &self,
        uri: Arc<str>,
        session_id: Arc<str>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<(), Failure> {
        let headers = self.signed("DELETE", &uri, &[], custom_headers)?;
        self.inner
            .delete_session(uri, session_id, auth_header, headers)
            .await
    }

    async fn get_stream(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, Failure> {
        let headers = self.signed("GET", &uri, &[], custom_headers)?;
        self.inner
            .get_stream(uri, session_id, last_event_id, auth_header, headers)
            .await
    }

    async fn get_stream_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, Failure> {
        let headers = self.signed("GET", &uri, &[], custom_headers)?;
        self.inner
            .get_stream_with_max_sse_event_size(
                uri,
                session_id,
                last_event_id,
                auth_header,
                headers,
                max_sse_event_size,
            )
            .await
    }
}
