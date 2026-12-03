//! An OpenAI-compatible [`ModelClient`].
//!
//! [`OpenAiCompatible`] speaks the chat-completions protocol
//! (`POST {base_url}/chat/completions`) and so works against OpenAI itself and
//! against any gateway or server that mirrors it: EAIG / Agent Router, AISIX,
//! LiteLLM, vLLM, Ollama, and so on. Agents never see this crate's types; they
//! hold an [`adam_model::DynModel`].
//!
//! ```no_run
//! use std::sync::Arc;
//! use std::time::Duration;
//! use adam_model::DynModel;
//! use adam_model_openai::{OpenAiCompatible, OpenAiConfig};
//! use secrecy::SecretString;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let model: DynModel = Arc::new(OpenAiCompatible::new(OpenAiConfig {
//!     base_url: "https://gateway.example.com/v1".into(),
//!     api_key: SecretString::from("sk-..."),
//!     timeout: Duration::from_secs(120),
//!     extra_headers: Default::default(),
//! })?);
//! # Ok(()) }
//! ```
//!
//! # Behaviour worth knowing
//!
//! * **No retries.** Failures are mapped onto [`adam_model::ModelError`] and
//!   returned; the runtime decides whether to retry
//!   ([`Classify::is_retryable`](adam_error::Classify::is_retryable)).
//!   `Retry-After` (seconds or HTTP-date) is surfaced in
//!   [`ModelError::RateLimited`].
//! * **Timeouts.** [`OpenAiConfig::timeout`] bounds a whole `complete` call.
//!   For `stream` it bounds the wait for the response headers and then the
//!   silence between chunks, so a long generation is never cut off while
//!   tokens keep arriving. Expiry is [`Transient`](adam_model::ModelError::Transient). A
//!   connection that cannot be made (refused, no route) is
//!   [`Unreachable`](adam_model::ModelError::Unreachable), class `Transient`; a connection that
//!   times out is a timeout, and a TLS handshake that fails is `Transient`.
//! * **Refusals** ([ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md)
//!   decision 3). For an answer of status 400 or above the client builds a
//!   [`Refusal`](adam_model::Refusal) (the status, the slug of an `application/problem+json`
//!   body's `type`, the `Retry-After`) and asks the provider whether it parks
//!   ([`ModelCredentials::parks`](adam_model::ModelCredentials::parks)). The slug `model_locked`
//!   on a status other than `402` is [`ModelLocked`](adam_model::ModelError::ModelLocked) for every
//!   provider. A park is [`Refused`](adam_model::ModelError::Refused), which holds no body and no
//!   header, and a `402` the provider parks is `over_limit` whatever the gateway named it: the
//!   person's usage limit is reached. No park is the error the status always gave. An error object
//!   inside a stream is the model's and never parks.
//! * **Response size caps.** A body over 16 MiB, an SSE line over 1 MiB, one
//!   event's `data:` over 4 MiB, or a stream over 64 MiB is a
//!   [`Protocol`](adam_model::ModelError::Protocol) error (class `Corrupt`),
//!   checked before the buffer grows past the cap; the stream is then dropped.
//!   The caps are constants, not settings.
//! * **Secrets.** The API key lives in a [`SecretString`]; it is sent as a
//!   sensitive `Authorization: Bearer` header and never appears in `Debug`
//!   output, error messages or logs. Extra header *values* are hidden from
//!   `Debug` too. An empty key sends no `Authorization` header (local servers).
//! * **Credentials per call** ([ADR 0058](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0058-the-models-credentials-come-from-a-provider-asked-for-each-call.md)).
//!   The key is the default [`ModelCredentials`](adam_model::ModelCredentials) provider;
//!   [`OpenAiCompatible::with_credentials`] gives another, asked for the headers of every call and told
//!   about a `401`, after which the call is sent once more if the provider asks.
//! * **Tool calls** arrive in streamed deltas keyed by index and are assembled
//!   before parsing; malformed argument JSON is a
//!   [`Protocol`](adam_model::ModelError::Protocol) error, empty arguments are
//!   `{}`. A `stop` finish that carries tool calls is reported as
//!   [`ToolCalls`](adam_model::FinishReason::ToolCalls).
//! * **`is_error` on tool messages** has no counterpart in the chat-completions
//!   format and is not sent; tools should describe failures in their content.
//! * **`max_output_tokens`** is sent as `max_tokens` by default, which every
//!   server accepts. OpenAI's newer reasoning models want
//!   `max_completion_tokens`; use [`OpenAiCompatible::with_max_tokens_field`].
//! * **`metadata`** is sent as the request's `metadata` object only when
//!   non-empty.
//! * **Reasoning** (*sources and dates in the crate README*): `delta.reasoning_content` (DeepSeek, GLM,
//!   LiteLLM) and `delta.reasoning` (OpenRouter, Ollama, current vLLM) of a stream arrive as
//!   [`ModelDelta::Reasoning`], and `message.reasoning_content` / `message.reasoning` of a
//!   completion as [`ModelResponse::reasoning`]; a value that is not a string is not reasoning
//!   text (it is kept raw in the carrier, [`Message::Assistant`]'s `provider`, and sent back only
//!   when the client echoes reasoning). It is
//!   never the answer's text and, unless [`with_echo_reasoning`](OpenAiCompatible::with_echo_reasoning)
//!   is set, never in the history and never sent back.
//! * **[`with_prompt_cache_key`](OpenAiCompatible::with_prompt_cache_key)** (off by default) sends
//!   a request's `prompt_cache_key`; a member of the extra body of the same name wins.
//! * **[`with_extra_body`](OpenAiCompatible::with_extra_body)** merges a JSON object into every
//!   request, for a flag that makes a model emit reasoning.
//! * **[`with_profiles`](OpenAiCompatible::with_profiles)** gives the client the deployment's
//!   per-model profiles (`MODEL_ALIASES_FILE`, ADR 0063 and ADR 0064): a request's
//!   `reasoning_effort` goes out through the profile's `reasoningWire`, after the extra body, which
//!   it wins over where the two would duplicate a member; a profile's `contextWindow` is the
//!   window [`ModelClient::context_window`] answers for its alias, over
//!   [`with_context_window`](OpenAiCompatible::with_context_window) (ADR 0088).

#![warn(missing_docs)]

mod batch;
mod sse;
mod tier;
mod wire;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use adam_model::{
    DynCredentials, InputModalities, Message, ModelClient, ModelDelta, ModelError, ModelProfile,
    ModelProfiles, ModelRequest, ModelResponse, Serves, StaticBearer, Urgency, UrgencyNote, Wire,
};
// What the wires share lives in `adam-model-http`; these are re-exported so this crate's public API
// is what it was.
pub use adam_model_http::{ExtraRoots, MAX_CA_FILE_BYTES, endpoint_for_logs};
use adam_model_http::{HttpConfigError, HttpEndpoint, Post, Settings, read_body};
use async_trait::async_trait;
pub use batch::BatchOptions;
use futures::stream::{BoxStream, StreamExt};
use reqwest::header::HeaderValue;
use secrecy::{ExposeSecret, SecretString};
pub use tier::{ServiceTier, TierBudget};

/// The prefix of the id of a chat-completions endpoint. A journal written before the other wires
/// existed holds ids with it, and they must still bind.
const ENDPOINT_PREFIX: &str = "openai";

/// The stable id of the endpoint at `base`: `openai:` and the first 16 hexadecimal digits of the
/// SHA-256 of the normalised base URL ([`adam_model_http::endpoint_id`]). The other wires have a
/// prefix of their own, so two wires on one URL never share a binding.
#[cfg(test)]
fn endpoint_id(base: &str) -> String {
    adam_model_http::endpoint_id(ENDPOINT_PREFIX, base)
}

/// Configuration of an [`OpenAiCompatible`] client.
#[derive(Clone)]
pub struct OpenAiConfig {
    /// Base URL of the API including the version prefix, e.g.
    /// `https://api.openai.com/v1`. `/chat/completions` is appended.
    pub base_url: String,
    /// Bearer token. Empty means "send no `Authorization` header".
    pub api_key: SecretString,
    /// Request timeout; see the [crate docs](crate#behaviour-worth-knowing).
    pub timeout: Duration,
    /// Extra headers sent with every request (gateway routing, tenant ids...).
    pub extra_headers: BTreeMap<String, String>,
}

impl OpenAiConfig {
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

impl fmt::Debug for OpenAiConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiConfig")
            // Scheme and host only: see `endpoint_for_logs`.
            .field("base_url", &endpoint_for_logs(&self.base_url))
            .field("api_key", &"[REDACTED]")
            .field("timeout", &self.timeout)
            // Header values can carry credentials (`x-api-key`); names cannot.
            .field(
                "extra_headers",
                &self.extra_headers.keys().collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// Which JSON field carries [`ModelRequest::max_output_tokens`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MaxTokensField {
    /// `max_tokens`: accepted by virtually every OpenAI-compatible server.
    #[default]
    MaxTokens,
    /// `max_completion_tokens`: required by OpenAI's reasoning models, and
    /// accepted by most current gateways.
    MaxCompletionTokens,
}

/// The name of the member that carries a model's reasoning when a client sends it back
/// ([`OpenAiCompatible::with_echo_reasoning`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasoningField {
    /// `reasoning_content`: DeepSeek, GLM (Z.ai), LiteLLM.
    ReasoningContent,
    /// `reasoning`: OpenRouter, current vLLM.
    Reasoning,
}

impl ReasoningField {
    /// The JSON member name.
    pub fn wire_name(self) -> &'static str {
        match self {
            Self::ReasoningContent => "reasoning_content",
            Self::Reasoning => "reasoning",
        }
    }
}

/// The configuration could not be turned into a client: the shared [`HttpConfigError`] of the wires
/// (the URL, a header, the key, the extra body, the CA file, the HTTP client). Classified
/// [`ErrorClass::Invalid`](adam_model::ErrorClass::Invalid), except the client itself, which is
/// `Internal`. No message carries the URL or the key.
pub type OpenAiConfigError = HttpConfigError;

/// A [`ModelClient`] for any OpenAI-compatible chat-completions endpoint.
///
/// Cheap to clone; clones share one connection pool.
#[derive(Clone)]
pub struct OpenAiCompatible {
    /// The HTTP of the endpoint, shared by the wires (`adam-model-http`): the URL, the credentials
    /// and the stable id of the endpoint (what a provider's opaque members are bound to, beside
    /// the model alias and the wire).
    http: HttpEndpoint,
    timeout: Duration,
    max_tokens_field: MaxTokensField,
    extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    echo_reasoning: Option<ReasoningField>,
    prompt_cache_key: bool,
    context_windows: BTreeMap<String, u64>,
    input_modalities: BTreeMap<String, InputModalities>,
    /// The deployment's per-model profiles (`MODEL_ALIASES_FILE`): what the reasoning wire applies
    /// and what [`ModelClient::profile`] answers. Empty by default. Shared, so a streamed call's
    /// `clone` of the client is cheap.
    profiles: Arc<ModelProfiles>,
    /// The service tier a [`Deferred`](Urgency::Deferred) call is made on, and how hard it tries
    /// ([`with_service_tier`](OpenAiCompatible::with_service_tier)). `None` by default.
    tier: Option<ServiceTier>,
    /// How hard a tier call tries ([`with_tier_budget`](OpenAiCompatible::with_tier_budget)).
    tier_budget: TierBudget,
    /// Provider batch for a [`Bulk`](Urgency::Bulk) call ([`with_batch`](OpenAiCompatible::with_batch)).
    batch: Option<BatchOptions>,
}

/// What [`OpenAiCompatible`] says its provider is ([`ModelClient::provider`]): the protocol it
/// speaks, whatever gateway or model is behind it.
pub const PROVIDER: &str = "openai";

impl fmt::Debug for OpenAiCompatible {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatible")
            .field("url", &endpoint_for_logs(self.http.url()))
            // A provider's own `Debug` decides what it shows; the shipped ones show no value.
            .field("credentials", &"[provider]")
            .field("timeout", &self.timeout)
            .field("max_tokens_field", &self.max_tokens_field)
            // Which members, not their values: an extra body is not a secret, but it is not a log line.
            .field(
                "extra_body",
                &self
                    .extra_body
                    .as_ref()
                    .map(|m| m.keys().collect::<Vec<_>>()),
            )
            .field("echo_reasoning", &self.echo_reasoning)
            .field("prompt_cache_key", &self.prompt_cache_key)
            .field("context_windows", &self.context_windows)
            .field("input_modalities", &self.input_modalities)
            // The model ids, never a profile's values.
            .field(
                "profiles",
                &self.profiles.profiles.keys().collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl OpenAiCompatible {
    /// Build a client. Validates the URL and headers; makes no network call.
    pub fn new(config: OpenAiConfig) -> Result<Self, OpenAiConfigError> {
        // The key is no default header: it is the default provider (ADR 0058), asked for each call
        // like any other, so `with_credentials` replaces it. Checked here, so a bad key still fails
        // at build time and never at the first call.
        let key = config.api_key.expose_secret();
        let key_error = if key.is_empty() {
            None
        } else {
            HeaderValue::from_str(&format!("Bearer {key}")).err()
        };
        let http = HttpEndpoint::new(
            &Settings {
                base_url: &config.base_url,
                path: "/chat/completions",
                endpoint_prefix: ENDPOINT_PREFIX,
                user_agent: concat!("adam-model-openai/", env!("CARGO_PKG_VERSION")),
                timeout: config.timeout,
                extra_headers: &config.extra_headers,
            },
            Arc::new(StaticBearer::new(config.api_key.clone())),
        )?;
        if key_error.is_some() {
            return Err(OpenAiConfigError::InvalidApiKey);
        }

        Ok(Self {
            http,
            timeout: config.timeout,
            max_tokens_field: MaxTokensField::default(),
            extra_body: None,
            echo_reasoning: None,
            prompt_cache_key: false,
            context_windows: BTreeMap::new(),
            input_modalities: BTreeMap::new(),
            profiles: Arc::default(),
            tier: None,
            tier_budget: TierBudget::default(),
            batch: None,
        })
    }

    /// Say that the model the alias `model` names has a context window of `window` tokens, as the
    /// deployment knows it (`DEFAULT_MODEL_CONTEXT_WINDOW`): what [`ModelClient::context_window`] answers
    /// for that alias when its profile ([`with_profiles`](Self::with_profiles)) names no
    /// `contextWindow`, and nothing for any other (ADR 0088). The client sends nothing of it; the
    /// history budget and the output cap are taken from it, and a report of a call says it, so a
    /// screen can show how full the context is.
    #[must_use]
    pub fn with_context_window(mut self, model: impl Into<String>, window: u64) -> Self {
        self.context_windows.insert(model.into(), window);
        self
    }

    /// Give the client the deployment's per-model profiles (`MODEL_ALIASES_FILE`, ADR 0063 and
    /// ADR 0064): what [`ModelClient::profile`] answers, and how a request's
    /// [`reasoning_effort`](adam_model::ModelRequest::reasoning_effort) is sent — through the
    /// `reasoningWire` of the request's model, after the extra body (the crate README, *Reasoning
    /// effort*). Empty by default: no model has a profile, and nothing is applied. The profiles are
    /// shared, so cloning the client (a stream does) is cheap.
    #[must_use]
    pub fn with_profiles(mut self, profiles: ModelProfiles) -> Self {
        self.profiles = Arc::new(profiles);
        self
    }

    /// Say that the model the alias `model` can read what `modalities` says, as the deployment
    /// declared it (`MODEL_INPUT_MODALITIES`): what [`ModelClient::input_modalities`] answers for
    /// that alias, and text only for any other, which fails closed. The client sends an image
    /// only as a `data:` URL part of a message and only when the request carries its bytes
    /// ([`ModelRequest::image_data`](adam_model::ModelRequest::image_data)).
    #[must_use]
    pub fn with_input_modalities(
        mut self,
        model: impl Into<String>,
        modalities: InputModalities,
    ) -> Self {
        self.input_modalities.insert(model.into(), modalities);
        self
    }

    /// Members merged into the body of **every** request, at its top level (they win over what
    /// the client wrote, except the members a typed reasoning level's wire duplicates, where the
    /// level wins: ADR 0063 decision 6): a flag that makes a gateway or a model emit its reasoning,
    /// for example `{"reasoning_effort": "medium"}`, `{"thinking": {"type": "enabled"}}` or
    /// `{"chat_template_kwargs": {"enable_thinking": true}}`. Not secret: it is sent as written
    /// and is not hidden from `Debug` beyond its member names. An empty object is no extra body.
    ///
    /// # Errors
    ///
    /// [`OpenAiConfigError::ReservedBodyKey`] for a member the client owns: `model`, `messages`,
    /// `tools`, `tool_choice` and `stream`.
    pub fn with_extra_body(
        mut self,
        extra: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Self, OpenAiConfigError> {
        if let Some(key) = wire::RESERVED_BODY_KEYS
            .iter()
            .find(|key| extra.contains_key(**key))
        {
            return Err(OpenAiConfigError::ReservedBodyKey((*key).to_owned()));
        }
        self.extra_body = Some(extra).filter(|extra| !extra.is_empty());
        Ok(self)
    }

    /// Send the reasoning back: a model's reasoning is kept in the history
    /// ([`Message::Assistant::reasoning`](adam_model::Message)) and goes out on its assistant
    /// message under `field`'s name. **Off by default**, which is what almost every provider wants
    /// (the reasoning of an earlier turn is not part of the conversation); on, for a provider that
    /// requires it: DeepSeek's thinking mode with tools answers a request without the reasoning of
    /// its earlier turns with a 400 (*verified 2026-10-05*,
    /// <https://api-docs.deepseek.com/guides/thinking_mode>). On, the reasoning is also in the
    /// run's stored history, and so in every later request.
    pub fn with_echo_reasoning(mut self, field: Option<ReasoningField>) -> Self {
        self.echo_reasoning = field;
        self
    }

    /// Send [`ModelRequest::prompt_cache_key`](adam_model::ModelRequest::prompt_cache_key), when a
    /// request has one, as the body's `prompt_cache_key`: OpenAI's way to route the requests of one
    /// conversation to the same prompt cache. **Off by default**: a gateway or a server that
    /// rejects an unknown member would fail every call (*unverified* for each: most ignore
    /// it). A member of [`with_extra_body`](Self::with_extra_body) of the same name wins.
    #[must_use]
    pub fn with_prompt_cache_key(mut self, on: bool) -> Self {
        self.prompt_cache_key = on;
        self
    }

    /// Make a [`Deferred`](Urgency::Deferred) call on `tier` (ADR 0098 slice D7): the body carries
    /// `service_tier`, and the client declares [`adam_model::Mechanism::Tier`] in
    /// [`serves`](ModelClient::serves), on the chat wire, keeping nothing at the provider.
    /// **Off by default**: a gateway or a provider that rejects an unknown member would fail every
    /// deferred call, and a provider that does not know the tier may serve it at the standard
    /// price (DeepInfra says so, *verified 2026-12-03*). A call of any other urgency never sends a
    /// tier.
    ///
    /// A tier answers "no capacity" ([`ModelError::NoCapacity`], class `Transient`: a `503`, or a
    /// `429` whose body speaks of capacity). The client then retries within the
    /// [`TierBudget`] (default two retries, 30 s of waiting at most, see
    /// [`with_tier_budget`](Self::with_tier_budget)) and, when it is spent, makes the call
    /// again **without the tier**: a `warn` line of target `adam_model::urgency`, and a note on
    /// the response's usage ([`UrgencyNote`], cause [`adam_model::Downgrade::NoCapacity`]). An answer of no
    /// capacity is not billed and never reaches the usage a call reports: only the attempt that
    /// ran does. An ordinary `429` is a rate limit as ever. A `service_tier` member of
    /// [`with_extra_body`](Self::with_extra_body) wins over the tier.
    #[must_use]
    pub fn with_service_tier(mut self, tier: ServiceTier) -> Self {
        self.tier = Some(tier);
        self
    }

    /// How hard a tier call tries before it is made again without the tier
    /// ([`TierBudget`]), in either order with [`with_service_tier`](Self::with_service_tier);
    /// without a tier it does nothing.
    #[must_use]
    pub fn with_tier_budget(mut self, budget: TierBudget) -> Self {
        self.tier_budget = budget;
        self
    }

    fn options(&self, tier: Option<ServiceTier>) -> wire::RequestOptions<'_> {
        wire::RequestOptions {
            service_tier: tier.map(ServiceTier::word),
            max_tokens_field: self.max_tokens_field,
            extra_body: self.extra_body.as_ref(),
            echo_reasoning: self.echo_reasoning,
            prompt_cache_key: self.prompt_cache_key,
            endpoint: self.http.endpoint(),
            profiles: Some(self.profiles.as_ref()),
        }
    }

    /// `response` as this client reports it: the reasoning is kept in the message only when the
    /// client echoes it (a raw block is cleared otherwise, ADR 0020), and the provider's opaque
    /// members are stamped with the model alias and endpoint that produced them (a parse never
    /// stamps: it does not know either).
    fn echoed(&self, mut response: ModelResponse, model: &str) -> ModelResponse {
        let echo = self.echo_reasoning.is_some();
        if let Message::Assistant {
            reasoning,
            provider,
            tool_calls,
            ..
        } = &mut response.message
        {
            if echo {
                reasoning.clone_from(&response.reasoning);
            } else if let Some(turn) = provider.as_mut() {
                // A structured reasoning block is only meaningful when it is sent back; off (the
                // default) nothing of it is stored (ADR 0020). The opaque members stay: they are
                // signatures, not reasoning.
                turn.reasoning = None;
            }
            // A turn with nothing left is no carrier: a response that only had a block, with echo
            // off, is the bytes it always was.
            let calls_opaque = tool_calls.iter().any(|call| {
                call.opaque
                    .as_ref()
                    .is_some_and(|members| !members.is_empty())
            });
            if provider.as_ref().is_some_and(|turn| {
                turn.members.is_empty()
                    && turn.reasoning.is_none()
                    && turn.items.is_empty()
                    && !calls_opaque
            }) {
                *provider = None;
            }
        }
        if let Message::Assistant {
            provider: Some(provider),
            ..
        } = &mut response.message
        {
            provider.model = model.to_owned();
            provider.wire = Wire::Chat;
            self.http.endpoint().clone_into(&mut provider.endpoint);
        }
        response
    }

    /// Choose the JSON field used for `max_output_tokens`.
    pub fn with_max_tokens_field(mut self, field: MaxTokensField) -> Self {
        self.max_tokens_field = field;
        self
    }

    /// Ask `credentials` for the headers of every call instead of sending `api_key` (ADR 0058):
    /// a host that mints, renews or proves a credential at the moment of use, or an injector's run
    /// header with no key at all. It replaces the key of the [`OpenAiConfig`]. On a `401` the
    /// provider is told why ([`ModelCredentials::rejected`](adam_model::ModelCredentials::rejected)) and, if it asks, the call is sent once
    /// more with new headers; a second `401` is the call's answer.
    #[must_use]
    pub fn with_credentials(mut self, credentials: DynCredentials) -> Self {
        self.http = self.http.with_credentials(credentials);
        self
    }

    /// Trust `roots` for the model endpoint, beside the default roots (`MODEL_CA_FILE`, ADR 0067):
    /// a gateway inside a cluster whose certificate no public root store holds. The HTTP client is
    /// built again with them; the default roots are kept.
    ///
    /// # Errors
    ///
    /// [`OpenAiConfigError::InvalidCaFile`] when the TLS backend refuses them.
    pub fn with_extra_roots(mut self, roots: &ExtraRoots) -> Result<Self, OpenAiConfigError> {
        self.http = self.http.with_extra_roots(roots)?;
        Ok(self)
    }

    /// The request of `req`, made as its urgency and the client's tier say: on the tier for a
    /// [`Deferred`](Urgency::Deferred) call of a client with one, else as ever. The note is the
    /// call's own fallback (the tier had no capacity within its budget): `None` for a call that
    /// ran as it was sent.
    async fn send_call(
        &self,
        req: &ModelRequest,
        streaming: bool,
    ) -> Result<(reqwest::Response, Option<UrgencyNote>), ModelError> {
        let tier = self.tier.filter(|_| req.urgency == Urgency::Deferred);
        let plain = |body| {
            self.send(
                body,
                streaming,
                &req.model,
                req.run.as_deref(),
                req.prompt_statement.as_ref(),
                &req.headers,
            )
        };
        let Some(tier) = tier else {
            let body = wire::build_request(req, streaming, self.options(None))?;
            return Ok((plain(body).await?, None));
        };
        let body = wire::build_request(req, streaming, self.options(Some(tier)))?;
        let budget = self.tier_budget;
        let mut retry = 0;
        let mut spent = Duration::ZERO;
        loop {
            let post = Post {
                body: &body,
                streaming,
                model: &req.model,
                run: req.run.as_deref(),
                prompt_statement: req.prompt_statement.as_ref(),
                headers: &req.headers,
            };
            let asked = match self.http.post_tier(post).await {
                Ok(response) => return Ok((response, None)),
                Err(ModelError::NoCapacity { retry_after }) => retry_after,
                Err(other) => return Err(other),
            };
            if let Some(wait) = budget.wait(retry, asked, spent) {
                tracing::info!(
                    tier = tier.word(),
                    retry = retry + 1,
                    wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
                    "the service tier has no capacity: retrying"
                );
                tokio::time::sleep(wait).await;
                spent += wait;
                retry += 1;
                continue;
            }
            if !budget.fall_back {
                return Err(ModelError::NoCapacity { retry_after: asked });
            }
            // The budget is spent: the ordinary request, which the stream serves. Dearer than
            // asked, so said (ADR 0098 decision 4).
            let note = UrgencyNote {
                asked: req.urgency,
                served: Urgency::Interactive,
                mechanism: adam_model::Mechanism::Stream,
                cause: adam_model::Downgrade::NoCapacity,
            };
            note.log();
            let body = wire::build_request(req, streaming, self.options(None))?;
            return Ok((plain(body).await?, Some(note)));
        }
    }

    /// Send the request of the run `run` for the model `model` and return the response if it is a
    /// success.
    async fn send(
        &self,
        body: Vec<u8>,
        streaming: bool,
        model: &str,
        run: Option<&str>,
        prompt_statement: Option<&adam_model::PromptStatement>,
        call_headers: &BTreeMap<String, String>,
    ) -> Result<reqwest::Response, ModelError> {
        self.http
            .post(Post {
                body: &body,
                streaming,
                model,
                run,
                prompt_statement,
                headers: call_headers,
            })
            .await
    }
}

#[async_trait]
impl ModelClient for OpenAiCompatible {
    fn endpoint(&self) -> Option<&str> {
        Some(self.http.endpoint())
    }

    fn provider(&self) -> Option<&str> {
        Some(PROVIDER)
    }

    /// The profile's `contextWindow` for `model`, else the window
    /// [`with_context_window`](OpenAiCompatible::with_context_window) gave that alias
    /// ([`adam_model::resolve_context_window`], ADR 0088).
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

    /// The stream, and, when [`with_service_tier`](OpenAiCompatible::with_service_tier) is on,
    /// [`adam_model::Mechanism::Tier`] for [`Deferred`](Urgency::Deferred): `service_tier` in the body of one
    /// request, on the chat wire, nothing kept at the provider.
    fn serves(&self, _model: &str) -> Serves {
        let mut serves = match self.tier {
            Some(tier) => Serves::default().and(tier.support()),
            None => Serves::default(),
        };
        if self.batch.is_some() {
            serves = serves.and(batch::support());
        }
        serves
    }

    fn jobs(&self) -> Option<&dyn adam_model::ModelJobs> {
        self.batch
            .is_some()
            .then_some(self as &dyn adam_model::ModelJobs)
    }

    #[tracing::instrument(name = "model.complete", skip_all, fields(model = %req.model, url = %self.http.url()))]
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        let (response, note) = self.send_call(&req, false).await?;
        let bytes = read_body(response).await?;
        let parsed = wire::parse_completion(&bytes).map(|r| {
            let mut r = self.echoed(r, &req.model);
            r.usage.urgency = note;
            r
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

    #[tracing::instrument(name = "model.stream", skip_all, fields(model = %req.model, url = %self.http.url()))]
    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        let (response, note) = self.send_call(&req, true).await?;
        let this = self.clone();
        let model = req.model.clone();
        Ok(sse::deltas(response.bytes_stream(), self.timeout)
            .map(move |item| {
                item.map(|delta| match delta {
                    ModelDelta::Finished(response) => {
                        let mut response = this.echoed(response, &model);
                        response.usage.urgency = note;
                        ModelDelta::Finished(response)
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

    fn config(base_url: &str) -> OpenAiConfig {
        OpenAiConfig::new(base_url, SecretString::from("sk-super-secret"))
    }

    #[test]
    fn debug_never_shows_secrets() {
        let mut cfg = config("https://x.example/v1");
        cfg.extra_headers
            .insert("x-api-key".into(), "header-secret".into());
        let shown = format!("{cfg:?}");
        assert!(!shown.contains("sk-super-secret"), "{shown}");
        assert!(!shown.contains("header-secret"), "{shown}");
        assert!(shown.contains("x-api-key"), "{shown}");

        let client = OpenAiCompatible::new(cfg).unwrap();
        let shown = format!("{client:?}");
        assert!(!shown.contains("sk-super-secret"), "{shown}");
        assert!(!shown.contains("header-secret"), "{shown}");
    }

    #[test]
    fn the_provider_is_openai_and_a_window_is_said_for_its_alias_only() {
        let client = OpenAiCompatible::new(config("https://x.example/v1")).unwrap();
        assert_eq!(client.provider(), Some(PROVIDER));
        assert_eq!(client.context_window("glm-5.3"), None);
        let client = client.with_context_window("glm-5.3", 131_072);
        assert_eq!(client.context_window("glm-5.3"), Some(131_072));
        assert_eq!(client.context_window("another"), None);
        let shared: adam_model::DynModel = std::sync::Arc::new(client);
        assert_eq!(shared.provider(), Some("openai"));
        assert_eq!(shared.context_window("glm-5.3"), Some(131_072));
    }

    /// ADR 0088 decision 1: the profile's window for an alias wins, then the window the deployment
    /// gave that alias (`DEFAULT_MODEL_CONTEXT_WINDOW`), then none; another alias with a profile has its
    /// own window, which `DEFAULT_MODEL_CONTEXT_WINDOW` never gave.
    #[test]
    fn a_profiles_window_wins_over_the_configured_one_alias_by_alias() {
        let profiles = ModelProfiles::parse_json(
            r#"{"profiles":{"main":{"contextWindow":400000},"sub":{"contextWindow":64000},"bare":{}}}"#,
        )
        .unwrap();
        let client = OpenAiCompatible::new(config("https://x.example/v1"))
            .unwrap()
            .with_context_window("main", 131_072)
            .with_context_window("bare", 32_768)
            .with_profiles(profiles);
        assert_eq!(client.context_window("main"), Some(400_000), "the profile");
        assert_eq!(client.context_window("sub"), Some(64_000), "another alias");
        assert_eq!(
            client.context_window("bare"),
            Some(32_768),
            "the configured"
        );
        assert_eq!(client.context_window("unknown"), None, "nobody said");
        let shared: adam_model::DynModel = std::sync::Arc::new(client);
        assert_eq!(shared.context_window("sub"), Some(64_000));
    }

    #[test]
    fn the_profiles_are_answered_for_their_models_and_debug_shows_ids_only() {
        let profiles = ModelProfiles::parse_json(
            r#"{"profiles":{"large":{"reasoningEfforts":["low","medium"],"reasoningWire":"reasoning_effort"}}}"#,
        )
        .unwrap();
        let client = OpenAiCompatible::new(config("https://x.example/v1")).unwrap();
        assert_eq!(client.profile("large"), None, "no profiles by default");
        let client = client.with_profiles(profiles);
        assert_eq!(
            client.profile("large").and_then(|p| p.reasoning_wire),
            Some(adam_model::ReasoningWire::ReasoningEffort)
        );
        assert_eq!(client.profile("small"), None);
        // The ids, never a profile's values.
        let shown = format!("{client:?}");
        assert!(shown.contains("large"), "{shown}");
        assert!(!shown.contains("reasoning_effort"), "{shown}");
        // A `DynModel` forwards it.
        let shared: adam_model::DynModel = std::sync::Arc::new(client);
        assert!(shared.profile("large").is_some());
        assert!(shared.profile("small").is_none());
    }

    #[test]
    fn debug_shows_the_gateway_by_scheme_and_host_only() {
        // The gateway's address is a secret of the deployment: a path, a query and a user part
        // never reach a log line.
        let secret = "https://user:pw@gw.internal:8443/tenant-4711/v1?key=k-123";
        let shown = format!("{:?}", config(secret));
        assert!(shown.contains("https://gw.internal:8443"), "{shown}");
        for hidden in ["tenant-4711", "k-123", "user", "pw", "/v1"] {
            assert!(!shown.contains(hidden), "{hidden} leaked: {shown}");
        }
        let client = OpenAiCompatible::new(config(secret)).unwrap();
        let shown = format!("{client:?}");
        assert!(shown.contains("https://gw.internal:8443"), "{shown}");
        for hidden in ["tenant-4711", "k-123", "pw", "chat/completions"] {
            assert!(!shown.contains(hidden), "{hidden} leaked: {shown}");
        }
        assert_eq!(
            endpoint_for_logs("https://api.example.com/v1"),
            "https://api.example.com"
        );
        assert_eq!(
            endpoint_for_logs("http://localhost:8080/v1"),
            "http://localhost:8080"
        );
        assert_eq!(endpoint_for_logs("  "), "<unset>");
        assert_eq!(endpoint_for_logs("not a url"), "<set>");
        assert_eq!(endpoint_for_logs("mailto:someone@example.com"), "<set>");
    }

    #[test]
    fn base_url_is_normalised_and_validated() {
        let c = OpenAiCompatible::new(config("https://x.example/v1/")).unwrap();
        assert_eq!(c.http.url(), "https://x.example/v1/chat/completions");
        for bad in ["", "not a url", "ftp://x.example", "/relative"] {
            assert!(
                matches!(
                    OpenAiCompatible::new(config(bad)),
                    Err(OpenAiConfigError::InvalidBaseUrl { .. })
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_endpoint_id_is_stable_short_and_never_the_url() {
        let first = endpoint_id("https://gw.example/v1");
        assert_eq!(first, endpoint_id("https://gw.example/v1"), "stable");
        assert!(first.starts_with("openai:"), "{first}");
        assert_eq!(first.len(), "openai:".len() + 16, "{first}");
        assert!(
            first["openai:".len()..]
                .chars()
                .all(|c| c.is_ascii_hexdigit())
        );
        assert!(!first.contains("gw.example"), "{first}");
        assert_ne!(first, endpoint_id("https://gw.example/v2"), "another path");
        assert_ne!(
            first,
            endpoint_id("https://other.example/v1"),
            "another host"
        );
        // The client trims a trailing slash before it hashes, so the two spellings are one
        // endpoint.
        let plain = OpenAiCompatible::new(config("https://x.example/v1")).unwrap();
        let slashed = OpenAiCompatible::new(config("https://x.example/v1/")).unwrap();
        assert_eq!(plain.http.endpoint(), slashed.http.endpoint());
    }

    #[test]
    fn a_config_error_is_invalid_and_never_names_the_url() {
        let e = OpenAiCompatible::new(config("not a url")).unwrap_err();
        assert!(matches!(
            e,
            OpenAiConfigError::InvalidBaseUrl {
                source: Some(_),
                ..
            }
        ));
        assert!(!e.to_string().contains("not a url"));
    }

    #[test]
    fn bad_headers_and_keys_are_rejected() {
        let mut cfg = config("https://x.example/v1");
        cfg.extra_headers.insert("bad name".into(), "v".into());
        assert!(matches!(
            OpenAiCompatible::new(cfg),
            Err(OpenAiConfigError::InvalidHeader(_))
        ));
        // A credential comes from the provider alone (ADR 0067 decision 1): no extra header may
        // carry one, whatever its case.
        for name in ["authorization", "Authorization", "PROXY-AUTHORIZATION"] {
            let mut cfg = config("https://x.example/v1");
            cfg.extra_headers.insert(name.into(), "Bearer extra".into());
            assert!(
                matches!(
                    OpenAiCompatible::new(cfg),
                    Err(OpenAiConfigError::CredentialHeader(ref n)) if n == name
                ),
                "{name}"
            );
        }
        let cfg = OpenAiConfig::new("https://x.example/v1", SecretString::from("line\nbreak"));
        assert!(matches!(
            OpenAiCompatible::new(cfg),
            Err(OpenAiConfigError::InvalidApiKey)
        ));
    }
}
