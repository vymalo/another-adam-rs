//! The keys both agent binaries read: one row for each variable the shared parsers ask for (ADR 0099,
//! slice C2).
//!
//! The rows are [`adam_config::Key`]s: the dotted snake_case key of the configuration file, today's
//! variable name, the kind of its value, whether it is a secret, and the built-in default where the
//! parser's own default is a constant (a test proves the two agree). `adam-coder` and `adam-agent`
//! add their own rows to these and hand the table to the loader.
//!
//! A deprecated alias ([`DEPRECATED_ALIASES`]) and a removed variable have no key: they are read from the
//! process environment alone, as before.

use adam_config::{Key, Kind};

/// Deprecated aliases of a variable in [`KEYS`], and the retired signing variables
/// ([`RETIRED_PREFIXES`]). They have no key, so a file never sets one, and
/// [`lookup`](crate::settings::lookup) reads them from the process environment. An alias works as
/// it always did (a warning at startup names the new variable); a retired variable is refused at
/// startup, naming it (ADR 0104).
pub const DEPRECATED_ALIASES: &[&str] = &[
    // Retired by the owner (2026-12-06): `A2A_BINDINGS` names the bindings; setting this is refused by name (config.rs).
    "A2A_STANDARD",
    "MODEL_CONTEXT_WINDOW",
    "ADAM_PG_POOL_SIZE",
    "ADAM_PG_STATEMENT_TIMEOUT_MS",
    "TURN_SIGNING_KEY_FILE",
    "TURN_SIGNING_KEY_ID",
    "TURN_VERIFY_KEYS_FILE",
    "RUN_CERT_ISSUER",
    "RUN_CERT_OPENBAO_MOUNT",
    "RUN_CERT_OPENBAO_ROLE",
    "RUN_CERT_OPENBAO_AUTH_MOUNT",
    "RUN_CERT_OPENBAO_AUTH_ROLE",
    "RUN_CERT_ISSUER_URL",
    "RUN_CERT_TOKEN_FILE",
    "RUN_CERT_CA_FILE",
    "RUN_CERT_RENEW_FRACTION",
];

/// The name prefixes of the retired model-call signing variables in [`DEPRECATED_ALIASES`]: the
/// owner's decision of 2026-12-03 retired adam's own signature of a model call, and a deployment
/// that still sets one must hear it.
pub const RETIRED_PREFIXES: &[&str] = &["TURN_", "RUN_CERT_"];

const fn k(key: &'static str, var: &'static str, kind: Kind) -> Key {
    Key::new(key, var, kind)
}

/// The rows both binaries share, in the order of the reference page
/// (`docs/reference/environment.md`).
pub const KEYS: &[Key] = &[
    // The store and the process.
    k("role", "ROLE", Kind::String).default_value("all"),
    k("database.url", "DATABASE_URL", Kind::String).url_password(),
    k(
        "database.direct_url",
        "ADAM_DATABASE_DIRECT_URL",
        Kind::String,
    )
    .url_password(),
    // No default on the two that have a deprecated alias: the alias is read only when the new
    // name is unset, so a default would hide it.
    k(
        "database.pool.max_connections",
        "ADAM_DATABASE_POOL_MAX_CONNECTIONS",
        Kind::Int,
    ),
    k(
        "database.pool.min_connections",
        "ADAM_DATABASE_POOL_MIN_CONNECTIONS",
        Kind::Int,
    )
    .default_value("0"),
    k(
        "database.pool.acquire_timeout_ms",
        "ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS",
        Kind::Int,
    )
    .default_value("30000"),
    k(
        "database.pool.idle_timeout_ms",
        "ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS",
        Kind::Int,
    )
    .default_value("0"),
    k(
        "database.pool.max_lifetime_ms",
        "ADAM_DATABASE_POOL_MAX_LIFETIME_MS",
        Kind::Int,
    )
    .default_value("0"),
    k(
        "database.statement_timeout_ms",
        "ADAM_DATABASE_STATEMENT_TIMEOUT_MS",
        Kind::Int,
    ),
    k("store.write_path", "ADAM_STORE_WRITE_PATH", Kind::String).default_value("direct"),
    // The A2A server.
    k("a2a.bearer_tokens", "A2A_BEARER_TOKENS", Kind::List).secret(),
    k("a2a.public_url", "PUBLIC_URL", Kind::String),
    k("a2a.catalog", "A2A_CATALOG", Kind::Json),
    k("a2a.listen_addr", "LISTEN_ADDR", Kind::String).default_value("0.0.0.0:8080"),
    k("activity.listen_addr", "ACTIVITY_LISTEN_ADDR", Kind::String),
    k(
        "activity.bearer_tokens",
        "ACTIVITY_BEARER_TOKENS",
        Kind::List,
    )
    .secret(),
    // What a process runs and may spend.
    k("workers", "WORKERS", Kind::Int).default_value("4"),
    k(
        "limits.max_parallel_tool_calls",
        "MAX_PARALLEL_TOOL_CALLS",
        Kind::Int,
    )
    .default_value("10"),
    k(
        "limits.max_run_continuations",
        "MAX_RUN_CONTINUATIONS",
        Kind::Int,
    )
    .default_value("3"),
    k("hooks.file", "ADAM_HOOKS_FILE", Kind::String),
    k("hooks.allow_programs", "HOOKS_ALLOW_PROGRAMS", Kind::Bool).default_value("false"),
    k(
        "limits.max_tool_calls_in_flight",
        "MAX_TOOL_CALLS_IN_FLIGHT",
        Kind::Int,
    )
    .default_value("4"),
    k("limits.max_model_calls", "MAX_MODEL_CALLS", Kind::Int).default_value("2"),
    k("limits.max_processes", "MAX_PROCESSES", Kind::Int).default_value("4"),
    k("limits.max_git_processes", "MAX_GIT_PROCESSES", Kind::Int).default_value("2"),
    // A size (`2GB`) or a number of bytes, and cores (`1.5`) or millicores (`500m`): strings.
    k(
        "limits.command_memory_max",
        "COMMAND_MEMORY_MAX",
        Kind::String,
    ),
    k("limits.command_cpu_max", "COMMAND_CPU_MAX", Kind::String),
    k(
        "limits.thread_tools_max_call_secs",
        "THREAD_TOOLS_MAX_CALL_SECS",
        Kind::Int,
    )
    .default_value("3600"),
    k(
        "model.tokens_per_minute",
        "MODEL_TOKENS_PER_MINUTE",
        Kind::Int,
    ),
    k("session.max_open", "SESSION_MAX_OPEN", Kind::Int).default_value("16"),
    // No default: unset is cut down to `SESSION_MAX_OPEN`.
    k("session.max_working", "SESSION_MAX_WORKING", Kind::Int),
    k("session.max_rounds", "SESSION_MAX_ROUNDS", Kind::Int).default_value("20"),
    k("session.idle_days", "SESSION_IDLE_DAYS", Kind::Int).default_value("7"),
    // A number of days or `off`: a string, so write `"30"`.
    k("retention.days", "RUN_RETENTION_DAYS", Kind::String).default_value("90"),
    k(
        "retention.sweep_secs",
        "RUN_RETENTION_SWEEP_SECS",
        Kind::Int,
    )
    .default_value("3600"),
    k("worker_id", "WORKER_ID", Kind::String),
    // The model.
    k("model.base_url", "MODEL_BASE_URL", Kind::String),
    // May be empty (a local server needs no key), and a secret when it is not.
    k("model.api_key", "MODEL_API_KEY", Kind::String)
        .secret()
        .allow_empty(),
    k("model.wire", "MODEL_WIRE", Kind::String).default_value("responses"),
    // The Messages wire's own settings: a problem on another wire, so no default is assumed here.
    k("model.anthropic.auth", "MODEL_ANTHROPIC_AUTH", Kind::String),
    k(
        "model.anthropic.version",
        "MODEL_ANTHROPIC_VERSION",
        Kind::String,
    ),
    // No default: `leaf` when `LEAF_SOURCE` is set, else `key`.
    k("model.auth", "MODEL_AUTH", Kind::String),
    k("model.ca_file", "MODEL_CA_FILE", Kind::String),
    // Whole seconds, or a number with `s`, `m`, `h` or `d`: a string.
    k("model.park_limit", "MODEL_PARK_LIMIT", Kind::String).default_value("24h"),
    k("model.switch_confirm", "MODEL_SWITCH_CONFIRM", Kind::String).default_value("on"),
    // ADR 0098, slice D1: what a call may wait for. A word each; an unknown one is exit 78.
    k(
        "model.urgency.ceiling",
        "MODEL_URGENCY_CEILING",
        Kind::String,
    )
    .default_value("bulk"),
    k(
        "model.urgency.fallback",
        "MODEL_URGENCY_FALLBACK",
        Kind::String,
    )
    .default_value("nearest"),
    // ADR 0098: which of the tier and off-peak hours a deferred call tries first when both are on.
    k(
        "model.urgency.deferred_order",
        "MODEL_URGENCY_DEFERRED_ORDER",
        Kind::String,
    )
    .default_value("tier-first"),
    k(
        "model.urgency.retention",
        "MODEL_URGENCY_RETENTION",
        Kind::String,
    )
    .default_value("allow"),
    // ADR 0098, slice D10: `off`, `soonest`, `2h` or `8h`; background mode on the Responses wire.
    k(
        "model.background_window",
        "MODEL_BACKGROUND_WINDOW",
        Kind::String,
    )
    .default_value("off"),
    // ADR 0098, slices D4, D5 and D7: the mechanisms the deployment turns on, all off by default. A
    // default would make the refusals below (a tier budget without a
    // tier) fire on every deployment, so only `batch`, which is off, has one.
    k("model.batch", "MODEL_BATCH", Kind::Bool).default_value("false"),
    k("model.service_tier", "MODEL_SERVICE_TIER", Kind::String),
    k(
        "model.tier_budget.retries",
        "MODEL_TIER_BUDGET_RETRIES",
        Kind::Int,
    ),
    // A time (`500ms`, `2s`, `1m`): a string.
    k(
        "model.tier_budget.backoff",
        "MODEL_TIER_BUDGET_BACKOFF",
        Kind::String,
    ),
    k(
        "model.tier_budget.max_wait",
        "MODEL_TIER_BUDGET_MAX_WAIT",
        Kind::String,
    ),
    // Whole seconds, or a number with `s`, `m`, `h` or `d`: a string. No default: unset is the
    // mechanism's own window (24h for a batch).
    k("model.job_max_wait", "MODEL_JOB_MAX_WAIT", Kind::String),
    // ADR 0098, slice D8: `<days> <hh:mm-hh:mm,...> UTC`; no default (unset declares no off-peak mechanism).
    k("model.peak_hours", "MODEL_PEAK_HOURS", Kind::String),
    // ADR 0098, slice D6: `deepinfra`, `openrouter` or `together`; unset holds the client to nothing.
    k("model.provider", "MODEL_PROVIDER", Kind::String),
    k("model.oauth.issuer", "MODEL_OAUTH_ISSUER", Kind::String),
    k(
        "model.oauth.client_id",
        "MODEL_OAUTH_CLIENT_ID",
        Kind::String,
    ),
    k("model.oauth.scope", "MODEL_OAUTH_SCOPE", Kind::String),
    k("model.alias", "MODEL", Kind::String),
    k("model.aliases_file", "MODEL_ALIASES_FILE", Kind::String),
    k("model.extra_body", "MODEL_EXTRA_BODY", Kind::Json),
    k("model.echo_reasoning", "MODEL_ECHO_REASONING", Kind::String),
    k(
        "model.prompt_cache_key",
        "MODEL_PROMPT_CACHE_KEY",
        Kind::String,
    )
    .default_value("off"),
    // No default: it has a deprecated alias.
    k(
        "model.context_window",
        "DEFAULT_MODEL_CONTEXT_WINDOW",
        Kind::Int,
    ),
    k(
        "model.input_modalities",
        "MODEL_INPUT_MODALITIES",
        Kind::List,
    )
    .default_value("text"),
    // No default on the four image limits: setting any of them without `image` in the input
    // modalities is exit 78, so a default would refuse every text-only model.
    k("model.image.max_bytes", "MODEL_IMAGE_MAX_BYTES", Kind::Int),
    k("model.image.max_count", "MODEL_IMAGE_MAX_COUNT", Kind::Int),
    k("model.image.max_side", "MODEL_IMAGE_MAX_SIDE", Kind::Int),
    k("model.image.sources", "MODEL_IMAGE_SOURCES", Kind::List),
    k(
        "model.output_modalities",
        "MODEL_OUTPUT_MODALITIES",
        Kind::List,
    )
    .default_value("text"),
    // MCP.
    k("mcp.allow_stdio", "MCP_ALLOW_STDIO", Kind::Bool).default_value("false"),
    k("mcp.allow_insecure", "MCP_ALLOW_INSECURE", Kind::Bool).default_value("false"),
    k("mcp.allow_url_vars", "MCP_ALLOW_URL_VARS", Kind::Bool).default_value("false"),
    k("mcp.max_call_secs", "MCP_MAX_CALL_SECS", Kind::Int).default_value("900"),
    k("mcp.ca_file", "MCP_CA_FILE", Kind::String),
    // The process's own leaf (ADR 0109): where it comes from, read by every profile. The issuer's address has no
    // default: the chart names it, and `LEAF_SOURCE=none` is a local run.
    k("leaf.source", "LEAF_SOURCE", Kind::String).default_value("none"),
    k("leaf.issuer.url", "LEAF_ISSUER_URL", Kind::String),
    k("leaf.issuer.audience", "LEAF_ISSUER_AUDIENCE", Kind::String).default_value("another-idp"),
    k("leaf.token_path", "LEAF_TOKEN_PATH", Kind::String)
        .default_value("/var/run/secrets/another/issuer/token"),
    k("leaf.chain_file", "LEAF_CHAIN_FILE", Kind::String),
    k("leaf.key_file", "LEAF_KEY_FILE", Kind::String),
    // The check of a call on `/rpc` and who the user is (ADR 0108, 0110). No default for the URL (no `/rpc` without it) nor for
    // the replay prefix (`agent:<name>:`: the name is the agent's).
    k("verify.redis.url", "VERIFY_REDIS_URL", Kind::String).url_password(),
    k("verify.redis.cluster", "VERIFY_REDIS_CLUSTER", Kind::Bool).default_value("false"),
    k("verify.redis.ca_file", "VERIFY_REDIS_CA_FILE", Kind::String),
    k(
        "verify.records_prefix",
        "VERIFY_RECORDS_PREFIX",
        Kind::String,
    )
    .default_value("edge:"),
    k("verify.replay_prefix", "VERIFY_REPLAY_PREFIX", Kind::String),
    k("verify.idp_key", "VERIFY_IDP_KEY", Kind::String),
    k("identity.mode", "IDENTITY_MODE", Kind::String).default_value("stamp"),
    k(
        "identity.prompt_audience",
        "IDENTITY_PROMPT_AUDIENCE",
        Kind::String,
    ),
    k("identity.agent_names", "IDENTITY_AGENT_NAMES", Kind::List),
    // Logs and traces. A blank `RUST_LOG` is a value (the empty filter), as it always was.
    k("log.filter", "RUST_LOG", Kind::String).allow_empty(),
    k("otel.endpoint", "OTEL_EXPORTER_OTLP_ENDPOINT", Kind::String),
    k("otel.service_name", "OTEL_SERVICE_NAME", Kind::String).default_value("adam"),
    // Optional A2A features.
    k("a2a.push.allowed_urls", "A2A_PUSH_ALLOWED_URLS", Kind::List),
    k(
        "a2a.push.allow_private",
        "A2A_PUSH_ALLOW_PRIVATE",
        Kind::Bool,
    )
    .default_value("false"),
    k(
        "a2a.push.give_up_after_secs",
        "A2A_PUSH_GIVE_UP_AFTER_SECS",
        Kind::Int,
    )
    .default_value("3600"),
    k(
        "a2a.push.request_timeout_secs",
        "A2A_PUSH_REQUEST_TIMEOUT_SECS",
        Kind::Int,
    )
    .default_value("15"),
    k(
        "a2a.card_signing.key_file",
        "A2A_CARD_SIGNING_KEY_FILE",
        Kind::String,
    ),
    k(
        "a2a.card_signing.key_id",
        "A2A_CARD_SIGNING_KEY_ID",
        Kind::String,
    ),
    k("a2a.card_signing.jku", "A2A_CARD_SIGNING_JKU", Kind::String),
    k("a2a.bindings", "A2A_BINDINGS", Kind::List),
    k("a2a.docs", "A2A_DOCS", Kind::Bool).default_value("false"),
    k("a2a.schedules", "A2A_SCHEDULES", Kind::Bool).default_value("false"),
    k(
        "a2a.schedules_max_per_caller",
        "A2A_SCHEDULES_MAX_PER_CALLER",
        Kind::Int,
    )
    .default_value("20"),
    k(
        "a2a.schedules_min_interval_secs",
        "A2A_SCHEDULES_MIN_INTERVAL_SECS",
        Kind::Int,
    )
    .default_value("60"),
    k(
        "a2a.schedules_max_prompt_bytes",
        "A2A_SCHEDULES_MAX_PROMPT_BYTES",
        Kind::Int,
    )
    .default_value("16384"),
    k("a2a.memory", "A2A_MEMORY", Kind::Bool).default_value("false"),
    k("a2a.resources", "A2A_RESOURCES", Kind::Bool).default_value("true"),
    k(
        "a2a.resources_bearer_tokens",
        "A2A_RESOURCES_BEARER_TOKENS",
        Kind::List,
    )
    .secret(),
    k("notify.local_only", "NOTIFY_LOCAL_ONLY", Kind::Bool).default_value("false"),
    k(
        "uploads.inline_max_bytes",
        "UPLOADS_INLINE_MAX_BYTES",
        Kind::Int,
    ),
    k("locale.default", "DEFAULT_LOCALE", Kind::String),
    // `identity/v1` (ADR 0072): `off`, `optional` or `required`.
    k("person.mode", "PERSON_MODE", Kind::String).default_value("off"),
    k("person.required", "PERSON_REQUIRED", Kind::Bool).default_value("false"),
    k("person.issuer", "PERSON_ISSUER", Kind::String),
    k("person.audience", "PERSON_AUDIENCE", Kind::String),
    k("person.jwks_url", "PERSON_JWKS_URL", Kind::String),
    k("person.ca_file", "PERSON_CA_FILE", Kind::String),
    // The agent's lease key (ADR 0072, the access check): a file path, or the secret itself.
    k(
        "person.lease_key_file",
        "PERSON_LEASE_KEY_FILE",
        Kind::String,
    ),
    k("person.lease_key", "PERSON_LEASE_KEY", Kind::String).secret(),
    // The agent folder, the memory and the export, read by both binaries.
    k("agent.dir", "ADAM_AGENT_DIR", Kind::String),
    k("agent.extra_mcp_file", "ADAM_EXTRA_MCP_FILE", Kind::String),
    // `on` or `off` (YAML 1.2 reads them as strings, so they need no quoting).
    k("memory.si", "SI_MEMORY", Kind::String).default_value("on"),
    k("memory.si_dir", "SI_MEMORY_DIR", Kind::String),
    // A Redis or MongoDB URL: a secret when it carries a password.
    k("memory.url", "MEMORY_URL", Kind::String).url_password(),
    k("memory.promotion.mode", "MEMORY_PROMOTION", Kind::String).default_value("off"),
    k(
        "memory.promotion.schedule",
        "MEMORY_PROMOTION_SCHEDULE",
        Kind::String,
    ),
    k("memory.promotion.url", "MEMORY_PROMOTION_URL", Kind::String),
    k(
        "memory.promotion.token",
        "MEMORY_PROMOTION_TOKEN",
        Kind::String,
    )
    .secret(),
    k(
        "memory.promotion.timeout",
        "MEMORY_PROMOTION_TIMEOUT",
        Kind::String,
    ),
    k(
        "memory.promotion.label_key",
        "MEMORY_PROMOTION_LABEL_KEY",
        Kind::String,
    )
    .secret(),
    // The built-in pass's own judge (ADR 0096): a model of its own, all or nothing. The key may be
    // empty, for a gateway without auth, so a blank value is kept, not read as unset.
    k(
        "memory.promotion.reviewer.model",
        "MEMORY_PROMOTION_REVIEWER_MODEL",
        Kind::String,
    ),
    k(
        "memory.promotion.reviewer.base_url",
        "MEMORY_PROMOTION_REVIEWER_BASE_URL",
        Kind::String,
    ),
    k(
        "memory.promotion.reviewer.api_key",
        "MEMORY_PROMOTION_REVIEWER_API_KEY",
        Kind::String,
    )
    .secret()
    .allow_empty(),
    k(
        "memory.promotion.reviewer.wire",
        "MEMORY_PROMOTION_REVIEWER_WIRE",
        Kind::String,
    ),
    // Set and empty is an error today (`export`), so a blank value is kept, not read as unset.
    k("export.pseudonym_key", "EXPORT_PSEUDONYM_KEY", Kind::String)
        .secret()
        .allow_empty(),
];
