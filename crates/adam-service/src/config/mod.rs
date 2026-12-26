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
//! | `A2A_MEMORY` | lists the `memory/v1` extension and lets a verified person see and delete what the agent learned with them ([`A2aSettings::memory`]); it needs `PERSON_MODE`, or the process exits 78, and a process that holds the whole memory | `false` |
//! | `A2A_RESOURCES` | lists the `resources/v1` extension and sends the process's pools to the callers of `A2A_RESOURCES_BEARER_TOKENS` while a task works (ADR 0117, [`ResourcesSettings`]) | `true` |
//! | `A2A_RESOURCES_BEARER_TOKENS` | comma-separated tokens that receive the report; each must also be in `A2A_BEARER_TOKENS`, or the process exits 78. Empty or unset: no recipient, not an error | empty |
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

mod a2a;
mod activity;
#[cfg(feature = "mcp")]
mod mcp;
mod memory;
mod model;
mod model_parse;
mod parse;
mod service;
mod sessions;
#[cfg(test)]
mod tests;
mod worker;

pub use self::a2a::*;
pub use self::activity::*;
#[cfg(feature = "mcp")]
pub use self::mcp::*;
pub use self::memory::*;
pub use self::model::*;
pub use self::model_parse::*;
pub use self::parse::*;
pub use self::service::*;
pub use self::sessions::*;
pub use self::worker::*;
