//! A [`ModelClient`] for the Anthropic Messages API
//! ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md),
//! slice W5).
//!
//! [`AnthropicClient`] speaks `POST {base_url}{path}` (by default `{base_url}/messages`, so a base URL
//! of `https://api.anthropic.com/v1` is `/v1/messages`) against Anthropic or a gateway that mirrors
//! it. Agents never see this crate's types; they hold an [`adam_model::DynModel`].
//!
//! ```no_run
//! use std::sync::Arc;
//! use adam_model::DynModel;
//! use adam_model_anthropic::{AnthropicClient, AnthropicConfig};
//! use secrecy::SecretString;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! // A gateway that serves Messages under a prefix: the base URL says it.
//! let model: DynModel = Arc::new(AnthropicClient::new(AnthropicConfig::new(
//!     "https://gateway.example.com/anthropic/v1",
//!     SecretString::from("key"),
//! ))?);
//! # Ok(()) }
//! ```
//!
//! # Behaviour worth knowing
//!
//! * **Stateless.** Every request carries the whole history; the API keeps nothing. The journal is
//!   the state (rule 5).
//! * **Blocks go back to their own binding.** The `content` blocks of a turn (`thinking` **with its
//!   `signature`**, `redacted_thinking`, `text`, `tool_use`, the tool search blocks) are kept value
//!   for value, in order, in [`ProviderTurn::items`](adam_model::ProviderTurn). A request to the same
//!   model alias, wire and endpoint sends them as they were, which is what the API requires of a
//!   turn that used tools with thinking on; any other binding renders the neutral fields, so a
//!   switch loses the thinking and nothing else.
//! * **The cache order is tools, system, messages**, and the breakpoints are written in that order:
//!   on the last tool the run started with, on the system prompt and on the last block of the
//!   history ([`AnthropicClient::with_prompt_cache`]).
//! * **`tool_choice` is `auto`** for `Auto` and for `Allowed`: a changed `tool_choice` invalidates the
//!   messages cache, so the tier and the modes never send the allowed subset; the call-time refusal
//!   of the loop enforces them (ADR 0097, the owner's answer of 2026-11-29).
//! * **A tool added after the run's first call** is sent with `defer_loading: true` when the client
//!   has [`with_tool_search`](AnthropicClient::with_tool_search), which keeps the cache (a deferred
//!   tool is not in the prefix); without it the tool is appended to the array and the cache after
//!   the tools is lost once.
//! * **Message Batches** (opt-in, [`AnthropicClient::with_message_batches`]): a `Bulk` call is one request in one batch, a
//!   [`ModelJobs`](adam_model::ModelJobs); see the crate README.
//! * **Errors** are those of the shared HTTP layer (`adam-model-http`); an `error` event is classed
//!   from its `type`. No retries are made here.

#![warn(missing_docs)]

mod batch;
mod wire;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use adam_model::{
    DynCredentials, InputModalities, Message, ModelClient, ModelDelta, ModelError, ModelProfile,
    ModelProfiles, ModelRequest, ModelResponse, StaticBearer, StaticKeyHeader, Wire,
};
pub use adam_model_http::{ExtraRoots, MAX_CA_FILE_BYTES, endpoint_for_logs};
use adam_model_http::{HttpConfigError, HttpEndpoint, Post, Settings, read_body};
use async_trait::async_trait;
use futures::stream::{BoxStream, StreamExt};
use reqwest::header::HeaderValue;
use secrecy::{ExposeSecret, SecretString};

/// The prefix of the id of a Messages endpoint: one of its own, so the same URL on another wire is
/// another binding.
const ENDPOINT_PREFIX: &str = "anthropic";

/// What [`AnthropicClient`] says its provider is ([`ModelClient::provider`]).
pub const PROVIDER: &str = "anthropic";

/// The `anthropic-version` sent unless the configuration says another. The API preserves the
/// parameters of a version it has published (*verified 2026-11-29*, API versions page), and this is
/// the version every gateway accepts; `2026-10-21` removes `temperature` and `top_p`.
pub const DEFAULT_VERSION: &str = "2023-06-01";

/// The `max_tokens` sent when a request names none: the API requires one.
pub const DEFAULT_MAX_TOKENS: u32 = 16_384;

/// The configuration could not be turned into a client: the shared [`HttpConfigError`] of the wires.
pub type AnthropicConfigError = HttpConfigError;

/// How the key is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthStyle {
    /// `x-api-key: <key>`: Anthropic's own header (*verified 2026-11-29*).
    #[default]
    ApiKey,
    /// `Authorization: Bearer <key>`: a gateway that takes a bearer token in front of Messages.
    Bearer,
}

/// Whether and how the reasoning is shown: `thinking.display` (*verified 2026-11-29*, thinking page).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThinkingDisplay {
    /// A summary of the reasoning comes back as the block's text.
    Summarized,
    /// The block's text is empty; only its signature comes back, so the text streams sooner.
    Omitted,
}

impl ThinkingDisplay {
    /// The word on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Summarized => "summarized",
            Self::Omitted => "omitted",
        }
    }
}

/// The `thinking` member a client always sends (the typed reasoning level of a request may replace
/// it, see the crate README). What a model accepts differs: the newest ones take only `adaptive`
/// (*verified 2026-11-29*, thinking page), the older ones `enabled` with a budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thinking {
    /// `{"type": "adaptive"}`, with `display` when given.
    Adaptive(Option<ThinkingDisplay>),
    /// `{"type": "enabled", "budget_tokens": n}`: the budget must be below `max_tokens`.
    Enabled {
        /// The thinking budget.
        budget_tokens: u32,
    },
    /// `{"type": "disabled"}`.
    Disabled,
}

/// How long a cache entry lives (`cache_control.ttl`, *verified 2026-11-29*, prompt caching page).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheTtl {
    /// `{"type": "ephemeral"}`: five minutes.
    FiveMinutes,
    /// `{"type": "ephemeral", "ttl": "1h"}`.
    OneHour,
}

/// Which server-side tool search the client sends so that a tool added later can be deferred
/// (`tool_search_tool_*_20251119`, *verified 2026-11-29*, tool search page).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSearch {
    /// `tool_search_tool_regex_20251119`: the model writes a regular expression.
    Regex,
    /// `tool_search_tool_bm25_20251119`: the model writes a natural-language query.
    Bm25,
}

/// Configuration of an [`AnthropicClient`].
#[derive(Clone)]
pub struct AnthropicConfig {
    /// Base URL of the API including the version prefix, e.g. `https://api.anthropic.com/v1`, or a
    /// gateway's prefix (`https://gw.example.com/anthropic/v1`). [`path`](Self::path) is appended.
    pub base_url: String,
    /// What is appended to the base URL: `/messages` by default.
    pub path: String,
    /// The key. Empty means "send no key header".
    pub api_key: SecretString,
    /// Which header carries the key.
    pub auth: AuthStyle,
    /// The `anthropic-version` header.
    pub version: String,
    /// Request timeout: a whole `complete` call; for `stream` the wait for the headers and then the
    /// silence between events.
    pub timeout: Duration,
    /// Extra headers sent with every request (gateway routing, tenant ids, `anthropic-beta`...).
    /// None may carry a credential.
    pub extra_headers: BTreeMap<String, String>,
}

impl AnthropicConfig {
    /// A config with the `/messages` path, [`DEFAULT_VERSION`], the key in `x-api-key`, a 120 second
    /// timeout and no extra headers.
    pub fn new(base_url: impl Into<String>, api_key: SecretString) -> Self {
        Self {
            base_url: base_url.into(),
            path: "/messages".to_owned(),
            api_key,
            auth: AuthStyle::ApiKey,
            version: DEFAULT_VERSION.to_owned(),
            timeout: Duration::from_secs(120),
            extra_headers: BTreeMap::new(),
        }
    }
}

impl fmt::Debug for AnthropicConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicConfig")
            .field("base_url", &endpoint_for_logs(&self.base_url))
            .field("path", &"[hidden]")
            .field("api_key", &"[REDACTED]")
            .field("auth", &self.auth)
            .field("version", &self.version)
            .field("timeout", &self.timeout)
            .field(
                "extra_headers",
                &self.extra_headers.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// A [`ModelClient`] for the Messages API. Cheap to clone; clones share one connection pool.
#[derive(Clone)]
pub struct AnthropicClient {
    http: HttpEndpoint,
    timeout: Duration,
    extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    thinking: Option<Thinking>,
    cache: Option<CacheTtl>,
    tool_search: Option<ToolSearch>,
    default_max_tokens: u32,
    batches: bool,
    context_windows: BTreeMap<String, u64>,
    input_modalities: BTreeMap<String, InputModalities>,
    profiles: Arc<ModelProfiles>,
}

impl fmt::Debug for AnthropicClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicClient")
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
            .field("thinking", &self.thinking)
            .field("cache", &self.cache)
            .field("tool_search", &self.tool_search)
            .field("default_max_tokens", &self.default_max_tokens)
            .field("batches", &self.batches)
            .field("context_windows", &self.context_windows)
            .field("input_modalities", &self.input_modalities)
            .field(
                "profiles",
                &self.profiles.profiles.keys().collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl AnthropicClient {
    /// Build a client. Validates the URL and headers; makes no network call.
    ///
    /// # Errors
    ///
    /// [`AnthropicConfigError`] for the URL, a header, the key or the HTTP client.
    pub fn new(config: AnthropicConfig) -> Result<Self, AnthropicConfigError> {
        let key = config.api_key.expose_secret();
        let key_error = if key.is_empty() {
            None
        } else {
            HeaderValue::from_str(key).err()
        };
        // `anthropic-version` is not a credential: it rides with the other default headers, so a
        // credential provider of any kind (a signer, a renewing token) leaves it alone.
        let mut headers = config.extra_headers.clone();
        if !headers
            .keys()
            .any(|name| name.eq_ignore_ascii_case("anthropic-version"))
        {
            headers.insert("anthropic-version".to_owned(), config.version.clone());
        }
        let path = format!("/{}", config.path.trim().trim_start_matches('/'));
        let credentials: DynCredentials = match config.auth {
            AuthStyle::ApiKey => {
                Arc::new(StaticKeyHeader::new("x-api-key", config.api_key.clone()))
            }
            AuthStyle::Bearer => Arc::new(StaticBearer::new(config.api_key.clone())),
        };
        let http = HttpEndpoint::new(
            &Settings {
                base_url: &config.base_url,
                path: &path,
                endpoint_prefix: ENDPOINT_PREFIX,
                user_agent: concat!("adam-model-anthropic/", env!("CARGO_PKG_VERSION")),
                timeout: config.timeout,
                extra_headers: &headers,
            },
            credentials,
        )?;
        if key_error.is_some() {
            return Err(AnthropicConfigError::InvalidApiKey);
        }
        Ok(Self {
            http,
            timeout: config.timeout,
            extra_body: None,
            thinking: None,
            cache: Some(CacheTtl::FiveMinutes),
            tool_search: None,
            default_max_tokens: DEFAULT_MAX_TOKENS,
            batches: false,
            context_windows: BTreeMap::new(),
            input_modalities: BTreeMap::new(),
            profiles: Arc::default(),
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
    /// and where the context window comes from. A profile whose `reasoningWire` is
    /// `thinking_budget` also decides the `thinking` member of a request that has a level; the
    /// other two reasoning wires are chat-completions settings and are ignored here.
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
    /// client wrote, except the typed reasoning members: `thinking` and `output_config.effort`).
    ///
    /// # Errors
    ///
    /// [`AnthropicConfigError::ReservedBodyKey`] for a member the client owns: `model`, `max_tokens`,
    /// `system`, `messages`, `tools`, `tool_choice` and `stream`.
    pub fn with_extra_body(
        mut self,
        extra: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Self, AnthropicConfigError> {
        if let Some(key) = wire::RESERVED_BODY_KEYS
            .iter()
            .find(|key| extra.contains_key(**key))
        {
            return Err(AnthropicConfigError::ReservedBodyKey((*key).to_owned()));
        }
        self.extra_body = Some(extra).filter(|extra| !extra.is_empty());
        Ok(self)
    }

    /// Always send this `thinking` member (a request's typed reasoning level may replace it).
    /// Absent by default: the model's own default applies.
    #[must_use]
    pub fn with_thinking(mut self, thinking: Option<Thinking>) -> Self {
        self.thinking = thinking;
        self
    }

    /// Write `cache_control` breakpoints on the last tool the run started with, on the system prompt
    /// and on the last block of the history, with this lifetime; `None` writes none and the API
    /// caches nothing. Five minutes by default.
    #[must_use]
    pub fn with_prompt_cache(mut self, ttl: Option<CacheTtl>) -> Self {
        self.cache = ttl;
        self
    }

    /// Send a tool search tool with the tools, and mark every tool the run was given after its first
    /// call (`Message::ToolsAdded`) `defer_loading: true`: such a tool is not in the cached prefix, so
    /// adding it keeps the cache. **Off by default**: the search tool is part of the tools of every
    /// request, so it is a choice made for a model that supports it (*verified 2026-11-29*, the
    /// models of the tool search page).
    #[must_use]
    pub fn with_tool_search(mut self, search: Option<ToolSearch>) -> Self {
        self.tool_search = search;
        self
    }

    /// The `max_tokens` of a request that names no output cap (the API requires one):
    /// [`DEFAULT_MAX_TOKENS`] unless set. At least 1.
    #[must_use]
    pub fn with_default_max_tokens(mut self, max_tokens: u32) -> Self {
        self.default_max_tokens = max_tokens.max(1);
        self
    }

    /// Serve [`Urgency::Bulk`](adam_model::Urgency::Bulk) with the Message Batches API: one request per batch, submitted,
    /// polled and cancelled as [`ModelJobs`](adam_model::ModelJobs) (ADR 0098, slice D5). **Off by
    /// default**: a batch keeps the request and its answer at Anthropic for up to 29 days
    /// ([`Retention::Days`](adam_model::Retention::Days)), so it is a choice made for a deployment.
    #[must_use]
    pub fn with_message_batches(mut self) -> Self {
        self.batches = true;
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
    /// [`AnthropicConfigError::InvalidCaFile`] when the TLS backend refuses them.
    pub fn with_extra_roots(mut self, roots: &ExtraRoots) -> Result<Self, AnthropicConfigError> {
        self.http = self.http.with_extra_roots(roots)?;
        Ok(self)
    }

    fn options<'a>(&'a self, req: &ModelRequest) -> wire::RequestOptions<'a> {
        wire::RequestOptions {
            extra_body: self.extra_body.as_ref(),
            endpoint: self.http.endpoint(),
            default_max_tokens: self.default_max_tokens,
            cache: self.cache,
            thinking: self.thinking,
            tool_search: self.tool_search,
            profile: self.profiles.profile(&req.model),
        }
    }

    /// `response` as this client reports it: the items are stamped with the model alias, the wire
    /// and the endpoint that produced them (a parse does not know them).
    fn stamped(&self, mut response: ModelResponse, model: &str) -> ModelResponse {
        if let Message::Assistant {
            provider: Some(provider),
            ..
        } = &mut response.message
        {
            model.clone_into(&mut provider.model);
            provider.wire = Wire::Anthropic;
            self.http.endpoint().clone_into(&mut provider.endpoint);
        }
        response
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
                thread_token: req.thread_token.as_ref(),
                headers: &req.headers,
            })
            .await
            .map_err(wire::refine_http_error)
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

#[async_trait]
impl ModelClient for AnthropicClient {
    fn wire(&self) -> adam_model::Wire {
        adam_model::Wire::Anthropic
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

    /// The stream; and, only after [`AnthropicClient::with_message_batches`], the Message Batches
    /// API for a [`Bulk`](adam_model::Urgency::Bulk) call, on the Messages wire, within 24 hours,
    /// keeping the request and its answer at the provider for 29 days.
    fn serves(&self, model: &str) -> adam_model::Serves {
        let _ = model;
        self.serves_for()
    }

    /// The jobs of the Message Batches API, once [`AnthropicClient::with_message_batches`] turned it on.
    fn jobs(&self) -> Option<&dyn adam_model::ModelJobs> {
        self.batches.then_some(self as &dyn adam_model::ModelJobs)
    }

    #[tracing::instrument(name = "model.complete", skip_all, fields(model = %req.model, wire = "anthropic", url = %self.http.url()))]
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        let body = wire::build_request(&req, false, self.options(&req))?;
        let response = self.send(body, false, &req).await?;
        let bytes = read_body(response).await?;
        let parsed = wire::parse_completion(&bytes).map(|r| self.stamped(r, &req.model));
        match &parsed {
            Ok(r) => tracing::debug!(
                finish = ?r.finish,
                input_tokens = r.usage.input_tokens,
                output_tokens = r.usage.output_tokens,
                cached_input_tokens = r.usage.cached_input_tokens,
                "model call finished"
            ),
            Err(e) => tracing::warn!(error = %e, "model call failed"),
        }
        parsed
    }

    #[tracing::instrument(name = "model.stream", skip_all, fields(model = %req.model, wire = "anthropic", url = %self.http.url()))]
    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        let body = wire::build_request(&req, true, self.options(&req))?;
        let response = self.send(body, true, &req).await?;
        let this = self.clone();
        let model = req.model.clone();
        Ok(adam_model_http::sse::deltas(
            response.bytes_stream(),
            self.timeout,
            wire::Assembler::default(),
        )
        .map(move |item| {
            item.map(|delta| match delta {
                ModelDelta::Finished(response) => {
                    ModelDelta::Finished(this.stamped(response, &model))
                }
                other => other,
            })
        })
        .boxed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(base_url: &str) -> AnthropicConfig {
        AnthropicConfig::new(base_url, SecretString::from("sk-super-secret"))
    }

    #[test]
    fn debug_never_shows_secrets_or_the_address() {
        let mut cfg = config("https://user:pw@gw.internal:8443/tenant-4711/v1?key=k-123");
        cfg.path = "/tenant-4711/messages".into();
        cfg.extra_headers
            .insert("x-tenant".into(), "hdr-secret".into());
        let shown = format!("{cfg:?}");
        let hidden = [
            "sk-super-secret",
            "hdr-secret",
            "tenant-4711",
            "k-123",
            "pw",
        ];
        for hidden in hidden {
            assert!(!shown.contains(hidden), "{hidden} leaked: {shown}");
        }
        let client = AnthropicClient::new(cfg).unwrap();
        let shown = format!("{client:?}");
        for hidden in hidden {
            assert!(!shown.contains(hidden), "{hidden} leaked: {shown}");
        }
    }

    #[test]
    fn the_url_is_the_base_and_the_path_and_the_endpoint_is_its_own() {
        let client = AnthropicClient::new(config("https://x.example/v1/")).unwrap();
        assert_eq!(client.http.url(), "https://x.example/v1/messages");
        assert!(client.http.endpoint().starts_with("anthropic:"));
        let chat = adam_model_http::endpoint_id("openai", "https://x.example/v1");
        assert_ne!(client.http.endpoint(), chat, "one URL, two bindings");
        assert_eq!(client.provider(), Some("anthropic"));

        // A gateway's prefix is a setting: the path is configurable, with or without its slash.
        for path in ["/v1/messages", "v1/messages"] {
            let mut cfg = config("https://gw.example/anthropic");
            cfg.path = path.into();
            let client = AnthropicClient::new(cfg).unwrap();
            assert_eq!(
                client.http.url(),
                "https://gw.example/anthropic/v1/messages"
            );
        }
    }

    #[test]
    fn a_reserved_member_of_the_extra_body_is_refused() {
        for key in wire::RESERVED_BODY_KEYS {
            let mut extra = serde_json::Map::new();
            extra.insert(key.to_owned(), serde_json::json!(1));
            let client = AnthropicClient::new(config("https://x.example/v1")).unwrap();
            assert!(
                matches!(
                    client.with_extra_body(extra),
                    Err(AnthropicConfigError::ReservedBodyKey(ref k)) if k == key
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
            AnthropicClient::new(cfg),
            Err(AnthropicConfigError::CredentialHeader(_))
        ));
        let cfg = AnthropicConfig::new("https://x.example/v1", SecretString::from("a\nb"));
        assert!(matches!(
            AnthropicClient::new(cfg),
            Err(AnthropicConfigError::InvalidApiKey)
        ));
        assert!(matches!(
            AnthropicClient::new(config("not a url")),
            Err(AnthropicConfigError::InvalidBaseUrl { .. })
        ));
    }
}
