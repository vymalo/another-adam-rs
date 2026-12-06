//! The configuration every agent binary shares, read from the environment.
//!
//! | Variable | Meaning | Default |
//! |---|---|---|
//! | `ROLE` | what this process runs: `all`, `control-plane` or `worker` ([`adam_host::Role`]) | `all` |
//! | `DATABASE_URL` | the run store: `postgres://`/`postgresql://`, `mongodb://`/`mongodb+srv://` or `sqlite://<path>` (one file, one process; `ROLE=all` only) | required |
//! | `ADAM_DATABASE_DIRECT_URL`, `ADAM_DATABASE_POOL_*`, `ADAM_DATABASE_STATEMENT_TIMEOUT_MS` | the direct URL, the pool and the per-transaction statement timeout, Postgres only; the table is in [`database`](crate::database) (`ADAM_PG_POOL_SIZE` and `ADAM_PG_STATEMENT_TIMEOUT_MS` are deprecated aliases) | the pre-setting behaviour |
//! | `NOTIFY_LOCAL_ONLY` | `true`/`1` or `false`/`0`: keep this process's run events local, without `NOTIFY` (one process; `ROLE=all`, one pod); signals still cross. Never detected ([`ServiceConfig::notify_local_only`]) | `false` |
//! | `A2A_BEARER_TOKENS` | comma-separated tokens accepted by the A2A server | required for `all` and `control-plane`, non-empty (fail closed) |
//! | `PUBLIC_URL` | URL clients reach the JSON-RPC endpoint at (agent card) | required for `all` and `control-plane` |
//! | `A2A_PUSH_ALLOWED_URLS` | turns A2A push notifications **on** and says which webhooks they may reach: comma-separated URL prefixes (`https://hooks.example.com/a2a/`) or hosts (`hooks.example.com`, `*.example.com`, `host:8443`) ([`PushSettings`]) | unset: push notifications are off, the card says so |
//! | `A2A_PUSH_ALLOW_PRIVATE` | also allow webhooks on loopback, private and link-local addresses, and `http` to loopback: **for development only** | `false` |
//! | `A2A_PUSH_GIVE_UP_AFTER_SECS` | how long one notification may keep failing before delivery to that webhook is abandoned (1 to 604800) | `3600` |
//! | `A2A_PUSH_REQUEST_TIMEOUT_SECS` | how long one request to a webhook may take (1 to 120) | `15` |
//! | `A2A_CARD_SIGNING_KEY_FILE` | a PKCS#8 PEM private key (ECDSA P-256 or Ed25519) that signs the agent card; mount it from a Secret ([`CardSigning`]) | unset: the card is unsigned |
//! | `A2A_CARD_SIGNING_KEY_ID` | the `kid` of the signature | the key's RFC 7638 thumbprint |
//! | `A2A_CARD_SIGNING_JKU` | the `jku` (URL of the key set) in the signature header; the server serves the key set at `/.well-known/jwks.json` | unset: no `jku` |
//! | `A2A_CATALOG` | the public API catalogue at `/.well-known/api-catalog` (RFC 9727), as a JSON object (`a2a.catalog` in the file): `base_url`, `apis`, `catalogs`, `max_age_secs` ([`A2aSettings::catalog`]) | unset: the A2A endpoint at the origin of `PUBLIC_URL` |
//! | `A2A_BINDINGS` | the A2A bindings this agent serves, a comma-separated list of `signed` (its own API: CrateStack procedures on `/rpc`, on the compact signed wire, checked against the identity provider's records, so it needs `VERIFY_REDIS_URL` and `VERIFY_IDP_KEY`) and `standard` (the standard A2A bindings for callers that are not ours: JSON-RPC at `POST /` and HTTP+JSON, behind `A2A_BEARER_TOKENS`); either, both or none, each independent of the other, and the card lists exactly the interfaces served. The aliases of earlier drafts are served in no case. Replaces `A2A_STANDARD` (ADR 0108, amended 2026-12-06), which is refused ([`A2aSettings::signed`], [`A2aSettings::standard`]) | empty: none |
//! | `A2A_DOCS` | Swagger UI at `/docs` and the OpenAPI document at `/openapi.json`, both public (the calls still need a token); they document the standard bindings, so `true` needs `standard` in `A2A_BINDINGS` ([`A2aSettings::docs`]) | `false` |
//! | `A2A_SCHEDULES` | lists the `schedules/v1` extension and lets a caller create, list and delete schedules of their own; each firing is a task of that caller's ([`SchedulesSettings`]) | `false` |
//! | `A2A_SCHEDULES_MAX_PER_CALLER` | the most open schedules one caller may have (1 to 1000) | `20` |
//! | `A2A_SCHEDULES_MIN_INTERVAL_SECS` | the shortest gap between two firings of a caller's `cron`, and the shortest `after` (1 to 86400) | `60` |
//! | `A2A_SCHEDULES_MAX_PROMPT_BYTES` | the most bytes of a caller's schedule prompt (1 to 1048576) | `16384` |
//! | `LISTEN_ADDR` | bind address: the A2A server, or for `worker` its `/healthz` listener | `0.0.0.0:8080` |
//! | `ACTIVITY_LISTEN_ADDR` | turns on the **activity listener**: a bind address that serves `GET /internal/activity` and nothing else, behind `ACTIVITY_BEARER_TOKENS`; the A2A port then stops serving the route ([`ActivitySettings`]). Read by every role; it must differ from `LISTEN_ADDR` | unset: the route stays on `LISTEN_ADDR` behind `A2A_BEARER_TOKENS` (**deprecated**) |
//! | `ACTIVITY_BEARER_TOKENS` | comma-separated tokens the activity listener accepts, none of them an A2A token; required with `ACTIVITY_LISTEN_ADDR` (fail closed: exit 78), refused without it | unset |
//! | `WORKERS` | runs advanced concurrently by this process | `4` |
//! | `MAX_PARALLEL_TOOL_CALLS` | the most tool calls of one model turn that run at the same time, 1 to 32 (`1` is one at a time); an agent file's `limits.max_parallel` may lower it for that agent; read by the roles that run workers ([`WorkerSettings::max_parallel_tool_calls`]), which refuse a bad value; **every role also reads it, leniently** (a bad value is the default and no problem), because a control plane holds a person's `start.config` to the same bound ([`SessionSettings::max_parallel_tool_calls`]) | `10` |
//! | `MAX_TOOL_CALLS_IN_FLIGHT` | the most tool calls of the whole process that run at the same time, 1 to 256: the process's pool, inside which `MAX_PARALLEL_TOOL_CALLS` still bounds one turn (ADR 0065) | `4` |
//! | `MAX_RUN_CONTINUATIONS` | the most times `run.ending` hooks may keep one run going, 0 to 20 (ADR 0050); anything else is exit 78 | `3` |
//! | `ADAM_HOOKS_FILE` | the deployment's hook programs (ADR 0050, slice P2a): a JSON file with `programs`, each `{name, command, args?, env?, agents?, points?, deadlineMs?}`; refused unless `HOOKS_ALLOW_PROGRAMS=true`, and a file under a directory the agent works on is refused ([`HooksSettings`](crate::HooksSettings)) | unset (no program) |
//! | `HOOKS_ALLOW_PROGRAMS` | `true` lets this process run hook programs at all; a file that names one without it is exit 78 | `false` |
//! | `MAX_MODEL_CALLS` | the most model calls in flight in the process, 1 to 64 (ADR 0065) | `2` |
//! | `MAX_PROCESSES` | the most commands (`run`, `run_command`, checks, background commands, language servers) of the whole process at once, 1 to 256; a command waits for a seat, then the tool says so and the run retries (ADR 0065) | `4` |
//! | `MAX_GIT_PROCESSES` | the most git processes at once, 1 to 64 (ADR 0065) | `2` |
//! | `COMMAND_MEMORY_MAX` | the memory one command may use: bytes, or `512MiB`, `2GB` (binary units), at least 64 MiB; over it the OS stops the command and the tool says "stopped: memory limit" | a quarter of the RAM, at most 8 GB |
//! | `COMMAND_CPU_MAX` | the CPU one command may use: cores (`2`, `1.5`) or millicores (`500m`), at least `100m`; needs a systemd user manager that delegates the `cpu` controller | half the cores, at least 1 |
//! | `MODEL_TOKENS_PER_MINUTE` | the model's tokens per minute, charged to a bucket the whole process shares (1 to 100000000); unset meters none | unset |
//! | `SESSION_MAX_OPEN` | the most sessions (a subagent that runs in the background) of one conversation open at once, 1 to 100; read by **every role**; the root agent's `limits.max_open_sessions` may lower it ([`SessionSettings::limits`]) | `16` |
//! | `SESSION_MAX_WORKING` | the most rounds of one conversation working at once, 1 to 32 and at most `SESSION_MAX_OPEN`; `limits.max_working_sessions` may lower it | `4` |
//! | `SESSION_MAX_ROUNDS` | the most rounds one session may have, 2 to 200; `limits.max_session_rounds` may lower it | `20` |
//! | `SESSION_IDLE_DAYS` | days a kept-open session may sit idle before it reads closed, 1 to 365; the same on every process that serves one store ([`SessionSettings::idle_ttl`]) | `7` |
//! | `WORKER_ID` | stable identity of this worker (the lease identity; the run owner for a binary that pins runs); letters, digits, `.`, `_`, `-` | random per process |
//! | `MODEL_BASE_URL` | OpenAI-compatible gateway, with its `/v1` prefix ([`ModelConfig`]) | required for `all` and `worker` |
//! | `MODEL_WIRE` | the protocol the gateway is spoken to in (ADR 0097): `responses` (`POST /responses`) or `chat` (`POST /chat/completions`); `anthropic` is not built yet and, like any other word, is a startup error. A setting that only fits `chat` (`MODEL_ECHO_REASONING`, a chat-only member of `MODEL_EXTRA_BODY`, a profile's `thinking_budget`) is a startup error on `responses`, never ignored ([`ModelConfig::wire`]). **Breaking:** the default flipped from Chat Completions to `responses`; a gateway that speaks only Chat Completions needs `MODEL_WIRE=chat` | `responses` |
//! | `MODEL_API_KEY` | bearer token for it (may be empty for local servers) | required for `all` and `worker`, unless `MODEL_AUTH=device`, `injector` or `leaf` |
//! | `MODEL_AUTH` | `key` (the token of `MODEL_API_KEY`), `device`: the process signs in to an OAuth 2.0 issuer with the device grant and renews its token (ADR 0058, [`ModelConfig::device_grant`]); the code and the link are a `WARN` log line at startup; or `injector`: no key, every model call carries `X-Run-Id: <root run id>` and no `Authorization`, for an injector in front of the model that adds the run's credential (ADR 0067, [`ModelConfig::injected_run`]). or `leaf` (ADR 0109): the process signs the body of every model call with the leaf it holds in memory ([`ModelConfig::leaf_signed`], [`crate::leaf::LeafSigned`]) and sends no key. With `device`, `injector` or `leaf`, `MODEL_API_KEY` must be unset or empty. Unset, it is `leaf` when `LEAF_SOURCE` is set and `key` otherwise; `leaf` without a leaf source is a startup error | `leaf` with a leaf source, else `key` |
//! | `LEAF_SOURCE` | where the process gets the leaf it signs with (ADR 0109, [`LeafConfig`](crate::LeafConfig)): `issuer` (a CSR and the pod's projected service-account token to the deployment's issuer, renewed at two thirds of the leaf's life), `files` (a PEM chain and its PKCS#8 key, for tests and operators with their own tooling) or `none` (no leaf: the process signs nothing and its readiness does not depend on one). Any other word is a startup error | `none` |
//! | `LEAF_ISSUER_URL` | with `LEAF_SOURCE=issuer`: the issuer's in-cluster address, an absolute `http` or `https` URL | required with `issuer` |
//! | `LEAF_ISSUER_AUDIENCE` | with `LEAF_SOURCE=issuer`: the issuer's name, the audience of the projected token | `another-idp` |
//! | `LEAF_TOKEN_PATH` | with `LEAF_SOURCE=issuer`: where the kubelet projects the service-account token (read at every request) | `/var/run/secrets/another/issuer/token` |
//! | `LEAF_CHAIN_FILE`, `LEAF_KEY_FILE` | with `LEAF_SOURCE=files`: the PEM chain (leaf first) and the leaf's PKCS#8 PEM key | required with `files` |
//! | `MODEL_SWITCH_CONFIRM` | whether a run asks its person before its first call on another model, gateway or wire than its last call's (ADR 0097, amended 2026-11-29): `on` parks the run on a question that says what the switch costs and calls the new binding only after a yes (any other answer keeps the old model); `off` says what it costs and goes on. A switch nobody chose (the locked-model fallback) and a run nobody can answer never wait. Any other word is a startup error ([`ModelConfig::switch_confirm`]) | `on` |
//! | `MODEL_URGENCY_CEILING`, `MODEL_URGENCY_DEFERRED_ORDER`, `MODEL_URGENCY_FALLBACK`, `MODEL_URGENCY_RETENTION` | what a model call may wait for (ADR 0098, slices D1 and D10: a firing of a schedule asks for `deferred`, an agent folder's `urgency:` for what it says, and a person's turn is always `interactive`): `MODEL_URGENCY_CEILING` is the laziest urgency allowed, `interactive`, `deferred` or `bulk` (`bulk` is no ceiling); `MODEL_URGENCY_DEFERRED_ORDER` is which of the service tier and off-peak hours a deferred call tries first when both are on, `tier-first` or `off-peak-first`; `MODEL_URGENCY_FALLBACK` is what a call does when its client cannot serve the urgency asked, `nearest` (the nearest more immediate level, with a log line and a note in the usage report) or `fail` (refused with class `Unsupported`); `MODEL_URGENCY_RETENTION` is `allow` or `forbid` (never a mechanism that keeps data at the provider). Any other word is a startup error ([`ModelConfig::urgency`]) | `bulk`, `tier-first`, `nearest`, `allow` |
//! | `MODEL_BACKGROUND_WINDOW` | whether a deferred model call is served as an OpenAI **background response** and how long the provider may take (ADR 0098, slices D2 and D10): `off` (the default: the client serves the stream only, so nothing is deferred and a firing of a schedule runs as a chat turn does, with a log line and a note in its usage report), `soonest`, `2h` or `8h`. Only on `MODEL_WIRE=responses`; OpenAI keeps a background response for a while even with `store: false`, which `MODEL_URGENCY_RETENTION=forbid` refuses. Any other word is a startup error ([`ModelConfig::background_window`]) | `off` |
//! | `MODEL_PROVIDER` | which provider's own terms the endpoint is held to (ADR 0098, slice D6): `deepinfra`, `openrouter` or `together` (a table of what each offers, with its source and the day it was read, is in `adam_model`'s `provider` module). Set, the client serves **no more than the provider offers**: a wire the provider is not declared to speak (DeepInfra with `MODEL_WIRE=responses`: its batch endpoints exclude it and its Responses support is *unverified*), a `MODEL_BATCH`, `MODEL_BACKGROUND_WINDOW` or `MODEL_SERVICE_TIER` it does not offer in the shape the client sends (OpenRouter's and Together's batch are their own APIs; only DeepInfra has `flex`) is a startup error, never a 404 at the provider. Any other word is a startup error ([`ModelConfig::provider`]) | unset: nothing narrows the client |
//! | `MODEL_PEAK_HOURS` | the upstream's peak hours, so a deferred model call waits for them to end (ADR 0098, slice D8): `<days> <hh:mm-hh:mm>[,<hh:mm-hh:mm>] UTC`, rules joined by `;`, days `*`, `Mon` or `Mon-Fri` (may wrap the week), a window ending before it starts spans midnight, e.g. `Mon-Fri 01:00-04:00,06:00-10:00 UTC`. UTC only, no holiday calendar, nothing built in; hours that cover the whole week, another zone or any other form is a startup error ([`ModelConfig::peak_hours`]). Set, the client declares the off-peak mechanism, and a run whose deferred call picks it parks until the hours end | unset (no off-peak mechanism) |
//! | `MODEL_PARK_LIMIT` | how long parks on a timer in a row may last, from the first, before the run fails with the last reason: a model call the gateway refused (or could not be reached, with `MODEL_AUTH=injector`) parks the run and is made again (ADR 0067, [`ModelConfig::park_limit`]). Whole seconds, or a number with `s`, `m`, `h` or `d` (`24h`), from 60 s to 30 d; anything else is a startup error | `24h` |
//! | `MODEL_CA_FILE` | a PEM file of certificates trusted for the model endpoint, beside the default roots (ADR 0067, [`ModelConfig::ca_roots`]); not for the device grant's issuer. A file that cannot be read or holds no certificate is a startup error | unset (the default roots) |
//! | `MODEL_OAUTH_ISSUER` | with `MODEL_AUTH=device`: the issuer, whose `/.well-known/openid-configuration` names the device and token endpoints (on its own origin); `https`, or `http` on a loopback address | required with `device` |
//! | `MODEL_OAUTH_CLIENT_ID` | with `MODEL_AUTH=device`: the public client the issuer knows the process as | required with `device` |
//! | `MODEL_OAUTH_SCOPE` | with `MODEL_AUTH=device`: the scope asked for | `offline_access` |
//! | `MODEL` | model alias of the agent | required for `all` and `worker` |
//! | `MODEL_ALIASES_FILE` | the per-model profiles (ADR 0063, ADR 0064): **JSON only for now**, one object with `profiles` and `presets`; a file that cannot be read or does not parse is a startup error naming the file and the key ([`ModelConfig::profiles`]) | unset (no profile) |
//! | `MODEL_EXTRA_BODY` | a JSON object merged into every request (on `responses` it may not set `store`, `include`, `input`, `instructions` or `previous_response_id`, nor a member of the chat shape), to make a gateway or a model emit its reasoning (`{"reasoning_effort":"medium"}`); **not secret**; an invalid value is a startup error ([`ModelConfig::extra_body`]) | unset (nothing added) |
//! | `MODEL_ECHO_REASONING` | send the reasoning of earlier turns back, under this member name (`reasoning_content` or `reasoning`), for a provider that requires it (DeepSeek's thinking mode with tools); `false` or unset sends none ([`ModelConfig::echo_reasoning`]) | unset (never sent) |
//! | `DEFAULT_MODEL_CONTEXT_WINDOW` | the context window of the model `MODEL` names, in tokens (1 to 9007199254740991), used only when that model's profile names no `contextWindow` (ADR 0088): the window its history budget, its output cap and each `usage/v1` call report on that alias take; an invalid value is a startup error ([`ModelConfig::context_window`]) | unset (the profile's, else none) |
//! | `MODEL_CONTEXT_WINDOW` | **deprecated** alias of `DEFAULT_MODEL_CONTEXT_WINDOW`, read only when that is unset, with one warning at startup naming it; both set to different values is a startup error (two answers to one question), to equal values the value and the warning (ADR 0088 decision 2) | unset |
//! | `MODEL_PROMPT_CACHE_KEY` | `off` or `conversation`: with `conversation` each request carries a `prompt_cache_key` that is the same for every request of one conversation (a SHA-256 of its id cut to 32 hex digits), so that a gateway with a prompt cache routes them together; anything else is a startup error ([`ModelConfig::prompt_cache_key`]) | `off` |
//! | `MODEL_INPUT_MODALITIES` | `text` or `text,image`: what the model `MODEL` names can read. With `image`, an image the person sends or a tool returns reaches the model, within the four limits below; without it a request carries a line of text in the image's place. Never guessed from a model name ([`ModelConfig::images`]) | `text` |
//! | `MODEL_IMAGE_MAX_BYTES` | the most bytes of one image sent to the model (1 to 4194304); needs `image` in `MODEL_INPUT_MODALITIES` | `1048576` |
//! | `MODEL_IMAGE_MAX_COUNT` | the most images one run admits (1 to 32); needs `image`. `MODEL_IMAGE_MAX_BYTES` times this may be at most 32 MiB, since a request resends every admitted image; over that is a startup error | `8` |
//! | `MODEL_IMAGE_MAX_SIDE` | the longest side of an image sent, in pixels (64 to 16384); needs `image` | `4096` |
//! | `MODEL_IMAGE_SOURCES` | which images may reach the model: a subset of `person`, `workspace`, `mcp` (an MCP server's result can carry expanded credentials, so it is opt-in); needs `image` | `person,workspace` |
//! | `MODEL_OUTPUT_MODALITIES` | `text`. `image` is refused: a model that makes images inline is not built for any provider yet (an image is made by an MCP server) | `text` |
//! | `MCP_ALLOW_STDIO`, `MCP_ALLOW_INSECURE`, `MCP_ALLOW_URL_VARS` | what the MCP servers of an agent folder may be ([`McpSettings`], feature `mcp`) | `false` each |
//! | `MCP_CA_FILE` | a PEM file of certificates trusted for the MCP servers and the thread-tools endpoint, beside the default roots ([`McpSettings::ca_roots`], feature `mcp`); not for the model endpoint (`MODEL_CA_FILE`). A file that cannot be read or holds no certificate is a startup error | unset (the default roots) |
//! | `MCP_MAX_CALL_SECS` | the longest one MCP server is waited for, a call and a connection each: what `timeoutSecs` and `connectTimeoutSecs` ask for and the defaults (60 s and 30 s) are lowered to it, and a value the file asks for is at least 1 s; a larger value is lowered to it with a warning (1 to 86400; [`McpSettings`], feature `mcp`) | `900` |
//! | `THREAD_TOOLS_MAX_CALL_SECS` | the longest a call to a tool of the thread's tools endpoint is waited for, whatever time the tool says it may take (1 to 86400; [`McpSettings`], feature `mcp`) | `3600` |
//!
//! A binary reads what it needs with the `parse` functions of this module, each of which adds
//! one line to a list of problems for every missing or malformed variable instead of stopping at
//! the first, so a misconfigured deployment is fixed in one round trip: it parses its own
//! variables with the same list, and only then turns a non-empty list into a [`ConfigError`].
//!
//! # Roles
//!
//! `ROLE` picks the halves a process runs, and each half brings its own variables:
//!
//! * **Every role** needs `DATABASE_URL`, and reads `LISTEN_ADDR` and the `SESSION_*` limits
//!   ([`ServiceConfig::sessions`]): the control plane checks a person's start of a session and
//!   reads the listing, the workers run the tools.
//! * **The control plane** (`all`, `control-plane`) also needs `A2A_BEARER_TOKENS` and
//!   `PUBLIC_URL`: it serves A2A and starts, delivers to, cancels and views runs, which needs only
//!   the agent's name and its `init`, so it holds no model configuration.
//! * **The workers** (`all`, `worker`) read `WORKERS` and `WORKER_ID` ([`ServiceConfig::worker`],
//!   a [`WorkerSettings`], `Some` exactly when [`Role::runs_workers`]) and, in a binary that
//!   runs an LLM agent, the `MODEL*` variables and the `MCP_ALLOW_*` flags.
//!
//! What a role does not use is not validated: a chart may set a variable for every role, and a
//! malformed `WORKERS` does not stop a control plane.
//!
//! Secrets are wrapped in [`SecretString`] and never appear in `Debug` output.

use adam_model_oauth::{DeviceGrant, DeviceGrantSettings, LogPrompt, OAuthConfigError};
use std::net::SocketAddr;
use std::str::FromStr;

use adam_a2a::CardSigner;
use adam_a2a::push::PushPolicy;
use adam_error::{Classify, ErrorClass};
use adam_host::Role;
use adam_model::{
    DEFAULT_MAX_OUTPUT_TOKENS, DynModel, ImageLimits, ImageOrigin, InputModalities, ModelProfiles,
    ReasoningWire, Wire,
};
use adam_model_anthropic::{AnthropicClient, AnthropicConfig, AuthStyle};
use adam_model_openai::{
    ExtraRoots, OpenAiCompatible, OpenAiConfig, OpenAiConfigError, ReasoningField,
    endpoint_for_logs,
};
use adam_model_responses::{ResponsesClient, ResponsesConfig};
use secrecy::SecretString;
use std::collections::BTreeSet;
use url::Url;

use crate::service::RuntimeOptions;
use adam_runtime::SessionLimits;
use std::time::Duration;

/// One or more environment variables are missing or unusable.
///
/// Classified as [`ErrorClass::Invalid`]: the same environment never works. It lists every
/// problem at once and never a secret's value.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
#[error("invalid configuration:\n  - {}", problems.join("\n  - "))]
pub struct ConfigError {
    /// One line per problem.
    pub problems: Vec<String>,
}

impl ConfigError {
    /// An error listing `problems`.
    pub fn new(problems: Vec<String>) -> Self {
        Self { problems }
    }

    /// `Ok(())` when `problems` is empty, otherwise the error that lists them all.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] when `problems` is not empty.
    pub fn check(problems: Vec<String>) -> Result<(), Self> {
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Self::new(problems))
        }
    }
}

impl Classify for ConfigError {
    fn class(&self) -> ErrorClass {
        ErrorClass::Invalid
    }
}

/// `lookup(name)` with a blank value counting as unset (every variable but `MODEL_API_KEY`, which
/// may be empty on purpose).
pub(crate) fn not_blank(lookup: &impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    lookup(name).filter(|v| !v.trim().is_empty())
}

/// The path in the variable `name`, which must be an existing file: `None` when it is unset (or
/// blank), and also, after adding a problem naming the variable, when it is not a file (a path
/// that does not exist, or a directory). Reads the file system, not the file.
/// Read a variable that names an **existing directory**, or report a problem and answer `None`.
///
/// The counterpart of [`parse_file`] for a setting that is a folder rather than a file (the L1
/// memory's `SI_MEMORY_DIR`, ADR 0081 decision 2). Unset or blank is `None`: a setting with no
/// default is absent, not an error.
pub fn parse_dir(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    problems: &mut Vec<String>,
) -> Option<std::path::PathBuf> {
    let raw = get(name)?;
    let path = std::path::PathBuf::from(raw.trim());
    if path.is_dir() {
        Some(path)
    } else {
        problems.push(format!(
            "{name} {:?} is not a directory (name an existing directory, or unset it)",
            path.display().to_string()
        ));
        None
    }
}

/// The folder L1 keeps its problems in when `SI_MEMORY_DIR` names none (ADR 0081 decision 2, as
/// amended for on-by-default memory): a `memory` folder inside the process's state directory.
///
/// The state directory is the first of, read through `get` (blank is unset):
///
/// 1. `STATE_DIRECTORY`, which systemd sets for a unit with `StateDirectory=` (the first of its
///    colon-separated list when there are several, and only an absolute path);
/// 2. `$XDG_STATE_HOME/adam`, when `XDG_STATE_HOME` is an absolute path;
/// 3. `.adam` under `agent_dir`, the folder the agent's files are read from, and `.adam` in the
///    working directory when the process has none (the coder runs the files embedded in its binary).
///
/// Pure: it reads no file system and creates nothing. The folder adapter creates the directory when
/// it opens it, and a directory it cannot create is a warning there, not a refusal to serve.
#[must_use]
pub fn default_si_memory_dir(
    get: &impl Fn(&str) -> Option<String>,
    agent_dir: Option<&std::path::Path>,
) -> std::path::PathBuf {
    let absolute = |name: &str| {
        get(name)
            .map(|raw| raw.trim().to_owned())
            .filter(|raw| !raw.is_empty())
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let state = get("STATE_DIRECTORY")
        .and_then(|raw| raw.split(':').next().map(|first| first.trim().to_owned()))
        .filter(|first| !first.is_empty())
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| absolute("XDG_STATE_HOME").map(|home| home.join("adam")))
        .unwrap_or_else(|| {
            agent_dir
                .unwrap_or_else(|| std::path::Path::new(""))
                .join(".adam")
        });
    state.join("memory")
}

/// Read a variable that names an **existing file**, or report a problem and answer `None`.
///
/// Unset or blank is `None`: a setting with no default is absent, not an error.
pub fn parse_file(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    problems: &mut Vec<String>,
) -> Option<std::path::PathBuf> {
    let raw = get(name)?;
    let path = std::path::PathBuf::from(raw.trim());
    if path.is_file() {
        Some(path)
    } else {
        problems.push(format!(
            "{name} {:?} is not a file (name an existing file, or unset it)",
            path.display().to_string()
        ));
        None
    }
}

/// The variable that names the deployment's L2 memory store.
pub const MEMORY_URL_ENV: &str = "MEMORY_URL";

/// The L2 memory store `MEMORY_URL` names: the scheme selects the adapter. The URL itself is
/// carried as text and never written to a log (it may carry a password) — the adapter a binary
/// builds over it is the one that opens a connection.
#[derive(Clone, PartialEq, Eq)]
pub enum MemoryStore {
    /// A MongoDB deployment, by its connection string.
    Mongo(String),
    /// A PostgreSQL database, by its connection string.
    Postgres(String),
    /// A Redis server (`redis://`, or `rediss://` over TLS), by its URL.
    Redis(String),
}

impl std::fmt::Debug for MemoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The URL may carry a password: never in a log.
        match self {
            Self::Mongo(_) => f.write_str("MemoryStore::Mongo(<url>)"),
            Self::Postgres(_) => f.write_str("MemoryStore::Postgres(<url>)"),
            Self::Redis(_) => f.write_str("MemoryStore::Redis(<url>)"),
        }
    }
}

/// Read [`MEMORY_URL_ENV`]: the L2 store, by the scheme its adapter takes. `adam-coder` and
/// `adam-agent` share this parse (ADR 0081 decisions 4 and 11), each building the adapter over the
/// variant it gets. Unset is no L2 and L1 alone works; a scheme no adapter in this build implements
/// is a problem, named, because a deployment that asks for a store the process cannot reach would
/// silently run without L2 (decision 12: fail closed).
///
/// The caller hands in a lookup that already counts a blank value as unset. Nothing here fails: a
/// bad value is a line in `problems` (the binaries turn a non-empty list into a [`ConfigError`],
/// exit 78).
pub fn parse_memory_url(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<MemoryStore> {
    let url = get(MEMORY_URL_ENV)?;
    let url = url.trim();
    if url.starts_with("mongodb://") || url.starts_with("mongodb+srv://") {
        return Some(MemoryStore::Mongo(url.to_owned()));
    }
    if url.starts_with("postgres://") || url.starts_with("postgresql://") {
        return Some(MemoryStore::Postgres(url.to_owned()));
    }
    if url.starts_with("redis://") || url.starts_with("rediss://") {
        return Some(MemoryStore::Redis(url.to_owned()));
    }
    problems.push(format!(
        "{MEMORY_URL_ENV} must name a store this build has an adapter for: `mongodb://`, \
         `mongodb+srv://`, `postgres://`, `postgresql://`, `redis://` or `rediss://` (a URL is never logged; unset it for \
         L1 alone)"
    ));
    None
}

/// The value of the variable `name` parsed as a `T`, or `default` when it is unset (or blank).
/// A value that does not parse adds a problem and also gives `default`.
pub fn parse_or<T: FromStr>(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    default: T,
    problems: &mut Vec<String>,
) -> T
where
    T::Err: std::fmt::Display,
{
    match get(name) {
        None => default,
        Some(raw) => raw.trim().parse().unwrap_or_else(|e| {
            problems.push(format!("{name} is invalid ({raw:?}): {e}"));
            default
        }),
    }
}

/// A boolean variable: `true`/`1` or `false`/`0` (ASCII case ignored), `false` when it is unset.
/// Anything else adds a problem naming the variable.
pub fn parse_flag(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    problems: &mut Vec<String>,
) -> bool {
    match get(name).as_deref() {
        None => false,
        Some(v) if v.eq_ignore_ascii_case("true") || v == "1" => true,
        Some(v) if v.eq_ignore_ascii_case("false") || v == "0" => false,
        Some(v) => {
            problems.push(format!("{name} must be true or false, got {v:?}"));
            false
        }
    }
}

/// `A2A_BINDINGS`: a comma-separated list of `signed` and `standard`, each at most once, in any order; empty or unset is none.
/// Returns `(signed, standard)`. Any other word is a problem naming the variable and the two words.
pub fn parse_bindings(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> (bool, bool) {
    let (mut signed, mut standard) = (false, false);
    let Some(raw) = get("A2A_BINDINGS") else {
        return (false, false);
    };
    for word in raw.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        let seen = match word {
            "signed" => &mut signed,
            "standard" => &mut standard,
            other => {
                problems.push(format!(
                    "A2A_BINDINGS names {other:?}: the words are `signed` (the agent's own API on /rpc) and `standard` (the standard A2A bindings)"
                ));
                continue;
            }
        };
        if *seen {
            problems.push(format!("A2A_BINDINGS names `{word}` twice"));
        }
        *seen = true;
    }
    (signed, standard)
}

/// `MAX_ACCESS_TIER` and the like: the highest `access-tier/v1` tier a deployment lets a message
/// name, exactly one of `plan`, `edits`, `auto` or `bypass` in lower case. `default` when it is
/// unset or blank; anything else adds a problem naming the variable.
pub fn parse_access_tier(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    default: adam_a2a::AccessTier,
    problems: &mut Vec<String>,
) -> adam_a2a::AccessTier {
    match get(name) {
        None => default,
        Some(raw) => raw
            .trim()
            .parse::<adam_a2a::AccessTier>()
            .unwrap_or_else(|_| {
                problems.push(format!(
                    "{name} {:?} is not an access tier (plan, edits, auto or bypass, in lower case)",
                    raw.trim()
                ));
                default
            }),
    }
}

/// A worker id is a lease identity and, for a binary that gives each worker a folder, a folder
/// name: no separator, no `..`.
pub fn is_worker_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// What the process is, whatever agent it serves: its role, its database, how it is reached and
/// how many runs it advances at once.
#[derive(Clone)]
pub struct ServiceConfig {
    /// `ROLE`: which halves this process runs.
    pub role: Role,
    /// `DATABASE_URL`.
    pub database_url: SecretString,
    /// `ADAM_DATABASE_*`: the direct URL and the pool (Postgres only; see
    /// [`DatabaseSettings`](crate::database::DatabaseSettings)).
    pub database: crate::database::DatabaseSettings,
    /// `NOTIFY_LOCAL_ONLY`: keep this process's run events local, without
    /// `NOTIFY`. Read by every role: every role runs the `notify` component.
    pub notify_local_only: bool,
    /// `A2A_BEARER_TOKENS`. Empty unless [`Role::runs_control_plane`].
    pub a2a_bearer_tokens: Vec<SecretString>,
    /// `PUBLIC_URL`. `Some` exactly when [`Role::runs_control_plane`].
    pub public_url: Option<Url>,
    /// `LISTEN_ADDR`: the A2A server, or the `/healthz` listener of a worker.
    pub listen_addr: SocketAddr,
    /// `ACTIVITY_LISTEN_ADDR` and `ACTIVITY_BEARER_TOKENS`: the listener of its own that serves
    /// `GET /internal/activity`. `None`: the route is on [`listen_addr`](Self::listen_addr) behind
    /// the A2A tokens, as before (deprecated). Read by every role.
    pub activity: Option<ActivitySettings>,
    /// `WORKERS` and `WORKER_ID`. `Some` exactly when [`Role::runs_workers`].
    pub worker: Option<WorkerSettings>,
    /// The optional A2A features (push notifications, the signature of the card): read only by a
    /// role that serves A2A, and nothing is on unless the environment turns it on.
    pub a2a: A2aSettings,
    /// `SESSION_*`: the limits on the sessions of one conversation and how long an idle one stays
    /// open. Read by every role.
    pub sessions: SessionSettings,
    /// `RUN_RETENTION_DAYS`, `RUN_RETENTION_SWEEP_SECS`: how long finished runs are kept (90 days
    /// by default; `off` keeps all). Read by every role; swept by the roles that run workers.
    pub retention: crate::retention::RetentionSettings,
    /// `DEFAULT_LOCALE`: the agent's default language, a BCP 47 tag; the card lists `locale/v1`
    /// with it when set (ADR 0069). `None`: the card lists nothing.
    pub default_locale: Option<adam_a2a::Locale>,
    /// `UPLOADS_INLINE_MAX_BYTES`: the largest file the agent sends inline, 1 byte to 256 MiB; a larger
    /// one asks for an upload slot (`uploads/v1`; the card carries no params). `None`: the card says
    /// [`DEFAULT_UPLOADS_INLINE_MAX_BYTES`](adam_a2a::DEFAULT_UPLOADS_INLINE_MAX_BYTES). The agent folder's
    /// `limits.max_inline_upload_bytes` wins over it ([`Agents::uploads_inline_max_bytes`](crate::Agents)).
    pub uploads_inline_max_bytes: Option<u64>,
    /// `ADAM_HOOKS_FILE` and `HOOKS_ALLOW_PROGRAMS`: the deployment's hook programs (ADR 0050, slice
    /// P2a). Empty unless the file is named and the switch is on. Read by every role; a program is
    /// started per worker, not here.
    pub hooks: crate::hooks::HooksSettings,
    /// `MODEL_AUTH=injector`, read by every role (the word only): the process's model calls carry a
    /// message's envelope and its binding, so the card lists `prompt-statement/v1` (ADR 0104).
    /// `false` with a key or a device grant: such a card does not list it, and no message is read
    /// for it.
    pub prompt_statement: bool,
    /// `MODEL_WIRE` is `responses` (also unset), read by every role (the word only): the process's
    /// model client names a person's file to the gateway by id, so the card lists `file-refs/v1`
    /// and the file types it takes (`defaultInputModes`). `false` on `chat` or `anthropic`: those
    /// clients refuse a file, so the card promises none.
    pub file_refs: bool,
    /// `LEAF_SOURCE` and its settings, read by every role and every profile (ADR 0109): where the
    /// process gets the leaf it signs with. [`LeafConfig::None`](crate::LeafConfig::None) (the default) holds no leaf.
    pub leaf: crate::leaf::LeafConfig,
    /// `VERIFY_REDIS_URL` and its settings, `IDENTITY_MODE` and `IDENTITY_PROMPT_AUDIENCE`, read by every role and every
    /// profile (ADR 0108 and 0110): the check of a call on `/rpc` and who the user is. Without `VERIFY_REDIS_URL`, no `/rpc`.
    pub rpc: crate::verify::RpcConfig,
}

impl std::fmt::Debug for ServiceConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceConfig")
            .field("role", &self.role)
            .field("database_url", &"[REDACTED]")
            .field("notify_local_only", &self.notify_local_only)
            .field("a2a_bearer_tokens", &self.a2a_bearer_tokens.len())
            .field(
                "public_url",
                &self
                    .public_url
                    .as_ref()
                    .map(|u| endpoint_for_logs(u.as_str())),
            )
            .field("listen_addr", &self.listen_addr)
            .field("activity", &self.activity)
            .field("worker", &self.worker)
            .field("a2a", &self.a2a)
            .field("sessions", &self.sessions)
            .field("prompt_statement", &self.prompt_statement)
            .field("file_refs", &self.file_refs)
            .field("leaf", &self.leaf)
            .field("rpc", &self.rpc)
            .field("hooks", &self.hooks.programs().len())
            .finish()
    }
}

impl ServiceConfig {
    /// Read the variables of the table in the [module docs](self) that [`ServiceConfig`] holds
    /// (`ROLE`, `DATABASE_URL`, `NOTIFY_LOCAL_ONLY`, `A2A_BEARER_TOKENS`, `PUBLIC_URL`,
    /// `LISTEN_ADDR` and, for a role that runs workers, `WORKERS` and `WORKER_ID`) through
    /// `lookup` (`None` = unset). A blank value counts as unset.
    ///
    /// Every missing or malformed variable adds a line to `problems`; the returned value then
    /// holds placeholders for it and must not be used. A role does not read the variables of the
    /// halves it does not run.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let role = match Role::from_optional(lookup("ROLE").as_deref()) {
            Ok(role) => role,
            Err(e) => {
                problems.push(format!("ROLE is invalid: {e}"));
                Role::default()
            }
        };

        let mut required = |name: &str| {
            let value = get(name);
            if value.is_none() {
                problems.push(format!("{name} is required"));
            }
            value.unwrap_or_default()
        };
        let database_url = required("DATABASE_URL");
        // The front's variables: only a role that serves A2A needs them.
        let front = role.runs_control_plane();
        let public_url_raw = if front {
            required("PUBLIC_URL")
        } else {
            String::new()
        };
        let tokens_raw = if front {
            required("A2A_BEARER_TOKENS")
        } else {
            String::new()
        };

        let public_url = if front {
            match Url::parse(&public_url_raw) {
                Ok(u) if matches!(u.scheme(), "http" | "https") => Some(u),
                Ok(_) => {
                    problems.push("PUBLIC_URL must be an http(s) URL".into());
                    None
                }
                Err(e) if !public_url_raw.is_empty() => {
                    problems.push(format!("PUBLIC_URL is not a URL: {e}"));
                    None
                }
                Err(_) => None,
            }
        } else {
            None
        };

        let a2a_bearer_tokens: Vec<SecretString> = tokens_raw
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| SecretString::from(t.to_owned()))
            .collect();
        if a2a_bearer_tokens.is_empty() && !tokens_raw.is_empty() {
            problems.push("A2A_BEARER_TOKENS has no usable token".into());
        }

        let listen_addr = parse_or(
            &get,
            "LISTEN_ADDR",
            SocketAddr::from(([0, 0, 0, 0], 8080)),
            problems,
        );

        let activity = ActivitySettings::parse(lookup, listen_addr, &a2a_bearer_tokens, problems);

        let notify_local_only = parse_flag(&get, "NOTIFY_LOCAL_ONLY", problems);

        let worker = role
            .runs_workers()
            .then(|| WorkerSettings::parse(lookup, problems));
        let a2a = if front {
            A2aSettings::parse(lookup, problems)
        } else {
            A2aSettings::default()
        };

        let default_locale = get("DEFAULT_LOCALE").and_then(|raw| {
            adam_a2a::Locale::parse(raw.trim())
                .map_err(|e| problems.push(format!("DEFAULT_LOCALE is invalid: {e}")))
                .ok()
        });
        let uploads_inline_max_bytes = get("UPLOADS_INLINE_MAX_BYTES").and_then(|raw| {
            match raw.trim().parse::<u64>() {
                Ok(n) if (1..=adam_a2a::UPLOADS_INLINE_MAX_BYTES_CEILING).contains(&n) => Some(n),
                _ => {
                    problems.push(format!(
                        "UPLOADS_INLINE_MAX_BYTES is invalid: a whole number of bytes from 1 to {} (256 MiB), got {raw:?}",
                        adam_a2a::UPLOADS_INLINE_MAX_BYTES_CEILING
                    ));
                    None
                }
            }
        });
        let config = Self {
            role,
            database: crate::database::DatabaseSettings::parse(lookup, &database_url, problems),
            database_url: SecretString::from(database_url),
            notify_local_only,
            a2a_bearer_tokens,
            public_url,
            listen_addr,
            activity,
            worker,
            a2a,
            sessions: SessionSettings::parse(lookup, problems),
            retention: crate::retention::RetentionSettings::parse(lookup, problems),
            default_locale,
            uploads_inline_max_bytes,
            hooks: crate::hooks::HooksSettings::parse(&get, problems),
            // The gateway reads the pair from a call that the injector or the leaf carries (ADR 0104,
            // ADR 0109): the card lists `prompt-statement/v1` for either.
            prompt_statement: is_injector(lookup) || is_leaf(lookup),
            file_refs: not_blank(lookup, "MODEL_WIRE")
                .is_none_or(|wire| wire.trim() == "responses"),
            leaf: crate::leaf::LeafConfig::parse(lookup, problems),
            rpc: crate::verify::RpcConfig::parse(lookup, problems),
        };
        // The signed API and the settings it is checked with go together (ADR 0108): naming one without the other is a mistake the
        // start refuses, not a silent absence of `/rpc`.
        if front {
            let verified = config.rpc.verify.is_some();
            if config.a2a.signed && !verified {
                problems.push(
                    "A2A_BINDINGS names `signed`, which needs VERIFY_REDIS_URL and VERIFY_IDP_KEY: the signed API is checked against the identity provider's records"
                        .into(),
                );
            }
            if verified && !config.a2a.signed {
                problems.push(
                    "VERIFY_REDIS_URL is set but A2A_BINDINGS does not name `signed`: add it, or remove the VERIFY_* settings"
                        .into(),
                );
            }
        }
        // Every role reads the names of the retired signing settings and refuses them.
        check_retired_settings(lookup, problems);
        // The catalogue's rules are the configuration's, so a bad `a2a.catalog` stops the start with the others.
        if front && let Err(errors) = config.catalog("adam") {
            problems.extend(errors.iter().map(ToString::to_string));
        }
        config
    }
}

/// `ACTIVITY_LISTEN_ADDR` and `ACTIVITY_BEARER_TOKENS`: `GET /internal/activity` on a listener of
/// its own, with tokens of its own (ADR 0083).
///
/// The caller of the route (an operator that scales the service) then holds no A2A token and needs
/// no path to the A2A port: a token of this list is refused on the A2A listener, and an A2A token
/// is refused here. The listener serves that one route; every other path is a 404.
#[derive(Clone)]
pub struct ActivitySettings {
    /// `ACTIVITY_LISTEN_ADDR`: where the route is served. Never [`ServiceConfig::listen_addr`].
    pub listen_addr: SocketAddr,
    /// `ACTIVITY_BEARER_TOKENS`: the tokens it accepts. Never empty, and none of them is one of
    /// [`ServiceConfig::a2a_bearer_tokens`].
    pub bearer_tokens: Vec<SecretString>,
}

impl std::fmt::Debug for ActivitySettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActivitySettings")
            .field("listen_addr", &self.listen_addr)
            .field("bearer_tokens", &self.bearer_tokens.len())
            .finish()
    }
}

impl ActivitySettings {
    /// Read the two variables. `None` when `ACTIVITY_LISTEN_ADDR` is unset or blank (the route
    /// stays on `listen_addr`). Each of these adds a problem, so the process exits 78 before
    /// anything binds: an address with no usable token (fail closed), tokens with no address, an
    /// address that is not one or that `listen_addr` already takes, and a token that is also in
    /// `a2a_tokens`. No message carries a token.
    pub fn parse(
        lookup: &impl Fn(&str) -> Option<String>,
        listen_addr: SocketAddr,
        a2a_tokens: &[SecretString],
        problems: &mut Vec<String>,
    ) -> Option<Self> {
        use secrecy::ExposeSecret as _;
        let get = |name: &str| not_blank(lookup, name);
        let tokens_raw = get("ACTIVITY_BEARER_TOKENS");
        let Some(addr_raw) = get("ACTIVITY_LISTEN_ADDR") else {
            if tokens_raw.is_some() {
                problems.push(
                    "ACTIVITY_BEARER_TOKENS is set and ACTIVITY_LISTEN_ADDR is not: the tokens are \
                     read only by the activity listener. Set ACTIVITY_LISTEN_ADDR, or unset the tokens"
                        .into(),
                );
            }
            return None;
        };
        let addr = match addr_raw.trim().parse::<SocketAddr>() {
            Ok(addr) => Some(addr),
            Err(e) => {
                problems.push(format!(
                    "ACTIVITY_LISTEN_ADDR is invalid ({addr_raw:?}): {e}"
                ));
                None
            }
        };
        let tokens: Vec<SecretString> = tokens_raw
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| SecretString::from(t.to_owned()))
            .collect();
        match &tokens_raw {
            None => problems.push(
                "ACTIVITY_BEARER_TOKENS is required when ACTIVITY_LISTEN_ADDR is set: the activity \
                 listener has tokens of its own and accepts no other (fail closed)"
                    .into(),
            ),
            Some(_) if tokens.is_empty() => {
                problems.push("ACTIVITY_BEARER_TOKENS has no usable token".into());
            }
            Some(_) => {}
        }
        let shared = tokens.iter().any(|token| {
            a2a_tokens
                .iter()
                .any(|a2a| a2a.expose_secret() == token.expose_secret())
        });
        if shared {
            problems.push(
                "ACTIVITY_BEARER_TOKENS and A2A_BEARER_TOKENS share a token: each listener needs \
                 tokens of its own, so that a caller of the activity route cannot reach A2A"
                    .into(),
            );
        }
        let addr = addr?;
        if same_port(addr, listen_addr) {
            problems.push(format!(
                "ACTIVITY_LISTEN_ADDR ({addr}) takes the port of LISTEN_ADDR ({listen_addr}): the \
                 activity route has a listener of its own, on another port"
            ));
        }
        Some(Self {
            listen_addr: addr,
            bearer_tokens: tokens,
        })
    }
}

/// Whether two bind addresses would take the same port: the same non-zero port, on the same
/// address or with either one unspecified (`0.0.0.0`, `::`). Port 0 picks a free port each time.
fn same_port(a: SocketAddr, b: SocketAddr) -> bool {
    a.port() != 0
        && a.port() == b.port()
        && (a.ip() == b.ip() || a.ip().is_unspecified() || b.ip().is_unspecified())
}

/// The default of `SESSION_IDLE_DAYS`.
pub const DEFAULT_SESSION_IDLE_DAYS: u64 = 7;

/// The most `SESSION_IDLE_DAYS` may say.
pub const MAX_SESSION_IDLE_DAYS: u64 = 365;

/// `SESSION_MAX_OPEN`, `SESSION_MAX_WORKING`, `SESSION_MAX_ROUNDS` and `SESSION_IDLE_DAYS`
/// ([ADR 0045](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0045-a-subagent-can-run-in-the-background-as-a-session.md)
/// decision 5): what the deployment allows of the sessions of one conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionSettings {
    /// The most open, the most working and the most rounds. The root agent's file may lower each
    /// (`AgentDef::session_limits` of `adam-assembly` takes these).
    pub limits: SessionLimits,
    /// How long a kept-open session may sit idle (its latest round ended, nobody wrote to it)
    /// before it reads closed ([`RuntimeOptions::session_idle_ttl`]).
    pub idle_ttl: Duration,
    /// `MAX_PARALLEL_TOOL_CALLS`, for the bounds of a person's `start.config` on **every role**
    /// (ADR 0054 decision 2): a control plane binds no agent, and holds a `config` to the same
    /// numbers the workers' session tools do. 1 to [`MAX_PARALLEL_TOOL_CALLS_LIMIT`], else
    /// [`DEFAULT_MAX_PARALLEL_TOOL_CALLS`]. Read **leniently**: a value out of range is the
    /// default here and no problem (the roles that run workers refuse it, with
    /// [`WorkerSettings::max_parallel_tool_calls`], and no worker runs on it), so a control plane
    /// still starts as it did.
    pub max_parallel_tool_calls: usize,
}

impl Default for SessionSettings {
    fn default() -> Self {
        Self {
            max_parallel_tool_calls: DEFAULT_MAX_PARALLEL_TOOL_CALLS,
            limits: SessionLimits::default(),
            idle_ttl: Duration::from_secs(DEFAULT_SESSION_IDLE_DAYS * 24 * 3600),
        }
    }
}

impl SessionSettings {
    /// Read the four variables, each the default when unset or blank; a value out of its range,
    /// and a `SESSION_MAX_WORKING` that is set and above `SESSION_MAX_OPEN`, are problems (and the
    /// default). A `SESSION_MAX_WORKING` that is not set is cut down to `SESSION_MAX_OPEN`, so
    /// setting a small `SESSION_MAX_OPEN` alone is not an error.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let default = Self::default();
        // The value, and whether it is usable: a bad one is a problem and the default.
        let mut bounded = |name: &str, default: u32, low: u32, high: u32| {
            let before = problems.len();
            let n = parse_or(&get, name, default, problems);
            if problems.len() != before {
                return (default, false);
            }
            if (low..=high).contains(&n) {
                return (n, true);
            }
            problems.push(format!("{name} must be between {low} and {high}, got {n}"));
            (default, false)
        };
        let page = u32::try_from(adam_runtime::MAX_SESSION_PAGE).unwrap_or(100);
        let (max_open, open_ok) = bounded("SESSION_MAX_OPEN", default.limits.max_open(), 1, page);
        let working_set = get("SESSION_MAX_WORKING").is_some();
        let (max_working, working_ok) = bounded(
            "SESSION_MAX_WORKING",
            // Unset: the default, never more than may be open.
            default.limits.max_working().min(max_open),
            1,
            SessionLimits::MAX_WORKING_BOUND,
        );
        let (low, high) = SessionLimits::MAX_ROUNDS_BOUNDS;
        let (max_rounds, _) = bounded("SESSION_MAX_ROUNDS", default.limits.max_rounds(), low, high);
        let days = parse_or(
            &get,
            "SESSION_IDLE_DAYS",
            DEFAULT_SESSION_IDLE_DAYS,
            problems,
        );
        let days = if (1..=MAX_SESSION_IDLE_DAYS).contains(&days) {
            days
        } else {
            problems.push(format!(
                "SESSION_IDLE_DAYS must be between 1 and {MAX_SESSION_IDLE_DAYS}, got {days}"
            ));
            DEFAULT_SESSION_IDLE_DAYS
        };
        // Only two values that are each fine can conflict; a bad one is already a problem.
        if open_ok && working_ok && working_set && max_working > max_open {
            problems.push(format!(
                "SESSION_MAX_WORKING ({max_working}) is more than SESSION_MAX_OPEN ({max_open})"
            ));
        }
        let limits =
            SessionLimits::new(max_open, max_working, max_rounds).unwrap_or(default.limits);
        // The roles that run workers report a bad value (`WorkerSettings`); here it is the
        // default, never a second problem and never a reason for a control plane not to start.
        let max_parallel_tool_calls = parse_max_parallel(&get, &mut Vec::new());
        Self {
            max_parallel_tool_calls,
            limits,
            idle_ttl: Duration::from_secs(days * 24 * 3600),
        }
    }
}

/// The optional features of the A2A server: **nothing is on by default**.
#[derive(Clone, Debug, Default)]
pub struct A2aSettings {
    /// `A2A_PUSH_*`: push notifications. `None`: off.
    pub push: Option<PushSettings>,
    /// `A2A_CARD_SIGNING_*`: the signature of the agent card. `None`: unsigned.
    pub card_signing: Option<CardSigning>,
    /// `A2A_DOCS`: Swagger UI at `/docs` and the OpenAPI document at `/openapi.json`, public. **Off** unless the variable says
    /// `true`, and then only with [`standard`](Self::standard).
    pub docs: bool,
    /// `standard` in `A2A_BINDINGS` (`a2a.bindings`, ADR 0108): the standard A2A bindings (JSON-RPC and HTTP+JSON, behind the
    /// bearer token). **Off** unless `A2A_BINDINGS` names it.
    pub standard: bool,
    /// `signed` in `A2A_BINDINGS`: the agent's own API on `/rpc`, on the compact signed wire. **Off** unless `A2A_BINDINGS` names
    /// it; it needs the `VERIFY_*` settings ([`crate::RpcConfig`]).
    pub signed: bool,
    /// `A2A_SCHEDULES` (`a2a.schedules`): `schedules/v1`. `None` (the default): the card lists nothing and the calls are
    /// refused.
    pub schedules: Option<SchedulesSettings>,
    /// `A2A_CATALOG` (`a2a.catalog`): the public API catalogue's section, as JSON. `None`: the catalogue lists the A2A endpoint
    /// at the origin of `PUBLIC_URL` (ADR 0103).
    pub catalog: Option<adam_a2a::CatalogSection>,
}

/// `schedules/v1` as the deployment turned it on (`A2A_SCHEDULES*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchedulesSettings {
    /// What a caller may do.
    pub limits: adam_schedule::OwnedLimits,
}

impl SchedulesSettings {
    /// `None` unless `A2A_SCHEDULES` is true; a bound out of range is a problem and the default.
    fn parse(get: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Option<Self> {
        let on = parse_flag(get, "A2A_SCHEDULES", problems);
        let mut bounded = |name: &str, default: u64, max: u64| {
            let n = parse_or(get, name, default, problems);
            if on && (n == 0 || n > max) {
                problems.push(format!("{name} must be between 1 and {max}, got {n}"));
                return default;
            }
            n
        };
        let per_caller = bounded("A2A_SCHEDULES_MAX_PER_CALLER", 20, 1000);
        let interval = bounded("A2A_SCHEDULES_MIN_INTERVAL_SECS", 60, 86_400);
        let prompt = bounded("A2A_SCHEDULES_MAX_PROMPT_BYTES", 16_384, 1_048_576);
        on.then(|| Self {
            limits: adam_schedule::OwnedLimits {
                max_per_caller: usize::try_from(per_caller).unwrap_or(20),
                min_interval: std::time::Duration::from_secs(interval),
                max_prompt_bytes: usize::try_from(prompt).unwrap_or(16_384),
            },
        })
    }
}

/// Push notifications the deployment turned on (`A2A_PUSH_*`): which webhooks they may reach and
/// how delivery behaves. The webhooks' credentials are the clients', in the store, never here.
#[derive(Clone, Debug)]
pub struct PushSettings {
    /// `A2A_PUSH_ALLOWED_URLS`, as written (already checked).
    pub allowed_urls: Vec<String>,
    /// `A2A_PUSH_ALLOW_PRIVATE`.
    pub allow_private_addresses: bool,
    /// `A2A_PUSH_GIVE_UP_AFTER_SECS`.
    pub give_up_after: std::time::Duration,
    /// `A2A_PUSH_REQUEST_TIMEOUT_SECS`.
    pub request_timeout: std::time::Duration,
}

impl PushSettings {
    /// The policy these settings state.
    ///
    /// # Errors
    ///
    /// An allow-list entry that cannot be read ([`PushSettings::parse`] has checked them, so this
    /// does not happen for settings that came from it).
    pub fn policy(&self) -> Result<PushPolicy, adam_a2a::push::PolicyEntryError> {
        Ok(PushPolicy::new(&self.allowed_urls)?
            .allow_private_addresses(self.allow_private_addresses))
    }

    /// Read the `A2A_PUSH_*` variables: `None` when `A2A_PUSH_ALLOWED_URLS` is unset or blank.
    pub fn parse(
        lookup: &impl Fn(&str) -> Option<String>,
        problems: &mut Vec<String>,
    ) -> Option<Self> {
        let get = |name: &str| not_blank(lookup, name);
        let raw = get("A2A_PUSH_ALLOWED_URLS")?;
        let allowed_urls: Vec<String> = raw
            .split(',')
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(str::to_owned)
            .collect();
        if let Err(e) = PushPolicy::new(&allowed_urls) {
            problems.push(format!("A2A_PUSH_ALLOWED_URLS: {e}"));
        }
        let allow_private_addresses = parse_flag(&get, "A2A_PUSH_ALLOW_PRIVATE", problems);
        let mut secs = |name: &str, default: u64, max: u64| {
            let n = parse_or(&get, name, default, problems);
            if n == 0 || n > max {
                problems.push(format!("{name} must be between 1 and {max}, got {n}"));
                return std::time::Duration::from_secs(default);
            }
            std::time::Duration::from_secs(n)
        };
        let give_up_after = secs("A2A_PUSH_GIVE_UP_AFTER_SECS", 3600, 604_800);
        let request_timeout = secs("A2A_PUSH_REQUEST_TIMEOUT_SECS", 15, 120);
        Some(Self {
            allowed_urls,
            allow_private_addresses,
            give_up_after,
            request_timeout,
        })
    }
}

/// The key that signs the agent card (`A2A_CARD_SIGNING_*`), read and checked at startup. The
/// key never appears in `Debug` output.
#[derive(Clone, Debug)]
pub struct CardSigning {
    /// The signer: the key, its `kid` and the `jku` if there is one.
    pub signer: CardSigner,
}

impl CardSigning {
    /// Read `A2A_CARD_SIGNING_KEY_FILE` (and `_KEY_ID`, `_JKU`): `None` when the file is not
    /// named. A key id or a `jku` without a key is a problem, and so is a key that cannot be read
    /// or used.
    pub fn parse(
        lookup: &impl Fn(&str) -> Option<String>,
        problems: &mut Vec<String>,
    ) -> Option<Self> {
        let get = |name: &str| not_blank(lookup, name);
        let kid = get("A2A_CARD_SIGNING_KEY_ID");
        let jku = get("A2A_CARD_SIGNING_JKU");
        if get("A2A_CARD_SIGNING_KEY_FILE").is_none() {
            for (name, set) in [
                ("A2A_CARD_SIGNING_KEY_ID", kid.is_some()),
                ("A2A_CARD_SIGNING_JKU", jku.is_some()),
            ] {
                if set {
                    problems.push(format!("{name} needs A2A_CARD_SIGNING_KEY_FILE"));
                }
            }
            return None;
        }
        let path = parse_file(&get, "A2A_CARD_SIGNING_KEY_FILE", problems)?;
        let pem = match std::fs::read_to_string(&path) {
            Ok(pem) => pem,
            Err(e) => {
                problems.push(format!(
                    "A2A_CARD_SIGNING_KEY_FILE {:?} cannot be read: {}",
                    path.display().to_string(),
                    e.kind()
                ));
                return None;
            }
        };
        // The error names the problem with the key, never its content.
        let signer = match CardSigner::from_pem(&pem, kid.as_deref()) {
            Ok(signer) => signer,
            Err(e) => {
                problems.push(format!("A2A_CARD_SIGNING_KEY_FILE or _KEY_ID: {e}"));
                return None;
            }
        };
        let signer = match jku.as_deref() {
            None => signer,
            Some(jku) => match signer.with_jku(jku) {
                Ok(signer) => signer,
                Err(e) => {
                    problems.push(format!("A2A_CARD_SIGNING_JKU: {e}"));
                    return None;
                }
            },
        };
        Some(Self { signer })
    }
}

impl ServiceConfig {
    /// The public API catalogue (ADR 0103): the `a2a.catalog` section over what the card gives. `name` is the card's.
    ///
    /// The default lists the A2A endpoint (`PUBLIC_URL`) with `service-desc` the agent card, `status` `/healthz` and, while the
    /// docs are on, `service-doc` Swagger UI and `service-meta` the OpenAPI document.
    ///
    /// # Errors
    ///
    /// Every rule the section breaks, each naming its key under `a2a.catalog` and never a value.
    pub fn catalog(&self, name: &str) -> Result<adam_a2a::Catalog, Vec<adam_a2a::CatalogError>> {
        use adam_a2a::{ApiSection, CatalogDefaults, LinkSection};
        let link = |href: &str, media_type: &str| LinkSection {
            href: href.to_owned(),
            media_type: Some(media_type.to_owned()),
            title: None,
        };
        // A process with no A2A front has no `PUBLIC_URL`, and no catalogue is served there.
        let (origin, anchor) = self.public_url.as_ref().map_or_else(
            || ("http://localhost".to_owned(), "http://localhost".to_owned()),
            |url| {
                (
                    url.origin().ascii_serialization(),
                    url.as_str().trim_end_matches('/').to_owned(),
                )
            },
        );
        let mut api = ApiSection {
            anchor,
            title: format!("{name} (A2A)"),
            service_desc: vec![link("/.well-known/agent-card.json", "application/json")],
            service_doc: Vec::new(),
            status: vec![LinkSection {
                href: "/healthz".to_owned(),
                media_type: None,
                title: None,
            }],
            service_meta: Vec::new(),
        };
        if self.a2a.docs {
            api.service_doc = vec![link("/docs", "text/html")];
            api.service_meta = vec![link("/openapi.json", "application/json")];
        }
        let defaults = CatalogDefaults {
            base_url: origin,
            apis: vec![api],
        };
        let section = self
            .a2a
            .catalog
            .clone()
            .unwrap_or(adam_a2a::CatalogSection {
                base_url: None,
                apis: None,
                catalogs: Vec::new(),
                max_age_secs: None,
            });
        adam_a2a::Catalog::from_section(&section, "a2a.catalog", &defaults)
    }
}

impl A2aSettings {
    /// Read the optional A2A variables, adding a problem for each unusable one.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let docs = parse_flag(&get, "A2A_DOCS", problems);
        if get("A2A_STANDARD").is_some() {
            problems.push(
                "A2A_STANDARD is retired (ADR 0108, amended 2026-12-06): name the bindings in A2A_BINDINGS, `signed`, `standard`, both or none"
                    .into(),
            );
        }
        let (signed, standard) = parse_bindings(&get, problems);
        if docs && !standard {
            problems.push(
                "A2A_DOCS=true needs `standard` in A2A_BINDINGS: the docs describe the standard bindings"
                    .into(),
            );
        }
        let catalog = get("A2A_CATALOG").and_then(|raw| {
            serde_json::from_str::<adam_a2a::CatalogSection>(&raw)
                .map_err(|_| {
                    // The text names the variable and the shape; it never repeats what the file wrote.
                    problems.push(
                        "A2A_CATALOG is not a catalogue section: it holds base_url, apis (anchor, title, service_desc, service_doc, status, service_meta), catalogs and max_age_secs"
                            .into(),
                    );
                })
                .ok()
        });
        Self {
            push: PushSettings::parse(lookup, problems),
            card_signing: CardSigning::parse(lookup, problems),
            docs,
            standard,
            signed,
            schedules: SchedulesSettings::parse(&get, problems),
            catalog,
        }
    }
}

/// The default of `MAX_PARALLEL_TOOL_CALLS`.
pub const DEFAULT_MAX_PARALLEL_TOOL_CALLS: usize = 10;

/// The most `MAX_PARALLEL_TOOL_CALLS` may say.
pub const MAX_PARALLEL_TOOL_CALLS_LIMIT: usize = 32;

/// `MAX_PARALLEL_TOOL_CALLS`: 1 to [`MAX_PARALLEL_TOOL_CALLS_LIMIT`], the default when unset or blank;
/// anything else is a problem and the default.
fn parse_max_parallel(get: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> usize {
    const NAME: &str = "MAX_PARALLEL_TOOL_CALLS";
    let n = parse_or(get, NAME, DEFAULT_MAX_PARALLEL_TOOL_CALLS, problems);
    if (1..=MAX_PARALLEL_TOOL_CALLS_LIMIT).contains(&n) {
        return n;
    }
    problems.push(format!(
        "{NAME} must be between 1 and {MAX_PARALLEL_TOOL_CALLS_LIMIT}, got {n}"
    ));
    DEFAULT_MAX_PARALLEL_TOOL_CALLS
}

/// The default of `MAX_TOOL_CALLS_IN_FLIGHT`: the desktop's four (ADR 0065 decision 11).
pub const DEFAULT_MAX_TOOL_CALLS_IN_FLIGHT: usize = 4;

/// The most `MAX_TOOL_CALLS_IN_FLIGHT` may say.
pub const MAX_TOOL_CALLS_IN_FLIGHT_LIMIT: usize = 256;

/// The default of `MAX_MODEL_CALLS`: the desktop's two.
pub const DEFAULT_MAX_MODEL_CALLS: usize = 2;

/// The most `MAX_MODEL_CALLS` may say.
pub const MAX_MODEL_CALLS_LIMIT: usize = 64;

/// The default of `MAX_PROCESSES`: the desktop's four (ADR 0065 decision 11).
pub const DEFAULT_MAX_PROCESSES: usize = 4;

/// The most `MAX_PROCESSES` may say.
pub const MAX_PROCESSES_LIMIT: usize = 256;

/// The default of `MAX_GIT_PROCESSES`.
pub const DEFAULT_MAX_GIT_PROCESSES: usize = 2;

/// The most `MAX_GIT_PROCESSES` may say.
pub const MAX_GIT_PROCESSES_LIMIT: usize = 64;

/// The least `COMMAND_MEMORY_MAX` may say: 64 MiB, under which no shell starts.
pub const COMMAND_MEMORY_MIN: u64 = 64 * 1024 * 1024;

/// The least `COMMAND_CPU_MAX` may say, in millicores: a tenth of a core.
pub const COMMAND_CPU_MIN: u32 = 100;

/// The most `MODEL_TOKENS_PER_MINUTE` may say.
pub const MODEL_TOKENS_PER_MINUTE_LIMIT: u32 = 100_000_000;

/// A count variable in `low..=high`, the default when unset or blank, a problem and the default
/// when it is not.
fn bounded_count(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    default: usize,
    high: usize,
    problems: &mut Vec<String>,
) -> usize {
    let n = parse_or(get, name, default, problems);
    if (1..=high).contains(&n) {
        return n;
    }
    problems.push(format!("{name} must be between 1 and {high}, got {n}"));
    default
}

/// `MODEL_TOKENS_PER_MINUTE`: unset or blank meters no tokens; otherwise 1 to
/// [`MODEL_TOKENS_PER_MINUTE_LIMIT`], and anything else is a problem and no rate.
fn parse_tokens_per_minute(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<u32> {
    const NAME: &str = "MODEL_TOKENS_PER_MINUTE";
    let raw = get(NAME)?;
    let Ok(n) = raw.trim().parse::<u32>() else {
        problems.push(format!("{NAME} is invalid ({raw:?}): not a whole number"));
        return None;
    };
    if (1..=MODEL_TOKENS_PER_MINUTE_LIMIT).contains(&n) {
        return Some(n);
    }
    problems.push(format!(
        "{NAME} must be between 1 and {MODEL_TOKENS_PER_MINUTE_LIMIT}, got {n}"
    ));
    None
}

/// The RAM of this machine, in bytes, where the system says (`MemTotal` of `/proc/meminfo`).
fn total_ram() -> Option<u64> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    kib.checked_mul(1024)
}

/// `COMMAND_MEMORY_MAX`: a size (`2GB`, `512MiB`, bytes) of at least [`COMMAND_MEMORY_MIN`]; unset or
/// blank is a quarter of the RAM, at most 8 GB. Anything else is a problem and the default.
fn parse_command_memory(get: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> u64 {
    const NAME: &str = "COMMAND_MEMORY_MAX";
    let default = adam_budget::default_command_memory(total_ram());
    let Some(raw) = get(NAME) else {
        return default;
    };
    match adam_budget::parse_bytes(&raw) {
        Ok(bytes) if bytes >= COMMAND_MEMORY_MIN => bytes,
        Ok(bytes) => {
            problems.push(format!(
                "{NAME} must be at least {COMMAND_MEMORY_MIN} bytes (64 MiB), got {bytes}"
            ));
            default
        }
        Err(e) => {
            problems.push(format!("{NAME} is invalid ({raw:?}): {e}"));
            default
        }
    }
}

/// `COMMAND_CPU_MAX`: cores (`2`, `1.5`) or millicores (`500m`) of at least [`COMMAND_CPU_MIN`];
/// unset or blank is half the cores, at least one. Anything else is a problem and the default.
fn parse_command_cpu(get: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> u32 {
    const NAME: &str = "COMMAND_CPU_MAX";
    let cores =
        std::thread::available_parallelism().map_or(1, |n| u32::try_from(n.get()).unwrap_or(1));
    let default = adam_budget::default_command_cpu(cores);
    let Some(raw) = get(NAME) else {
        return default;
    };
    match adam_budget::parse_millicores(&raw) {
        Ok(milli) if milli >= COMMAND_CPU_MIN => milli,
        Ok(milli) => {
            problems.push(format!(
                "{NAME} must be at least {COMMAND_CPU_MIN} millicores (0.1 core), got {milli}"
            ));
            default
        }
        Err(e) => {
            problems.push(format!("{NAME} is invalid ({raw:?}): {e}"));
            default
        }
    }
}

/// `MAX_RUN_CONTINUATIONS`: the most times `run.ending` hooks may keep one run going (ADR 0050,
/// decision 10), 0 to this.
pub const MAX_RUN_CONTINUATIONS_LIMIT: u32 = 20;
/// The default of `MAX_RUN_CONTINUATIONS`.
pub const DEFAULT_MAX_RUN_CONTINUATIONS: u32 = 3;

/// `WORKERS`, `WORKER_ID` and `MAX_PARALLEL_TOOL_CALLS`: how a worker process takes runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerSettings {
    /// `WORKERS`: runs advanced concurrently.
    pub workers: usize,
    /// `WORKER_ID`: the lease identity of this worker. `None`: a random one per process.
    pub worker_id: Option<String>,
    /// `MAX_PARALLEL_TOOL_CALLS`: the most tool calls of one model turn that run at the same time,
    /// 1 to [`MAX_PARALLEL_TOOL_CALLS_LIMIT`] (`1` is one at a time). An agent file's
    /// `limits.max_parallel` may lower it for that agent, never raise it.
    pub max_parallel_tool_calls: usize,
    /// `MAX_TOOL_CALLS_IN_FLIGHT`: the most tool calls of the whole process that run at once, 1 to
    /// [`MAX_TOOL_CALLS_IN_FLIGHT_LIMIT`]. The per-turn bound sits inside it (ADR 0065).
    pub max_tool_calls_in_flight: usize,
    /// `MAX_MODEL_CALLS`: the most model calls in flight in the process, 1 to
    /// [`MAX_MODEL_CALLS_LIMIT`].
    pub max_model_calls: usize,
    /// `MODEL_TOKENS_PER_MINUTE`: the model's tokens per minute, or `None` to meter none.
    pub model_tokens_per_minute: Option<u32>,
    /// `MAX_PROCESSES`: the most commands (`run`, `run_command`, checks, background commands and
    /// language servers) at once, 1 to [`MAX_PROCESSES_LIMIT`] (ADR 0065).
    pub max_processes: usize,
    /// `MAX_GIT_PROCESSES`: the most git processes at once, 1 to [`MAX_GIT_PROCESSES_LIMIT`].
    pub max_git_processes: usize,
    /// `COMMAND_MEMORY_MAX`: the memory one command may use, in bytes.
    pub command_memory_max: u64,
    /// `COMMAND_CPU_MAX`: the CPU one command may use, in millicores.
    pub command_cpu_max: u32,
    /// `MAX_RUN_CONTINUATIONS`: the most times `run.ending` hooks may keep one run going, 0 to
    /// `MAX_RUN_CONTINUATIONS_LIMIT`; hand it to `LlmAgentBuilder::max_run_continuations`.
    pub max_run_continuations: u32,
}

impl WorkerSettings {
    /// Read `WORKERS` (at least 1) and `WORKER_ID` (see [`is_worker_id`]), adding a problem for
    /// each one that is unusable.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let workers = parse_or(&get, "WORKERS", 4usize, problems);
        if workers == 0 {
            problems.push("WORKERS must be at least 1".into());
        }
        let worker_id = get("WORKER_ID").map(|id| id.trim().to_owned());
        if let Some(id) = &worker_id
            && !is_worker_id(id)
        {
            problems.push(format!(
                "WORKER_ID {id:?} is not usable: 1 to 128 letters, digits, `.`, `_` or `-`, not starting with `.`"
            ));
        }
        let max_parallel_tool_calls = parse_max_parallel(&get, problems);
        let max_tool_calls_in_flight = bounded_count(
            &get,
            "MAX_TOOL_CALLS_IN_FLIGHT",
            DEFAULT_MAX_TOOL_CALLS_IN_FLIGHT,
            MAX_TOOL_CALLS_IN_FLIGHT_LIMIT,
            problems,
        );
        let max_model_calls = bounded_count(
            &get,
            "MAX_MODEL_CALLS",
            DEFAULT_MAX_MODEL_CALLS,
            MAX_MODEL_CALLS_LIMIT,
            problems,
        );
        let model_tokens_per_minute = parse_tokens_per_minute(&get, problems);
        let max_processes = bounded_count(
            &get,
            "MAX_PROCESSES",
            DEFAULT_MAX_PROCESSES,
            MAX_PROCESSES_LIMIT,
            problems,
        );
        let max_git_processes = bounded_count(
            &get,
            "MAX_GIT_PROCESSES",
            DEFAULT_MAX_GIT_PROCESSES,
            MAX_GIT_PROCESSES_LIMIT,
            problems,
        );
        let command_memory_max = parse_command_memory(&get, problems);
        let command_cpu_max = parse_command_cpu(&get, problems);
        let max_run_continuations = {
            let n = parse_or(
                &get,
                "MAX_RUN_CONTINUATIONS",
                DEFAULT_MAX_RUN_CONTINUATIONS,
                problems,
            );
            if n > MAX_RUN_CONTINUATIONS_LIMIT {
                problems.push(format!(
                    "MAX_RUN_CONTINUATIONS must be between 0 and {MAX_RUN_CONTINUATIONS_LIMIT}, got {n}"
                ));
                DEFAULT_MAX_RUN_CONTINUATIONS
            } else {
                n
            }
        };
        Self {
            workers,
            worker_id,
            max_parallel_tool_calls,
            max_tool_calls_in_flight,
            max_model_calls,
            model_tokens_per_minute,
            max_processes,
            max_git_processes,
            command_memory_max,
            command_cpu_max,
            max_run_continuations,
        }
    }

    /// The process's budget: this many runs ([`WORKERS`](Self::workers)), the two pools of
    /// [ADR 0065](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0065-resource-governance-admission-pools-and-os-limits.md)
    /// slice 2, the process pools and the memory and CPU of one command (slice 3) and, when the
    /// deployment meters them, the tokens per minute. Every other ceiling is `Budget::UNLIMITED`:
    /// the slices that build them lower it.
    #[must_use]
    pub fn budget(&self) -> adam_budget::Budget {
        let budget = adam_budget::Budget::builder()
            .runs(u32::try_from(self.workers).unwrap_or(u32::MAX))
            .tool_calls(u32::try_from(self.max_tool_calls_in_flight).unwrap_or(u32::MAX))
            .model_calls(u32::try_from(self.max_model_calls).unwrap_or(u32::MAX))
            .processes(u32::try_from(self.max_processes).unwrap_or(u32::MAX))
            .git(u32::try_from(self.max_git_processes).unwrap_or(u32::MAX))
            .command_memory(self.command_memory_max)
            .command_cpu(self.command_cpu_max)
            // The share ADR 0065 decision 11 gives one conversation: half of each pool.
            .per_conversation_share(adam_budget::Ratio::HALF);
        match self.model_tokens_per_minute {
            Some(tokens) => budget.tokens_per_minute(tokens).build(),
            None => budget.build(),
        }
    }

    /// The runtime options these settings give: this many runs at once, under this id. The claim
    /// scope is any run's, as for a worker that keeps no files of a run; a binary that pins runs
    /// sets [`RuntimeOptions::claim_scope`] itself.
    pub fn options(&self) -> RuntimeOptions {
        RuntimeOptions {
            worker_id: self.worker_id.clone(),
            concurrency: self.workers,
            ..RuntimeOptions::default()
        }
    }
}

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

/// `MODEL_WIRE` (ADR 0097): `responses` (also unset), `chat` or `anthropic`; anything else is not a
/// wire and is a startup problem, never a silent fallback.
fn parse_wire(raw: &Option<String>, problems: &mut Vec<String>) -> Wire {
    match raw.as_deref().map(str::trim) {
        None | Some("responses") => Wire::Responses,
        Some("chat") => Wire::Chat,
        Some("anthropic") => Wire::Anthropic,
        Some(_) => {
            problems.push("MODEL_WIRE must be `responses`, `chat` or `anthropic`".into());
            Wire::Responses
        }
    }
}

/// `MODEL_ANTHROPIC_AUTH` (`x-api-key`, the default, or `bearer`) and `MODEL_ANTHROPIC_VERSION`
/// (the `anthropic-version` header, [`adam_model_anthropic::DEFAULT_VERSION`] by default): they
/// belong to the Messages wire, so on another one a value is a startup problem, never ignored.
fn parse_anthropic(
    get: &impl Fn(&str) -> Option<String>,
    wire: Wire,
    problems: &mut Vec<String>,
) -> (AuthStyle, String) {
    let auth = get("MODEL_ANTHROPIC_AUTH");
    let version = get("MODEL_ANTHROPIC_VERSION");
    if wire != Wire::Anthropic {
        for (name, value) in [
            ("MODEL_ANTHROPIC_AUTH", &auth),
            ("MODEL_ANTHROPIC_VERSION", &version),
        ] {
            if value.is_some() {
                problems.push(format!(
                    "{name} only fits MODEL_WIRE=anthropic: unset it or set MODEL_WIRE=anthropic"
                ));
            }
        }
        return (
            AuthStyle::ApiKey,
            adam_model_anthropic::DEFAULT_VERSION.into(),
        );
    }
    let auth = match auth.as_deref() {
        None | Some("x-api-key") => AuthStyle::ApiKey,
        Some("bearer") => AuthStyle::Bearer,
        Some(_) => {
            problems.push("MODEL_ANTHROPIC_AUTH must be `x-api-key` or `bearer`".into());
            AuthStyle::ApiKey
        }
    };
    let version = match version {
        None => adam_model_anthropic::DEFAULT_VERSION.to_owned(),
        Some(v)
            if v.len() <= 32
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.') =>
        {
            v
        }
        Some(_) => {
            problems
                .push("MODEL_ANTHROPIC_VERSION must be a version word such as `2023-06-01`".into());
            adam_model_anthropic::DEFAULT_VERSION.to_owned()
        }
    };
    (auth, version)
}

/// What a profile says that only fits the chat wire: `thinking_budget` is a chat gateway's
/// `thinking` member, which Responses has no place for. The two effort-shaped words stay, because
/// a profile cannot declare its levels without one; on Responses the level is `reasoning.effort`
/// whichever it names.
fn wire_refuses_profile_shapes(wire: Wire, profiles: &ModelProfiles, problems: &mut Vec<String>) {
    // The Messages wire has `thinking` with a budget of its own: the shape is that wire's.
    if wire != Wire::Responses {
        return;
    }
    for (model, profile) in &profiles.profiles {
        if profile.reasoning_wire == Some(ReasoningWire::ThinkingBudget) {
            problems.push(format!(
                "MODEL_ALIASES_FILE: the profile of {model:?} names the `thinking_budget` reasoning wire, which only fits MODEL_WIRE=chat: use `reasoning_effort` or set MODEL_WIRE=chat"
            ));
        }
    }
}

/// `MODEL_AUTH` and, with `device`, `MODEL_OAUTH_ISSUER`, `MODEL_OAUTH_CLIENT_ID` and
/// `MODEL_OAUTH_SCOPE`: whether `device` was chosen, and its provider (`None` for `key`, the
/// default, or when a setting has a problem). Each problem is added; nothing is sent.
fn parse_device_grant(
    lookup: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> (bool, Option<DeviceGrant>) {
    match not_blank(lookup, "MODEL_AUTH")
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("key" | "injector" | "leaf") => return (false, None),
        Some("device") => {}
        Some(_) => {
            problems.push("MODEL_AUTH must be `key`, `device`, `injector` or `leaf`".into());
            return (false, None);
        }
    }
    let mut required = |name: &str| {
        let value = not_blank(lookup, name);
        if value.is_none() {
            problems.push(format!("{name} is required with MODEL_AUTH=device"));
        }
        value
    };
    let issuer = required("MODEL_OAUTH_ISSUER");
    let client_id = required("MODEL_OAUTH_CLIENT_ID");
    let (Some(issuer), Some(client_id)) = (issuer, client_id) else {
        return (true, None);
    };
    let mut settings = DeviceGrantSettings::new(issuer, client_id);
    if let Some(scope) = not_blank(lookup, "MODEL_OAUTH_SCOPE") {
        settings.scope = scope;
    }
    let grant = match DeviceGrant::new(settings, std::sync::Arc::new(LogPrompt)) {
        Ok(grant) => Some(grant),
        Err(OAuthConfigError::InvalidIssuer(_)) => {
            problems.push(
                "MODEL_OAUTH_ISSUER must be an absolute https URL (http only on a loopback address)".into(),
            );
            None
        }
        Err(e) => {
            problems.push(format!("MODEL_AUTH=device: {e}"));
            None
        }
    };
    (true, grant)
}

/// Whether the model calls are signed with the process's own leaf (ADR 0109 decision 5): `MODEL_AUTH=leaf`, and
/// the default when `MODEL_AUTH` is unset and a leaf source is set (`LEAF_SOURCE` is not `none`).
fn is_leaf(lookup: &impl Fn(&str) -> Option<String>) -> bool {
    match not_blank(lookup, "MODEL_AUTH") {
        Some(auth) => auth.eq_ignore_ascii_case("leaf"),
        None => not_blank(lookup, "LEAF_SOURCE").is_some_and(|s| !s.eq_ignore_ascii_case("none")),
    }
}

/// Whether `MODEL_AUTH` is `injector` (ADR 0067).
fn is_injector(lookup: &impl Fn(&str) -> Option<String>) -> bool {
    not_blank(lookup, "MODEL_AUTH").is_some_and(|auth| auth.eq_ignore_ascii_case("injector"))
}

/// Push `message` once: the service's and the model's checks both run on a worker.
fn push_once(problems: &mut Vec<String>, message: String) {
    if !problems.contains(&message) {
        problems.push(message);
    }
}

/// A retired signing variable (the model-call signing of ADR 0104, the owner's decision of
/// 2026-12-03: adam signs no model call, the person's envelope and its binding travel with it) that
/// is set (not blank) is a startup error naming it, never an ignored one: a deployment that
/// believes its calls are signed would send them without.
fn check_retired_settings(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) {
    let retired = crate::keys::DEPRECATED_ALIASES.iter().filter(|name| {
        crate::keys::RETIRED_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    });
    for var in retired {
        if not_blank(lookup, var).is_some() {
            push_once(
                problems,
                format!(
                    "{var} is set, but adam no longer signs model calls (ADR 0104): the person's \
                     envelope and its binding travel with each call, and the process signs with its own \
                     leaf (MODEL_AUTH=leaf, ADR 0109). Unset {var}"
                ),
            );
        }
    }
}

/// `MODEL_CA_FILE`: the certificates of the PEM file it names, `None` when unset. A file that
/// cannot be read, is not PEM or holds no certificate the TLS backend accepts is a problem.
fn parse_ca_file(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<ExtraRoots> {
    let raw = get("MODEL_CA_FILE")?;
    let path = std::path::PathBuf::from(raw.trim());
    match ExtraRoots::read(&path) {
        Ok(roots) => Some(roots),
        Err(e) => {
            problems.push(format!(
                "MODEL_CA_FILE {:?}: {e}",
                path.display().to_string()
            ));
            None
        }
    }
}

/// The words of a `MODEL_*_MODALITIES` value: a comma-separated list of `text` and `image`, which
/// must hold `text`. `None`, with a problem, for anything else.
fn parse_modalities(name: &str, raw: &str, problems: &mut Vec<String>) -> Option<Vec<String>> {
    let words: Vec<String> = raw
        .split(',')
        .map(|w| w.trim().to_ascii_lowercase())
        .collect();
    if words
        .iter()
        .any(|w| !matches!(w.as_str(), "text" | "image"))
        || words.is_empty()
    {
        problems.push(format!("{name} must be `text` or `text,image`"));
        return None;
    }
    if !words.iter().any(|w| w == "text") {
        problems.push(format!("{name} must include `text`"));
        return None;
    }
    Some(words)
}

/// `MODEL_INPUT_MODALITIES`, the `MODEL_IMAGE_*` limits and `MODEL_OUTPUT_MODALITIES`: the limits
/// when the model sees images, `None` for text only. An image variable set while the model is text
/// only is a problem that names it, so a deployer is never silently ignored; so is `image` in
/// `MODEL_OUTPUT_MODALITIES`.
fn parse_images(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<ImageLimits> {
    if let Some(raw) = get("MODEL_OUTPUT_MODALITIES")
        && let Some(words) = parse_modalities("MODEL_OUTPUT_MODALITIES", &raw, problems)
        && words.iter().any(|w| w == "image")
    {
        problems.push(
            "MODEL_OUTPUT_MODALITIES: `image` is not built for any provider yet; an image is made by an MCP server"
                .into(),
        );
    }
    let sees = match get("MODEL_INPUT_MODALITIES") {
        None => false,
        Some(raw) => parse_modalities("MODEL_INPUT_MODALITIES", &raw, problems)
            .is_some_and(|words| words.iter().any(|w| w == "image")),
    };
    let limits = [
        "MODEL_IMAGE_MAX_BYTES",
        "MODEL_IMAGE_MAX_COUNT",
        "MODEL_IMAGE_MAX_SIDE",
        "MODEL_IMAGE_SOURCES",
    ];
    if !sees {
        for name in limits {
            if get(name).is_some() {
                problems.push(format!(
                    "{name} is set but MODEL_INPUT_MODALITIES does not include `image`: set it to `text,image` or remove {name}"
                ));
            }
        }
        return None;
    }
    let number = |name: &str,
                  default: u64,
                  range: std::ops::RangeInclusive<u64>,
                  problems: &mut Vec<String>| {
        match get(name) {
            None => default,
            Some(raw) => match raw.trim().parse::<u64>() {
                Ok(n) if range.contains(&n) => n,
                _ => {
                    problems.push(format!(
                        "{name} must be a whole number from {} to {}",
                        range.start(),
                        range.end()
                    ));
                    default
                }
            },
        }
    };
    let max_bytes = number(
        "MODEL_IMAGE_MAX_BYTES",
        IMAGE_MAX_BYTES_DEFAULT,
        1..=IMAGE_MAX_BYTES_LIMIT,
        problems,
    );
    let max_count = number(
        "MODEL_IMAGE_MAX_COUNT",
        IMAGE_MAX_COUNT_DEFAULT as u64,
        1..=IMAGE_MAX_COUNT_LIMIT as u64,
        problems,
    );
    let max_side = number(
        "MODEL_IMAGE_MAX_SIDE",
        u64::from(IMAGE_MAX_SIDE_DEFAULT),
        u64::from(*IMAGE_MAX_SIDE_RANGE.start())..=u64::from(*IMAGE_MAX_SIDE_RANGE.end()),
        problems,
    );
    if max_bytes.saturating_mul(max_count) > IMAGE_REQUEST_MAX_BYTES {
        problems.push(format!(
            "MODEL_IMAGE_MAX_BYTES ({max_bytes}) times MODEL_IMAGE_MAX_COUNT ({max_count}) is over {} MiB, the most a request may carry: lower one of them",
            IMAGE_REQUEST_MAX_BYTES / (1024 * 1024)
        ));
    }
    let sources = match get("MODEL_IMAGE_SOURCES") {
        None => BTreeSet::from([ImageOrigin::Person, ImageOrigin::Workspace]),
        Some(raw) => {
            let mut set = BTreeSet::new();
            for word in raw.split(',').map(str::trim) {
                match word {
                    "person" => set.insert(ImageOrigin::Person),
                    "workspace" => set.insert(ImageOrigin::Workspace),
                    "mcp" => set.insert(ImageOrigin::Mcp),
                    _ => {
                        problems.push(
                            "MODEL_IMAGE_SOURCES must be a comma-separated subset of `person`, `workspace`, `mcp`"
                                .into(),
                        );
                        return None;
                    }
                };
            }
            set
        }
    };
    Some(ImageLimits {
        max_bytes,
        max_count: usize::try_from(max_count).unwrap_or(IMAGE_MAX_COUNT_DEFAULT),
        max_side: u32::try_from(max_side).unwrap_or(IMAGE_MAX_SIDE_DEFAULT),
        sources,
    })
}

/// `MODEL_ALIASES_FILE`: the per-model profiles (ADR 0063, ADR 0064), JSON only for now. Each
/// problem names the file and the profile or preset and key it is about; an unreadable file is one
/// problem, and an empty set is returned either way, so the rest of the configuration is still
/// reported.
/// The aliases among `aliases` that cannot be an OpenTelemetry label ([ANR-1512]), sorted and
/// without duplicates.
///
/// A metric labelled by an alias outside [`adam_otel::labels::Name`]'s alphabet is **not emitted
/// at all** — no substitute label, no counter of refusals — so a deployment using one loses every
/// model metric and nothing else says so.
fn aliases_outside_labels<'a>(aliases: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut out: Vec<&str> = aliases.into_iter().collect();
    out.sort_unstable();
    out.dedup();
    out.retain(|alias| adam_otel::labels::Name::new(*alias).is_err());
    out
}

/// Warn, once per alias, when an alias cannot be an OTel label ([ANR-1512]): the deployment keeps
/// booting (refusing would stop a deployment that boots today, which is the owner's to ask for) and
/// nothing is normalised (a lower-cased alias is a different model to the gateway).
fn warn_about_aliases(file: Option<&std::path::Path>, profiles: &ModelProfiles, model: &str) {
    let source = if file.is_some() {
        "MODEL_ALIASES_FILE"
    } else {
        "MODEL"
    };
    let aliases = profiles
        .profiles
        .keys()
        .map(String::as_str)
        .chain((!model.is_empty()).then_some(model));
    for alias in aliases_outside_labels(aliases) {
        tracing::warn!(
            alias = %alias,
            source,
            "this alias cannot be an OpenTelemetry label, so every model metric for it is \
             dropped: labels accept [a-z0-9._-] and at most 64 bytes (ANR-1512)"
        );
    }
}

fn parse_profiles(path: Option<&std::path::Path>, problems: &mut Vec<String>) -> ModelProfiles {
    const NAME: &str = "MODEL_ALIASES_FILE";
    let Some(path) = path else {
        return ModelProfiles::default();
    };
    let shown = path.display().to_string();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            problems.push(format!("{NAME} {shown:?} cannot be read: {}", e.kind()));
            return ModelProfiles::default();
        }
    };
    match ModelProfiles::parse_json(&text) {
        Ok(profiles) => profiles,
        Err(errors) => {
            for error in errors {
                problems.push(format!("{NAME} {shown:?}: {error}"));
            }
            ModelProfiles::default()
        }
    }
}

/// Whether the startup log warns that the alias has no `maxOutputTokensLimit` (ADR 0064): a
/// profiles file is set and the profile gives none (or does not exist). With no file the 128,000
/// fallback is logged at `info`, not as a warning.
fn warns_no_output_limit(
    model_aliases_file: Option<&std::path::Path>,
    profiles: &ModelProfiles,
    alias: &str,
) -> bool {
    model_aliases_file.is_some()
        && !alias.is_empty()
        && profiles
            .profile(alias)
            .and_then(|p| p.max_output_tokens_limit)
            .is_none()
}

/// `MODEL_EXTRA_BODY`: a JSON object, or a problem. The message names what is wrong and never
/// repeats the value (a parse error of `serde_json` says where, not what).
fn parse_extra_body(
    raw: &Option<String>,
    wire: Wire,
    problems: &mut Vec<String>,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let raw = raw.as_deref()?;
    let value: serde_json::Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(e) => {
            problems.push(format!(
                "MODEL_EXTRA_BODY is not valid JSON ({}, line {} column {})",
                match e.classify() {
                    serde_json::error::Category::Eof => "it ends too soon",
                    _ => "it does not parse",
                },
                e.line(),
                e.column()
            ));
            return None;
        }
    };
    let serde_json::Value::Object(map) = value else {
        problems.push(
            "MODEL_EXTRA_BODY must be a JSON object, like {\"reasoning_effort\":\"medium\"}".into(),
        );
        return None;
    };
    // The members the runtime owns on each wire (the clients refuse the same lists).
    let owned: &[&str] = match wire {
        Wire::Chat => &["model", "messages", "tools", "tool_choice", "stream"],
        Wire::Anthropic => &[
            "model",
            "max_tokens",
            "system",
            "messages",
            "tools",
            "tool_choice",
            "stream",
        ],
        Wire::Responses => &[
            "model",
            "input",
            "instructions",
            "tools",
            "tool_choice",
            "stream",
            "store",
            "include",
            "previous_response_id",
        ],
    };
    for key in owned {
        if map.contains_key(*key) {
            problems.push(format!(
                "MODEL_EXTRA_BODY may not set `{key}`: the runtime owns it"
            ));
            return None;
        }
    }
    // A member of the chat shape on another wire is a request the provider answers with a 400
    // (or ignores): refused at startup, never dropped.
    if wire != Wire::Chat {
        let chat_shaped: &[&str] = if wire == Wire::Anthropic {
            // `thinking` and `max_tokens` are Messages members (the first is welcome, the second
            // is the runtime's, refused above).
            &[
                "reasoning_effort",
                "max_completion_tokens",
                "stream_options",
            ]
        } else {
            &[
                "messages",
                "reasoning_effort",
                "max_tokens",
                "max_completion_tokens",
                "stream_options",
                "thinking",
            ]
        };
        for key in chat_shaped.iter().copied() {
            if map.contains_key(key) {
                problems.push(format!(
                    "MODEL_EXTRA_BODY sets `{key}`, which only fits MODEL_WIRE=chat: on `{wire}` use the wire's own member (for the level, a profile's reasoning effort) or set MODEL_WIRE=chat"
                ));
                return None;
            }
        }
    }
    Some(map).filter(|map| !map.is_empty())
}

/// The largest `DEFAULT_MODEL_CONTEXT_WINDOW`: the largest count a `usage/v1` report may carry
/// (2^53 - 1, the largest integer a JSON number keeps exactly), the same bound as a profile's
/// `contextWindow`.
pub use adam_model::MAX_CONTEXT_WINDOW;

/// The variable of the window of the model `MODEL` names when its profile names none (ADR 0088).
const DEFAULT_CONTEXT_WINDOW_VAR: &str = "DEFAULT_MODEL_CONTEXT_WINDOW";

/// The deprecated alias of [`DEFAULT_CONTEXT_WINDOW_VAR`], kept for one minor release (ADR 0088
/// decision 2).
const DEPRECATED_CONTEXT_WINDOW_VAR: &str = "MODEL_CONTEXT_WINDOW";

/// `DEFAULT_MODEL_CONTEXT_WINDOW`, else its deprecated alias `MODEL_CONTEXT_WINDOW` (ADR 0088
/// decision 2). The alias is read only when the new variable is unset, and warns once (this runs
/// once, at startup). Both set to different values is a problem naming both: two answers to one
/// question fail closed. Both set to the same value is that value, with the warning.
fn parse_default_context_window(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<u64> {
    let current = get(DEFAULT_CONTEXT_WINDOW_VAR);
    let Some(deprecated) = get(DEPRECATED_CONTEXT_WINDOW_VAR) else {
        return current
            .and_then(|raw| parse_context_window(DEFAULT_CONTEXT_WINDOW_VAR, &raw, problems));
    };
    tracing::warn!(
        variable = DEPRECATED_CONTEXT_WINDOW_VAR,
        rename_to = DEFAULT_CONTEXT_WINDOW_VAR,
        "a deprecated context window variable is set: rename it (ADR 0088)"
    );
    let alias = parse_context_window(DEPRECATED_CONTEXT_WINDOW_VAR, &deprecated, problems);
    let Some(current) = current else {
        return alias;
    };
    let window = parse_context_window(DEFAULT_CONTEXT_WINDOW_VAR, &current, problems);
    if let (Some(window), Some(alias)) = (window, alias)
        && window != alias
    {
        problems.push(format!(
            "{DEFAULT_CONTEXT_WINDOW_VAR} and {DEPRECATED_CONTEXT_WINDOW_VAR} (its deprecated \
             alias) give different windows: set {DEFAULT_CONTEXT_WINDOW_VAR} alone"
        ));
        return None;
    }
    window
}

/// The variable `name` (`DEFAULT_MODEL_CONTEXT_WINDOW` or its alias): a whole number of tokens
/// from 1 to [`MAX_CONTEXT_WINDOW`], or a problem.
fn parse_context_window(name: &str, raw: &str, problems: &mut Vec<String>) -> Option<u64> {
    match raw.trim().parse::<u64>() {
        Ok(window) if (1..=MAX_CONTEXT_WINDOW).contains(&window) => Some(window),
        _ => {
            problems.push(format!(
                "{name} must be a whole number of tokens from 1 to {MAX_CONTEXT_WINDOW}, like 131072"
            ));
            None
        }
    }
}

/// The default of `MODEL_PARK_LIMIT`: 24 hours.
const MODEL_PARK_LIMIT_DEFAULT: Duration = Duration::from_secs(24 * 60 * 60);

/// The range of `MODEL_PARK_LIMIT`: a minute to thirty days.
const MODEL_PARK_LIMIT_RANGE: std::ops::RangeInclusive<Duration> =
    Duration::from_secs(60)..=Duration::from_secs(30 * 24 * 60 * 60);

/// `MODEL_SWITCH_CONFIRM` (ADR 0097): `on` (also unset) or `off`; any other word is a startup
/// problem, never a silent fallback to a run that does not ask.
fn parse_switch_confirm(
    raw: &Option<String>,
    problems: &mut Vec<String>,
) -> adam_model::SwitchConfirm {
    let Some(raw) = raw.as_deref() else {
        return adam_model::SwitchConfirm::default();
    };
    adam_model::SwitchConfirm::parse(raw).unwrap_or_else(|| {
        problems.push("MODEL_SWITCH_CONFIRM must be `on` or `off`".into());
        adam_model::SwitchConfirm::default()
    })
}

/// `MODEL_URGENCY_CEILING`, `MODEL_URGENCY_FALLBACK` and `MODEL_URGENCY_RETENTION` (ADR 0098):
/// each a word, unset meaning the default of [`adam_model::UrgencyPolicy`]; any other word is a
/// startup problem, never a silent fallback to a call that waits (or does not).
fn parse_urgency_policy(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> adam_model::UrgencyPolicy {
    use adam_model::{DeferredOrder, Fallback, RetentionPolicy, Urgency};
    let mut policy = adam_model::UrgencyPolicy::default();
    if let Some(raw) = get("MODEL_URGENCY_CEILING") {
        match Urgency::parse(&raw) {
            Some(level) => policy.ceiling = level,
            None => problems
                .push("MODEL_URGENCY_CEILING must be `interactive`, `deferred` or `bulk`".into()),
        }
    }
    if let Some(raw) = get("MODEL_URGENCY_FALLBACK") {
        match Fallback::parse(&raw) {
            Some(fallback) => policy.fallback = fallback,
            None => problems.push("MODEL_URGENCY_FALLBACK must be `nearest` or `fail`".into()),
        }
    }
    if let Some(raw) = get("MODEL_URGENCY_DEFERRED_ORDER") {
        match DeferredOrder::parse(&raw) {
            Some(order) => policy.deferred_order = order,
            None => problems.push(
                "MODEL_URGENCY_DEFERRED_ORDER must be `tier-first` or `off-peak-first`".into(),
            ),
        }
    }
    if let Some(raw) = get("MODEL_URGENCY_RETENTION") {
        match RetentionPolicy::parse(&raw) {
            Some(retention) => policy.retention = retention,
            None => problems.push("MODEL_URGENCY_RETENTION must be `allow` or `forbid`".into()),
        }
    }
    policy
}

/// `MODEL_PEAK_HOURS` (ADR 0098, slice D8): unset or empty is no hours; anything the grammar of
/// [`adam_model::PeakHours`] refuses is a startup problem.
fn parse_peak_hours(
    raw: &Option<String>,
    problems: &mut Vec<String>,
) -> Option<adam_model::PeakHours> {
    let raw = raw.as_deref().filter(|r| !r.trim().is_empty())?;
    match adam_model::PeakHours::parse(raw) {
        Ok(hours) => Some(hours),
        Err(error) => {
            problems.push(format!(
                "MODEL_PEAK_HOURS must be like `Mon-Fri 01:00-04:00,06:00-10:00 UTC`: {error}"
            ));
            None
        }
    }
}

/// `MODEL_BACKGROUND_WINDOW` (ADR 0098, slice D2): `off` (also unset), `soonest`, `2h` or `8h`; any
/// other word is a startup problem, and so is a window on a wire that has no background mode.
fn parse_background_window(
    raw: &Option<String>,
    wire: Wire,
    problems: &mut Vec<String>,
) -> Option<adam_model_responses::BackgroundWindow> {
    use adam_model_responses::BackgroundWindow;
    let raw = raw.as_deref()?;
    let window = match raw.trim().to_ascii_lowercase().as_str() {
        "off" => return None,
        "soonest" => BackgroundWindow::Soonest,
        "2h" => BackgroundWindow::TwoHours,
        "8h" => BackgroundWindow::EightHours,
        _ => {
            problems.push("MODEL_BACKGROUND_WINDOW must be `off`, `soonest`, `2h` or `8h`".into());
            return None;
        }
    };
    if wire != Wire::Responses {
        problems.push(
            "MODEL_BACKGROUND_WINDOW only fits MODEL_WIRE=responses (background mode is a feature of OpenAI's Responses API)"
                .into(),
        );
        return None;
    }
    Some(window)
}

/// `MODEL_BATCH` (ADR 0098, slices D4, D5 and D12): a boolean, off when unset. Every wire has a batch
/// now; a provider that does not offer it in this shape is refused by `MODEL_PROVIDER`.
fn parse_batch(
    get: &impl Fn(&str) -> Option<String>,
    wire: Wire,
    problems: &mut Vec<String>,
) -> bool {
    // The chat wire speaks OpenAI Batch too (ADR 0098, slice D12): `/v1/chat/completions` lines.
    let _ = wire;
    parse_flag(get, "MODEL_BATCH", problems)
}

/// `MODEL_PROVIDER` (ADR 0098, slice D6): `deepinfra`, `openrouter` or `together`, unset for none.
/// Any other word, a wire the provider does not speak, and a setting that turns on a mechanism the
/// provider does not offer in a shape the client sends (`wanted`: batch, background, the tier) are
/// startup problems, so the refusal is here and not a 404 at the provider.
fn parse_provider(
    raw: &Option<String>,
    wire: Wire,
    wanted: (bool, bool, Option<adam_model_openai::ServiceTier>),
    problems: &mut Vec<String>,
) -> Option<adam_model::Provider> {
    use adam_model::{Mechanism, Provider};
    let raw = raw.as_deref()?;
    let Some(provider) = Provider::parse(raw) else {
        problems.push("MODEL_PROVIDER must be `deepinfra`, `openrouter` or `together`".into());
        return None;
    };
    let offers = provider.offers();
    let speaks = offers.wires();
    if !speaks.contains(&wire) {
        let list = speaks
            .iter()
            .map(|w| format!("`{w}`"))
            .collect::<Vec<_>>()
            .join(" or ");
        problems.push(format!(
            "MODEL_PROVIDER={provider} is declared to speak the {list} wire, not `{wire}` (its endpoints, as its documentation lists them): set MODEL_WIRE accordingly or unset MODEL_PROVIDER"
        ));
        return Some(provider);
    }
    let (batch, background, tier) = wanted;
    for (on, setting, mechanism) in [
        (batch, "MODEL_BATCH", Mechanism::Batch),
        (background, "MODEL_BACKGROUND_WINDOW", Mechanism::Background),
        (tier.is_some(), "MODEL_SERVICE_TIER", Mechanism::Tier),
    ] {
        if !on {
            continue;
        }
        if let Some(why) = offers.refusal(mechanism, wire) {
            problems.push(format!("MODEL_PROVIDER with {setting}: {why}"));
        }
    }
    if let Some(tier) = tier
        && offers.refusal(Mechanism::Tier, wire).is_none()
        && !offers.accepts_tier(wire, tier.word())
    {
        problems.push(format!(
            "MODEL_PROVIDER={provider} does not accept the service tier `{}`",
            tier.word()
        ));
    }
    Some(provider)
}

/// `MODEL_SERVICE_TIER` (ADR 0098, slice D7): `flex` or `spot`, unset for none; the tier is a
/// parameter of the chat wire only.
fn parse_service_tier(
    get: &impl Fn(&str) -> Option<String>,
    wire: Wire,
    problems: &mut Vec<String>,
) -> Option<adam_model_openai::ServiceTier> {
    let raw = get("MODEL_SERVICE_TIER")?;
    let Some(tier) = adam_model_openai::ServiceTier::parse(&raw) else {
        problems.push("MODEL_SERVICE_TIER must be `flex` or `spot`".into());
        return None;
    };
    if wire != Wire::Chat {
        problems.push(
            "MODEL_SERVICE_TIER only fits MODEL_WIRE=chat (a service tier is a parameter of the chat completions API)"
                .into(),
        );
        return None;
    }
    Some(tier)
}

/// `MODEL_TIER_BUDGET_RETRIES`, `_BACKOFF` and `_MAX_WAIT`: how hard a tier call tries, over
/// [`adam_model_openai::TierBudget::default`]. `fall_back` is what `MODEL_URGENCY_FALLBACK` says.
/// `None` without a tier; a budget set without one is a startup problem.
fn parse_tier_budget(
    get: &impl Fn(&str) -> Option<String>,
    tier: Option<adam_model_openai::ServiceTier>,
    fallback: adam_model::Fallback,
    problems: &mut Vec<String>,
) -> Option<adam_model_openai::TierBudget> {
    const NAMES: [&str; 3] = [
        "MODEL_TIER_BUDGET_RETRIES",
        "MODEL_TIER_BUDGET_BACKOFF",
        "MODEL_TIER_BUDGET_MAX_WAIT",
    ];
    if tier.is_none() {
        for name in NAMES {
            if get(name).is_some() {
                problems.push(format!(
                    "{name} is for MODEL_SERVICE_TIER: set a tier (on MODEL_WIRE=chat) or unset it"
                ));
            }
        }
        return None;
    }
    let mut budget = adam_model_openai::TierBudget {
        fall_back: fallback == adam_model::Fallback::Nearest,
        ..adam_model_openai::TierBudget::default()
    };
    if let Some(raw) = get(NAMES[0]) {
        match raw.trim().parse::<u32>() {
            Ok(n) if n <= 10 => budget.retries = n,
            _ => problems.push(format!("{} must be a whole number from 0 to 10", NAMES[0])),
        }
    }
    let span = |name: &str, max: Duration, problems: &mut Vec<String>| {
        let raw = get(name)?;
        let found = parse_span(&raw).filter(|d| (Duration::from_millis(1)..=max).contains(d));
        if found.is_none() {
            problems.push(format!(
                "{name} must be a time such as `500ms`, `2s` or `1m` (whole seconds without a unit), from 1ms to {}s",
                max.as_secs()
            ));
        }
        found
    };
    if let Some(d) = span(NAMES[1], Duration::from_secs(300), problems) {
        budget.backoff = d;
    }
    if let Some(d) = span(NAMES[2], Duration::from_secs(600), problems) {
        budget.max_wait = d;
    }
    Some(budget)
}

/// `MODEL_JOB_MAX_WAIT` (ADR 0098, slice D4): the most a run waits on one provider job, within
/// [`MODEL_PARK_LIMIT_RANGE`]; unset is the mechanism's own window. It means nothing without a
/// mechanism that makes jobs (`MODEL_BATCH`, `MODEL_BACKGROUND_WINDOW`), so there it is a problem.
fn parse_job_max_wait(
    raw: &Option<String>,
    has_jobs: bool,
    problems: &mut Vec<String>,
) -> Option<Duration> {
    let raw = raw.as_deref()?;
    let Some(cap) = parse_span(raw).filter(|d| MODEL_PARK_LIMIT_RANGE.contains(d)) else {
        problems.push(
            "MODEL_JOB_MAX_WAIT must be whole seconds or a whole number with `s`, `m`, `h` or `d`, from 60s to 30d, like 24h".into(),
        );
        return None;
    };
    if !has_jobs {
        problems.push(
            "MODEL_JOB_MAX_WAIT is for provider jobs: set MODEL_BATCH=true or MODEL_BACKGROUND_WINDOW (on MODEL_WIRE=responses), or unset it"
                .into(),
        );
        return None;
    }
    Some(cap)
}

/// A time: whole seconds, or a whole number with `ms`, `s`, `m`, `h` or `d`.
fn parse_span(raw: &str) -> Option<Duration> {
    let raw = raw.trim();
    let (digits, unit) = match raw.find(|c: char| !c.is_ascii_digit()) {
        Some(at) => raw.split_at(at),
        None => (raw, "s"),
    };
    let millis = match unit {
        "ms" => 1,
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(millis))
        .map(Duration::from_millis)
}

/// `MODEL_PARK_LIMIT`: whole seconds, or a whole number with `s`, `m`, `h` or `d`, within
/// [`MODEL_PARK_LIMIT_RANGE`].
fn parse_park_limit(raw: &Option<String>, problems: &mut Vec<String>) -> Duration {
    let Some(raw) = raw.as_deref().map(str::trim) else {
        return MODEL_PARK_LIMIT_DEFAULT;
    };
    let (digits, unit) = match raw.find(|c: char| !c.is_ascii_digit()) {
        Some(at) => raw.split_at(at),
        None => (raw, "s"),
    };
    let scale = match unit {
        "s" => Some(1),
        "m" => Some(60),
        "h" => Some(3600),
        "d" => Some(86_400),
        _ => None,
    };
    let limit = scale
        .zip(digits.parse::<u64>().ok())
        .and_then(|(scale, n)| n.checked_mul(scale))
        .map(Duration::from_secs)
        .filter(|limit| MODEL_PARK_LIMIT_RANGE.contains(limit));
    limit.unwrap_or_else(|| {
        problems.push(
            "MODEL_PARK_LIMIT must be whole seconds or a whole number with `s`, `m`, `h` or `d`, from 60s to 30d, like 24h".into(),
        );
        MODEL_PARK_LIMIT_DEFAULT
    })
}

/// `MODEL_ECHO_REASONING`: `reasoning_content`, `reasoning`, or off (`false`, `off`, `no`, `0`).
fn parse_echo_reasoning(
    raw: &Option<String>,
    problems: &mut Vec<String>,
) -> Option<ReasoningField> {
    match raw.as_deref().map(str::trim) {
        None | Some("false" | "off" | "no" | "0") => None,
        Some("reasoning_content") => Some(ReasoningField::ReasoningContent),
        Some("reasoning") => Some(ReasoningField::Reasoning),
        Some(_) => {
            problems.push(
                "MODEL_ECHO_REASONING must be `reasoning_content`, `reasoning` or `false`".into(),
            );
            None
        }
    }
}

/// `MODEL_PROMPT_CACHE_KEY`: `off` (also unset) or `conversation`, or a problem.
fn parse_prompt_cache_key(raw: &Option<String>, problems: &mut Vec<String>) -> PromptCacheKey {
    match raw.as_deref().map(str::trim) {
        None | Some("off") => PromptCacheKey::Off,
        Some("conversation") => PromptCacheKey::Conversation,
        Some(_) => {
            problems.push("MODEL_PROMPT_CACHE_KEY must be `off` or `conversation`".into());
            PromptCacheKey::Off
        }
    }
}

/// The default of `THREAD_TOOLS_MAX_CALL_SECS`: one hour.
#[cfg(feature = "mcp")]
pub const DEFAULT_THREAD_TOOLS_MAX_CALL_SECS: u64 = 3600;

/// The default of `MCP_MAX_CALL_SECS`: fifteen minutes.
#[cfg(feature = "mcp")]
pub const DEFAULT_MCP_MAX_CALL_SECS: u64 = 900;

/// The most `MCP_MAX_CALL_SECS` may say: a day.
#[cfg(feature = "mcp")]
pub const MAX_MCP_MAX_CALL_SECS: u64 = 86_400;

/// The most `THREAD_TOOLS_MAX_CALL_SECS` may say: a day.
#[cfg(feature = "mcp")]
pub const MAX_THREAD_TOOLS_MAX_CALL_SECS: u64 = 86_400;

/// What the deployment lets an agent folder's `mcp.json` do (`MCP_ALLOW_STDIO`,
/// `MCP_ALLOW_INSECURE`, `MCP_ALLOW_URL_VARS`), and how long it waits for the thread's tools
/// (`THREAD_TOOLS_MAX_CALL_SECS`). The files say which servers an agent uses; these say which kinds
/// may be used. Every flag is off by default, as in [`McpPolicy`](adam_mcp::McpPolicy).
#[cfg(feature = "mcp")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSettings {
    /// `MCP_ALLOW_STDIO`: a server may be a local process (`command` in `mcp.json`). The file
    /// would decide what this process runs, with this process's rights.
    pub allow_stdio: bool,
    /// `MCP_ALLOW_INSECURE`: a server may be at a plain `http` URL that is not this machine.
    /// Development only: the requests and their headers cross the network in the clear.
    pub allow_insecure: bool,
    /// `MCP_ALLOW_URL_VARS`: a server's `url` may contain `${VAR}`. Off by default because the
    /// MCP client library logs the URL it dials; a credential belongs in `headers`, which are
    /// never logged, and `${VAR}` in a header works without this flag.
    pub allow_url_vars: bool,
    /// `THREAD_TOOLS_MAX_CALL_SECS`: the longest, in seconds, that a call to a tool of the thread's
    /// tools endpoint is waited for. A tool of the orchestration layer says how long it may take
    /// (`_meta["thread-tools/v1"].timeoutSecs`: 125 s for a relayed search, 30 minutes for an
    /// asked agent); the agent waits that long, **capped by this**. 1 to 86400, default 3600.
    pub thread_tools_max_call_secs: u64,
    /// `MCP_MAX_CALL_SECS`: the longest, in seconds, that an agent's own files may ask of one MCP
    /// server: a `timeoutSecs` or a `connectTimeoutSecs` of an `mcp.json` (or of the extra MCP
    /// file) above it is lowered to it, with a warning at startup. The files never decide alone
    /// how long a call may take. 1 to 86400, default 900.
    pub max_call_secs: u64,
    /// `MCP_CA_FILE`: certificates trusted for the MCP servers and the thread-tools endpoint beside
    /// the default roots, read from the PEM file the variable names (`None` when unset). For a
    /// server in the cluster whose certificate a private CA signed: with its CA here it is reached
    /// over `https`, with no need for `MCP_ALLOW_INSECURE`. Not for the model endpoint
    /// (`MODEL_CA_FILE`).
    pub ca_roots: Option<adam_mcp::ExtraRoots>,
}

#[cfg(feature = "mcp")]
impl Default for McpSettings {
    fn default() -> Self {
        Self {
            allow_stdio: false,
            allow_insecure: false,
            allow_url_vars: false,
            thread_tools_max_call_secs: DEFAULT_THREAD_TOOLS_MAX_CALL_SECS,
            max_call_secs: DEFAULT_MCP_MAX_CALL_SECS,
            ca_roots: None,
        }
    }
}

#[cfg(feature = "mcp")]
impl McpSettings {
    /// Read the three flags (`true`/`1`, `false`/`0`), adding a problem for a value that is
    /// neither, and the cap on a call to the thread's tools (a whole number of seconds from 1 to
    /// 86400, else a problem and the default).
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        Self {
            allow_stdio: parse_flag(&get, "MCP_ALLOW_STDIO", problems),
            allow_insecure: parse_flag(&get, "MCP_ALLOW_INSECURE", problems),
            allow_url_vars: parse_flag(&get, "MCP_ALLOW_URL_VARS", problems),
            thread_tools_max_call_secs: parse_max_call_secs(&get, problems),
            max_call_secs: parse_mcp_max_call_secs(&get, problems),
            ca_roots: parse_mcp_ca_file(&get, problems),
        }
    }

    /// The policy `AgentDef::connect_mcp` is given.
    pub fn policy(&self) -> adam_mcp::McpPolicy {
        adam_mcp::McpPolicy::default()
            .trust_roots(self.ca_roots.clone().unwrap_or_default())
            .allow_stdio(self.allow_stdio)
            .allow_insecure(self.allow_insecure)
            .allow_url_secrets(self.allow_url_vars)
            .thread_tools_max_call(std::time::Duration::from_secs(
                self.thread_tools_max_call_secs,
            ))
            .max_call(std::time::Duration::from_secs(self.max_call_secs))
    }
}

/// `MCP_CA_FILE`: the certificates of the PEM file it names, `None` when unset or blank. A file that
/// cannot be read, is not PEM or holds no certificate the TLS backend accepts is a problem.
#[cfg(feature = "mcp")]
fn parse_mcp_ca_file(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<adam_mcp::ExtraRoots> {
    let raw = get("MCP_CA_FILE")?;
    let path = std::path::PathBuf::from(raw.trim());
    match adam_mcp::ExtraRoots::read(&path) {
        Ok(roots) => Some(roots),
        Err(e) => {
            problems.push(format!("MCP_CA_FILE {:?}: {e}", path.display().to_string()));
            None
        }
    }
}

/// `MCP_MAX_CALL_SECS`: 1 to 86400, [`DEFAULT_MCP_MAX_CALL_SECS`] when unset or blank; anything
/// else is a problem and the default.
#[cfg(feature = "mcp")]
fn parse_mcp_max_call_secs(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> u64 {
    const NAME: &str = "MCP_MAX_CALL_SECS";
    let secs = parse_or(get, NAME, DEFAULT_MCP_MAX_CALL_SECS, problems);
    if (1..=MAX_MCP_MAX_CALL_SECS).contains(&secs) {
        return secs;
    }
    problems.push(format!(
        "{NAME} must be between 1 and {MAX_MCP_MAX_CALL_SECS} seconds, got {secs}"
    ));
    DEFAULT_MCP_MAX_CALL_SECS
}

/// `THREAD_TOOLS_MAX_CALL_SECS`: 1 to 86400, [`DEFAULT_THREAD_TOOLS_MAX_CALL_SECS`] when unset or
/// blank; anything else is a problem and the default.
#[cfg(feature = "mcp")]
fn parse_max_call_secs(get: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> u64 {
    const NAME: &str = "THREAD_TOOLS_MAX_CALL_SECS";
    let secs = parse_or(get, NAME, DEFAULT_THREAD_TOOLS_MAX_CALL_SECS, problems);
    if (1..=MAX_THREAD_TOOLS_MAX_CALL_SECS).contains(&secs) {
        return secs;
    }
    problems.push(format!(
        "{NAME} must be between 1 and {MAX_THREAD_TOOLS_MAX_CALL_SECS} seconds, got {secs}"
    ));
    DEFAULT_THREAD_TOOLS_MAX_CALL_SECS
}

#[cfg(test)]
mod tests {
    /// L1's default folder (ADR 0081, on by default): the first state directory that is set, with a
    /// `memory` folder in it; a relative or blank value is not one.
    #[test]
    fn the_default_l1_folder_follows_the_state_directory() {
        use std::path::{Path, PathBuf};
        let dir = |vars: &[(&str, &str)], agent: Option<&Path>| {
            let vars: Vec<(String, String)> = vars
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            default_si_memory_dir(
                &|name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()),
                agent,
            )
        };
        let agent = Path::new("/srv/agent");
        assert_eq!(
            dir(&[], Some(agent)),
            PathBuf::from("/srv/agent/.adam/memory"),
            "no variable: under the agent folder"
        );
        assert_eq!(
            dir(&[], None),
            PathBuf::from(".adam/memory"),
            "no agent folder: the working directory's"
        );
        assert_eq!(
            dir(&[("XDG_STATE_HOME", "/home/a/.local/state")], Some(agent)),
            PathBuf::from("/home/a/.local/state/adam/memory")
        );
        assert_eq!(
            dir(
                &[
                    ("STATE_DIRECTORY", "/var/lib/adam:/var/lib/other"),
                    ("XDG_STATE_HOME", "/home/a/.local/state"),
                ],
                Some(agent)
            ),
            PathBuf::from("/var/lib/adam/memory"),
            "systemd's wins, and its first entry"
        );
        for blank_or_relative in [
            &[("STATE_DIRECTORY", "  "), ("XDG_STATE_HOME", "state")][..],
            &[("STATE_DIRECTORY", "relative"), ("XDG_STATE_HOME", "")][..],
        ] {
            assert_eq!(
                dir(blank_or_relative, Some(agent)),
                PathBuf::from("/srv/agent/.adam/memory"),
                "{blank_or_relative:?}"
            );
        }
    }

    use adam_cell::Cell;
    use std::collections::HashMap;

    use secrecy::ExposeSecret;

    use super::*;

    type Vars = HashMap<&'static str, &'static str>;

    fn full() -> Vars {
        HashMap::from([
            ("DATABASE_URL", "postgres://u:hunter2@db/adam"),
            ("A2A_BEARER_TOKENS", "one, two ,,"),
            ("PUBLIC_URL", "http://agent.svc:8080/"),
        ])
    }

    fn with_role(role: &'static str) -> Vars {
        let mut vars = full();
        vars.insert("ROLE", role);
        vars
    }

    fn lookup(vars: &Vars) -> impl Fn(&str) -> Option<String> + '_ {
        |k| vars.get(k).map(|v| (*v).to_owned())
    }

    fn parse(vars: &Vars) -> Result<ServiceConfig, ConfigError> {
        let mut problems = Vec::new();
        let config = ServiceConfig::parse(&lookup(vars), &mut problems);
        ConfigError::check(problems).map(|()| config)
    }

    fn problems_of(vars: &Vars) -> Vec<String> {
        parse(vars).unwrap_err().problems
    }

    fn mentions(problems: &[String], name: &str) -> bool {
        problems.iter().any(|p| p.starts_with(name))
    }

    #[test]
    fn a_file_variable_must_name_an_existing_file() {
        let dir =
            std::env::temp_dir().join(format!("adam-service-parse-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("mcp.json");
        std::fs::write(&file, "{}").unwrap();
        let file_text = file.display().to_string();
        let dir_text = dir.display().to_string();
        let run = |value: Option<&str>| {
            let mut problems = Vec::new();
            let get = |_: &str| value.map(str::to_owned);
            let found = parse_file(&get, "ADAM_EXTRA_MCP_FILE", &mut problems);
            (found, problems)
        };
        assert_eq!(run(None), (None, vec![]));
        assert_eq!(run(Some(&file_text)), (Some(file.clone()), vec![]));
        assert_eq!(run(Some(&format!("  {file_text} "))), (Some(file), vec![]));
        for bad in [dir_text.as_str(), "/definitely/not/here.json"] {
            let (found, problems) = run(Some(bad));
            assert_eq!(found, None);
            assert!(mentions(&problems, "ADAM_EXTRA_MCP_FILE"), "{problems:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `MEMORY_URL` selects the L2 adapter by its scheme (ADR 0081 decisions 4 and 11): unset is
    /// no L2 and L1 alone, each known scheme names its variant with the URL it carries, any other
    /// scheme is a problem naming the variable, and `Debug` shows never the URL (it may carry a
    /// password).
    #[test]
    fn memory_url_selects_the_adapter_its_scheme_names() {
        let run = |value: Option<&str>| {
            let mut problems = Vec::new();
            let get = |_: &str| value.map(str::to_owned);
            let found = parse_memory_url(&get, &mut problems);
            (found, problems)
        };
        assert_eq!(run(None), (None, Vec::new()), "unset is no L2");
        for (url, variant) in [
            ("mongodb://localhost:27017/adam", "Mongo"),
            ("mongodb+srv://cluster.example/adam", "Mongo"),
            ("postgres://localhost:5432/adam", "Postgres"),
            ("postgresql://localhost:5432/adam", "Postgres"),
            ("redis://localhost:6379", "Redis"),
            ("rediss://cache.example:6380/1", "Redis"),
        ] {
            let (found, problems) = run(Some(url));
            assert_eq!(problems, Vec::<String>::new(), "{url}");
            let store = found.unwrap_or_else(|| panic!("{url} parses"));
            let carried = match &store {
                MemoryStore::Mongo(u) | MemoryStore::Postgres(u) | MemoryStore::Redis(u) => u,
            };
            assert_eq!(carried, url, "{url}");
            assert_eq!(
                format!("{store:?}"),
                format!("MemoryStore::{variant}(<url>)"),
                "the URL never reaches a log"
            );
        }
        let (found, problems) = run(Some("memcached://localhost:11211"));
        assert_eq!(found, None);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("MEMORY_URL"), "{problems:?}");
    }

    #[test]
    fn defaults_apply_and_tokens_are_split() {
        let c = parse(&full()).expect("valid");
        assert_eq!(c.role, Role::All);
        assert_eq!(c.listen_addr, "0.0.0.0:8080".parse().unwrap());
        let tokens: Vec<_> = c
            .a2a_bearer_tokens
            .iter()
            .map(|t| t.expose_secret().to_owned())
            .collect();
        assert_eq!(tokens, ["one", "two"]);
        assert_eq!(c.public_url.unwrap().as_str(), "http://agent.svc:8080/");
        assert_eq!(
            c.worker,
            Some(WorkerSettings {
                workers: 4,
                worker_id: None,
                max_parallel_tool_calls: 10,
                max_tool_calls_in_flight: 4,
                max_model_calls: 2,
                model_tokens_per_minute: None,
                max_processes: 4,
                max_git_processes: 2,
                command_memory_max: adam_budget::default_command_memory(total_ram()),
                command_cpu_max: parse_command_cpu(&|_: &str| None, &mut Vec::new()),
                max_run_continuations: 3,
            })
        );
    }

    /// The process pool and a command's limits (ADR 0065 slice 3): read like the other pools, and a
    /// bad value is a problem naming the variable (exit 78), never a silent default.
    #[test]
    fn the_process_pool_and_command_limits_are_read_and_bounded() {
        let mut vars = full();
        vars.insert("MAX_PROCESSES", "8");
        vars.insert("MAX_GIT_PROCESSES", "3");
        vars.insert("COMMAND_MEMORY_MAX", "2GB");
        vars.insert("COMMAND_CPU_MAX", "1.5");
        let worker = parse(&vars).expect("valid").worker.expect("workers");
        assert_eq!(worker.max_processes, 8);
        assert_eq!(worker.max_git_processes, 3);
        assert_eq!(worker.command_memory_max, 2 * 1024 * 1024 * 1024);
        assert_eq!(worker.command_cpu_max, 1500);
        let budget = worker.budget();
        assert_eq!(budget.processes, 8);
        assert_eq!(budget.git, 3);
        assert_eq!(budget.command_memory, 2 * 1024 * 1024 * 1024);
        assert_eq!(budget.command_cpu, 1500);

        for (name, bad) in [
            ("MAX_PROCESSES", "0"),
            ("MAX_PROCESSES", "257"),
            ("MAX_PROCESSES", "many"),
            ("MAX_GIT_PROCESSES", "0"),
            ("MAX_GIT_PROCESSES", "65"),
            ("COMMAND_MEMORY_MAX", "1MB"),
            ("COMMAND_MEMORY_MAX", "lots"),
            ("COMMAND_CPU_MAX", "0"),
            ("COMMAND_CPU_MAX", "50m"),
            ("COMMAND_CPU_MAX", "fast"),
        ] {
            let mut vars = full();
            vars.insert(name, bad);
            assert!(mentions(&problems_of(&vars), name), "{name}={bad}");
        }
    }

    /// `DEFAULT_LOCALE` names the agent's default language: unset is none, a well-formed tag is
    /// kept, a malformed one is a startup problem (exit 78), never a guessed language.
    /// The pools of ADR 0065 slice 2: read from their variables, with a problem naming each one
    /// that is out of range, never silently clamped.
    #[test]
    fn the_pool_variables_are_read_and_bounded() {
        let c = parse(&full()).expect("valid");
        let worker = c.worker.expect("the role runs workers");
        assert_eq!(worker.max_tool_calls_in_flight, 4);
        assert_eq!(worker.max_model_calls, 2);
        assert_eq!(worker.model_tokens_per_minute, None, "unset meters none");
        let budget = worker.budget();
        assert_eq!(budget.runs, 4, "WORKERS is the run ceiling");
        assert_eq!(budget.tool_calls, 4);
        assert_eq!(budget.model_calls, 2);
        assert_eq!(budget.tokens_per_minute, None);

        let mut vars = full();
        vars.insert("MAX_TOOL_CALLS_IN_FLIGHT", "16");
        vars.insert("MAX_MODEL_CALLS", "8");
        vars.insert("MODEL_TOKENS_PER_MINUTE", "20000");
        let worker = parse(&vars).expect("valid").worker.expect("workers");
        assert_eq!(worker.max_tool_calls_in_flight, 16);
        assert_eq!(worker.max_model_calls, 8);
        assert_eq!(worker.model_tokens_per_minute, Some(20_000));
        assert_eq!(worker.budget().tokens_per_minute, Some(20_000));

        for (name, bad) in [
            ("MAX_TOOL_CALLS_IN_FLIGHT", "0"),
            ("MAX_TOOL_CALLS_IN_FLIGHT", "257"),
            ("MAX_TOOL_CALLS_IN_FLIGHT", "many"),
            ("MAX_MODEL_CALLS", "0"),
            ("MAX_MODEL_CALLS", "65"),
            ("MAX_RUN_CONTINUATIONS", "21"),
            ("MAX_RUN_CONTINUATIONS", "-1"),
            ("MODEL_TOKENS_PER_MINUTE", "0"),
            ("MODEL_TOKENS_PER_MINUTE", "100000001"),
            ("MODEL_TOKENS_PER_MINUTE", "lots"),
        ] {
            let mut vars = full();
            vars.insert(name, bad);
            assert!(mentions(&problems_of(&vars), name), "{name}={bad}");
        }
        let mut vars = full();
        vars.insert("MAX_RUN_CONTINUATIONS", "0");
        let worker = parse(&vars).expect("valid").worker.expect("workers");
        assert_eq!(
            worker.max_run_continuations, 0,
            "0 never lets a hook keep a run going"
        );
        // A blank rate meters none, as an unset one does.
        let mut vars = full();
        vars.insert("MODEL_TOKENS_PER_MINUTE", "  ");
        assert_eq!(
            parse(&vars)
                .expect("valid")
                .worker
                .expect("workers")
                .model_tokens_per_minute,
            None
        );
    }

    #[test]
    fn uploads_inline_max_bytes_is_a_size_in_range_or_a_startup_problem() {
        assert!(
            parse(&full())
                .expect("valid")
                .uploads_inline_max_bytes
                .is_none()
        );
        let mut vars = full();
        vars.insert("UPLOADS_INLINE_MAX_BYTES", "1048576");
        assert_eq!(
            parse(&vars).expect("valid").uploads_inline_max_bytes,
            Some(1_048_576)
        );
        // The ceiling itself is a threshold; one byte past it is not.
        vars.insert("UPLOADS_INLINE_MAX_BYTES", "268435456");
        assert_eq!(
            parse(&vars).expect("valid").uploads_inline_max_bytes,
            Some(268_435_456)
        );
        for bad in ["0", "-1", "ten", "1.5", "268435457"] {
            let mut vars = full();
            vars.insert("UPLOADS_INLINE_MAX_BYTES", bad);
            assert!(
                mentions(&problems_of(&vars), "UPLOADS_INLINE_MAX_BYTES"),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn default_locale_is_a_well_formed_tag_or_a_startup_problem() {
        assert!(parse(&full()).expect("valid").default_locale.is_none());
        let mut vars = full();
        vars.insert("DEFAULT_LOCALE", "fr-FR");
        let c = parse(&vars).expect("valid");
        assert_eq!(c.default_locale.expect("a tag").as_str(), "fr-FR");
        for bad in ["fr_CM", "not a tag", "x-private", "toolongsubtagxx"] {
            let mut vars = full();
            vars.insert("DEFAULT_LOCALE", bad);
            assert!(mentions(&problems_of(&vars), "DEFAULT_LOCALE"), "{bad:?}");
        }
    }

    /// `prompt-statement/v1` is listed exactly when the model calls send the headers: through the
    /// injector (ADR 0104).
    #[test]
    fn the_prompt_statement_follows_model_auth_injector() {
        assert!(!parse(&full()).expect("valid").prompt_statement);
        for (auth, listed) in [("injector", true), ("Injector", true), ("key", false)] {
            let mut vars = full();
            vars.insert("MODEL_AUTH", auth);
            assert_eq!(
                parse(&vars).expect("valid").prompt_statement,
                listed,
                "{auth}"
            );
        }
    }

    /// The card lists `file-refs/v1` only where the model client can send a file by id: the
    /// Responses wire, which is also the default.
    #[test]
    fn the_card_lists_file_refs_with_the_responses_wire() {
        assert!(
            parse(&full()).expect("valid").file_refs,
            "unset is responses"
        );
        for (wire, listed) in [("responses", true), ("chat", false)] {
            let mut vars = full();
            vars.insert("MODEL_WIRE", wire);
            assert_eq!(parse(&vars).expect("valid").file_refs, listed, "{wire}");
        }
    }

    /// `NOTIFY_LOCAL_ONLY` is a startup variable of every role (every role runs
    /// the `notify` component), so a bad value is exit 78, not a late failure.
    #[test]
    fn notify_local_only_is_a_boolean_read_by_every_role() {
        let c = parse(&full()).expect("valid");
        assert!(!c.notify_local_only, "off by default");
        for (raw, want) in [
            ("true", true),
            ("TRUE", true),
            ("1", true),
            ("false", false),
            ("0", false),
        ] {
            let mut vars = full();
            vars.insert("NOTIFY_LOCAL_ONLY", raw);
            assert_eq!(
                parse(&vars).expect("valid").notify_local_only,
                want,
                "{raw:?}"
            );
        }
        // A control plane runs no workers, but it does run `notify`.
        let mut vars = with_role("control-plane");
        vars.insert("NOTIFY_LOCAL_ONLY", "true");
        assert!(parse(&vars).expect("valid").notify_local_only);
        let mut vars = full();
        vars.insert("NOTIFY_LOCAL_ONLY", "yes");
        assert!(mentions(&problems_of(&vars), "NOTIFY_LOCAL_ONLY"));
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let problems = problems_of(&HashMap::new());
        for name in ["DATABASE_URL", "PUBLIC_URL", "A2A_BEARER_TOKENS"] {
            assert!(
                mentions(&problems, name),
                "{name} missing from {problems:?}"
            );
        }
        let mut vars = full();
        vars.insert("LISTEN_ADDR", "everywhere");
        vars.insert("WORKERS", "0");
        vars.insert("WORKER_ID", "a/b");
        vars.insert("PUBLIC_URL", "ftp://x");
        let problems = problems_of(&vars);
        for name in ["LISTEN_ADDR", "WORKERS", "WORKER_ID", "PUBLIC_URL"] {
            assert!(
                mentions(&problems, name),
                "{name} missing from {problems:?}"
            );
        }
    }

    #[test]
    fn max_parallel_tool_calls_is_10_by_default_and_1_to_32() {
        let workers = |value: Option<&'static str>| {
            let mut vars = full();
            if let Some(value) = value {
                vars.insert("MAX_PARALLEL_TOOL_CALLS", value);
            }
            parse(&vars).map(|c| c.worker.unwrap().max_parallel_tool_calls)
        };
        assert_eq!(workers(None).unwrap(), 10);
        assert_eq!(workers(Some("  ")).unwrap(), 10, "blank is unset");
        assert_eq!(workers(Some("1")).unwrap(), 1);
        assert_eq!(workers(Some(" 32 ")).unwrap(), 32);
        for bad in ["0", "33", "x", "-1", "2.5"] {
            let problems = workers(Some(bad)).unwrap_err().problems;
            assert!(
                mentions(&problems, "MAX_PARALLEL_TOOL_CALLS"),
                "{bad}: {problems:?}"
            );
        }
    }

    #[test]
    fn a_control_plane_does_not_validate_max_parallel_tool_calls() {
        let mut vars = with_role("control-plane");
        vars.insert("MAX_PARALLEL_TOOL_CALLS", "99");
        let config = parse(&vars).expect("a control plane does not read it");
        assert!(config.worker.is_none());
    }

    /// Every role reads `MAX_PARALLEL_TOOL_CALLS` for the bounds of a person's `start.config`
    /// (ADR 0054, ANR-1093), so a control plane holds a `config` to what the workers' session
    /// tools do. The roles that run workers still refuse a bad value; a control plane takes it as
    /// the default and starts, as before.
    #[test]
    fn every_role_reads_max_parallel_for_the_session_bounds() {
        for role in ["all", "control-plane", "worker"] {
            let read = |value: Option<&'static str>| {
                let mut vars = with_role(role);
                if let Some(value) = value {
                    vars.insert("MAX_PARALLEL_TOOL_CALLS", value);
                }
                parse(&vars).map(|c| c.sessions.max_parallel_tool_calls)
            };
            assert_eq!(read(None).unwrap(), 10, "{role}");
            assert_eq!(read(Some(" 4 ")).unwrap(), 4, "{role}");
            assert_eq!(read(Some("32")).unwrap(), 32, "{role}");
            for bad in ["0", "33", "x"] {
                match (role, read(Some(bad))) {
                    ("control-plane", Ok(n)) => {
                        assert_eq!(n, 10, "{role}: {bad} is the default");
                    }
                    (_, Err(error)) => assert_eq!(
                        error
                            .problems
                            .iter()
                            .filter(|p| p.starts_with("MAX_PARALLEL_TOOL_CALLS"))
                            .count(),
                        1,
                        "{role}: {bad} is one problem, not two: {error:?}"
                    ),
                    (_, Ok(n)) => panic!("{role}: {bad} was read as {n}"),
                }
            }
        }
    }

    #[test]
    fn session_settings_have_defaults_and_bounds() {
        let sessions = |pairs: &[(&'static str, &'static str)]| {
            let mut vars = full();
            for (k, v) in pairs {
                vars.insert(*k, *v);
            }
            parse(&vars).map(|c| c.sessions)
        };
        let d = sessions(&[]).unwrap();
        assert_eq!(d, SessionSettings::default());
        assert_eq!(
            (
                d.limits.max_open(),
                d.limits.max_working(),
                d.limits.max_rounds()
            ),
            (16, 4, 20)
        );
        assert_eq!(d.idle_ttl, Duration::from_secs(7 * 24 * 3600));
        assert_eq!(
            sessions(&[("SESSION_MAX_OPEN", "  ")]).unwrap(),
            d,
            "blank is unset"
        );

        let set = sessions(&[
            ("SESSION_MAX_OPEN", "100"),
            ("SESSION_MAX_WORKING", " 32 "),
            ("SESSION_MAX_ROUNDS", "200"),
            ("SESSION_IDLE_DAYS", "365"),
        ])
        .unwrap();
        assert_eq!(
            (
                set.limits.max_open(),
                set.limits.max_working(),
                set.limits.max_rounds()
            ),
            (100, 32, 200)
        );
        assert_eq!(set.idle_ttl, Duration::from_secs(365 * 24 * 3600));
        let low = sessions(&[
            ("SESSION_MAX_OPEN", "1"),
            ("SESSION_MAX_WORKING", "1"),
            ("SESSION_MAX_ROUNDS", "2"),
            ("SESSION_IDLE_DAYS", "1"),
        ])
        .unwrap();
        assert_eq!(low.idle_ttl, Duration::from_secs(24 * 3600));

        for (name, bad) in [
            ("SESSION_MAX_OPEN", "0"),
            ("SESSION_MAX_OPEN", "101"),
            ("SESSION_MAX_OPEN", "x"),
            ("SESSION_MAX_WORKING", "0"),
            ("SESSION_MAX_WORKING", "33"),
            ("SESSION_MAX_ROUNDS", "1"),
            ("SESSION_MAX_ROUNDS", "201"),
            ("SESSION_MAX_ROUNDS", "-1"),
            ("SESSION_IDLE_DAYS", "0"),
            ("SESSION_IDLE_DAYS", "366"),
            ("SESSION_IDLE_DAYS", "1.5"),
        ] {
            let problems = sessions(&[(name, bad)]).unwrap_err().problems;
            assert!(mentions(&problems, name), "{name}={bad}: {problems:?}");
        }
        // More working than open is one problem, naming both.
        let problems = sessions(&[("SESSION_MAX_OPEN", "3"), ("SESSION_MAX_WORKING", "5")])
            .unwrap_err()
            .problems;
        assert!(
            mentions(&problems, "SESSION_MAX_WORKING") && problems[0].contains("SESSION_MAX_OPEN"),
            "{problems:?}"
        );
        // The default working is cut to open when only open is set: no variable is blamed that the
        // operator never set.
        for open in ["2", "3"] {
            let c = sessions(&[("SESSION_MAX_OPEN", open)]).unwrap();
            let open: u32 = open.parse().unwrap();
            assert_eq!(
                (c.limits.max_open(), c.limits.max_working()),
                (open, open.min(4)),
                "SESSION_MAX_OPEN={open}"
            );
        }
        assert_eq!(
            sessions(&[("SESSION_MAX_OPEN", "9")])
                .unwrap()
                .limits
                .max_working(),
            4,
            "the default stands when open is larger"
        );
        // A bad open value is one problem, and says nothing of working.
        for bad in ["0", "101"] {
            let problems = sessions(&[("SESSION_MAX_OPEN", bad)]).unwrap_err().problems;
            assert_eq!(problems.len(), 1, "{bad}: {problems:?}");
            assert!(mentions(&problems, "SESSION_MAX_OPEN"), "{problems:?}");
        }
    }

    #[test]
    fn a_control_plane_reads_the_session_settings() {
        // The front checks a person's start and reads the listing, so every role reads them.
        for role in Role::VALUES {
            let mut vars = with_role(role.as_str());
            vars.insert("SESSION_MAX_OPEN", "5");
            vars.insert("SESSION_MAX_WORKING", "2");
            vars.insert("SESSION_MAX_ROUNDS", "9");
            vars.insert("SESSION_IDLE_DAYS", "3");
            let c = parse(&vars).unwrap().sessions;
            assert_eq!(
                (
                    c.limits.max_open(),
                    c.limits.max_working(),
                    c.limits.max_rounds()
                ),
                (5, 2, 9),
                "{role}"
            );
            assert_eq!(c.idle_ttl, Duration::from_secs(3 * 24 * 3600), "{role}");
            let mut bad = with_role(role.as_str());
            bad.insert("SESSION_IDLE_DAYS", "0");
            assert!(
                mentions(&problems_of(&bad), "SESSION_IDLE_DAYS"),
                "{role} does not stop at a bad value"
            );
        }
    }

    #[test]
    fn the_role_defaults_to_all_and_each_value_parses() {
        // Blank counts as unset, like every other variable.
        assert_eq!(parse(&with_role("  ")).unwrap().role, Role::All);
        for role in Role::VALUES {
            assert_eq!(parse(&with_role(role.as_str())).unwrap().role, role);
        }
        // `adam_host` trims and ignores ASCII case.
        assert_eq!(
            parse(&with_role(" Control-Plane ")).unwrap().role,
            Role::ControlPlane
        );
    }

    #[test]
    fn an_unknown_role_names_the_variable_and_the_accepted_values() {
        for bad in ["boss", "controlplane", "workers"] {
            let problems = problems_of(&with_role(bad));
            let problem = problems
                .iter()
                .find(|p| p.starts_with("ROLE"))
                .unwrap_or_else(|| panic!("{bad:?} accepted or misreported: {problems:?}"));
            assert!(problem.contains(&format!("{bad:?}")), "{problem}");
            for accepted in ["all", "control-plane", "worker"] {
                assert!(problem.contains(accepted), "{problem}");
            }
        }
    }

    #[test]
    fn the_activity_listener_is_off_unless_its_address_is_set() {
        let c = parse(&full()).expect("valid");
        assert!(c.activity.is_none(), "{:?}", c.activity);
        let mut vars = full();
        vars.insert("ACTIVITY_LISTEN_ADDR", "  ");
        assert!(parse(&vars).expect("blank is unset").activity.is_none());
    }

    #[test]
    fn the_activity_listener_reads_its_address_and_its_own_tokens_on_every_role() {
        for role in ["all", "control-plane", "worker"] {
            let mut vars = with_role(role);
            vars.insert("ACTIVITY_LISTEN_ADDR", "0.0.0.0:8081");
            vars.insert("ACTIVITY_BEARER_TOKENS", " act-1 ,, act-2 ");
            let c = parse(&vars).unwrap_or_else(|e| panic!("{role}: {e}"));
            let activity = c.activity.as_ref().expect("on");
            assert_eq!(activity.listen_addr, "0.0.0.0:8081".parse().unwrap());
            let tokens: Vec<_> = activity
                .bearer_tokens
                .iter()
                .map(|t| t.expose_secret().to_owned())
                .collect();
            assert_eq!(tokens, ["act-1", "act-2"], "{role}");
            // Debug says how many, never which.
            let debug = format!("{c:?}");
            assert!(
                !debug.contains("act-1") && !debug.contains("act-2"),
                "{debug}"
            );
        }
    }

    /// Fail closed: an activity listener with no token of its own is a startup error (exit 78), it
    /// never falls back to the A2A tokens or to serving anyone.
    #[test]
    fn an_activity_address_without_its_own_tokens_is_refused() {
        for role in ["all", "control-plane", "worker"] {
            let mut vars = with_role(role);
            vars.insert("ACTIVITY_LISTEN_ADDR", "0.0.0.0:8081");
            let problems = problems_of(&vars);
            let problem = problems
                .iter()
                .find(|p| p.starts_with("ACTIVITY_BEARER_TOKENS is required"))
                .unwrap_or_else(|| panic!("{role}: {problems:?}"));
            assert!(problem.contains("fail closed"), "{problem}");
            vars.insert("ACTIVITY_BEARER_TOKENS", " , ");
            assert!(
                problems_of(&vars)
                    .iter()
                    .any(|p| p == "ACTIVITY_BEARER_TOKENS has no usable token"),
                "{role}"
            );
        }
        let mut vars = full();
        vars.insert("ACTIVITY_LISTEN_ADDR", "0.0.0.0:8081");
        let error = parse(&vars).unwrap_err();
        assert_eq!(crate::exit_code(&error), 78);
    }

    #[test]
    fn activity_tokens_without_an_address_are_refused() {
        let mut vars = full();
        vars.insert("ACTIVITY_BEARER_TOKENS", "act-1");
        let problems = problems_of(&vars);
        assert!(
            problems
                .iter()
                .any(|p| p
                    .starts_with("ACTIVITY_BEARER_TOKENS is set and ACTIVITY_LISTEN_ADDR is not")),
            "{problems:?}"
        );
    }

    /// A token in both lists would open A2A to the caller of the activity route (and the reverse):
    /// refused, without saying which token.
    #[test]
    fn an_activity_token_that_is_also_an_a2a_token_is_refused() {
        let mut vars = full();
        vars.insert("ACTIVITY_LISTEN_ADDR", "0.0.0.0:8081");
        vars.insert("ACTIVITY_BEARER_TOKENS", "act-1,two");
        let problems = problems_of(&vars);
        let problem = problems
            .iter()
            .find(|p| p.starts_with("ACTIVITY_BEARER_TOKENS and A2A_BEARER_TOKENS share a token"))
            .unwrap_or_else(|| panic!("{problems:?}"));
        assert!(
            !problem.contains("two") && !problem.contains("act-1"),
            "{problem}"
        );
    }

    #[test]
    fn the_activity_address_must_be_an_address_on_another_port() {
        for (listen, activity) in [
            ("0.0.0.0:8080", "0.0.0.0:8080"),
            ("0.0.0.0:8080", "127.0.0.1:8080"),
            ("127.0.0.1:8080", "0.0.0.0:8080"),
            ("[::]:8080", "127.0.0.1:8080"),
        ] {
            let mut vars = full();
            vars.insert("LISTEN_ADDR", listen);
            vars.insert("ACTIVITY_LISTEN_ADDR", activity);
            vars.insert("ACTIVITY_BEARER_TOKENS", "act-1");
            assert!(
                problems_of(&vars)
                    .iter()
                    .any(|p| p.starts_with("ACTIVITY_LISTEN_ADDR") && p.contains("LISTEN_ADDR")),
                "{listen} {activity}"
            );
        }
        // Another port, another address on the same port, and port 0 (a free port each) are fine.
        for (listen, activity) in [
            ("0.0.0.0:8080", "0.0.0.0:8081"),
            ("127.0.0.1:8080", "127.0.0.2:8080"),
            ("127.0.0.1:0", "127.0.0.1:0"),
        ] {
            let mut vars = full();
            vars.insert("LISTEN_ADDR", listen);
            vars.insert("ACTIVITY_LISTEN_ADDR", activity);
            vars.insert("ACTIVITY_BEARER_TOKENS", "act-1");
            assert!(parse(&vars).is_ok(), "{listen} {activity}");
        }
        let mut vars = full();
        vars.insert("ACTIVITY_LISTEN_ADDR", "everywhere");
        vars.insert("ACTIVITY_BEARER_TOKENS", "act-1");
        assert!(mentions(
            &problems_of(&vars),
            "ACTIVITY_LISTEN_ADDR is invalid"
        ));
    }

    #[test]
    fn the_roles_that_serve_a2a_need_the_front_variables_and_fail_closed() {
        for role in ["all", "control-plane"] {
            let mut vars = with_role(role);
            vars.remove("A2A_BEARER_TOKENS");
            vars.remove("PUBLIC_URL");
            let problems = problems_of(&vars);
            for name in ["A2A_BEARER_TOKENS", "PUBLIC_URL"] {
                assert!(mentions(&problems, name), "{role}: {problems:?}");
            }
            // A blank list is no list.
            let mut vars = with_role(role);
            vars.insert("A2A_BEARER_TOKENS", " , ");
            assert!(mentions(&problems_of(&vars), "A2A_BEARER_TOKENS"), "{role}");
        }
    }

    #[test]
    fn a_worker_needs_no_front_variables_and_a_control_plane_no_worker_ones() {
        let mut vars = with_role("worker");
        vars.remove("A2A_BEARER_TOKENS");
        vars.remove("PUBLIC_URL");
        let c = parse(&vars).expect("a worker serves no A2A");
        assert!(c.a2a_bearer_tokens.is_empty() && c.public_url.is_none());
        // What a role does not use is not validated: a chart may set it for all roles.
        vars.insert("PUBLIC_URL", "ftp://not-used");
        vars.insert("A2A_BEARER_TOKENS", " , ");
        assert!(parse(&vars).is_ok());

        let mut vars = with_role("control-plane");
        vars.insert("WORKERS", "0");
        vars.insert("WORKER_ID", "a/b");
        let c = parse(&vars).expect("a control plane steps no run");
        assert!(c.worker.is_none());
    }

    #[test]
    fn the_worker_settings_are_some_exactly_when_the_role_runs_workers() {
        for role in Role::VALUES {
            let c = parse(&with_role(role.as_str())).unwrap();
            assert_eq!(c.worker.is_some(), role.runs_workers(), "{role}");
        }
    }

    #[test]
    fn workers_and_the_worker_id_are_checked() {
        let mut vars = full();
        vars.insert("WORKERS", "8");
        vars.insert("WORKER_ID", " agent-0 ");
        let w = parse(&vars).unwrap().worker.unwrap();
        assert_eq!(w.workers, 8);
        assert_eq!(w.worker_id.as_deref(), Some("agent-0"));
        let options = w.options();
        assert_eq!(options.concurrency, 8);
        assert_eq!(options.worker_id.as_deref(), Some("agent-0"));

        let long = "x".repeat(128);
        assert!(is_worker_id(&long));
        for good in ["a", "coder-0", "adam.coder_1", "A-b_C.9"] {
            assert!(is_worker_id(good), "{good}");
        }
        for bad in [
            ".hidden",
            "..",
            "a/b",
            "a b",
            "pod:0",
            "ünï",
            "",
            &"x".repeat(129),
        ] {
            assert!(!is_worker_id(bad), "{bad:?}");
        }
        for (name, bad) in [("WORKERS", "0"), ("WORKERS", "many"), ("WORKER_ID", "a/b")] {
            let mut vars = full();
            vars.insert(name, bad);
            assert!(mentions(&problems_of(&vars), name), "{name}={bad}");
        }
    }

    #[test]
    fn nothing_of_a2a_is_on_by_default() {
        let config = parse(&full()).unwrap();
        assert!(config.a2a.push.is_none() && config.a2a.card_signing.is_none());
        // A role that does not serve A2A reads none of it, and is not stopped by a bad value.
        let mut vars = with_role("worker");
        vars.insert("A2A_PUSH_ALLOWED_URLS", "not a url at all");
        vars.insert("A2A_CARD_SIGNING_KEY_FILE", "/nonexistent");
        let config = parse(&vars).unwrap();
        assert!(config.a2a.push.is_none() && config.a2a.card_signing.is_none());
    }

    #[test]
    fn schedules_are_off_unless_asked_for_and_their_limits_are_checked() {
        assert!(
            parse(&full()).unwrap().a2a.schedules.is_none(),
            "off by default"
        );
        let mut vars = full();
        vars.insert("A2A_SCHEDULES", "true");
        let on = parse(&vars).unwrap().a2a.schedules.unwrap();
        assert_eq!(on.limits, adam_schedule::OwnedLimits::default());
        vars.insert("A2A_SCHEDULES_MAX_PER_CALLER", "3");
        vars.insert("A2A_SCHEDULES_MIN_INTERVAL_SECS", "5");
        let tuned = parse(&vars).unwrap().a2a.schedules.unwrap();
        assert_eq!(tuned.limits.max_per_caller, 3);
        assert_eq!(tuned.limits.min_interval.as_secs(), 5);
        for (name, value) in [
            ("A2A_SCHEDULES_MAX_PER_CALLER", "0"),
            ("A2A_SCHEDULES_MIN_INTERVAL_SECS", "999999"),
            ("A2A_SCHEDULES_MAX_PROMPT_BYTES", "lots"),
        ] {
            let mut vars = full();
            vars.insert("A2A_SCHEDULES", "true");
            vars.insert(name, value);
            assert!(mentions(&problems_of(&vars), name), "{name}={value}");
        }
        let mut vars = full();
        vars.insert("A2A_SCHEDULES", "maybe");
        assert!(mentions(&problems_of(&vars), "A2A_SCHEDULES"));
    }

    #[test]
    fn the_docs_and_the_bindings_are_off_unless_asked_for() {
        let config = parse(&full()).unwrap();
        assert!(
            !config.a2a.docs && !config.a2a.standard && !config.a2a.signed,
            "none by default"
        );
        // Any, both or none (ADR 0108, amended 2026-12-06): `signed` needs the VERIFY settings, so it is tried apart.
        for (value, standard) in [("", false), ("standard", true), (" standard ", true)] {
            let mut vars = full();
            vars.insert("A2A_BINDINGS", value);
            assert_eq!(
                parse(&vars).unwrap().a2a.standard,
                standard,
                "A2A_BINDINGS={value:?}"
            );
        }
        let mut vars = full();
        vars.insert("A2A_BINDINGS", "standard,standard");
        assert!(problems_of(&vars).iter().any(|p| p.contains("twice")));
        let mut vars = full();
        vars.insert("A2A_BINDINGS", "standard");
        vars.insert("A2A_DOCS", "true");
        assert!(parse(&vars).unwrap().a2a.docs);
        // The docs describe the standard bindings.
        let mut vars = full();
        vars.insert("A2A_DOCS", "true");
        assert!(
            problems_of(&vars)
                .iter()
                .any(|p| p.contains("needs `standard` in A2A_BINDINGS"))
        );
        let mut vars = full();
        vars.insert("A2A_DOCS", "maybe");
        assert!(mentions(&problems_of(&vars), "A2A_DOCS"));
        // A word that is no binding, and the variable this replaces, are refused by name.
        let mut vars = full();
        vars.insert("A2A_BINDINGS", "standard,rest");
        assert!(mentions(&problems_of(&vars), "A2A_BINDINGS"));
        let mut vars = full();
        vars.insert("A2A_STANDARD", "true");
        assert!(
            problems_of(&vars)
                .iter()
                .any(|p| p.contains("A2A_STANDARD is retired"))
        );
        // A role that serves no A2A reads none of it.
        let mut vars = with_role("worker");
        vars.insert("A2A_DOCS", "maybe");
        assert!(parse(&vars).is_ok());
    }

    #[test]
    fn the_signed_binding_and_the_verify_settings_go_together() {
        let mut vars = full();
        vars.insert("A2A_BINDINGS", "signed");
        assert!(
            problems_of(&vars)
                .iter()
                .any(|p| p.contains("`signed`, which needs VERIFY_REDIS_URL")),
            "signed with no VERIFY settings"
        );
        let mut vars = full();
        vars.insert("VERIFY_REDIS_URL", "redis://localhost:6379");
        vars.insert(
            "VERIFY_IDP_KEY",
            "KGqrXh_xrtPcJ_3nBd_TIJ9WeHGZ_E2yK9yi6A5SKLc",
        );
        assert!(
            problems_of(&vars)
                .iter()
                .any(|p| p.contains("does not name `signed`")),
            "VERIFY settings with no signed"
        );
        vars.insert("A2A_BINDINGS", "signed,standard");
        let config = parse(&vars).unwrap();
        assert!(config.a2a.signed && config.a2a.standard);
        assert!(config.rpc.verify.is_some());
        vars.insert("A2A_BINDINGS", "signed");
        let config = parse(&vars).unwrap();
        assert!(config.a2a.signed && !config.a2a.standard);
    }

    #[test]
    fn push_is_turned_on_by_an_allow_list_and_nothing_else() {
        let mut vars = full();
        vars.insert(
            "A2A_PUSH_ALLOWED_URLS",
            " https://hooks.example.com/a2a/ , *.partner.io,, ",
        );
        let push = parse(&vars).unwrap().a2a.push.expect("on");
        assert_eq!(
            push.allowed_urls,
            ["https://hooks.example.com/a2a/", "*.partner.io"]
        );
        assert!(!push.allow_private_addresses);
        assert_eq!(push.give_up_after.as_secs(), 3600);
        assert_eq!(push.request_timeout.as_secs(), 15);
        let policy = push.policy().unwrap();
        assert!(policy.is_enabled() && !policy.allows_private_addresses());
        assert!(policy.check("https://hooks.example.com/a2a/x").is_ok());
        assert!(policy.check("https://hooks.example.com/other").is_err());

        vars.insert("A2A_PUSH_ALLOW_PRIVATE", "true");
        vars.insert("A2A_PUSH_GIVE_UP_AFTER_SECS", "60");
        vars.insert("A2A_PUSH_REQUEST_TIMEOUT_SECS", "5");
        let push = parse(&vars).unwrap().a2a.push.unwrap();
        assert!(push.allow_private_addresses);
        assert_eq!(
            (push.give_up_after.as_secs(), push.request_timeout.as_secs()),
            (60, 5)
        );

        // Blank means off.
        let mut off = full();
        off.insert("A2A_PUSH_ALLOWED_URLS", "  ");
        assert!(parse(&off).unwrap().a2a.push.is_none());
    }

    #[test]
    fn a_bad_push_setting_names_its_variable() {
        for (name, value) in [
            ("A2A_PUSH_ALLOWED_URLS", "ftp://hooks.example.com/"),
            ("A2A_PUSH_ALLOWED_URLS", "hooks.example.com/path"),
            ("A2A_PUSH_GIVE_UP_AFTER_SECS", "0"),
            ("A2A_PUSH_GIVE_UP_AFTER_SECS", "999999999"),
            ("A2A_PUSH_GIVE_UP_AFTER_SECS", "soon"),
            ("A2A_PUSH_REQUEST_TIMEOUT_SECS", "121"),
            ("A2A_PUSH_ALLOW_PRIVATE", "maybe"),
        ] {
            let mut vars = full();
            vars.insert("A2A_PUSH_ALLOWED_URLS", "hooks.example.com");
            vars.insert(name, value);
            assert!(mentions(&problems_of(&vars), name), "{name}={value}");
        }
    }

    #[test]
    fn the_card_signing_key_is_read_checked_and_never_shown() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("adam-service-sign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("key.pem");
        std::fs::File::create(&good)
            .unwrap()
            .write_all(adam_a2a::generate_signing_key_pem(false).as_bytes())
            .unwrap();
        let bad = dir.join("bad.pem");
        std::fs::write(&bad, "not a key").unwrap();
        let (good, bad) = (
            good.to_str().unwrap().to_owned(),
            bad.to_str().unwrap().to_owned(),
        );
        let (good, bad): (&'static str, &'static str) = (
            Box::leak(good.into_boxed_str()),
            Box::leak(bad.into_boxed_str()),
        );

        let mut vars = full();
        vars.insert("A2A_CARD_SIGNING_KEY_FILE", good);
        vars.insert("A2A_CARD_SIGNING_KEY_ID", "key-1");
        vars.insert(
            "A2A_CARD_SIGNING_JKU",
            "https://agent.example.com/.well-known/jwks.json",
        );
        let config = parse(&vars).unwrap();
        let signing = config.a2a.card_signing.as_ref().expect("signing is on");
        assert_eq!(signing.signer.kid(), "key-1");
        assert_eq!(
            signing.signer.jku(),
            Some("https://agent.example.com/.well-known/jwks.json")
        );
        let shown = format!("{config:?}");
        assert!(
            !shown.contains("PRIVATE") && !shown.contains("MIG"),
            "{shown}"
        );

        // Without a kid, the thumbprint; a key that is not one, a missing file, and a kid or a
        // jku without a key are problems that name their variable and never the key.
        vars.remove("A2A_CARD_SIGNING_KEY_ID");
        vars.remove("A2A_CARD_SIGNING_JKU");
        assert!(
            !parse(&vars)
                .unwrap()
                .a2a
                .card_signing
                .unwrap()
                .signer
                .kid()
                .is_empty()
        );
        vars.insert("A2A_CARD_SIGNING_KEY_FILE", bad);
        let problems = problems_of(&vars);
        assert!(
            mentions(&problems, "A2A_CARD_SIGNING_KEY_FILE"),
            "{problems:?}"
        );
        assert!(!problems.join(" ").contains("not a key"));
        vars.insert("A2A_CARD_SIGNING_KEY_FILE", "/does/not/exist.pem");
        assert!(mentions(&problems_of(&vars), "A2A_CARD_SIGNING_KEY_FILE"));
        vars.remove("A2A_CARD_SIGNING_KEY_FILE");
        vars.insert("A2A_CARD_SIGNING_KEY_ID", "orphan");
        assert!(mentions(&problems_of(&vars), "A2A_CARD_SIGNING_KEY_ID"));
        vars.remove("A2A_CARD_SIGNING_KEY_ID");
        vars.insert("A2A_CARD_SIGNING_JKU", "https://x.example/jwks");
        assert!(mentions(&problems_of(&vars), "A2A_CARD_SIGNING_JKU"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn debug_output_hides_secrets() {
        let c = parse(&full()).unwrap();
        let text = format!("{c:?}");
        // The short tokens are checked in their quoted form: a bare "one" is inside "None".
        for secret in ["hunter2", "\"one\"", "\"two\""] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
    }

    #[test]
    fn a_config_error_lists_every_problem_and_is_invalid() {
        let e = ConfigError::new(vec!["A is required".into(), "B is invalid".into()]);
        assert_eq!(
            e.to_string(),
            "invalid configuration:\n  - A is required\n  - B is invalid"
        );
        assert_eq!(e.class(), ErrorClass::Invalid);
        assert!(ConfigError::check(Vec::new()).is_ok());
        assert!(ConfigError::check(vec!["x".into()]).is_err());
    }

    #[test]
    fn parse_or_and_parse_flag_collect_problems_and_fall_back() {
        let vars: Vars = HashMap::from([
            ("N", " 7 "),
            ("BAD", "seven"),
            ("YES", "TRUE"),
            ("ONE", "1"),
            ("NO", "false"),
            ("ZERO", "0"),
            ("MAYBE", "maybe"),
        ]);
        let get = |name: &str| vars.get(name).map(|v| (*v).to_owned());
        let mut problems = Vec::new();
        assert_eq!(parse_or(&get, "N", 1u32, &mut problems), 7);
        assert_eq!(parse_or(&get, "UNSET", 1u32, &mut problems), 1);
        assert!(problems.is_empty());
        assert_eq!(parse_or(&get, "BAD", 3u32, &mut problems), 3);
        assert!(mentions(&problems, "BAD"), "{problems:?}");

        let mut problems = Vec::new();
        assert!(parse_flag(&get, "YES", &mut problems));
        assert!(parse_flag(&get, "ONE", &mut problems));
        assert!(!parse_flag(&get, "NO", &mut problems));
        assert!(!parse_flag(&get, "ZERO", &mut problems));
        assert!(!parse_flag(&get, "UNSET", &mut problems));
        assert!(problems.is_empty());
        assert!(!parse_flag(&get, "MAYBE", &mut problems));
        assert!(
            problems[0].starts_with("MAYBE must be true or false"),
            "{problems:?}"
        );
    }

    fn model_problems(vars: &Vars) -> (ModelConfig, Vec<String>) {
        let mut problems = Vec::new();
        let model = ModelConfig::parse(&lookup(vars), &mut problems);
        (model, problems)
    }

    /// The parser on `vars` exactly as given, for the tests about the signing rules themselves.
    fn model_problems_raw(vars: &Vars) -> Vec<String> {
        let mut problems = Vec::new();
        let _ = ModelConfig::parse(&lookup(vars), &mut problems);
        problems
    }

    /// A retired signing variable is refused, naming it, on a worker and on a control plane; blank
    /// is unset (ADR 0104).
    #[test]
    fn a_retired_signing_setting_is_refused() {
        for name in crate::keys::DEPRECATED_ALIASES
            .iter()
            .filter(|n| n.starts_with("TURN_") || n.starts_with("RUN_CERT_"))
        {
            let mut vars = model_vars();
            vars.insert(name, "x");
            let problems = model_problems_raw(&vars);
            assert!(
                problems
                    .iter()
                    .any(|p| p.starts_with(name) && p.contains("no longer signs model calls")),
                "{name}: {problems:?}"
            );
            let mut vars = with_role("control-plane");
            vars.insert(name, "x");
            let problems = problems_of(&vars);
            assert!(
                problems
                    .iter()
                    .any(|p| p.starts_with(name) && p.contains("no longer signs model calls")),
                "control plane, {name}: {problems:?}"
            );
        }
        // Blank is unset, and nothing set is no problem.
        let mut vars = model_vars();
        vars.insert("TURN_SIGNING_KEY_FILE", "  ");
        assert!(model_problems_raw(&vars).is_empty());
        assert!(model_problems_raw(&model_vars()).is_empty());
        assert!(parse(&with_role("control-plane")).is_ok());
    }

    fn model_vars() -> Vars {
        HashMap::from([
            ("MODEL_BASE_URL", "https://gw.example/v1"),
            ("MODEL_API_KEY", "sk-secret"),
            ("MODEL", "large"),
        ])
    }

    #[test]
    fn the_extra_body_is_a_json_object_or_a_startup_problem() {
        let mut vars = model_vars();
        // The chat wire's own list of members the runtime owns (the Responses one is below).
        vars.insert("MODEL_WIRE", "chat");
        // Unset, blank and `{}` add nothing.
        for none in [None, Some(""), Some("  "), Some("{}")] {
            if let Some(v) = none {
                vars.insert("MODEL_EXTRA_BODY", v);
            }
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{none:?}: {problems:?}");
            assert!(model.extra_body.is_none(), "{none:?}");
        }
        vars.insert(
            "MODEL_EXTRA_BODY",
            r#"{"reasoning_effort":"medium","chat_template_kwargs":{"enable_thinking":true}}"#,
        );
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        let extra = model.extra_body.as_ref().expect("an extra body");
        assert_eq!(extra["reasoning_effort"], "medium");
        // Its members show in `Debug`, its values do not.
        let shown = format!("{model:?}");
        assert!(shown.contains("reasoning_effort"), "{shown}");
        assert!(!shown.contains("medium"), "{shown}");
        model.client().expect("a usable client");

        // Not JSON, not an object, or a member the runtime owns: a problem that names the variable
        // and does not repeat the value.
        for bad in [
            "{oops",
            "[1]",
            "\"a string\"",
            "null",
            r#"{"model":"x"}"#,
            r#"{"stream":false}"#,
            r#"{"messages":[]}"#,
        ] {
            vars.insert("MODEL_EXTRA_BODY", bad);
            let (model, problems) = model_problems(&vars);
            assert_eq!(problems.len(), 1, "{bad}: {problems:?}");
            assert!(mentions(&problems, "MODEL_EXTRA_BODY"), "{problems:?}");
            assert!(!problems[0].contains("a string"), "{}", problems[0]);
            assert!(model.extra_body.is_none(), "{bad}");
        }
    }

    /// ADR 0097 decision 1 and 6: `MODEL_WIRE` is `responses` unset, `chat`, or a startup problem.
    #[test]
    fn model_wire_defaults_to_responses_and_names_only_built_wires() {
        let mut vars = model_vars();
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.wire, Wire::Responses);
        for (word, wire) in [
            ("responses", Wire::Responses),
            ("chat", Wire::Chat),
            (" chat ", Wire::Chat),
        ] {
            vars.insert("MODEL_WIRE", word);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{word:?}: {problems:?}");
            assert_eq!(model.wire, wire, "{word:?}");
        }
        vars.insert("MODEL_WIRE", "  ");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty() && model.wire == Wire::Responses);
        vars.insert("MODEL_WIRE", "anthropic");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.wire, Wire::Anthropic);
        for bad in ["grpc", "Responses", "chat-completions"] {
            vars.insert("MODEL_WIRE", bad);
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, "MODEL_WIRE must be"),
                "{bad}: {problems:?}"
            );
        }
    }

    /// A setting that only fits the chat wire is exit 78 on another one, never ignored.
    #[test]
    fn a_setting_for_the_chat_wire_alone_is_a_problem_on_responses() {
        for (name, value) in [
            ("MODEL_ECHO_REASONING", "reasoning_content"),
            ("MODEL_EXTRA_BODY", r#"{"reasoning_effort":"medium"}"#),
            ("MODEL_EXTRA_BODY", r#"{"max_tokens":5}"#),
            ("MODEL_EXTRA_BODY", r#"{"thinking":{"type":"enabled"}}"#),
            ("MODEL_EXTRA_BODY", r#"{"store":true}"#),
            ("MODEL_EXTRA_BODY", r#"{"input":[]}"#),
        ] {
            let mut vars = model_vars();
            vars.insert(name, value);
            let (_, problems) = model_problems(&vars);
            assert!(mentions(&problems, name), "{name}={value}: {problems:?}");
            // The same value is the chat wire's own (`store` and `input` mean nothing to it).
            vars.insert("MODEL_WIRE", "chat");
            let (_, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{name}={value} on chat: {problems:?}");
        }
        // A member of its own is welcome, and the level a profile declares still works.
        let mut vars = model_vars();
        vars.insert("MODEL_EXTRA_BODY", r#"{"prompt_cache_retention":"24h"}"#);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(model.extra_body.is_some());
    }

    /// A profile's `thinking_budget` wire is a chat gateway's member; the effort-shaped words stay,
    /// because a profile cannot declare levels without one.
    #[test]
    fn a_thinking_budget_profile_is_a_problem_on_responses_only() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let file = dir.path().join("aliases.json");
        let profile = |wire: &str, extra: &str| {
            format!(
                r#"{{"profiles":{{"large":{{"reasoningWire":"{wire}","reasoningEfforts":["low","high"]{extra}}}}}}}"#
            )
        };
        let shown: &'static str = Box::leak(file.to_string_lossy().into_owned().into_boxed_str());
        for (wire, extra, on_responses_ok) in [
            ("reasoning_effort", "", true),
            ("reasoning_object", "", true),
            (
                "thinking_budget",
                r#","reasoningBudgets":{"low":1024,"high":8192}"#,
                false,
            ),
        ] {
            std::fs::write(&file, profile(wire, extra)).expect("the file");
            let mut vars = model_vars();
            vars.insert("MODEL_ALIASES_FILE", shown);
            let (_, problems) = model_problems(&vars);
            assert_eq!(problems.is_empty(), on_responses_ok, "{wire}: {problems:?}");
            vars.insert("MODEL_WIRE", "chat");
            let (_, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{wire} on chat: {problems:?}");
        }
    }

    /// `client()` builds the wire `MODEL_WIRE` names, and says which it is.
    #[test]
    fn the_client_speaks_the_wire_that_was_asked_for() {
        let mut vars = model_vars();
        for (word, wire) in [
            ("responses", Wire::Responses),
            ("chat", Wire::Chat),
            ("anthropic", Wire::Anthropic),
        ] {
            vars.insert("MODEL_WIRE", word);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{problems:?}");
            assert_eq!(model.client().expect("a usable client").wire(), wire);
        }
    }

    /// `MODEL_ANTHROPIC_AUTH` and `MODEL_ANTHROPIC_VERSION`: defaults, each value, a bad one, and a
    /// problem on every other wire.
    #[test]
    fn the_anthropic_settings_parse_and_fit_their_wire_only() {
        let mut vars = model_vars();
        vars.insert("MODEL_WIRE", "anthropic");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.anthropic_auth, AuthStyle::ApiKey);
        assert_eq!(
            model.anthropic_version,
            adam_model_anthropic::DEFAULT_VERSION
        );
        for (word, style) in [
            ("x-api-key", AuthStyle::ApiKey),
            ("bearer", AuthStyle::Bearer),
        ] {
            vars.insert("MODEL_ANTHROPIC_AUTH", word);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{word}: {problems:?}");
            assert_eq!(model.anthropic_auth, style);
        }
        vars.insert("MODEL_ANTHROPIC_VERSION", "2099-01-01");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.anthropic_version, "2099-01-01");
        for (name, bad) in [
            ("MODEL_ANTHROPIC_AUTH", "basic"),
            ("MODEL_ANTHROPIC_AUTH", "Bearer"),
            ("MODEL_ANTHROPIC_VERSION", "2023 06"),
            ("MODEL_ANTHROPIC_VERSION", "a\r\nb"),
        ] {
            let mut vars = model_vars();
            vars.insert("MODEL_WIRE", "anthropic");
            vars.insert(name, bad);
            let (_, problems) = model_problems(&vars);
            assert!(mentions(&problems, name), "{name}={bad:?}: {problems:?}");
        }
        for wire in ["responses", "chat"] {
            for (name, value) in [
                ("MODEL_ANTHROPIC_AUTH", "bearer"),
                ("MODEL_ANTHROPIC_VERSION", "2023-06-01"),
            ] {
                let mut vars = model_vars();
                vars.insert("MODEL_WIRE", wire);
                vars.insert(name, value);
                let (_, problems) = model_problems(&vars);
                assert!(
                    mentions(&problems, name)
                        && problems[0].contains("only fits MODEL_WIRE=anthropic"),
                    "{wire} {name}: {problems:?}"
                );
            }
        }
    }

    /// The chat-only settings are startup problems on the Messages wire too, and its own members
    /// are not: `thinking` in the extra body and a `thinking_budget` profile are its shape.
    #[test]
    fn a_setting_for_another_wire_is_a_problem_on_anthropic() {
        for (name, value) in [
            ("MODEL_ECHO_REASONING", "reasoning_content"),
            ("MODEL_EXTRA_BODY", r#"{"reasoning_effort":"medium"}"#),
            ("MODEL_EXTRA_BODY", r#"{"max_tokens":5}"#),
            ("MODEL_EXTRA_BODY", r#"{"messages":[]}"#),
            ("MODEL_EXTRA_BODY", r#"{"stream_options":{}}"#),
        ] {
            let mut vars = model_vars();
            vars.insert("MODEL_WIRE", "anthropic");
            vars.insert(name, value);
            let (_, problems) = model_problems(&vars);
            assert!(mentions(&problems, name), "{name}={value}: {problems:?}");
        }
        let mut vars = model_vars();
        vars.insert("MODEL_WIRE", "anthropic");
        vars.insert("MODEL_EXTRA_BODY", r#"{"thinking":{"type":"adaptive"}}"#);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(model.extra_body.is_some());
    }

    #[test]
    fn model_prompt_cache_key_parses_off_and_conversation_only() {
        let mut vars = model_vars();
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            model.prompt_cache_key,
            PromptCacheKey::Off,
            "off by default"
        );
        for (value, want) in [
            ("off", PromptCacheKey::Off),
            (" conversation ", PromptCacheKey::Conversation),
            ("", PromptCacheKey::Off),
        ] {
            vars.insert("MODEL_PROMPT_CACHE_KEY", value);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{value:?}: {problems:?}");
            assert_eq!(model.prompt_cache_key, want, "{value:?}");
            model.client().expect("a usable client");
        }
        for bad in ["on", "true", "Conversation", "run", "conversation,off"] {
            vars.insert("MODEL_PROMPT_CACHE_KEY", bad);
            let (model, problems) = model_problems(&vars);
            assert_eq!(problems.len(), 1, "{bad}: {problems:?}");
            assert!(
                mentions(&problems, "MODEL_PROMPT_CACHE_KEY"),
                "{problems:?}"
            );
            assert_eq!(model.prompt_cache_key, PromptCacheKey::Off, "{bad}");
        }
    }

    #[test]
    fn reasoning_is_echoed_only_when_asked_and_under_a_name_that_is_checked() {
        let mut vars = model_vars();
        vars.insert("MODEL_WIRE", "chat");
        assert_eq!(model_problems(&vars).0.echo_reasoning, None);
        for (value, want) in [
            ("reasoning_content", Some(ReasoningField::ReasoningContent)),
            ("reasoning", Some(ReasoningField::Reasoning)),
            ("false", None),
            ("off", None),
        ] {
            vars.insert("MODEL_ECHO_REASONING", value);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{value}: {problems:?}");
            assert_eq!(model.echo_reasoning, want, "{value}");
        }
        vars.insert("MODEL_ECHO_REASONING", "yes please");
        let (_, problems) = model_problems(&vars);
        assert!(mentions(&problems, "MODEL_ECHO_REASONING"), "{problems:?}");
    }

    #[test]
    fn the_no_output_limit_warning_needs_a_file_and_a_missing_limit() {
        use std::collections::BTreeMap;

        use adam_model::ModelProfile;

        let alias = "large";
        let file = std::path::Path::new("/etc/adam/model-profiles.json");
        let empty = ModelProfiles::default();
        let no_limit = ModelProfiles {
            profiles: BTreeMap::from([(
                alias.to_owned(),
                ModelProfile {
                    max_output_tokens: Some(64_000),
                    ..ModelProfile::default()
                },
            )]),
            presets: BTreeMap::new(),
        };
        let limited = ModelProfiles {
            profiles: BTreeMap::from([(
                alias.to_owned(),
                ModelProfile {
                    max_output_tokens_limit: Some(131_072),
                    ..ModelProfile::default()
                },
            )]),
            presets: BTreeMap::new(),
        };
        assert!(
            warns_no_output_limit(Some(file), &empty, alias),
            "a file with no profile for the alias"
        );
        assert!(
            warns_no_output_limit(Some(file), &no_limit, alias),
            "a profile with no limit"
        );
        assert!(
            !warns_no_output_limit(Some(file), &limited, alias),
            "a declared limit"
        );
        assert!(
            !warns_no_output_limit(None, &empty, alias),
            "no file is an info, not a warning"
        );
        assert!(
            !warns_no_output_limit(Some(file), &empty, ""),
            "an unset MODEL is not warned about"
        );
    }

    #[test]
    fn the_profiles_file_is_read_and_a_bad_one_names_the_file_and_the_key() {
        let dir =
            std::env::temp_dir().join(format!("adam-service-profiles-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("model-profiles.json");
        // The test's `Vars` holds `&'static str`: leak this one path for the test's lifetime.
        let shown: &'static str = Box::leak(file.display().to_string().into_boxed_str());
        let run = |text: Option<&str>| {
            let mut vars = model_vars();
            if let Some(text) = text {
                std::fs::write(&file, text).unwrap();
                vars.insert("MODEL_ALIASES_FILE", shown);
            }
            model_problems(&vars)
        };

        // Unset (or blank): no file, no profile.
        let (model, problems) = run(None);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.model_aliases_file, None);
        assert!(model.profiles.is_empty());
        let mut vars = model_vars();
        vars.insert("MODEL_ALIASES_FILE", "  ");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(model.profiles.is_empty());

        // The ADR 0064 example: read, validated, and the path and the keys (never a value) in `Debug`.
        let good = r#"{
            "presets": { "quick": { "reasoningEffort": "low" } },
            "profiles": {
                "large-coder": {
                    "preset": "quick",
                    "reasoningEfforts": ["low", "medium", "high", "max"],
                    "reasoningWire": "reasoning_effort",
                    "maxOutputTokensLimit": 131072,
                    "contextWindow": 1000000
                },
                "small-chat": { "reasoningEfforts": [], "maxOutputTokensLimit": 65536 }
            }
        }"#;
        let (model, problems) = run(Some(good));
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.model_aliases_file.as_deref(), Some(file.as_path()));
        assert_eq!(model.profiles.profiles.len(), 2);
        assert_eq!(
            model
                .profiles
                .profile("large-coder")
                .and_then(|p| p.reasoning_efforts.as_ref())
                .map(Vec::len),
            Some(4)
        );
        let debug = format!("{model:?}");
        assert!(debug.contains(shown), "{debug}");
        assert!(
            debug.contains("large-coder") && debug.contains("small-chat"),
            "{debug}"
        );
        assert!(!debug.contains("131072"), "{debug}");
        // The client is given the profiles: it applies a model's wire and answers `profile`.
        use adam_model::ModelClient as _;
        let client = model.client().expect("a usable client");
        assert_eq!(
            client.profile("large-coder").and_then(|p| p.reasoning_wire),
            Some(adam_model::ReasoningWire::ReasoningEffort)
        );
        assert!(client.profile("small").is_none(), "an undeclared alias");

        // An unknown level names the file, the profile and the key, and the run is refused.
        let (model, problems) = run(Some(
            r#"{"profiles": {"gpt-x": {"reasoningEfforts": ["ultra"], "reasoningWire": "reasoning_effort"}}}"#,
        ));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with("MODEL_ALIASES_FILE"),
            "{problems:?}"
        );
        assert!(problems[0].contains(shown), "{problems:?}");
        assert!(problems[0].contains("gpt-x"), "{problems:?}");
        assert!(problems[0].contains("reasoningEfforts"), "{problems:?}");
        assert!(model.profiles.is_empty(), "a refused file leaves nothing");

        // A file that is not JSON, and a path that is not a file.
        let (_, problems) = run(Some("{oops"));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("not valid JSON"), "{problems:?}");
        let mut vars = model_vars();
        vars.insert("MODEL_ALIASES_FILE", "/definitely/not/here.json");
        let (model, problems) = model_problems(&vars);
        assert!(mentions(&problems, "MODEL_ALIASES_FILE"), "{problems:?}");
        assert!(model.profiles.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_context_window_is_a_positive_count_for_the_models_alias() {
        use adam_model::ModelClient as _;
        let mut vars = model_vars();
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.context_window, None);
        let client = model.client().expect("a usable client");
        assert_eq!(client.context_window("large"), None);

        for (value, want) in [
            ("131072", 131_072),
            (" 8192 ", 8192),
            ("1", 1),
            ("9007199254740991", MAX_CONTEXT_WINDOW),
        ] {
            vars.insert("DEFAULT_MODEL_CONTEXT_WINDOW", value);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{value}: {problems:?}");
            assert_eq!(model.context_window, Some(want), "{value}");
            assert!(format!("{model:?}").contains(&want.to_string()));
            // The client says it for the alias `MODEL` names, and for no other.
            let client = model.client().expect("a usable client");
            assert_eq!(client.context_window("large"), Some(want), "{value}");
            assert_eq!(client.context_window("small"), None);
            assert_eq!(client.provider(), Some("openai"));
        }
        // Blank is unset.
        vars.insert("DEFAULT_MODEL_CONTEXT_WINDOW", "  ");
        assert!(model_problems(&vars).1.is_empty());

        for bad in [
            "0",
            "-1",
            "128k",
            "1.5",
            "131072.0",
            "9007199254740992",
            "99999999999999999999999",
        ] {
            // The new variable and its deprecated alias are held to the same bound.
            for name in ["DEFAULT_MODEL_CONTEXT_WINDOW", "MODEL_CONTEXT_WINDOW"] {
                let mut vars = model_vars();
                vars.insert(name, bad);
                let (model, problems) = model_problems(&vars);
                assert_eq!(problems.len(), 1, "{name}={bad}: {problems:?}");
                assert!(problems[0].starts_with(name), "{problems:?}");
                assert_eq!(model.context_window, None, "{name}={bad}");
            }
        }
    }

    /// The `warn`-and-above logs of the current thread while `f` runs.
    fn warnings_of<T>(f: impl FnOnce() -> T) -> (T, String) {
        #[derive(Clone, Default)]
        struct Sink(std::sync::Arc<Cell<Vec<u8>>>);
        impl std::io::Write for Sink {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.with(|state| state.extend_from_slice(buf));
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Sink {
            type Writer = Sink;
            fn make_writer(&'a self) -> Self::Writer {
                self.clone()
            }
        }
        let sink = Sink::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(sink.clone())
            .with_max_level(tracing::Level::WARN)
            .with_ansi(false)
            .finish();
        let out = tracing::subscriber::with_default(subscriber, f);
        let logs = String::from_utf8_lossy(&sink.0.get()).into_owned();
        (out, logs)
    }

    /// ADR 0088 decision 2: `MODEL_CONTEXT_WINDOW` is the deprecated alias of
    /// `DEFAULT_MODEL_CONTEXT_WINDOW`: read only when that is unset, with one warning that names
    /// the new variable; both set agree or are a problem naming both, never their values.
    #[test]
    fn model_context_window_is_a_deprecated_alias_of_default_model_context_window() {
        use adam_model::ModelClient as _;
        const DEPRECATION: &str =
            "a deprecated context window variable is set: rename it (ADR 0088)";
        let with = |pairs: &[(&'static str, &'static str)]| {
            let mut vars = model_vars();
            vars.extend(pairs.iter().copied());
            warnings_of(|| model_problems(&vars))
        };

        // The new variable alone: its value, no warning.
        let ((model, problems), logs) = with(&[("DEFAULT_MODEL_CONTEXT_WINDOW", "131072")]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.context_window, Some(131_072));
        assert!(!logs.contains("deprecated"), "{logs}");

        // The alias alone still works: its value, for the alias `MODEL` names, and one warning.
        let ((model, problems), logs) = with(&[("MODEL_CONTEXT_WINDOW", "65536")]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.context_window, Some(65_536));
        assert_eq!(logs.matches(DEPRECATION).count(), 1, "{logs}");
        assert!(
            logs.contains("MODEL_CONTEXT_WINDOW") && logs.contains("DEFAULT_MODEL_CONTEXT_WINDOW"),
            "the warning names the variable and the one to rename it to: {logs}"
        );
        let client = model.client().expect("a usable client");
        assert_eq!(client.context_window("large"), Some(65_536));
        assert_eq!(client.context_window("small"), None);

        // Both, equal (as numbers): the value, and the warning.
        let ((model, problems), logs) = with(&[
            ("DEFAULT_MODEL_CONTEXT_WINDOW", "131072"),
            ("MODEL_CONTEXT_WINDOW", " 131072 "),
        ]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.context_window, Some(131_072));
        assert_eq!(logs.matches(DEPRECATION).count(), 1, "{logs}");

        // Both, different: one problem naming both variables and neither value, and no window.
        let ((model, problems), _) = with(&[
            ("DEFAULT_MODEL_CONTEXT_WINDOW", "131072"),
            ("MODEL_CONTEXT_WINDOW", "65536"),
        ]);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            mentions(&problems, "DEFAULT_MODEL_CONTEXT_WINDOW"),
            "{problems:?}"
        );
        assert!(
            problems[0].contains(" MODEL_CONTEXT_WINDOW"),
            "{problems:?}"
        );
        assert!(
            !problems[0].contains("131072") && !problems[0].contains("65536"),
            "{problems:?}"
        );
        assert_eq!(model.context_window, None);

        // Both, one of them invalid: that one's problem alone, not a conflict.
        let ((_, problems), _) = with(&[
            ("DEFAULT_MODEL_CONTEXT_WINDOW", "128k"),
            ("MODEL_CONTEXT_WINDOW", "65536"),
        ]);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with("DEFAULT_MODEL_CONTEXT_WINDOW must be"),
            "{problems:?}"
        );
        let ((_, problems), _) = with(&[
            ("DEFAULT_MODEL_CONTEXT_WINDOW", "131072"),
            ("MODEL_CONTEXT_WINDOW", "0"),
        ]);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with("MODEL_CONTEXT_WINDOW must be"),
            "{problems:?}"
        );

        // A blank alias is unset: no warning.
        let ((model, problems), logs) = with(&[
            ("DEFAULT_MODEL_CONTEXT_WINDOW", "8192"),
            ("MODEL_CONTEXT_WINDOW", "  "),
        ]);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.context_window, Some(8192));
        assert!(!logs.contains("deprecated"), "{logs}");
    }

    /// ADR 0088 decision 1: a profile's `contextWindow` is its alias's window, over
    /// `DEFAULT_MODEL_CONTEXT_WINDOW`, and an alias `MODEL` does not name (a subagent's) has its own.
    #[test]
    fn a_profiles_context_window_wins_over_default_model_context_window() {
        use adam_model::ModelClient as _;
        let dir = std::env::temp_dir().join(format!("adam-service-windows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("model-profiles.json");
        let shown: &'static str = Box::leak(file.display().to_string().into_boxed_str());
        let client_with = |profiles: &str| {
            std::fs::write(&file, profiles).unwrap();
            let mut vars = model_vars();
            vars.insert("MODEL_ALIASES_FILE", shown);
            vars.insert("DEFAULT_MODEL_CONTEXT_WINDOW", "131072");
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{problems:?}");
            model.client().expect("a usable client")
        };

        let client = client_with(
            r#"{"profiles": {"large": {"contextWindow": 400000}, "small": {"contextWindow": 64000}}}"#,
        );
        assert_eq!(
            client.context_window("large"),
            Some(400_000),
            "the profile wins"
        );
        assert_eq!(
            client.context_window("small"),
            Some(64_000),
            "another alias"
        );
        assert_eq!(client.context_window("other"), None, "nobody said");

        // A profile without a window leaves `DEFAULT_MODEL_CONTEXT_WINDOW` for its alias.
        let client = client_with(r#"{"profiles": {"large": {}}}"#);
        assert_eq!(client.context_window("large"), Some(131_072));

        // A window the loader refuses names the file, the profile and the key.
        std::fs::write(&file, r#"{"profiles": {"large": {"contextWindow": 0}}}"#).unwrap();
        let mut vars = model_vars();
        vars.insert("MODEL_ALIASES_FILE", shown);
        let (_, problems) = model_problems(&vars);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains(shown), "{problems:?}");
        assert!(problems[0].contains("contextWindow"), "{problems:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn input_modalities_parse_and_refuse() {
        use adam_model::ImageOrigin;
        let mut vars = model_vars();
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.images, None, "text only is the default");
        for text in ["text", " TEXT ", "  "] {
            vars.insert("MODEL_INPUT_MODALITIES", text);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{text}: {problems:?}");
            assert_eq!(model.images, None, "{text}");
        }
        for both in ["text,image", "image, text"] {
            vars.insert("MODEL_INPUT_MODALITIES", both);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{both}: {problems:?}");
            let limits = model.images.expect("images");
            assert_eq!(limits.max_bytes, 1_048_576);
            assert_eq!(limits.max_count, 8);
            assert_eq!(limits.max_side, 4096);
            assert_eq!(
                limits.sources,
                std::collections::BTreeSet::from([ImageOrigin::Person, ImageOrigin::Workspace])
            );
        }
        vars.insert("MODEL_INPUT_MODALITIES", "text,image");
        vars.insert("MODEL_IMAGE_MAX_BYTES", "4194304");
        vars.insert("MODEL_IMAGE_MAX_COUNT", "8");
        vars.insert("MODEL_IMAGE_MAX_SIDE", "64");
        vars.insert("MODEL_IMAGE_SOURCES", "mcp, person");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        let limits = model.images.expect("images");
        assert_eq!(
            (limits.max_bytes, limits.max_count, limits.max_side),
            (4_194_304, 8, 64)
        );
        assert!(limits.sources.contains(&ImageOrigin::Mcp));
        assert!(!limits.sources.contains(&ImageOrigin::Workspace));

        for (name, bad) in [
            ("MODEL_INPUT_MODALITIES", "image"),
            ("MODEL_INPUT_MODALITIES", "text,audio"),
            ("MODEL_INPUT_MODALITIES", "text,,image"),
            ("MODEL_IMAGE_MAX_BYTES", "0"),
            ("MODEL_IMAGE_MAX_BYTES", "4194305"),
            ("MODEL_IMAGE_MAX_COUNT", "0"),
            ("MODEL_IMAGE_MAX_COUNT", "33"),
            ("MODEL_IMAGE_MAX_SIDE", "63"),
            ("MODEL_IMAGE_MAX_SIDE", "16385"),
            ("MODEL_IMAGE_MAX_SIDE", "big"),
            ("MODEL_IMAGE_SOURCES", "person,web"),
            ("MODEL_IMAGE_SOURCES", ""),
        ] {
            let mut vars = model_vars();
            vars.insert("MODEL_INPUT_MODALITIES", "text,image");
            vars.insert(name, bad);
            let (_, problems) = model_problems(&vars);
            // A blank value is unset.
            if bad.is_empty() {
                assert!(problems.is_empty(), "{name}={bad:?}: {problems:?}");
            } else {
                assert!(mentions(&problems, name), "{name}={bad:?}: {problems:?}");
            }
        }
    }

    #[test]
    fn a_request_may_carry_at_most_32_mib_of_images() {
        let with = |bytes: &'static str, count: &'static str| {
            let mut vars = model_vars();
            vars.insert("MODEL_INPUT_MODALITIES", "text,image");
            vars.insert("MODEL_IMAGE_MAX_BYTES", bytes);
            vars.insert("MODEL_IMAGE_MAX_COUNT", count);
            model_problems(&vars).1
        };
        // The defaults and the edge pass; one image more than fits is exit 78 naming both variables.
        assert!(with("1048576", "8").is_empty());
        assert!(with("4194304", "8").is_empty());
        assert!(with("1048576", "32").is_empty());
        for (bytes, count) in [("4194304", "9"), ("1048577", "32"), ("4194304", "32")] {
            let problems = with(bytes, count);
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(
                problems[0].contains("MODEL_IMAGE_MAX_BYTES"),
                "{problems:?}"
            );
            assert!(
                problems[0].contains("MODEL_IMAGE_MAX_COUNT"),
                "{problems:?}"
            );
        }
    }

    #[test]
    fn image_settings_without_image_are_a_problem() {
        for name in [
            "MODEL_IMAGE_MAX_BYTES",
            "MODEL_IMAGE_MAX_COUNT",
            "MODEL_IMAGE_MAX_SIDE",
            "MODEL_IMAGE_SOURCES",
        ] {
            for modalities in [None, Some("text")] {
                let mut vars = model_vars();
                if let Some(m) = modalities {
                    vars.insert("MODEL_INPUT_MODALITIES", m);
                }
                vars.insert(name, "person");
                let (model, problems) = model_problems(&vars);
                assert_eq!(problems.len(), 1, "{name}: {problems:?}");
                assert!(mentions(&problems, name), "{problems:?}");
                assert_eq!(model.images, None);
            }
        }
    }

    #[test]
    fn output_image_is_refused_until_built() {
        let mut vars = model_vars();
        vars.insert("MODEL_OUTPUT_MODALITIES", "text");
        assert!(model_problems(&vars).1.is_empty());
        for bad in ["text,image", "image,text", "image"] {
            vars.insert("MODEL_OUTPUT_MODALITIES", bad);
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, "MODEL_OUTPUT_MODALITIES"),
                "{bad}: {problems:?}"
            );
        }
    }

    #[test]
    fn an_image_reaches_the_wire_only_for_alias_model() {
        use adam_model::ModelClient as _;
        let mut vars = model_vars();
        let client = model_problems(&vars).0.client().expect("client");
        assert!(client.input_modalities("large").images.is_none());
        vars.insert("MODEL_INPUT_MODALITIES", "text,image");
        let client = model_problems(&vars).0.client().expect("client");
        assert!(client.input_modalities("large").images.is_some());
        // A subagent on another alias is text only, whatever the deployment said of `MODEL`.
        assert!(client.input_modalities("small").images.is_none());
    }

    #[test]
    fn model_auth_device_signs_in_with_the_issuer_instead_of_the_key() {
        let mut vars = model_vars();
        vars.remove("MODEL_API_KEY");
        vars.insert("MODEL_AUTH", "device");
        vars.insert("MODEL_OAUTH_ISSUER", "https://id.example.test");
        vars.insert("MODEL_OAUTH_CLIENT_ID", "tools");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(model.device_grant.is_some());
        assert!(format!("{model:?}").contains("https://id.example.test"));
        // An empty key is accepted beside it; a key is not.
        vars.insert("MODEL_API_KEY", "");
        assert!(model_problems(&vars).1.is_empty());
        vars.insert("MODEL_API_KEY", "sk-secret");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_API_KEY and MODEL_AUTH=device"),
            "{problems:?}"
        );
        assert!(
            problems.iter().all(|p| !p.contains("sk-secret")),
            "{problems:?}"
        );
    }

    #[test]
    fn model_auth_device_needs_an_issuer_and_a_client() {
        let mut vars = model_vars();
        vars.insert("MODEL_AUTH", "device");
        vars.remove("MODEL_API_KEY");
        let (model, problems) = model_problems(&vars);
        assert!(mentions(&problems, "MODEL_OAUTH_ISSUER"), "{problems:?}");
        assert!(mentions(&problems, "MODEL_OAUTH_CLIENT_ID"), "{problems:?}");
        assert!(
            !mentions(&problems, "MODEL_API_KEY"),
            "no key is asked for: {problems:?}"
        );
        assert!(model.device_grant.is_none());
        vars.insert("MODEL_OAUTH_CLIENT_ID", "tools");
        for bad in [
            "http://id.example.test",
            "id.example.test",
            "ftp://id.example.test",
        ] {
            vars.insert("MODEL_OAUTH_ISSUER", bad);
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, "MODEL_OAUTH_ISSUER"),
                "{bad}: {problems:?}"
            );
        }
        vars.insert("MODEL_OAUTH_ISSUER", "http://127.0.0.1:9");
        assert!(
            model_problems(&vars).1.is_empty(),
            "loopback http is allowed"
        );
    }

    #[test]
    fn model_switch_confirm_is_on_by_default_and_takes_on_or_off() {
        use adam_model::SwitchConfirm;
        let mut vars = model_vars();
        assert_eq!(model_problems(&vars).0.switch_confirm, SwitchConfirm::On);
        for (word, want) in [
            ("on", SwitchConfirm::On),
            ("off", SwitchConfirm::Off),
            (" OFF ", SwitchConfirm::Off),
        ] {
            vars.insert("MODEL_SWITCH_CONFIRM", word);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{word}: {problems:?}");
            assert_eq!(model.switch_confirm, want, "{word}");
        }
        for bad in ["warn", "yes", "true"] {
            vars.insert("MODEL_SWITCH_CONFIRM", bad);
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, "MODEL_SWITCH_CONFIRM must be"),
                "{bad:?}: {problems:?}"
            );
        }
    }

    /// ADR 0098 slice D10: background mode is off unless the deployment turns it on; the setting
    /// reaches the client (`serves` then lists the mechanism); another word, or a wire without
    /// background mode, is a startup problem.
    #[test]
    fn the_background_window_is_off_by_default_and_the_setting_turns_it_on() {
        use adam_model::{Mechanism, ModelClient as _, Urgency};
        use adam_model_responses::BackgroundWindow;
        let mut vars = model_vars();
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.background_window, None);
        let serves = model.client().expect("a client").serves("large");
        assert!(!serves.serves(Urgency::Deferred), "off: the stream only");
        assert!(serves.serves(Urgency::Interactive));

        for (word, want) in [
            ("off", None),
            ("soonest", Some(BackgroundWindow::Soonest)),
            ("2h", Some(BackgroundWindow::TwoHours)),
            (" 8H ", Some(BackgroundWindow::EightHours)),
        ] {
            vars.insert("MODEL_BACKGROUND_WINDOW", word);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{word}: {problems:?}");
            assert_eq!(model.background_window, want, "{word}");
            let serves = model.client().expect("a client").serves("large");
            assert_eq!(serves.serves(Urgency::Deferred), want.is_some(), "{word}");
            if want.is_some() {
                let mechanisms: Vec<Mechanism> =
                    serves.at(Urgency::Deferred).map(|s| s.mechanism).collect();
                assert_eq!(mechanisms, [Mechanism::Background], "{word}");
            }
        }
        for bad in ["on", "1h", "24h", "true"] {
            vars.insert("MODEL_BACKGROUND_WINDOW", bad);
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, "MODEL_BACKGROUND_WINDOW must be"),
                "{bad:?}: {problems:?}"
            );
        }
        // Another wire has no background mode: a window there is refused, `off` is not.
        vars.insert("MODEL_WIRE", "chat");
        vars.insert("MODEL_BACKGROUND_WINDOW", "2h");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(
                &problems,
                "MODEL_BACKGROUND_WINDOW only fits MODEL_WIRE=responses"
            ),
            "{problems:?}"
        );
        vars.insert("MODEL_BACKGROUND_WINDOW", "off");
        assert!(model_problems(&vars).1.is_empty());
    }

    /// ADR 0098 slices D4 and D5: a batch is off by default; the setting turns it on for the wires
    /// that have one, the chat wire included (`serves` then lists the mechanism).
    #[test]
    fn the_batch_setting_is_off_by_default_and_turns_the_providers_batch_on() {
        use adam_model::{Mechanism, ModelClient as _, Urgency};
        for wire in ["responses", "anthropic"] {
            let mut vars = model_vars();
            vars.insert("MODEL_WIRE", wire);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{wire}: {problems:?}");
            assert!(!model.batch);
            let serves = model.client().expect("a client").serves("large");
            assert!(!serves.serves(Urgency::Bulk), "{wire}: off");

            for on in ["true", "1", "TRUE"] {
                vars.insert("MODEL_BATCH", on);
                let (model, problems) = model_problems(&vars);
                assert!(problems.is_empty(), "{wire} {on}: {problems:?}");
                assert!(model.batch);
                let serves = model.client().expect("a client").serves("large");
                let mechanisms: Vec<Mechanism> =
                    serves.at(Urgency::Bulk).map(|s| s.mechanism).collect();
                assert_eq!(mechanisms, [Mechanism::Batch], "{wire} {on}");
            }
            vars.insert("MODEL_BATCH", "false");
            assert!(!model_problems(&vars).0.batch);
        }
        let mut vars = model_vars();
        vars.insert("MODEL_WIRE", "chat");
        vars.insert("MODEL_BATCH", "true");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "chat batch: {problems:?}");
        let serves = model.client().expect("a client").serves("large");
        let batch = serves.at(Urgency::Bulk).next().expect("batch on chat");
        assert_eq!(batch.mechanism, Mechanism::Batch);
        assert_eq!(batch.wires, vec![adam_model::Wire::Chat]);
        // DeepInfra offers it on chat (ADR 0098 slice D12): served, not refused.
        vars.insert("MODEL_PROVIDER", "deepinfra");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "deepinfra chat batch: {problems:?}");
        let serves = model.client().expect("a client").serves("large");
        assert!(serves.serves(Urgency::Bulk), "deepinfra + chat + batch");
        vars.remove("MODEL_PROVIDER");
        vars.insert("MODEL_BATCH", "false");
        assert!(model_problems(&vars).1.is_empty(), "off is fine on chat");
        vars.insert("MODEL_BATCH", "maybe");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_BATCH must be true or false"),
            "{problems:?}"
        );
    }

    /// ADR 0098 slice D6: no provider by default (the client is held to nothing); each word names a
    /// provider whose offers narrow `serves`; a wire it does not speak, a mechanism it does not
    /// offer and any other word are startup problems.
    #[test]
    fn the_provider_setting_holds_the_client_to_what_the_provider_offers() {
        use adam_model::{Mechanism, ModelClient as _, Provider, Urgency};
        let mut vars = model_vars();
        let (model, problems) = model_problems(&vars);
        assert!(
            problems.is_empty() && model.provider.is_none(),
            "{problems:?}"
        );
        vars.insert("MODEL_PROVIDER", "  ");
        assert!(model_problems(&vars).0.provider.is_none(), "blank is unset");

        for (word, provider) in [
            ("deepinfra", Provider::DeepInfra),
            ("OpenRouter", Provider::OpenRouter),
            ("together", Provider::Together),
        ] {
            let mut vars = model_vars();
            vars.insert("MODEL_PROVIDER", word);
            vars.insert("MODEL_WIRE", "chat");
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{word}: {problems:?}");
            assert_eq!(model.provider, Some(provider));
            let serves = model.client().expect("a client").serves("large");
            assert!(serves.serves(Urgency::Interactive), "{word}");
        }

        // DeepInfra's flex is on its chat wire, and `spot` is not its tier.
        let mut vars = model_vars();
        vars.insert("MODEL_PROVIDER", "deepinfra");
        vars.insert("MODEL_WIRE", "chat");
        vars.insert("MODEL_SERVICE_TIER", "flex");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        let serves = model.client().expect("a client").serves("large");
        let tiers: Vec<Mechanism> = serves.at(Urgency::Deferred).map(|s| s.mechanism).collect();
        assert_eq!(tiers, [Mechanism::Tier]);
        vars.insert("MODEL_SERVICE_TIER", "spot");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(
                &problems,
                "MODEL_PROVIDER=deepinfra does not accept the service tier `spot`"
            ),
            "{problems:?}"
        );
        // The others declare no tier at all.
        vars.insert("MODEL_PROVIDER", "openrouter");
        vars.insert("MODEL_SERVICE_TIER", "flex");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(
                &problems,
                "MODEL_PROVIDER with MODEL_SERVICE_TIER: openrouter declares no `tier`"
            ),
            "{problems:?}"
        );

        // A combination refused: DeepInfra with the default (responses) wire, and with it set.
        for wire in [None, Some("responses")] {
            let mut vars = model_vars();
            vars.insert("MODEL_PROVIDER", "deepinfra");
            if let Some(wire) = wire {
                vars.insert("MODEL_WIRE", wire);
            }
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(
                    &problems,
                    "MODEL_PROVIDER=deepinfra is declared to speak the `chat` wire, not `responses`"
                ),
                "{wire:?}: {problems:?}"
            );
        }
        // The Messages wire is declared for none of them.
        let mut vars = model_vars();
        vars.insert("MODEL_PROVIDER", "together");
        vars.insert("MODEL_WIRE", "anthropic");
        assert!(mentions(
            &model_problems(&vars).1,
            "MODEL_PROVIDER=together is declared"
        ));

        // OpenRouter and Together batch in their own APIs: no client speaks them, so it is refused.
        for word in ["openrouter", "together"] {
            let mut vars = model_vars();
            vars.insert("MODEL_PROVIDER", word);
            vars.insert("MODEL_BATCH", "true");
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, "MODEL_PROVIDER with MODEL_BATCH:")
                    && problems.iter().any(|p| p.contains("its own API")),
                "{word}: {problems:?}"
            );
            // Background mode is OpenAI's: none of the three declares it.
            let mut vars = model_vars();
            vars.insert("MODEL_PROVIDER", word);
            vars.insert("MODEL_BACKGROUND_WINDOW", "2h");
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, "MODEL_PROVIDER with MODEL_BACKGROUND_WINDOW:"),
                "{word}: {problems:?}"
            );
        }

        // Any other word.
        let mut vars = model_vars();
        vars.insert("MODEL_PROVIDER", "openai");
        let (model, problems) = model_problems(&vars);
        assert!(model.provider.is_none());
        assert!(
            mentions(&problems, "MODEL_PROVIDER must be"),
            "{problems:?}"
        );
    }

    /// ADR 0098 slice D7: no tier by default; `flex` and `spot` reach the client (`serves` lists the
    /// tier), the budget is read over the default and `fall_back` follows the urgency fallback; a
    /// tier or a budget on another wire, or a budget without a tier, is a startup problem.
    #[test]
    fn the_service_tier_and_its_budget_reach_the_chat_client_and_are_refused_elsewhere() {
        use adam_model::{Fallback, Mechanism, ModelClient as _, Urgency};
        use adam_model_openai::{ServiceTier, TierBudget};
        let mut vars = model_vars();
        vars.insert("MODEL_WIRE", "chat");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!((model.service_tier, model.tier_budget), (None, None));
        assert!(
            !model
                .client()
                .expect("a client")
                .serves("large")
                .serves(Urgency::Deferred)
        );

        for (word, tier) in [("flex", ServiceTier::Flex), (" SPOT ", ServiceTier::Spot)] {
            vars.insert("MODEL_SERVICE_TIER", word);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{word}: {problems:?}");
            assert_eq!(model.service_tier, Some(tier));
            assert_eq!(model.tier_budget, Some(TierBudget::default()));
            let serves = model.client().expect("a client").serves("large");
            let mechanisms: Vec<Mechanism> =
                serves.at(Urgency::Deferred).map(|s| s.mechanism).collect();
            assert_eq!(mechanisms, [Mechanism::Tier], "{word}");
        }

        vars.insert("MODEL_TIER_BUDGET_RETRIES", "0");
        vars.insert("MODEL_TIER_BUDGET_BACKOFF", "500ms");
        vars.insert("MODEL_TIER_BUDGET_MAX_WAIT", "1m");
        vars.insert("MODEL_URGENCY_FALLBACK", "fail");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            model.tier_budget,
            Some(TierBudget {
                retries: 0,
                backoff: Duration::from_millis(500),
                max_wait: Duration::from_secs(60),
                fall_back: false,
            })
        );
        assert_eq!(model.urgency.fallback, Fallback::Fail);

        for (name, bad) in [
            ("MODEL_SERVICE_TIER", "standard"),
            ("MODEL_TIER_BUDGET_RETRIES", "11"),
            ("MODEL_TIER_BUDGET_RETRIES", "-1"),
            ("MODEL_TIER_BUDGET_BACKOFF", "0ms"),
            ("MODEL_TIER_BUDGET_BACKOFF", "2 weeks"),
            ("MODEL_TIER_BUDGET_MAX_WAIT", "1h"),
        ] {
            let mut vars = vars.clone();
            vars.insert(name, bad);
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, &format!("{name} must be")),
                "{name}={bad}: {problems:?}"
            );
        }

        // A tier is a parameter of the chat wire only.
        for wire in ["responses", "anthropic"] {
            let mut vars = model_vars();
            vars.insert("MODEL_WIRE", wire);
            vars.insert("MODEL_SERVICE_TIER", "flex");
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, "MODEL_SERVICE_TIER only fits MODEL_WIRE=chat"),
                "{wire}: {problems:?}"
            );
        }
        // A budget needs its tier.
        let mut vars = model_vars();
        vars.insert("MODEL_WIRE", "chat");
        vars.insert("MODEL_TIER_BUDGET_RETRIES", "1");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(
                &problems,
                "MODEL_TIER_BUDGET_RETRIES is for MODEL_SERVICE_TIER"
            ),
            "{problems:?}"
        );
    }

    /// ADR 0098 slice D4: the cap on a job's wait is unset by default (the mechanism's window), reads
    /// its time into the urgency policy, and is refused without a mechanism that makes jobs.
    #[test]
    fn the_job_cap_is_read_into_the_urgency_policy_and_needs_a_job_mechanism() {
        let mut vars = model_vars();
        assert_eq!(model_problems(&vars).0.urgency.job_max_wait, None);
        vars.insert("MODEL_BATCH", "true");
        for (word, secs) in [
            ("6h", 6 * 3600),
            ("3600", 3600),
            (" 2d ", 2 * 86_400),
            ("60s", 60),
        ] {
            vars.insert("MODEL_JOB_MAX_WAIT", word);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{word}: {problems:?}");
            assert_eq!(
                model.urgency.job_max_wait,
                Some(Duration::from_secs(secs)),
                "{word}"
            );
        }
        // Background mode makes jobs too.
        let mut vars = model_vars();
        vars.insert("MODEL_BACKGROUND_WINDOW", "2h");
        vars.insert("MODEL_JOB_MAX_WAIT", "1h");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.urgency.job_max_wait, Some(Duration::from_secs(3600)));

        for bad in ["59s", "31d", "soon", "1.5h", "-1"] {
            let mut vars = model_vars();
            vars.insert("MODEL_BATCH", "true");
            vars.insert("MODEL_JOB_MAX_WAIT", bad);
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, "MODEL_JOB_MAX_WAIT must be"),
                "{bad}: {problems:?}"
            );
        }
        // No job mechanism: the cap would mean nothing.
        let mut vars = model_vars();
        vars.insert("MODEL_JOB_MAX_WAIT", "1h");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_JOB_MAX_WAIT is for provider jobs"),
            "{problems:?}"
        );
    }

    /// ADR 0098 slice D8: no hours, no off-peak mechanism; hours declare it; a bad form is a startup problem.
    #[test]
    fn peak_hours_declare_the_off_peak_mechanism_and_a_bad_form_is_refused() {
        use adam_model::{Mechanism, ModelClient as _, Urgency};
        let mut vars = model_vars();
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(model.peak_hours.is_none());
        assert!(
            !model
                .client()
                .expect("a client")
                .serves("large")
                .serves(Urgency::Deferred)
        );

        vars.insert("MODEL_PEAK_HOURS", "Mon-Fri 01:00-04:00,06:00-10:00 UTC");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(model.peak_hours.is_some());
        let serves = model.client().expect("a client").serves("large");
        let mechanisms: Vec<Mechanism> =
            serves.at(Urgency::Deferred).map(|s| s.mechanism).collect();
        assert_eq!(mechanisms, [Mechanism::OffPeak]);

        for bad in [
            "Mon-Fri 01:00-04:00",
            "Mon-Fri 01:00-04:00 CET",
            "nonsense",
            "* 00:00-24:00 UTC",
        ] {
            vars.insert("MODEL_PEAK_HOURS", bad);
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, "MODEL_PEAK_HOURS must be"),
                "{bad:?}: {problems:?}"
            );
        }
        vars.insert("MODEL_PEAK_HOURS", "  ");
        assert!(model_problems(&vars).1.is_empty(), "blank is unset");
    }

    /// ADR 0098 slice D1: the three urgency settings default to no ceiling, the nearest level and
    /// any retention; they take their words in any case; any other word is a startup problem.
    #[test]
    fn the_urgency_settings_default_take_their_words_and_refuse_the_rest() {
        use adam_model::{DeferredOrder, Fallback, RetentionPolicy, Urgency, UrgencyPolicy};
        let mut vars = model_vars();
        assert_eq!(model_problems(&vars).0.urgency, UrgencyPolicy::default());
        assert_eq!(UrgencyPolicy::default().ceiling, Urgency::Bulk);
        vars.insert("MODEL_URGENCY_CEILING", " Interactive ");
        vars.insert("MODEL_URGENCY_FALLBACK", "FAIL");
        vars.insert("MODEL_URGENCY_RETENTION", "forbid");
        vars.insert("MODEL_URGENCY_DEFERRED_ORDER", " Off-Peak-First ");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            model.urgency,
            UrgencyPolicy {
                ceiling: Urgency::Interactive,
                fallback: Fallback::Fail,
                retention: RetentionPolicy::Forbid,
                job_max_wait: None,
                deferred_order: DeferredOrder::OffPeakFirst,
            }
        );
        for (name, expect) in [
            ("MODEL_URGENCY_CEILING", "MODEL_URGENCY_CEILING must be"),
            ("MODEL_URGENCY_FALLBACK", "MODEL_URGENCY_FALLBACK must be"),
            ("MODEL_URGENCY_RETENTION", "MODEL_URGENCY_RETENTION must be"),
            (
                "MODEL_URGENCY_DEFERRED_ORDER",
                "MODEL_URGENCY_DEFERRED_ORDER must be",
            ),
        ] {
            for bad in ["", "warn", "batch", "1", "tier", "off-peak"] {
                let mut vars = model_vars();
                vars.insert(name, bad);
                let (_, problems) = model_problems(&vars);
                // An empty value is the same as unset (`not_blank`), so it is the default.
                if bad.is_empty() {
                    assert!(problems.is_empty(), "{name}={bad:?}: {problems:?}");
                } else {
                    assert!(mentions(&problems, expect), "{name}={bad:?}: {problems:?}");
                }
            }
        }
    }

    #[test]
    fn model_park_limit_is_a_day_by_default_and_a_minute_to_thirty_days() {
        let mut vars = model_vars();
        assert_eq!(
            model_problems(&vars).0.park_limit,
            Duration::from_secs(86_400)
        );
        for (raw, secs) in [
            ("3600", 3600),
            ("90m", 5400),
            ("2h", 7200),
            ("60s", 60),
            ("30d", 30 * 86_400),
            (" 12h ", 43_200),
        ] {
            vars.insert("MODEL_PARK_LIMIT", raw);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{raw}: {problems:?}");
            assert_eq!(model.park_limit, Duration::from_secs(secs), "{raw}");
        }
        for bad in [
            "59",
            "31d",
            "0",
            "1w",
            "-5m",
            "h",
            "1.5h",
            "24 h",
            "99999999999999999999d",
        ] {
            vars.insert("MODEL_PARK_LIMIT", bad);
            assert!(
                mentions(&model_problems(&vars).1, "MODEL_PARK_LIMIT"),
                "{bad} is refused"
            );
        }
    }

    #[test]
    fn model_auth_injector_sends_the_run_and_refuses_a_key() {
        let mut vars = model_vars();
        vars.remove("MODEL_API_KEY");
        vars.insert("MODEL_AUTH", "injector");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(model.injected_run);
        assert!(model.device_grant.is_none());
        model.client().expect("a usable client");
        vars.insert("MODEL_AUTH", "Injector");
        assert!(model_problems(&vars).0.injected_run);
        // An empty key is accepted beside it; a key is not, and the process exits 78.
        vars.insert("MODEL_API_KEY", "");
        assert!(model_problems(&vars).1.is_empty());
        vars.insert("MODEL_API_KEY", "sk-secret");
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_API_KEY and MODEL_AUTH=injector"),
            "{problems:?}"
        );
        assert!(
            problems.iter().all(|p| !p.contains("sk-secret")),
            "{problems:?}"
        );
        let error = ConfigError::check(problems).unwrap_err();
        assert_eq!(crate::exit_code(&error), 78);
        // A device-grant setting beside the injector is a contradiction, named, and exit 78.
        vars.insert("MODEL_API_KEY", "");
        for name in [
            "MODEL_OAUTH_ISSUER",
            "MODEL_OAUTH_CLIENT_ID",
            "MODEL_OAUTH_SCOPE",
        ] {
            let mut with = vars.clone();
            with.insert(name, "https://id.example.test");
            let (_, problems) = model_problems(&with);
            assert!(mentions(&problems, name), "{name}: {problems:?}");
            let error = ConfigError::check(problems).unwrap_err();
            assert_eq!(crate::exit_code(&error), 78);
        }
        // `key`, the default, is not the injector.
        vars.insert("MODEL_AUTH", "key");
        assert!(!model_problems(&vars).0.injected_run);
    }

    #[test]
    fn model_ca_file_is_read_at_startup_and_a_bad_one_is_78() {
        let dir = std::env::temp_dir().join(format!("adam-service-ca-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ca = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../adam-model-openai/tests/fixtures/test-ca.pem");
        // `Vars` holds static strings: a test may leak three short ones.
        let ca_text: &'static str = ca.display().to_string().leak();
        let empty = dir.join("empty.pem");
        std::fs::write(&empty, "no certificate here").unwrap();
        let empty_text: &'static str = empty.display().to_string().leak();
        let missing_text: &'static str = dir.join("missing.pem").display().to_string().leak();

        let mut vars = model_vars();
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty() && model.ca_roots.is_none());
        vars.insert("MODEL_CA_FILE", ca_text);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.ca_roots.as_ref().map(ExtraRoots::len), Some(1));
        assert!(format!("{model:?}").contains("ExtraRoots(1)"));
        model.client().expect("a client that trusts the CA");

        for (file, says) in [
            (empty_text, "no certificate"),
            (missing_text, "cannot be read"),
        ] {
            vars.insert("MODEL_CA_FILE", file);
            let (model, problems) = model_problems(&vars);
            assert!(model.ca_roots.is_none());
            assert!(mentions(&problems, "MODEL_CA_FILE"), "{problems:?}");
            assert!(problems[0].contains(says), "{problems:?}");
            let error = ConfigError::check(problems).unwrap_err();
            assert_eq!(crate::exit_code(&error), 78);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn model_auth_is_key_or_device() {
        let mut vars = model_vars();
        for ok in ["key", "KEY", "", " "] {
            vars.insert("MODEL_AUTH", ok);
            let (model, problems) = model_problems(&vars);
            assert!(problems.is_empty(), "{ok:?}: {problems:?}");
            assert!(model.device_grant.is_none());
        }
        vars.insert("MODEL_AUTH", "oauth");
        assert!(mentions(&model_problems(&vars).1, "MODEL_AUTH"));
    }

    #[test]
    fn the_model_needs_a_url_an_alias_and_a_key_that_may_be_empty() {
        let mut vars: Vars = HashMap::from([
            ("MODEL_BASE_URL", "https://gw.example/v1"),
            ("MODEL_API_KEY", "sk-secret"),
            ("MODEL", "large"),
        ]);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.base_url, "https://gw.example/v1");
        assert_eq!(model.alias, "large");
        assert!(!format!("{model:?}").contains("sk-secret"));
        // The gateway's address is kept in a secret by deployments: only its scheme and host print.
        assert!(format!("{model:?}").contains("https://gw.example"));
        assert!(!format!("{model:?}").contains("/v1"));
        model.client().expect("a usable client");

        // An empty key is allowed, an unset one is not.
        vars.insert("MODEL_API_KEY", "");
        assert!(model_problems(&vars).1.is_empty());
        vars.remove("MODEL_API_KEY");
        assert!(mentions(&model_problems(&vars).1, "MODEL_API_KEY"));
        let (_, problems) = model_problems(&HashMap::new());
        for name in ["MODEL_BASE_URL", "MODEL_API_KEY", "MODEL"] {
            assert!(
                mentions(&problems, name),
                "{name} missing from {problems:?}"
            );
        }
    }

    #[test]
    fn a_gateway_that_is_not_a_url_is_a_client_error_with_the_invalid_class() {
        let vars: Vars = HashMap::from([
            ("MODEL_BASE_URL", "not a url"),
            ("MODEL_API_KEY", ""),
            ("MODEL", "large"),
        ]);
        let (model, problems) = model_problems(&vars);
        assert!(
            problems.is_empty(),
            "the URL is checked when the client is built"
        );
        let error = model.client().err().expect("not a URL");
        assert_eq!(error.class(), ErrorClass::Invalid);
    }

    #[cfg(feature = "mcp")]
    mod mcp {
        use super::*;

        fn settings(vars: &Vars) -> (McpSettings, Vec<String>) {
            let mut problems = Vec::new();
            let settings = McpSettings::parse(&lookup(vars), &mut problems);
            (settings, problems)
        }

        #[test]
        fn the_flags_are_off_by_default_and_each_one_is_read() {
            let (s, problems) = settings(&HashMap::new());
            assert!(problems.is_empty());
            assert_eq!(s, McpSettings::default());
            let policy = s.policy();
            assert!(!policy.stdio_allowed());
            assert!(!policy.insecure_allowed());
            assert!(!policy.url_secrets_allowed());

            for (name, expected) in [
                ("MCP_ALLOW_STDIO", (true, false, false)),
                ("MCP_ALLOW_INSECURE", (false, true, false)),
                ("MCP_ALLOW_URL_VARS", (false, false, true)),
            ] {
                let (s, problems) = settings(&HashMap::from([(name, "true")]));
                assert!(problems.is_empty());
                assert_eq!(
                    (s.allow_stdio, s.allow_insecure, s.allow_url_vars),
                    expected
                );
                assert_eq!(s.thread_tools_max_call_secs, 3600);
                let policy = s.policy();
                assert_eq!(
                    (
                        policy.stdio_allowed(),
                        policy.insecure_allowed(),
                        policy.url_secrets_allowed()
                    ),
                    expected
                );
            }
        }

        #[test]
        fn the_cap_on_a_thread_tools_call_is_an_hour_and_can_be_set() {
            let (s, problems) = settings(&HashMap::new());
            assert!(problems.is_empty());
            assert_eq!(s.thread_tools_max_call_secs, 3600);
            assert_eq!(
                s.policy().thread_tools_max_call_value(),
                std::time::Duration::from_secs(3600)
            );
            // Blank is unset; a number is read (spaces trimmed), at both ends of the range.
            for (value, secs) in [("", 3600), (" 900 ", 900), ("1", 1), ("86400", 86_400)] {
                let (s, problems) =
                    settings(&HashMap::from([("THREAD_TOOLS_MAX_CALL_SECS", value)]));
                assert!(problems.is_empty(), "{value}: {problems:?}");
                assert_eq!(s.thread_tools_max_call_secs, secs, "{value}");
                assert_eq!(
                    s.policy().thread_tools_max_call_value(),
                    std::time::Duration::from_secs(secs)
                );
            }
        }

        #[test]
        fn the_cap_on_what_the_files_may_ask_is_fifteen_minutes_and_can_be_set() {
            let (s, problems) = settings(&HashMap::new());
            assert!(problems.is_empty());
            assert_eq!(s.max_call_secs, 900);
            assert_eq!(
                s.policy().max_call_value(),
                std::time::Duration::from_secs(900)
            );
            for (value, secs) in [("", 900), (" 120 ", 120), ("1", 1), ("86400", 86_400)] {
                let (s, problems) = settings(&HashMap::from([("MCP_MAX_CALL_SECS", value)]));
                assert!(problems.is_empty(), "{value}: {problems:?}");
                assert_eq!(s.max_call_secs, secs, "{value}");
                assert_eq!(
                    s.policy().max_call_value(),
                    std::time::Duration::from_secs(secs)
                );
            }
            for bad in ["0", "86401", "-5", "a quarter hour", "1.5"] {
                let (s, problems) = settings(&HashMap::from([("MCP_MAX_CALL_SECS", bad)]));
                assert!(
                    problems.iter().any(|p| p.starts_with("MCP_MAX_CALL_SECS")),
                    "{bad}: {problems:?}"
                );
                assert_eq!(s.max_call_secs, 900, "{bad}");
            }
        }

        #[test]
        fn a_bad_cap_names_the_variable_and_falls_back_to_the_default() {
            for bad in ["0", "86401", "-5", "an hour", "1.5"] {
                let (s, problems) = settings(&HashMap::from([("THREAD_TOOLS_MAX_CALL_SECS", bad)]));
                assert!(
                    problems
                        .iter()
                        .any(|p| p.starts_with("THREAD_TOOLS_MAX_CALL_SECS")),
                    "{bad}: {problems:?}"
                );
                assert_eq!(s.thread_tools_max_call_secs, 3600, "{bad}");
            }
        }

        #[test]
        fn the_ca_file_is_read_into_the_policy_and_a_bad_one_is_a_problem() {
            let ca = concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../adam-model-openai/tests/fixtures/test-ca.pem"
            );
            let (s, problems) = settings(&HashMap::from([("MCP_CA_FILE", ca)]));
            assert!(problems.is_empty(), "{problems:?}");
            assert_eq!(s.ca_roots.as_ref().map(adam_mcp::ExtraRoots::len), Some(1));
            assert_eq!(s.policy().roots().len(), 1);
            assert!(
                !s.policy().insecure_allowed(),
                "a CA is not a licence for plain http"
            );

            let (s, problems) = settings(&HashMap::new());
            assert!(problems.is_empty() && s.ca_roots.is_none());
            assert!(s.policy().roots().is_empty());

            let (s, problems) = settings(&HashMap::from([("MCP_CA_FILE", "/nonexistent/ca.pem")]));
            assert!(
                problems
                    .iter()
                    .any(|p| p.starts_with("MCP_CA_FILE \"/nonexistent/ca.pem\"")),
                "{problems:?}"
            );
            assert!(s.ca_roots.is_none());
        }

        #[test]
        fn a_bad_flag_names_the_variable() {
            let vars: Vars = HashMap::from([
                ("MCP_ALLOW_STDIO", "sometimes"),
                ("MCP_ALLOW_INSECURE", "yes"),
                ("MCP_ALLOW_URL_VARS", "2"),
            ]);
            let (_, problems) = settings(&vars);
            for name in [
                "MCP_ALLOW_STDIO",
                "MCP_ALLOW_INSECURE",
                "MCP_ALLOW_URL_VARS",
            ] {
                assert!(
                    problems
                        .iter()
                        .any(|p| p.starts_with(name) && p.contains("true or false")),
                    "{name} missing from {problems:?}"
                );
            }
        }
    }
}

/// Which aliases lose their model metrics ([ANR-1512]).
///
/// [ANR-1512]: https://github.com/vymalo/another-adam-rs/issues
#[cfg(test)]
mod alias_label_tests {
    use super::aliases_outside_labels;

    #[test]
    fn an_alias_outside_the_label_alphabet_is_named() {
        // A gateway-style alias (a slash, an upper-case letter) is plausible and loses every
        // metric for that model; a dotted or dashed one is fine.
        assert_eq!(
            aliases_outside_labels([
                "gpt-5.3",
                "openrouter/claude-3.5",
                "Anthropic/Claude",
                "glm-5.3",
                "openrouter/claude-3.5",
            ]),
            vec!["Anthropic/Claude", "openrouter/claude-3.5"],
            "sorted, without duplicates, and only the ones a label cannot hold"
        );
    }

    #[test]
    fn every_alias_in_the_alphabet_names_nothing() {
        assert!(aliases_outside_labels(["gpt-5.3", "glm-5.3", "a_b-c.d"]).is_empty());
    }
}
