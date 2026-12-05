//! A [`ModelClient`] for the OpenAI Responses API
//! ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)).
//!
//! [`ResponsesClient`] speaks `POST {base_url}/responses` against OpenAI or a gateway that mirrors
//! it. Agents never see this crate's types; they hold an [`adam_model::DynModel`].
//!
//! ```no_run
//! use std::sync::Arc;
//! use adam_model::DynModel;
//! use adam_model_responses::{ResponsesClient, ResponsesConfig};
//! use secrecy::SecretString;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let model: DynModel = Arc::new(ResponsesClient::new(ResponsesConfig::new(
//!     "https://gateway.example.com/v1",
//!     SecretString::from("sk-..."),
//! ))?);
//! # Ok(()) }
//! ```
//!
//! # Behaviour worth knowing
//!
//! * **Chained.** Every interactive request carries `store: true` and `include:
//!   ["reasoning.encrypted_content"]`. When the history still matches the last turn the provider
//!   holds (a fingerprint in [`ProviderTurn::response`](adam_model::ProviderTurn)), `input` is only
//!   what came after it and `previous_response_id` names that turn; otherwise the whole history is
//!   sent. If the provider has forgotten the response, the whole history is sent once. The journal
//!   is still the state (rule 5): the id and the fingerprint are in it, so a run resumes on any
//!   worker, and a gateway that knows nothing of them gets the whole history.
//!   [`ResponsesClient::with_chaining`]`(false)` is stateless (`store: false`) for zero data retention.
//! * **Items go back to their own binding.** The output items of a turn (`reasoning` with its
//!   `encrypted_content`, `message`, `function_call`) are kept value for value, in order, in
//!   [`ProviderTurn::items`](adam_model::ProviderTurn). A request to the same model alias, wire and
//!   endpoint sends them as they were; any other binding renders the neutral fields (text, calls,
//!   results), so a switch loses the reasoning and nothing else.
//! * **`strict: false`** is written on every function tool: a Responses request that omits it
//!   tries to turn the schema into a strict one.
//! * **Reasoning effort** is `reasoning.effort`, from the request's level (ADR 0063). A profile's
//!   `reasoningWire` is a chat-completions setting and is ignored here. A summary of the reasoning
//!   (`reasoning.summary`) is asked for with [`ResponsesClient::with_reasoning_summary`].
//! * **Refusals and `incomplete`.** A `refusal` part is the answer's text with
//!   [`FinishReason::ContentFilter`](adam_model::FinishReason); `incomplete` with
//!   `max_output_tokens` is `Length`, with `content_filter` is `ContentFilter`.
//! * **Errors** are those of the shared HTTP layer (`adam-model-http`), a `failed` response or an
//!   `error` event is classed from its `code`; no retries are made here.

#![warn(missing_docs)]

mod background;
mod batch;
mod mixed;
mod wire;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use adam_model::{
    DynCredentials, InputModalities, Message, ModelClient, ModelDelta, ModelError, ModelProfile,
    ModelProfiles, ModelRequest, ModelResponse, Serves, StaticBearer, Urgency, Wire,
};
pub use adam_model_http::{ExtraRoots, MAX_CA_FILE_BYTES, endpoint_for_logs};
use adam_model_http::{HttpConfigError, HttpEndpoint, Post, Settings, read_body};
use async_trait::async_trait;
pub use background::{BackgroundWindow, IDEMPOTENCY_HEADER, Polling};
pub use batch::BatchOptions;
use futures::stream::{BoxStream, StreamExt};
pub use mixed::{
    MANIFEST_METADATA, MANIFEST_PART, MANIFEST_VERSION, Manifest, ManifestError, ManifestLine,
    MixOptions, Proof, VerifiedUpload, sha256_hex, verify_upload,
};
use reqwest::header::HeaderValue;
use secrecy::{ExposeSecret, SecretString};

/// The prefix of the id of a Responses endpoint: not `openai`, so the same URL on the chat wire is
/// another binding.
const ENDPOINT_PREFIX: &str = "responses";

/// What [`ResponsesClient`] says its provider is ([`ModelClient::provider`]): the vendor, as the
/// chat client does.
pub const PROVIDER: &str = "openai";

/// The configuration could not be turned into a client: the shared [`HttpConfigError`] of the wires.
pub type ResponsesConfigError = HttpConfigError;

/// Whether and how the API summarises the model's reasoning (`reasoning.summary`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasoningSummary {
    /// The model decides how much.
    Auto,
    /// A short one.
    Concise,
    /// A long one.
    Detailed,
}

impl ReasoningSummary {
    /// The word on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Concise => "concise",
            Self::Detailed => "detailed",
        }
    }
}

/// Configuration of a [`ResponsesClient`].
#[derive(Clone)]
pub struct ResponsesConfig {
    /// Base URL of the API including the version prefix, e.g. `https://api.openai.com/v1`.
    /// `/responses` is appended.
    pub base_url: String,
    /// Bearer token. Empty means "send no `Authorization` header".
    pub api_key: SecretString,
    /// Request timeout: a whole `complete` call; for `stream` the wait for the headers and then the
    /// silence between events.
    pub timeout: Duration,
    /// Extra headers sent with every request (gateway routing, tenant ids...).
    pub extra_headers: BTreeMap<String, String>,
}

impl ResponsesConfig {
    /// A config with a 120 second timeout and no extra headers.
    pub fn new(base_url: impl Into<String>, api_key: SecretString) -> Self {
        Self {
            base_url: base_url.into(),
            api_key,
            timeout: Duration::from_secs(120),
            extra_headers: BTreeMap::new(),
        }
    }
}

impl fmt::Debug for ResponsesConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponsesConfig")
            .field("base_url", &endpoint_for_logs(&self.base_url))
            .field("api_key", &"[REDACTED]")
            .field("timeout", &self.timeout)
            .field(
                "extra_headers",
                &self.extra_headers.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// A [`ModelClient`] for the Responses API. Cheap to clone; clones share one connection pool.
#[derive(Clone)]
pub struct ResponsesClient {
    http: HttpEndpoint,
    timeout: Duration,
    extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    prompt_cache_key: bool,
    reasoning_summary: Option<ReasoningSummary>,
    context_windows: BTreeMap<String, u64>,
    input_modalities: BTreeMap<String, InputModalities>,
    profiles: Arc<ModelProfiles>,
    background: Option<BackgroundWindow>,
    batch: Option<BatchOptions>,
    mixing: Option<mixed::Mixing>,
    polling: Polling,
    chaining: bool,
}

impl fmt::Debug for ResponsesClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponsesClient")
            .field("url", &endpoint_for_logs(self.http.url()))
            .field("credentials", &"[provider]")
            .field("timeout", &self.timeout)
            .field(
                "extra_body",
                &self
                    .extra_body
                    .as_ref()
                    .map(|m| m.keys().collect::<Vec<_>>()),
            )
            .field("prompt_cache_key", &self.prompt_cache_key)
            .field("reasoning_summary", &self.reasoning_summary)
            .field("background", &self.background)
            .field("batch", &self.batch)
            .field("chaining", &self.chaining)
            .field("mixing", &self.mixing.as_ref().map(|m| m.options))
            .field("context_windows", &self.context_windows)
            .field("input_modalities", &self.input_modalities)
            .field(
                "profiles",
                &self.profiles.profiles.keys().collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl ResponsesClient {
    /// Build a client. Validates the URL and headers; makes no network call.
    ///
    /// # Errors
    ///
    /// [`ResponsesConfigError`] for the URL, a header, the key or the HTTP client.
    pub fn new(config: ResponsesConfig) -> Result<Self, ResponsesConfigError> {
        let key = config.api_key.expose_secret();
        let key_error = if key.is_empty() {
            None
        } else {
            HeaderValue::from_str(&format!("Bearer {key}")).err()
        };
        let http = HttpEndpoint::new(
            &Settings {
                base_url: &config.base_url,
                path: "/responses",
                endpoint_prefix: ENDPOINT_PREFIX,
                user_agent: concat!("adam-model-responses/", env!("CARGO_PKG_VERSION")),
                timeout: config.timeout,
                extra_headers: &config.extra_headers,
            },
            Arc::new(StaticBearer::new(config.api_key.clone())),
        )?;
        if key_error.is_some() {
            return Err(ResponsesConfigError::InvalidApiKey);
        }
        Ok(Self {
            http,
            timeout: config.timeout,
            extra_body: None,
            prompt_cache_key: false,
            reasoning_summary: None,
            context_windows: BTreeMap::new(),
            input_modalities: BTreeMap::new(),
            profiles: Arc::default(),
            background: None,
            batch: None,
            mixing: None,
            polling: Polling::default(),
            chaining: true,
        })
    }

    /// Say that the model the alias `model` names has a context window of `window` tokens
    /// (`DEFAULT_MODEL_CONTEXT_WINDOW`), when its profile names none (ADR 0088). Nothing is sent.
    #[must_use]
    pub fn with_context_window(mut self, model: impl Into<String>, window: u64) -> Self {
        self.context_windows.insert(model.into(), window);
        self
    }

    /// Give the client the deployment's per-model profiles: what [`ModelClient::profile`] answers
    /// and where the context window comes from. The profile's `reasoningWire` is not used on this
    /// wire.
    #[must_use]
    pub fn with_profiles(mut self, profiles: ModelProfiles) -> Self {
        self.profiles = Arc::new(profiles);
        self
    }

    /// Say what the model the alias `model` can read; text only for any other alias.
    #[must_use]
    pub fn with_input_modalities(
        mut self,
        model: impl Into<String>,
        modalities: InputModalities,
    ) -> Self {
        self.input_modalities.insert(model.into(), modalities);
        self
    }

    /// Members merged into the body of every request, at its top level (they win over what the
    /// client wrote, except the typed reasoning level, which writes `reasoning.effort` over them).
    /// The retention of the prompt cache (`prompt_cache_retention`) is one such member.
    ///
    /// # Errors
    ///
    /// [`ResponsesConfigError::ReservedBodyKey`] for a member the client owns: `model`, `input`,
    /// `instructions`, `tools`, `tool_choice`, `stream`, `store`, `include` and
    /// `previous_response_id`.
    pub fn with_extra_body(
        mut self,
        extra: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Self, ResponsesConfigError> {
        if let Some(key) = wire::RESERVED_BODY_KEYS
            .iter()
            .find(|key| extra.contains_key(**key))
        {
            return Err(ResponsesConfigError::ReservedBodyKey((*key).to_owned()));
        }
        self.extra_body = Some(extra).filter(|extra| !extra.is_empty());
        Ok(self)
    }

    /// Send [`ModelRequest::prompt_cache_key`] as the body's `prompt_cache_key`. **Off by default**
    /// (ADR 0097 slice W7 decides the default from a measurement).
    #[must_use]
    pub fn with_prompt_cache_key(mut self, on: bool) -> Self {
        self.prompt_cache_key = on;
        self
    }

    /// Ask for a summary of the reasoning (`reasoning.summary`): what a person reads of it, as
    /// [`ModelDelta::Reasoning`] and [`ModelResponse::reasoning`]. Off by default.
    #[must_use]
    pub fn with_reasoning_summary(mut self, summary: Option<ReasoningSummary>) -> Self {
        self.reasoning_summary = summary;
        self
    }

    /// Whether a conversation is chained at the provider (**on by default**): the response is kept
    /// (`store: true`) and each request sends only what came after the last turn the provider holds,
    /// with that turn's `previous_response_id`, while the history still matches it. Off, every
    /// request is `store: false` and carries the whole history, which is what a provider under
    /// zero data retention needs. Background and batch calls are never chained.
    #[must_use]
    pub fn with_chaining(mut self, on: bool) -> Self {
        self.chaining = on;
        self
    }

    /// Ask `credentials` for the headers of every call instead of sending the key (ADR 0058).
    #[must_use]
    pub fn with_credentials(mut self, credentials: DynCredentials) -> Self {
        self.http = self.http.with_credentials(credentials);
        self
    }

    /// Trust `roots` for the model endpoint, beside the default roots (`MODEL_CA_FILE`).
    ///
    /// # Errors
    ///
    /// [`ResponsesConfigError::InvalidCaFile`] when the TLS backend refuses them.
    pub fn with_extra_roots(mut self, roots: &ExtraRoots) -> Result<Self, ResponsesConfigError> {
        self.http = self.http.with_extra_roots(roots)?;
        Ok(self)
    }

    fn options(&self) -> wire::RequestOptions<'_> {
        self.options_with(None)
    }

    fn options_with(&self, background: Option<BackgroundWindow>) -> wire::RequestOptions<'_> {
        wire::RequestOptions {
            background,
            extra_body: self.extra_body.as_ref(),
            prompt_cache_key: self.prompt_cache_key,
            endpoint: self.http.endpoint(),
            reasoning_summary: self.reasoning_summary,
        }
    }

    /// `response` as this client reports it, for a call that is not chained to: stamped, and with
    /// no link to the provider's copy.
    fn stamped(&self, response: ModelResponse, model: &str) -> ModelResponse {
        let mut response = self.stamp(response, model);
        wire::unlink(&mut response);
        response
    }

    /// `response` as this client reports it, for a call that may be chained to: stamped, and linked
    /// to the provider's copy through the fingerprint of the history its request carried.
    fn linked(&self, response: ModelResponse, model: &str, prefix: wire::Prefix) -> ModelResponse {
        let mut response = self.stamp(response, model);
        wire::link(&mut response, prefix);
        response
    }

    /// The items are stamped with the model alias, the wire and the endpoint that produced them (a
    /// parse does not know them).
    fn stamp(&self, mut response: ModelResponse, model: &str) -> ModelResponse {
        if let Message::Assistant {
            provider: Some(provider),
            ..
        } = &mut response.message
        {
            model.clone_into(&mut provider.model);
            provider.wire = Wire::Responses;
            self.http.endpoint().clone_into(&mut provider.endpoint);
        }
        response
    }

    /// An interactive call. Chained when the client chains and the history still matches a turn the
    /// provider holds; if the provider says it does not know that response (expired, deleted), the
    /// whole history is sent once, as a new chain. The fingerprint to link the answer with comes
    /// back, unless the client does not chain.
    async fn send_interactive(
        &self,
        req: &ModelRequest,
        streaming: bool,
    ) -> Result<(reqwest::Response, Option<wire::Prefix>), ModelError> {
        if !self.chaining {
            let body = wire::build_request(req, streaming, self.options())?;
            return Ok((self.send(body, streaming, req).await?, None));
        }
        let wire::Built {
            body,
            chained,
            prefix,
        } = wire::build(req, streaming, self.options(), wire::State::Chain)?;
        match self.send(body, streaming, req).await {
            Err(ModelError::NotFound { message }) if chained => {
                tracing::info!(
                    reason = %message,
                    "the provider does not know the previous response; sending the whole history once"
                );
                let full = wire::build(req, streaming, self.options(), wire::State::Full)?;
                let response = self.send(full.body, streaming, req).await?;
                Ok((response, Some(full.prefix)))
            }
            other => Ok((other?, Some(prefix))),
        }
    }

    async fn send(
        &self,
        body: Vec<u8>,
        streaming: bool,
        req: &ModelRequest,
    ) -> Result<reqwest::Response, ModelError> {
        self.http
            .post(Post {
                body: &body,
                streaming,
                model: &req.model,
                run: req.run.as_deref(),
                prompt_statement: req.prompt_statement.as_ref(),
                headers: &req.headers,
            })
            .await
    }
}

impl adam_model_http::SseDecoder for wire::Assembler {
    fn push(&mut self, data: &str) -> Result<Vec<ModelDelta>, ModelError> {
        wire::Assembler::push(self, data)
    }

    fn push_last(&mut self, data: &str) -> Result<Vec<ModelDelta>, ModelError> {
        wire::Assembler::push_last(self, data)
    }

    fn remaining(&mut self) -> Vec<ModelDelta> {
        wire::Assembler::remaining(self)
    }

    fn finish(self) -> Result<ModelResponse, ModelError> {
        wire::Assembler::finish(self)
    }
}

/// The refusal of a call whose urgency this client does not serve.
fn unserved(req: &ModelRequest) -> ModelError {
    ModelError::unsupported(format!(
        "the Responses client does not serve a {} call (model {})",
        req.urgency, req.model
    ))
}

#[async_trait]
impl ModelClient for ResponsesClient {
    fn wire(&self) -> adam_model::Wire {
        adam_model::Wire::Responses
    }

    fn endpoint(&self) -> Option<&str> {
        Some(self.http.endpoint())
    }

    fn provider(&self) -> Option<&str> {
        Some(PROVIDER)
    }

    fn context_window(&self, model: &str) -> Option<u64> {
        adam_model::resolve_context_window(
            self.profiles.profile(model),
            self.context_windows.get(model).copied(),
        )
    }

    fn input_modalities(&self, model: &str) -> InputModalities {
        self.input_modalities
            .get(model)
            .cloned()
            .unwrap_or_default()
    }

    fn profile(&self, model: &str) -> Option<&ModelProfile> {
        self.profiles.profile(model)
    }

    /// The stream; and, only after [`ResponsesClient::with_background_window`], background mode
    /// (a [`Deferred`](Urgency::Deferred) call) with that window, on the Responses wire, keeping data at the provider for a time it does
    /// not state ([`adam_model::Retention::Temporary`]), once [`ResponsesClient::with_background_window`] turned it on.
    fn serves(&self, model: &str) -> Serves {
        let _ = model;
        self.serves_for()
    }

    /// The jobs of background mode, once [`ResponsesClient::with_background_window`] turned it on.
    fn jobs(&self) -> Option<&dyn adam_model::ModelJobs> {
        (self.background.is_some() || self.batch.is_some())
            .then_some(self as &dyn adam_model::ModelJobs)
    }

    #[tracing::instrument(name = "model.complete", skip_all, fields(model = %req.model, wire = "responses", url = %self.http.url()))]
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        match req.urgency {
            Urgency::Interactive => {}
            Urgency::Deferred => return self.complete_background(req).await,
            Urgency::Bulk => return Err(unserved(&req)),
        }
        let (response, prefix) = self.send_interactive(&req, false).await?;
        let bytes = read_body(response).await?;
        let parsed = wire::parse_completion(&bytes).map(|r| match prefix {
            Some(prefix) => self.linked(r, &req.model, prefix),
            None => self.stamped(r, &req.model),
        });
        match &parsed {
            Ok(r) => tracing::debug!(
                finish = ?r.finish,
                input_tokens = r.usage.input_tokens,
                output_tokens = r.usage.output_tokens,
                "model call finished"
            ),
            Err(e) => tracing::warn!(error = %e, "model call failed"),
        }
        parsed
    }

    #[tracing::instrument(name = "model.stream", skip_all, fields(model = %req.model, wire = "responses", url = %self.http.url()))]
    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        match req.urgency {
            Urgency::Interactive => {}
            Urgency::Deferred => return self.stream_background(req).await,
            Urgency::Bulk => return Err(unserved(&req)),
        }
        let (response, mut prefix) = self.send_interactive(&req, true).await?;
        let this = self.clone();
        let model = req.model.clone();
        Ok(adam_model_http::sse::deltas(
            response.bytes_stream(),
            self.timeout,
            wire::Assembler::default(),
        )
        .map(move |item| {
            item.map(|delta| match delta {
                ModelDelta::Finished(response) => ModelDelta::Finished(match prefix.take() {
                    Some(prefix) => this.linked(response, &model, prefix),
                    None => this.stamped(response, &model),
                }),
                other => other,
            })
        })
        .boxed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(base_url: &str) -> ResponsesConfig {
        ResponsesConfig::new(base_url, SecretString::from("sk-super-secret"))
    }

    #[test]
    fn debug_never_shows_secrets_or_the_address() {
        let mut cfg = config("https://user:pw@gw.internal:8443/tenant-4711/v1?key=k-123");
        cfg.extra_headers
            .insert("x-tenant".into(), "hdr-secret".into());
        let shown = format!("{cfg:?}");
        for hidden in [
            "sk-super-secret",
            "hdr-secret",
            "tenant-4711",
            "k-123",
            "pw",
        ] {
            assert!(!shown.contains(hidden), "{hidden} leaked: {shown}");
        }
        let client = ResponsesClient::new(cfg).unwrap();
        let shown = format!("{client:?}");
        for hidden in [
            "sk-super-secret",
            "hdr-secret",
            "tenant-4711",
            "k-123",
            "pw",
        ] {
            assert!(!shown.contains(hidden), "{hidden} leaked: {shown}");
        }
    }

    #[test]
    fn the_url_ends_in_responses_and_the_endpoint_is_not_chats() {
        let client = ResponsesClient::new(config("https://x.example/v1/")).unwrap();
        assert_eq!(client.http.url(), "https://x.example/v1/responses");
        assert!(client.http.endpoint().starts_with("responses:"));
        let chat = adam_model_http::endpoint_id("openai", "https://x.example/v1");
        assert_ne!(client.http.endpoint(), chat, "one URL, two bindings");
        assert_eq!(client.provider(), Some("openai"));
    }

    #[test]
    fn a_reserved_member_of_the_extra_body_is_refused() {
        for key in wire::RESERVED_BODY_KEYS {
            let mut extra = serde_json::Map::new();
            extra.insert(key.to_owned(), serde_json::json!(1));
            let client = ResponsesClient::new(config("https://x.example/v1")).unwrap();
            assert!(
                matches!(
                    client.with_extra_body(extra),
                    Err(ResponsesConfigError::ReservedBodyKey(ref k)) if k == key
                ),
                "{key}"
            );
        }
    }

    #[test]
    fn bad_headers_and_keys_are_rejected() {
        let mut cfg = config("https://x.example/v1");
        cfg.extra_headers.insert("Authorization".into(), "x".into());
        assert!(matches!(
            ResponsesClient::new(cfg),
            Err(ResponsesConfigError::CredentialHeader(_))
        ));
        let cfg = ResponsesConfig::new("https://x.example/v1", SecretString::from("a\nb"));
        assert!(matches!(
            ResponsesClient::new(cfg),
            Err(ResponsesConfigError::InvalidApiKey)
        ));
        assert!(matches!(
            ResponsesClient::new(config("not a url")),
            Err(ResponsesConfigError::InvalidBaseUrl { .. })
        ));
    }
}
