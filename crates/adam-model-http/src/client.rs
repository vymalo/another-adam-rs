//! The HTTP client of one model endpoint, whatever wire it speaks.

use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, SystemTime};

use adam_model::{
    AfterRejection, CredentialHeaders, CredentialRequest, DynCredentials, MODEL_LOCKED_SLUG,
    ModelError, OVER_LIMIT_SLUG, PROJECT_STOP_SLUGS, Park, PromptStatement, Refusal, Rejection,
};
use bytes::Bytes;
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use secrecy::ExposeSecret;

use crate::{ExtraRoots, HttpConfigError, ca_error, endpoint_for_logs, endpoint_id, errors};

/// What a wire says of its endpoint when it builds one ([`HttpEndpoint::new`]).
#[derive(Debug, Clone, Copy)]
pub struct Settings<'a> {
    /// The base URL of the API including the version prefix, e.g. `https://api.openai.com/v1`.
    pub base_url: &'a str,
    /// What is appended to the base URL: the wire's endpoint (`/chat/completions`).
    pub path: &'a str,
    /// The prefix of the endpoint's id ([`endpoint_id`]): one per wire, so two wires on one base
    /// URL never share a binding. `openai` is chat completions'.
    pub endpoint_prefix: &'a str,
    /// The `User-Agent`.
    pub user_agent: &'a str,
    /// A whole call's timeout; for a stream, the wait for the headers (the driver bounds the rest).
    pub timeout: Duration,
    /// Headers sent with every request (gateway routing, tenant ids...). None may carry a
    /// credential.
    pub extra_headers: &'a BTreeMap<String, String>,
}

/// The HTTP client of one endpoint. Cheap to clone; clones share one connection pool.
#[derive(Clone)]
pub struct HttpEndpoint {
    http: reqwest::Client,
    /// What the HTTP client was built with, so [`with_extra_roots`](Self::with_extra_roots) can
    /// build it again.
    default_headers: HeaderMap,
    user_agent: String,
    url: String,
    /// The base URL as given (version prefix included, no trailing slash): what
    /// [`request_at`](Self::request_at) appends a path to.
    base: String,
    /// The stable id of the endpoint ([`endpoint_id`]).
    endpoint: String,
    credentials: DynCredentials,
    timeout: Duration,
}

impl fmt::Debug for HttpEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpEndpoint")
            .field("url", &endpoint_for_logs(&self.url))
            // A provider's own `Debug` decides what it shows; the shipped ones show no value.
            .field("credentials", &"[provider]")
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

/// One call: what [`HttpEndpoint::post`] sends and the credentials are asked about.
#[derive(Debug, Clone, Copy)]
pub struct Post<'a> {
    /// The body, the exact bytes sent (and signed, if the provider signs).
    pub body: &'a [u8],
    /// Whether the call asks for a stream: `Accept: text/event-stream`, and the timeout bounds the
    /// wait for the headers only.
    pub streaming: bool,
    /// The model alias, for the refusal that names a locked model.
    pub model: &'a str,
    /// The run the call belongs to, for the credential provider.
    pub run: Option<&'a str>,
    /// The person's pair of the call, for the credential provider.
    pub prompt_statement: Option<&'a PromptStatement>,
    /// The headers one call asks for ([`adam_model::ModelRequest::headers`]); none may look like a
    /// credential or frame the request.
    pub headers: &'a BTreeMap<String, String>,
}

/// The HTTP method of a call on an endpoint: closed, because a model endpoint has no other (a
/// background response is read with a `GET`, started and cancelled with a `POST`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Read: the call has no body, and none is sent or signed over.
    Get,
    /// Write: the body is sent as JSON.
    Post,
}

impl Method {
    /// The word a credential provider and a signature name the method by.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

impl HttpEndpoint {
    /// Build the client. Validates the URL and the headers; makes no network call.
    ///
    /// # Errors
    ///
    /// [`HttpConfigError`]: the URL, a header or the HTTP client.
    pub fn new(
        settings: &Settings<'_>,
        credentials: DynCredentials,
    ) -> Result<Self, HttpConfigError> {
        let base = settings.base_url.trim().trim_end_matches('/');
        let parsed = reqwest::Url::parse(base).map_err(|e| HttpConfigError::InvalidBaseUrl {
            reason: e.to_string(),
            source: Some(Box::new(e)),
        })?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(HttpConfigError::InvalidBaseUrl {
                reason: "expected an absolute http(s) URL".into(),
                source: None,
            });
        }

        let mut headers = HeaderMap::new();
        for (name, value) in settings.extra_headers {
            let header_name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| HttpConfigError::InvalidHeader(name.clone()))?;
            if header_name == reqwest::header::AUTHORIZATION
                || header_name == reqwest::header::PROXY_AUTHORIZATION
            {
                return Err(HttpConfigError::CredentialHeader(name.clone()));
            }
            let mut header_value = HeaderValue::from_str(value)
                .map_err(|_| HttpConfigError::InvalidHeader(name.clone()))?;
            header_value.set_sensitive(true);
            headers.insert(header_name, header_value);
        }

        let http = build_http(&headers, settings.user_agent, settings.timeout, None)
            .map_err(|e| HttpConfigError::Client(Box::new(e)))?;

        Ok(Self {
            http,
            default_headers: headers,
            user_agent: settings.user_agent.to_owned(),
            base: base.to_owned(),
            // As the URL parser writes it, so the request target a signature names
            // (`adam_model::request_target`) is the one sent.
            url: reqwest::Url::parse(&format!("{base}{}", settings.path))
                .map_err(|e| HttpConfigError::InvalidBaseUrl {
                    reason: e.to_string(),
                    source: Some(Box::new(e)),
                })?
                .to_string(),
            endpoint: endpoint_id(settings.endpoint_prefix, base),
            credentials,
            timeout: settings.timeout,
        })
    }

    /// The URL of the endpoint, as the request is sent (and signed). Not secret, but not for a log
    /// line: use [`endpoint_for_logs`].
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The stable id of the endpoint: what a provider's opaque members are bound to, beside the
    /// model alias and the wire.
    #[must_use]
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// The timeout the endpoint was built with.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Ask `credentials` for the headers of every call instead of the ones given at the build
    /// (ADR 0058). On a `401` the provider is told why
    /// ([`ModelCredentials::rejected`](adam_model::ModelCredentials::rejected)) and, if it asks, the
    /// call is sent once more with new headers; a second `401` is the call's answer.
    #[must_use]
    pub fn with_credentials(mut self, credentials: DynCredentials) -> Self {
        self.credentials = credentials;
        self
    }

    /// Trust `roots` for the endpoint, beside the default roots (`MODEL_CA_FILE`, ADR 0067). The
    /// HTTP client is built again with them; the default roots are kept.
    ///
    /// # Errors
    ///
    /// [`HttpConfigError::InvalidCaFile`] when the TLS backend refuses them.
    pub fn with_extra_roots(mut self, roots: &ExtraRoots) -> Result<Self, HttpConfigError> {
        self.http = build_http(
            &self.default_headers,
            &self.user_agent,
            self.timeout,
            Some(roots),
        )
        .map_err(|e| ca_error("the TLS backend refused it", Some(Box::new(e))))?;
        Ok(self)
    }

    /// Send `post` and return the response if it is a success.
    ///
    /// The credentials are asked for every call (and for the one that follows a `401` they asked
    /// to retry); a status of 400 or above is mapped as the crate docs say: a refusal a provider
    /// parks on, a locked model, or the error the status always gave.
    ///
    /// # Errors
    ///
    /// A classed [`ModelError`].
    pub async fn post(&self, post: Post<'_>) -> Result<reqwest::Response, ModelError> {
        self.request(Method::Post, "", post).await
    }

    /// [`post`](Self::post) for a call made on a cheaper service tier (flex, spot, ADR 0098
    /// slice D7): an answer that says the tier has **no capacity** is
    /// [`ModelError::NoCapacity`] and not [`ModelError::RateLimited`]. That is a `503`, or a `429`
    /// whose body speaks of capacity ([`no_capacity`](errors::no_capacity)), and only when the
    /// refusal carries no problem type of the gateway's own (a gateway's refusal is its own, and
    /// parks or fails as [`post`](Self::post) says). Any other status is mapped as `post` maps it,
    /// so an ordinary rate limit stays one.
    ///
    /// # Errors
    ///
    /// A classed [`ModelError`].
    pub async fn post_tier(&self, post: Post<'_>) -> Result<reqwest::Response, ModelError> {
        let url = self.url.clone();
        self.send_to(url, Method::Post, "application/json", post, true)
            .await
    }

    /// [`post`](Self::post) for another call on the same endpoint: `method` on the endpoint's URL
    /// followed by `suffix` (`/resp_1`, `/resp_1/cancel`, `/resp_1?stream=true&starting_after=7`),
    /// with the same credentials, signing, `401` retry and status mapping. The caller makes sure
    /// `suffix` holds nothing a provider gave it unchecked. A [`Method::Get`] sends no body and no
    /// `Content-Type`; `post.body` is ignored for it.
    ///
    /// # Errors
    ///
    /// A classed [`ModelError`].
    pub async fn request(
        &self,
        method: Method,
        suffix: &str,
        post: Post<'_>,
    ) -> Result<reqwest::Response, ModelError> {
        let url = format!("{}{suffix}", self.url);
        self.send_to(url, method, "application/json", post, false)
            .await
    }

    /// [`request`](Self::request) for another resource of the same API: `method` on the base URL
    /// (`https://api.openai.com/v1`) followed by `path` (`/files`, `/batches/batch_1/cancel`), with
    /// a body of `content_type` (a multipart upload is not JSON). The same credentials, signing,
    /// `401` retry and status mapping: the credential provider sees this method, this URL and
    /// these exact bytes. The caller makes sure `path` holds nothing a provider gave it unchecked.
    ///
    /// # Errors
    ///
    /// A classed [`ModelError`].
    pub async fn request_at(
        &self,
        method: Method,
        path: &str,
        content_type: &str,
        post: Post<'_>,
    ) -> Result<reqwest::Response, ModelError> {
        let url = format!("{}{path}", self.base);
        self.send_to(url, method, content_type, post, false).await
    }

    /// The headers a verifier in front of the model checks a call by, for a call that is **not
    /// sent**: what the credential provider would add to `method` on `target` (a path and query,
    /// `/v1/responses`, on the origin of the base URL) with `post`'s exact body, run and prompt
    /// pair. Only the prompt headers are returned (`Prompt-User-Signature`, `Prompt-Binding`),
    /// never a key or a token. An empty list is a provider that sends no pair. A mixed batch (ADR 0098 D11) uses it to carry each run's own proof of its own line.
    ///
    /// # Errors
    ///
    /// What the provider refuses with: the injector refuses a call that names no run
    /// ([`ModelError::InvalidRequest`]).
    pub async fn signature_headers_at(
        &self,
        method: Method,
        target: &str,
        post: Post<'_>,
    ) -> Result<Vec<(String, String)>, ModelError> {
        let origin = reqwest::Url::parse(&self.base)
            .map_err(|e| ModelError::invalid_request("the base URL is not a URL").with_source(e))?
            .origin()
            .ascii_serialization();
        let url = format!("{origin}{target}");
        let call = CredentialRequest {
            method: method.as_str(),
            url: &url,
            content_type: "application/json",
            attempt: 0,
            run: post.run,
            prompt_statement: post.prompt_statement,
            body: post.body,
        };
        let headers = self.credentials.headers(call).await?;
        Ok(headers
            .iter()
            .filter(|(name, _)| {
                [
                    adam_model::PROMPT_USER_SIGNATURE_HEADER,
                    adam_model::PROMPT_BINDING_HEADER,
                ]
                .iter()
                .any(|known| known.eq_ignore_ascii_case(name))
            })
            .map(|(name, value)| (name.to_owned(), value.expose_secret().to_owned()))
            .collect())
    }

    async fn send_to(
        &self,
        url: String,
        method: Method,
        content_type: &str,
        post: Post<'_>,
        tier: bool,
    ) -> Result<reqwest::Response, ModelError> {
        let body = match method {
            Method::Get => Bytes::new(),
            Method::Post => Bytes::copy_from_slice(post.body),
        };
        let call_headers = request_headers(post.headers)?;
        let mut attempt = 0;
        let response = loop {
            let call = CredentialRequest {
                method: method.as_str(),
                url: &url,
                content_type,
                attempt,
                run: post.run,
                prompt_statement: post.prompt_statement,
                body: &body,
            };
            let credentials = self.credentials.headers(call).await?;
            let mut request = self
                .http
                .request(
                    match method {
                        Method::Get => reqwest::Method::GET,
                        Method::Post => reqwest::Method::POST,
                    },
                    &url,
                )
                .headers(call_headers.clone())
                .headers(credential_headers(&credentials)?);
            // A provider that signs the body sends its own bytes and media type in place of the
            // caller's (ADR 0109); the credentials it is asked for are the only place a body is
            // replaced, so what was signed is what goes out.
            if let Some(signed) = credentials.body() {
                request = request
                    .header(CONTENT_TYPE, signed.content_type())
                    .body(Bytes::copy_from_slice(signed.bytes()));
            } else if method == Method::Post {
                request = request
                    .header(CONTENT_TYPE, content_type)
                    .body(body.clone());
            }
            if post.streaming {
                request = request.header(ACCEPT, "text/event-stream");
            } else {
                request = request.timeout(self.timeout);
            }

            // For streams the timeout covers only the wait for response headers.
            let response = tokio::time::timeout(self.timeout, request.send())
                .await
                .map_err(|_| {
                    ModelError::transient(format!("no response within {:?}", self.timeout))
                })?
                .map_err(transport_error)?;
            if response.status() != reqwest::StatusCode::UNAUTHORIZED || attempt > 0 {
                break response;
            }
            let rejection = rejection_of(&response);
            if self.credentials.rejected(call, &rejection).await == AfterRejection::GiveUp {
                break response;
            }
            attempt += 1;
        };

        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok());
        let retry_after = if status.as_u16() == 429 {
            // The wait of a busy model: `Retry-After`, else `RateLimit-Reset`.
            errors::busy_wait(
                header("retry-after"),
                header("ratelimit-reset"),
                header("ratelimit"),
                SystemTime::now(),
            )
        } else {
            header("retry-after").and_then(|v| errors::parse_retry_after(v, SystemTime::now()))
        };
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        // The code of a refusal in the stream form, which the gateway and the signer carry in a header.
        let error_code = response
            .headers()
            .get("error-code")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let raw = tokio::time::timeout(self.timeout, read_body(response))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&raw).into_owned();
        // A refusal (ADR 0067 decision 3) is read by its problem type, and its provider says whether
        // it parks the run. A gateway refuses before a response streams, so this is the only place
        // a refusal is read: an error object inside a stream is the upstream model's
        // (`errors::from_error_object`) and never parks.
        if status.as_u16() >= 400 {
            let refusal = Refusal::new(status.as_u16())
                .with_problem(errors::refusal_code(
                    error_code.as_deref(),
                    content_type.as_deref(),
                    &raw,
                ))
                .with_retry_after(retry_after);
            if tier && refusal.slug().is_none() && errors::no_capacity(status.as_u16(), &text) {
                return Err(ModelError::NoCapacity { retry_after });
            }
            // A call to a person's own model that its key's state or cap refuses is final: it is not parked, not retried, and
            // never answered by another model. This is read before the credentials may park it.
            if let Some(slug) = refusal.slug()
                && let Some(error) =
                    errors::own_key_refusal(status.as_u16(), slug, content_type.as_deref(), &raw)
            {
                return Err(error);
            }
            let park = self.credentials.parks(&refusal);
            // A `402` is the person's usage limit reached for the model the call named, whatever the
            // gateway called it (`over_limit`, `model_locked`, or no problem document): a run with
            // another model tries it, and parks until it is woken when none is left (ADR 0067
            // decision 3, amended 2026-11-25). A project's stops keep their name: they are not the writer's limit.
            if refusal.status == 402 && park != Park::No {
                return Err(ModelError::Refused {
                    status: 402,
                    slug: Some(
                        refusal
                            .slug()
                            .filter(|slug| PROJECT_STOP_SLUGS.contains(slug))
                            .unwrap_or(OVER_LIMIT_SLUG)
                            .to_owned(),
                    ),
                    retry_after: refusal.retry_after,
                    park,
                });
            }
            if refusal.slug() == Some(adam_model::MODEL_OUTPUT_INVALID_SLUG) {
                return Err(ModelError::OutputInvalid);
            }
            if refusal.slug() == Some(MODEL_LOCKED_SLUG) {
                return Err(ModelError::ModelLocked {
                    model: post.model.to_owned(),
                });
            }
            match park {
                Park::No => {}
                // The status, the slug and the wait only: the body and the headers stay here.
                park => {
                    return Err(ModelError::Refused {
                        status: refusal.status,
                        slug: refusal.slug().map(str::to_owned),
                        retry_after: refusal.retry_after,
                        park,
                    });
                }
            }
        }
        Err(errors::from_http(status, retry_after, &text))
    }
}

/// The HTTP client of the model endpoint: `headers` on every request, no redirect, and `roots`
/// trusted beside the default roots.
pub(crate) fn build_http(
    headers: &HeaderMap,
    user_agent: &str,
    timeout: Duration,
    roots: Option<&ExtraRoots>,
) -> Result<reqwest::Client, reqwest::Error> {
    let mut builder = reqwest::Client::builder()
        .default_headers(headers.clone())
        .user_agent(user_agent)
        .connect_timeout(timeout)
        // Never replay a POST carrying credentials somewhere else.
        .redirect(reqwest::redirect::Policy::none());
    if let Some(roots) = roots {
        builder = builder.tls_certs_merge(roots.0.iter().cloned());
    }
    builder.build().map_err(reqwest::Error::without_url)
}

/// The most bytes one response body may carry, read whole or streamed.
pub const MAX_BODY_BYTES: usize = 16 << 20;

/// Read a response body, refusing one over [`MAX_BODY_BYTES`] before it grows past it.
///
/// # Errors
///
/// [`ModelError::Protocol`] for a body over the cap; a transport error otherwise.
pub async fn read_body(mut response: reqwest::Response) -> Result<Vec<u8>, ModelError> {
    let mut body = BoundedBody::new(MAX_BODY_BYTES);
    if response
        .content_length()
        .is_some_and(|len| len > MAX_BODY_BYTES as u64)
    {
        return Err(body.over());
    }
    while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
        body.push(&chunk)?;
    }
    Ok(body.bytes)
}

/// A body being read under a cap.
#[derive(Debug)]
pub struct BoundedBody {
    bytes: Vec<u8>,
    cap: usize,
}

impl BoundedBody {
    /// An empty body that may grow to `cap` bytes.
    #[must_use]
    pub fn new(cap: usize) -> Self {
        Self {
            bytes: Vec::new(),
            cap,
        }
    }

    /// Append `chunk`.
    ///
    /// # Errors
    ///
    /// [`ModelError::Protocol`] when the body would pass its cap; nothing is appended then.
    pub fn push(&mut self, chunk: &[u8]) -> Result<(), ModelError> {
        if self.bytes.len() + chunk.len() > self.cap {
            return Err(self.over());
        }
        self.bytes.extend_from_slice(chunk);
        Ok(())
    }

    /// The error of a body over its cap.
    #[must_use]
    pub fn over(&self) -> ModelError {
        ModelError::protocol(format!("the model sent a body over {} bytes", self.cap))
    }

    /// The bytes read so far.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

const FRAMING: [&str; 5] = [
    "content-type",
    "content-length",
    "accept",
    "host",
    "transfer-encoding",
];

/// The headers one call asks for ([`adam_model::ModelRequest::headers`]): none that looks like a
/// credential or frames the request, so a hook can never set the model's key. Values are hidden
/// from `Debug`.
fn request_headers(headers: &BTreeMap<String, String>) -> Result<HeaderMap, ModelError> {
    let mut out = HeaderMap::new();
    for (name, value) in headers {
        if adam_model::is_credential_header(name)
            || FRAMING.iter().any(|f| name.eq_ignore_ascii_case(f))
        {
            return Err(ModelError::invalid_request(format!(
                "the request asks for a header that cannot be sent: {name}"
            )));
        }
        let refused =
            || ModelError::invalid_request(format!("the request's header is not valid: {name}"));
        let header_name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| refused())?;
        let mut header_value = HeaderValue::from_str(value).map_err(|_| refused())?;
        header_value.set_sensitive(true);
        out.insert(header_name, header_value);
    }
    Ok(out)
}

/// The headers a provider gave, as a request's: names checked, values sensitive (never in `Debug`).
/// A provider may not set the headers that frame the request.
fn credential_headers(credentials: &CredentialHeaders) -> Result<HeaderMap, ModelError> {
    let mut headers = HeaderMap::new();
    for (name, value) in credentials.iter() {
        let refused = || {
            ModelError::invalid_request(format!(
                "the credential provider gave a header that cannot be sent: {name}"
            ))
        };
        if FRAMING.iter().any(|f| name.eq_ignore_ascii_case(f)) {
            return Err(refused());
        }
        let header_name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| refused())?;
        let mut header_value =
            HeaderValue::from_str(value.expose_secret()).map_err(|_| refused())?;
        header_value.set_sensitive(true);
        headers.insert(header_name, header_value);
    }
    Ok(headers)
}

/// What a provider is told about a `401`.
fn rejection_of(response: &reqwest::Response) -> Rejection {
    let text = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    Rejection {
        status: response.status().as_u16(),
        www_authenticate: text("www-authenticate"),
        dpop_nonce: text("dpop-nonce"),
    }
}

/// Whether `err`'s chain holds a [`rustls::Error`]. `tokio-rustls` wraps it in an `io::Error`, and
/// hyper-rustls wraps that in another one; an `io::Error` built around an error does not give it as
/// its `source` (it gives that error's source), so each `io::Error` is opened with `get_ref`.
fn is_tls_failure(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut current = Some(err);
    while let Some(err) = current {
        if err.is::<rustls::Error>() {
            return true;
        }
        if let Some(inner) = err
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
            && is_tls_failure(inner)
        {
            return true;
        }
        current = err.source();
    }
    false
}

/// A transport failure as the class it has: a timeout, a TLS handshake that failed, an endpoint
/// that cannot be reached, or a request that could not be built.
#[must_use]
pub fn transport_error(e: reqwest::Error) -> ModelError {
    // The URL is not secret, but it is noise; the key is never in it.
    let e = e.without_url();
    // A timeout first: a connection that timed out is a timeout, never `Unreachable` (ADR 0067
    // decision 3: a timeout keeps today's retries and failure, and never parks a run). A failed TLS
    // handshake (a CA not trusted, a name that does not match) is no endpoint that waiting brings
    // back: `Transient`, as before, never `Unreachable`.
    if e.is_timeout() {
        ModelError::transient("request timed out").with_source(e)
    } else if e.is_connect() && is_tls_failure(&e) {
        ModelError::transient("TLS handshake failed").with_source(e)
    } else if e.is_connect() {
        ModelError::unreachable().with_source(e)
    } else if e.is_builder() {
        ModelError::invalid_request("the request could not be built").with_source(e)
    } else {
        ModelError::transient("transport error").with_source(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_is_refused_before_it_grows_past_the_cap() {
        let mut body = BoundedBody::new(8);
        body.push(b"12345").expect("5 of 8");
        body.push(b"678").expect("exactly 8");
        let err = body.push(b"9").expect_err("the 9th byte");
        assert!(matches!(err, ModelError::Protocol { .. }), "{err:?}");
        assert!(err.to_string().contains("over 8 bytes"), "{err}");
        assert_eq!(body.bytes, b"12345678");

        // One chunk over the cap is refused whole: nothing is copied first.
        let mut body = BoundedBody::new(4);
        let err = body.push(b"12345").expect_err("one chunk over");
        assert!(err.to_string().contains("over 4 bytes"), "{err}");
        assert!(body.bytes.is_empty());
    }

    #[test]
    fn the_default_body_cap_is_the_documented_one() {
        assert_eq!(MAX_BODY_BYTES, 16 << 20, "one body: 16 MiB");
    }

    #[test]
    fn a_rustls_error_is_found_however_it_is_wrapped() {
        #[derive(Debug, thiserror::Error)]
        #[error("outer")]
        struct Outer(#[source] std::io::Error);
        let tls = || rustls::Error::General("bad certificate".into());
        // As tokio-rustls and hyper-rustls wrap it.
        let wrapped =
            std::io::Error::other(std::io::Error::new(std::io::ErrorKind::InvalidData, tls()));
        assert!(is_tls_failure(&wrapped));
        assert!(is_tls_failure(&Outer(wrapped)));
        assert!(is_tls_failure(&tls()));
        let refused = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
        assert!(!is_tls_failure(&refused));
        assert!(!is_tls_failure(&Outer(std::io::Error::other("no route"))));
    }
}
