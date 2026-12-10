//! [`ModelConfig`]: the model of an LLM agent.

use super::*;

/// The model of an LLM agent: an OpenAI-compatible gateway, its key and the alias of the model
/// (`MODEL_BASE_URL`, `MODEL_API_KEY`, `MODEL`). Read by the roles that run workers.
#[derive(Clone)]
pub struct ModelConfig {
    /// `MODEL_BASE_URL`: the gateway, with its `/v1` prefix.
    pub base_url: String,
    /// `MODEL_WIRE`: the protocol the gateway is spoken to in (ADR 0097): `responses` (the
    /// default), `chat` or `anthropic`; any other word is a startup error.
    pub wire: Wire,
    /// `MODEL_ANTHROPIC_AUTH`: how the key is sent on `anthropic`: `x-api-key` (the default) or
    /// `bearer`. Only set on that wire.
    pub anthropic_auth: AuthStyle,
    /// `MODEL_ANTHROPIC_VERSION`: the `anthropic-version` header on `anthropic`
    /// ([`adam_model_anthropic::DEFAULT_VERSION`] unless set). Only set on that wire.
    pub anthropic_version: String,
    /// `MODEL_API_KEY`: may be empty, for a gateway without auth.
    pub api_key: SecretString,
    /// `MODEL_AUTH=device` and `MODEL_OAUTH_*`: the provider that signs the process in with the
    /// OAuth 2.0 device grant and renews its token (ADR 0058), used instead of `api_key`. `None`
    /// (the default) sends `api_key`.
    pub device_grant: Option<DeviceGrant>,
    /// `MODEL_AUTH=injector`: no key; every call names its root run in `X-Run-Id` and carries no
    /// `Authorization` ([`adam_model::InjectedRun`], ADR 0067). `api_key` is empty then.
    pub injected_run: bool,
    /// `MODEL_AUTH=leaf`, or unset while `LEAF_SOURCE` is set (ADR 0109): the process signs the body of
    /// each call with its own leaf ([`crate::leaf::LeafSigned`]) and sends no key. `api_key` is empty
    /// then. The binary gives the process's [`Signing`](crate::Signing) with
    /// [`with_signing`](Self::with_signing) before it asks for the client.
    pub leaf_signed: bool,
    /// The process's leaf, for [`leaf_signed`](Self::leaf_signed): `None` until the binary gives it.
    pub signing: Option<crate::Signing>,
    /// `MODEL_CA_FILE`: certificates trusted for the model endpoint beside the default roots, read
    /// and checked at startup. `None` when unset.
    pub ca_roots: Option<ExtraRoots>,
    /// `MODEL_PARK_LIMIT`: how long parks on a timer in a row may last, from the first, before the
    /// run fails with the last reason (ADR 0067; `adam_llm_agent::ModelParking::limit`). 24 hours
    /// by default. A binary gives it to its agents with whether an unreachable endpoint parks,
    /// which is [`injected_run`](Self::injected_run).
    pub park_limit: Duration,
    /// `MODEL_SWITCH_CONFIRM`: whether a run asks its person before its first call on another model,
    /// gateway or wire than its last call's (ADR 0097, amended 2026-11-29): `on` (the default)
    /// parks the run on a question, `off` tells and goes on. Given to every agent
    /// (`LlmAgentBuilder::model_switch_confirm`).
    pub switch_confirm: adam_model::SwitchConfirm,
    /// `MODEL_URGENCY_CEILING`, `MODEL_URGENCY_FALLBACK`, `MODEL_URGENCY_RETENTION`: what a model
    /// call may wait for and what to do when its client cannot serve it (ADR 0098, slice D1). The
    /// default asks nothing of a call: [`adam_model::UrgencyPolicy::default`]. Read at startup and
    /// given to every agent (`LlmAgentBuilder::urgency_policy`), whose calls
    /// [`adam_model::resolve`] it caps; what asks for a lazier urgency is a firing of a schedule and
    /// an agent folder's `urgency:` (ADR 0098, slice D10).
    pub urgency: adam_model::UrgencyPolicy,
    /// `MODEL_BACKGROUND_WINDOW`: whether the client serves a deferred call as an OpenAI **background
    /// response** and how long the provider may take (`soonest`, `2h` or `8h`; ADR 0098, slice D2).
    /// `None` (`off`, also unset) is the default: the client serves the stream only, so nothing is
    /// deferred. On `MODEL_WIRE=responses` only; the response is kept by the provider for a while
    /// even with `store: false`, so a deployment that forbids that sets `MODEL_URGENCY_RETENTION`.
    /// [`client`](Self::client) turns it on (`ResponsesClient::with_background_window`).
    pub background_window: Option<adam_model_responses::BackgroundWindow>,
    /// `MODEL_BATCH`: whether the client serves a [`Bulk`](adam_model::Urgency::Bulk) call by the
    /// provider's batch API (ADR 0098, slices D4, D5 and D12): OpenAI Batch on `MODEL_WIRE=responses` and `chat`,
    /// the Message Batches API on `anthropic`. `false` (the default) leaves the stream alone, so a
    /// bulk call runs one level more immediate under [`urgency`](Self::urgency). A batch keeps its
    /// request and answer at the provider for days, which `MODEL_URGENCY_RETENTION=forbid` refuses.
    /// On `chat` it is OpenAI Batch with `/v1/chat/completions` lines (slice D12; DeepInfra's too).
    /// Mixed batches (several runs per file) stay on `responses`.
    /// [`client`](Self::client) turns it on.
    pub batch: bool,
    /// `MODEL_SERVICE_TIER`: the cheaper service tier a [`Deferred`](adam_model::Urgency::Deferred)
    /// call is sent on (`flex` or `spot`; ADR 0098, slice D7). `None` (unset, the default) sends
    /// none. `MODEL_WIRE=chat` only. [`client`](Self::client) turns it on with
    /// [`tier_budget`](Self::tier_budget).
    pub service_tier: Option<adam_model_openai::ServiceTier>,
    /// `MODEL_TIER_BUDGET_RETRIES`, `_BACKOFF` and `_MAX_WAIT`, and `fall_back` from
    /// `MODEL_URGENCY_FALLBACK` (`nearest` falls back, `fail` does not): how hard a tier call
    /// tries before it is made again without the tier. `Some` only with a
    /// [`service_tier`](Self::service_tier); setting a budget without one is a startup problem.
    pub tier_budget: Option<adam_model_openai::TierBudget>,
    /// `MODEL_PROVIDER`: which provider's own terms the endpoint is held to (ADR 0098, slice D6):
    /// `deepinfra`, `openrouter` or `together`. Set, [`client`](Self::client) wraps the client in an
    /// [`adam_model::ProviderClient`], so what it serves is only what the provider offers, and a wire
    /// or a mechanism the provider lacks is a startup problem. `None` (unset, the default) is today's
    /// behaviour: the client declares what it can do and nothing narrows it.
    pub provider: Option<adam_model::Provider>,
    /// `MODEL_PEAK_HOURS`: the upstream's peak hours (ADR 0098, slice D8). Set, [`client`](Self::client)
    /// wraps the client in an [`adam_model::OffPeakClient`], which declares the off-peak mechanism
    /// beside what the client serves. `None` (unset) declares nothing.
    pub peak_hours: Option<adam_model::PeakHours>,
    /// `MODEL`: the model alias the gateway knows.
    pub alias: String,
    /// `MODEL_ALIASES_FILE`: the file of per-model profiles (ADR 0063, ADR 0064), **JSON only for
    /// now**. `None` when unset: no model has a profile, and nothing beyond the variables below
    /// changes. Read and checked at startup; a file that cannot be read or does not parse is a
    /// problem naming the file and the key.
    pub model_aliases_file: Option<std::path::PathBuf>,
    /// The profiles read from [`model_aliases_file`](Self::model_aliases_file), by model id; empty
    /// when the file is unset. [`client`](Self::client) gives them to the client, which applies a
    /// model's `reasoningWire` to its requests (ADR 0063 decision 6); the binaries also pass them
    /// to the assembly, which resolves each agent's default reasoning effort and output cap and
    /// refuses a level the model does not take (ADR 0063, ADR 0064).
    pub profiles: ModelProfiles,
    /// `MODEL_EXTRA_BODY`: members merged into every request body (a flag that makes the model
    /// emit its reasoning). Not secret, and never a member the runtime owns (`model`, `messages`,
    /// `tools`, `tool_choice`, `stream`). `None` when unset or `{}`.
    pub extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    /// `MODEL_ECHO_REASONING`: the member name under which the reasoning of earlier turns is sent
    /// back; `None` (the default) sends none.
    pub echo_reasoning: Option<ReasoningField>,
    /// `DEFAULT_MODEL_CONTEXT_WINDOW` (or its deprecated alias `MODEL_CONTEXT_WINDOW`): the
    /// context window, in tokens, of the model [`alias`](Self::alias) names. The client says it for that alias only ([`OpenAiCompatible::with_context_window`]),
    /// and only when the alias's profile names no `contextWindow`, which wins (ADR 0088): an agent
    /// whose files name another alias has its own profile's window, or none. `None` when unset.
    pub context_window: Option<u64>,
    /// `MODEL_PROMPT_CACHE_KEY`: whether the client sends the conversation's `prompt_cache_key`.
    pub prompt_cache_key: PromptCacheKey,
    /// `MODEL_INPUT_MODALITIES` and the `MODEL_IMAGE_*` limits: what the model [`alias`](Self::alias)
    /// names may be sent as images. `None` (the default) is text only. The client says it for that
    /// alias only, so a subagent on another alias stays text only.
    pub images: Option<ImageLimits>,
}

/// The defaults of the `MODEL_IMAGE_*` variables, and their ranges.
pub const IMAGE_MAX_BYTES_DEFAULT: u64 = 1024 * 1024;
/// The largest `MODEL_IMAGE_MAX_BYTES`.
pub const IMAGE_MAX_BYTES_LIMIT: u64 = 4 * 1024 * 1024;
/// The default `MODEL_IMAGE_MAX_COUNT`.
pub const IMAGE_MAX_COUNT_DEFAULT: usize = 8;
/// The largest `MODEL_IMAGE_MAX_COUNT`.
pub const IMAGE_MAX_COUNT_LIMIT: usize = 32;
/// The default `MODEL_IMAGE_MAX_SIDE`.
pub const IMAGE_MAX_SIDE_DEFAULT: u32 = 4096;
/// The range of `MODEL_IMAGE_MAX_SIDE`.
pub const IMAGE_MAX_SIDE_RANGE: std::ops::RangeInclusive<u32> = 64..=16_384;
/// The most bytes of images one request may carry: `MODEL_IMAGE_MAX_BYTES` times
/// `MODEL_IMAGE_MAX_COUNT` over this is a startup error, because every request resends every image
/// the history holds.
pub const IMAGE_REQUEST_MAX_BYTES: u64 = 32 * 1024 * 1024;

/// `MODEL_PROMPT_CACHE_KEY`: whether the requests of a conversation carry a key that routes them to
/// the same prompt cache. Off by default: a gateway that rejects members it does not know would
/// fail every call (*unverified* for each).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PromptCacheKey {
    /// Send none.
    #[default]
    Off,
    /// Send `prompt_cache_key`, the same for every request of one conversation.
    Conversation,
}

impl std::fmt::Debug for ModelConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("ModelConfig");
        debug
            // The gateway's address is a secret of the deployment: scheme and host only.
            .field("base_url", &endpoint_for_logs(&self.base_url))
            .field("alias", &self.alias)
            .field("wire", &self.wire)
            .field("device_grant", &self.device_grant)
            .field("injected_run", &self.injected_run)
            .field("leaf_signed", &self.leaf_signed)
            .field("ca_roots", &self.ca_roots);
        debug
            .field("park_limit", &self.park_limit)
            .field("switch_confirm", &self.switch_confirm)
            .field("urgency", &self.urgency)
            .field("background_window", &self.background_window)
            .field("batch", &self.batch)
            .field("service_tier", &self.service_tier)
            .field("tier_budget", &self.tier_budget)
            .field("provider", &self.provider)
            .field("peak_hours", &self.peak_hours)
            // The members, not their values.
            .field(
                "extra_body",
                &self
                    .extra_body
                    .as_ref()
                    .map(|m| m.keys().collect::<Vec<_>>()),
            )
            .field("echo_reasoning", &self.echo_reasoning)
            .field("context_window", &self.context_window)
            .field("prompt_cache_key", &self.prompt_cache_key)
            .field("images", &self.images)
            // The path and the models the file declares, never a profile's values.
            .field("model_aliases_file", &self.model_aliases_file)
            .field(
                "profiles",
                &self.profiles.profiles.keys().collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl ModelConfig {
    /// Read `MODEL_BASE_URL`, `MODEL_API_KEY` (which may be set empty, but not unset) and
    /// `MODEL`, adding a problem for each one that is missing.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let mut required = |name: &str| {
            let value = get(name);
            if value.is_none() {
                problems.push(format!("{name} is required"));
            }
            value.unwrap_or_default()
        };
        let base_url = required("MODEL_BASE_URL");
        let alias = required("MODEL");
        let wire = parse_wire(&get("MODEL_WIRE"), problems);
        let (anthropic_auth, anthropic_version) = parse_anthropic(&get, wire, problems);
        let (device, device_grant) = parse_device_grant(lookup, problems);
        let injected_run = is_injector(lookup);
        let leaf_signed = is_leaf(lookup);
        if leaf_signed
            && !not_blank(lookup, "LEAF_SOURCE").is_some_and(|s| !s.eq_ignore_ascii_case("none"))
        {
            problems.push(
                "MODEL_AUTH=leaf needs a leaf: set LEAF_SOURCE to `issuer` or `files`".into(),
            );
        }
        if injected_run || leaf_signed {
            // The injector signs nothing in: a device-grant setting beside it is a contradiction.
            for name in [
                "MODEL_OAUTH_ISSUER",
                "MODEL_OAUTH_CLIENT_ID",
                "MODEL_OAUTH_SCOPE",
            ] {
                if not_blank(lookup, name).is_some() {
                    problems.push(format!(
                        "{name} is for MODEL_AUTH=device: unset it with MODEL_AUTH={}",
                        if leaf_signed { "leaf" } else { "injector" }
                    ));
                }
            }
        }
        let keyless = device || injected_run || leaf_signed;
        let api_key = match (lookup("MODEL_API_KEY"), keyless) {
            (Some(v), false) => v,
            (Some(v), true) if !v.is_empty() => {
                let auth = if injected_run {
                    "injector"
                } else if leaf_signed {
                    "leaf"
                } else {
                    "device"
                };
                problems.push(format!(
                    "MODEL_API_KEY and MODEL_AUTH={auth} are exclusive: unset MODEL_API_KEY or leave it empty"
                ));
                String::new()
            }
            (_, true) => String::new(),
            (None, false) => {
                problems.push(
                    "MODEL_API_KEY is required (set it empty for a gateway without auth)".into(),
                );
                String::new()
            }
        };
        let model_aliases_file = parse_file(&get, "MODEL_ALIASES_FILE", problems);
        let profiles = parse_profiles(model_aliases_file.as_deref(), problems);
        wire_refuses_profile_shapes(wire, &profiles, problems);
        warn_about_aliases(model_aliases_file.as_deref(), &profiles, &alias);
        let context_window = parse_default_context_window(&get, problems);
        // The window the client will answer for `MODEL` (ADR 0088): the profile's, else the variable's.
        let window = adam_model::resolve_context_window(profiles.profile(&alias), context_window);
        if warns_no_output_limit(model_aliases_file.as_deref(), &profiles, &alias) {
            tracing::warn!(
                model = %alias,
                fallback = DEFAULT_MAX_OUTPUT_TOKENS,
                window,
                "MODEL_ALIASES_FILE gives no maxOutputTokensLimit for this alias: its output cap \
                 is the 128,000 fallback, clamped to the context window when one is known \
                 (ADR 0064)"
            );
        } else if model_aliases_file.is_none() && !alias.is_empty() {
            tracing::info!(
                model = %alias,
                fallback = DEFAULT_MAX_OUTPUT_TOKENS,
                window,
                "no MODEL_ALIASES_FILE: every model's output cap is the 128,000 fallback, \
                 clamped to the context window when one is known (ADR 0064)"
            );
        }
        // The retired signing settings are refused here too (a library caller of this parser too).
        check_retired_settings(lookup, problems);
        let mut urgency = parse_urgency_policy(&get, problems);
        let background_window =
            parse_background_window(&get("MODEL_BACKGROUND_WINDOW"), wire, problems);
        let batch = parse_batch(&get, wire, problems);
        let service_tier = parse_service_tier(&get, wire, problems);
        let tier_budget = parse_tier_budget(&get, service_tier, urgency.fallback, problems);
        let provider = parse_provider(
            &get("MODEL_PROVIDER"),
            wire,
            (batch, background_window.is_some(), service_tier),
            problems,
        );
        urgency.job_max_wait = parse_job_max_wait(
            &get("MODEL_JOB_MAX_WAIT"),
            batch || background_window.is_some(),
            problems,
        );
        let echo_reasoning = parse_echo_reasoning(&get("MODEL_ECHO_REASONING"), problems);
        if wire != Wire::Chat && echo_reasoning.is_some() {
            problems.push(format!(
                "MODEL_ECHO_REASONING only fits MODEL_WIRE=chat: on `{wire}` the provider's own reasoning items go back, so there is no member to name; unset it or set MODEL_WIRE=chat"
            ));
        }
        Self {
            base_url,
            wire,
            anthropic_auth,
            anthropic_version,
            api_key: SecretString::from(api_key),
            device_grant,
            injected_run,
            leaf_signed,
            signing: None,
            ca_roots: parse_ca_file(&get, problems),
            park_limit: parse_park_limit(&get("MODEL_PARK_LIMIT"), problems),
            switch_confirm: parse_switch_confirm(&get("MODEL_SWITCH_CONFIRM"), problems),
            urgency,
            background_window,
            batch,
            service_tier,
            tier_budget,
            provider,
            peak_hours: parse_peak_hours(&get("MODEL_PEAK_HOURS"), problems),
            alias,
            model_aliases_file,
            profiles,
            extra_body: parse_extra_body(&get("MODEL_EXTRA_BODY"), wire, problems),
            echo_reasoning,
            context_window,
            prompt_cache_key: parse_prompt_cache_key(&get("MODEL_PROMPT_CACHE_KEY"), problems),
            images: parse_images(&get, problems),
        }
    }

    /// The client for the gateway. Nothing is sent until a worker steps a run.
    ///
    /// # Errors
    ///
    /// [`OpenAiConfigError`] for a `MODEL_BASE_URL` that is not an absolute http(s) URL or a key
    /// that cannot be a header value.
    pub fn client(&self) -> Result<DynModel, OpenAiConfigError> {
        let mut client = self.wire_client()?;
        if let Some(provider) = self.provider {
            // Inside the off-peak wrapper: the peak hours are the deployment's, not the provider's.
            client = adam_model::ProviderClient::shared(client, provider);
        }
        Ok(match &self.peak_hours {
            Some(hours) => adam_model::OffPeakClient::shared(client, hours.clone()),
            None => client,
        })
    }

    /// The client of the configured wire, before any wrapper.
    fn wire_client(&self) -> Result<DynModel, OpenAiConfigError> {
        let credentials = self.credentials()?;
        let cache_key = self.prompt_cache_key == PromptCacheKey::Conversation;
        match self.wire {
            Wire::Chat => {
                let mut client = OpenAiCompatible::new(OpenAiConfig::new(
                    self.base_url.clone(),
                    self.api_key.clone(),
                ))?;
                if let Some(credentials) = credentials {
                    client = client.with_credentials(credentials);
                }
                if let Some(roots) = &self.ca_roots {
                    client = client.with_extra_roots(roots)?;
                }
                let mut client = client
                    .with_echo_reasoning(self.echo_reasoning)
                    .with_prompt_cache_key(cache_key);
                if let Some(tier) = self.service_tier {
                    client = client.with_service_tier(tier);
                    if let Some(budget) = self.tier_budget {
                        client = client.with_tier_budget(budget);
                    }
                }
                if self.batch {
                    client = client.with_batch(adam_model_openai::BatchOptions::default());
                }
                if let Some(window) = self.context_window {
                    client = client.with_context_window(self.alias.clone(), window);
                }
                if let Some(limits) = &self.images {
                    client = client.with_input_modalities(
                        self.alias.clone(),
                        InputModalities::with_images(limits.clone()),
                    );
                }
                if let Some(extra) = &self.extra_body {
                    client = client.with_extra_body(extra.clone())?;
                }
                client = client.with_profiles(self.profiles.clone());
                Ok(std::sync::Arc::new(client))
            }
            Wire::Responses => {
                let mut client = ResponsesClient::new(ResponsesConfig::new(
                    self.base_url.clone(),
                    self.api_key.clone(),
                ))?;
                if let Some(credentials) = credentials {
                    client = client.with_credentials(credentials);
                }
                if let Some(roots) = &self.ca_roots {
                    client = client.with_extra_roots(roots)?;
                }
                let mut client = client.with_prompt_cache_key(cache_key);
                if let Some(window) = self.background_window {
                    client = client.with_background_window(window);
                }
                if self.batch {
                    client = client.with_batch(adam_model_responses::BatchOptions::default());
                }
                if let Some(window) = self.context_window {
                    client = client.with_context_window(self.alias.clone(), window);
                }
                if let Some(limits) = &self.images {
                    client = client.with_input_modalities(
                        self.alias.clone(),
                        InputModalities::with_images(limits.clone()),
                    );
                }
                if let Some(extra) = &self.extra_body {
                    client = client.with_extra_body(extra.clone())?;
                }
                client = client.with_profiles(self.profiles.clone());
                Ok(std::sync::Arc::new(client))
            }
            Wire::Anthropic => {
                let mut config = AnthropicConfig::new(self.base_url.clone(), self.api_key.clone());
                config.auth = self.anthropic_auth;
                config.version.clone_from(&self.anthropic_version);
                let mut client = AnthropicClient::new(config)?;
                if self.batch {
                    client = client.with_message_batches();
                }
                if let Some(credentials) = credentials {
                    client = client.with_credentials(credentials);
                }
                if let Some(roots) = &self.ca_roots {
                    client = client.with_extra_roots(roots)?;
                }
                if let Some(window) = self.context_window {
                    client = client.with_context_window(self.alias.clone(), window);
                }
                if let Some(limits) = &self.images {
                    client = client.with_input_modalities(
                        self.alias.clone(),
                        InputModalities::with_images(limits.clone()),
                    );
                }
                if let Some(extra) = &self.extra_body {
                    client = client.with_extra_body(extra.clone())?;
                }
                client = client.with_profiles(self.profiles.clone());
                Ok(std::sync::Arc::new(client))
            }
        }
    }

    /// What authorises the model calls: the device grant, the injector (the run's id and the
    /// person's envelope with its binding), or `None` for the plain key.
    fn credentials(&self) -> Result<Option<adam_model::DynCredentials>, OpenAiConfigError> {
        let mut credentials: Option<adam_model::DynCredentials> = None;
        if let Some(grant) = &self.device_grant {
            // The code is asked for now, so the person can sign in before the first run.
            grant.start();
            credentials = Some(std::sync::Arc::new(grant.clone()));
        }
        if self.injected_run {
            credentials = Some(std::sync::Arc::new(adam_model::InjectedRun::new()));
        }
        if self.leaf_signed {
            // Never a call without a signature: a client without a leaf is not built.
            let signing = self.signing.clone().ok_or(OpenAiConfigError::NoLeaf)?;
            credentials = Some(std::sync::Arc::new(crate::leaf::LeafSigned::new(signing)));
        }
        Ok(credentials)
    }

    /// The process's leaf, which a client built for `MODEL_AUTH=leaf` signs with. The binary starts
    /// it ([`Signing::start`](crate::Signing::start)) and gives it before [`client`](Self::client).
    #[must_use]
    pub fn with_signing(mut self, signing: Option<crate::Signing>) -> Self {
        self.signing = signing;
        self
    }

    /// Whether an endpoint that is not reachable parks the run instead of failing the call: the
    /// calls go through a gateway that checks them (the injector, or the process's own leaf).
    #[must_use]
    pub fn parks_when_unreachable(&self) -> bool {
        self.injected_run || self.leaf_signed
    }
}
