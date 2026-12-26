//! Expose an adam-rs agent as an [A2A](https://a2a-protocol.org) server.
//!
//! The crate defines its own backend seam, [`TaskBackend`], so it is
//! independent of the agent runtime; `adam-a2a-runtime` implements it over the
//! durable runtime. [`A2aServer::router`] turns a backend into an [`axum::Router`]
//! that the orchestrator (or any A2A client) can talk to with no adam-specific
//! code.
//!
//! ```no_run
//! # #[cfg(feature = "test-util")] {
//! use std::sync::Arc;
//! use adam_a2a::{A2aServer, AgentCardConfig, AuthConfig, InMemoryBackend};
//! use secrecy::SecretString;
//!
//! # async fn run() -> std::io::Result<()> {
//! let card = AgentCardConfig::new(
//!     "echo", "Echoes what it is told", "http://127.0.0.1:8080/".parse().unwrap(), "0.1.0",
//! );
//! let auth = AuthConfig::BearerTokens(vec![SecretString::from("s3cret")]);
//! let app = A2aServer::standard_router(card, Arc::new(InMemoryBackend::new()), auth);
//! let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
//! // axum::serve(listener, app).await
//! # Ok(()) }
//! # }
//! ```
//!
//! # Protocol version (deviation from the issue text)
//!
//! The official SDK (`a2a-lf` 0.3, `a2a-server-lf` 0.4) speaks **A2A 1.0
//! only**. It does not implement the 0.3 dialect, and this crate does not
//! hand-roll one. The issue's method names map to the 1.0 ones:
//!
//! | Issue text | A2A 1.0 (served) |
//! |---|---|
//! | `message/send` | `SendMessage` |
//! | `message/stream` | `SendStreamingMessage` |
//! | `tasks/get` | `GetTask` |
//! | `tasks/cancel` | `CancelTask` |
//! | `tasks/resubscribe` | `SubscribeToTask` |
//!
//! States on the wire are `TASK_STATE_*`. The other 1.0 methods are served too, and what is optional is
//! **off by default** and the card says so: `ListTasks` ([`TaskBackend::list`]); the four push-notification
//! methods (the [`push`] module: `PushNotificationNotSupported` unless [`ServerOptions::with_push`]
//! gave a policy that allows a webhook); and `GetExtendedAgentCard` (the public card plus an
//! [`ExtendedCardConfig`], for authenticated callers only: `UnsupportedOperation` without one). The card is signed
//! when [`ServerOptions::with_card_signer`] is given a [`CardSigner`].
//!
//! # Why not the SDK's `DefaultRequestHandler`
//!
//! Its resubscribe only works for a task running in the same process, which
//! contradicts stateless replicas over one durable log. This crate implements
//! the SDK's public `RequestHandler` trait on top of [`TaskBackend`] instead
//! and mounts it with the SDK's own `jsonrpc_router`, `rest_router` and
//! `agent_card_router`, so JSON-RPC and HTTP+JSON parsing, ProtoJSON and SSE
//! framing stay the SDK's job. Nothing in this crate holds task state.
//!
//! # Two bindings, one handler, and the docs
//!
//! The JSON-RPC endpoint (`POST /`) and the HTTP+JSON binding (`POST /message:send`,
//! `GET /tasks/{id}`, ...) are the same handler behind the same layers; the card lists
//! JSON-RPC first and HTTP+JSON second, at the same URL. `GET /docs` serves Swagger UI and
//! `GET /openapi.json` the OpenAPI 3.1 document of both, publicly (the calls need the token);
//! [`ServerOptions::with_docs`] turns them off. [`ServerOptions::with_catalog`] adds the public API catalogue at
//! `/.well-known/api-catalog` ([`catalog`], RFC 9727).
//!
//! # Streaming
//!
//! `SendStreamingMessage` is `submit` followed by `subscribe`; the first frame
//! is the task snapshot, then status/artifact updates, and the stream ends
//! after a terminal state or `input-required`/`auth-required`.
//! `SubscribeToTask` is `subscribe`. A task's work is independent of any
//! connection: a client disconnect drops the subscription and nothing else.
//! The SDK sends an SSE comment frame every 15 s (a constant it does not let
//! us change); [`ServerOptions::with_keepalive_interval`] adds a shorter
//! interval on top.
//!
//! # Authentication
//!
//! [`AuthConfig::BearerTokens`] compares in constant time (SHA-256 digests, so
//! token length is hidden too) and answers 401 with `WWW-Authenticate: Bearer`
//! and an error body (a JSON-RPC error with code `-32000` at `POST /`, since A2A
//! defines no "unauthorized" code; a `google.rpc.Status` `UNAUTHENTICATED` on the
//! HTTP+JSON paths) on every route but the agent card, `/healthz`, the docs and,
//! when the card is signed, its key set.
//! The middleware strips any client-sent identity header and injects the
//! trusted [`Caller`] (`token-<index>` or `anonymous`); the SDK gives request
//! handlers nothing but headers, so that is the channel.
//! [`AuthConfig::AllowAnonymous`] logs a warning at construction.
//!
//! # Data caveat
//!
//! The SDK encodes RPC payloads as ProtoJSON, so numbers inside data parts and
//! metadata come back as floats (`1` becomes `1.0`). Send exact integers and
//! money as strings.
//!
//! # TLS
//!
//! The SDK crates default to rustls with `aws-lc-rs`, which needs a C
//! toolchain to build. TLS is used by the delivery client of the [`push`] module (webhooks
//! over `https`), which is this crate's own (`reqwest`), not the SDK's push sender.

#![forbid(unsafe_code)]
#![warn(missing_docs)]
// These docs describe the server; built without it (the embedded set, ADR 0047) their links to it have
// no target. The documented build, with every feature, checks every link.
#![cfg_attr(not(feature = "server"), allow(rustdoc::broken_intra_doc_links))]

mod activation;
#[cfg(feature = "server")]
mod auth;
mod backend;
#[cfg(feature = "signed")]
pub mod call;
#[cfg(feature = "signed")]
mod call_verify;
mod card;
#[cfg(feature = "server")]
pub mod catalog;
#[cfg(feature = "client")]
pub mod compact;
#[cfg(feature = "standard")]
mod docs;
mod extensions;
#[cfg(feature = "server")]
mod handler;
#[cfg(feature = "signed")]
pub mod identity;
mod locale;
#[cfg(feature = "test-util")]
mod memory;
mod model_pick;
mod modes;
#[cfg(feature = "standard")]
mod openapi;
mod page;
mod prompt_statement;
#[cfg(feature = "server")]
pub mod push;
mod reasoning;
#[cfg(feature = "standard")]
mod rest;
pub mod rpc;
#[cfg(feature = "server")]
mod server;
#[cfg(feature = "client")]
pub mod signed;
#[cfg(feature = "server")]
mod signing;
mod tier;

#[cfg(feature = "server")]
pub use auth::AuthConfig;
pub use backend::{
    BackendError, Caller, DynTaskBackend, PROJECT_WAITS, RESUME_METADATA_KEY,
    RETRY_AFTER_METADATA_KEY, STOP_CPU_GUARD, STOP_METADATA_KEY, TaskBackend, TaskEvent,
    WAIT_METADATA_KEY, WAIT_MODEL_BUSY, is_resume,
};
#[cfg(feature = "signed")]
pub use call::{CallVerifier, Signer, VerifiedCall};
#[cfg(feature = "signed")]
pub use call_verify::RequestVerifier;
pub use card::{
    AgentCardConfig, ExtendedCardConfig, ExtensionConfig, SkillConfig, TRANSPORT_PROTOCOL_COMPACT,
};
pub use extensions::{
    A2UI_BASIC_CATALOG_V1_0, A2UI_EXTENSION_V1_0, A2UI_MEDIA_TYPE, ACCESS_TIER_EXTENSION,
    AGENT_MODE_EXTENSION, APPROVAL_ANSWER_MEDIA_TYPE, APPROVAL_MEDIA_TYPE, APPROVALS_EXTENSION,
    BUILD_EXTENSION, CHILD_SESSIONS_EXTENSION, COMMANDS_EXTENSION, ChildSessionInfo, CommandInfo,
    DEFAULT_UPLOADS_INLINE_MAX_BYTES, FILE_INPUT_TYPES, FILE_REF_MEDIA_TYPE, FILE_REFS_EXTENSION,
    IDENTITY_EXTENSION, LOCALE_EXTENSION, MAX_SESSION_CONFIG_NAME_CHARS, MAX_SESSION_CONFIG_NAMES,
    MAX_SESSION_CONFIG_OPTIONS, MEMORY_EXTENSION, MENTIONS_EXTENSION, MODEL_PICK_EXTENSION,
    ModeInfo, PROMOTION_EXTENSION, PROMPT_STATEMENT_EXTENSION, QUESTIONS_ANSWER_MEDIA_TYPE,
    QUESTIONS_EXTENSION, QUESTIONS_MEDIA_TYPE, REASONING_EXTENSION, REPLACEABLE_ARTIFACT,
    RESOURCES_EXTENSION, REVISION_ACTIVITY_EXTENSION, SANDBOX_MEMBER, SCHEDULES_EXTENSION,
    STEER_EXTENSION, STEPS_EXTENSION, SandboxDeclaration, SchedulesInfo, TEXT_STREAM_EXTENSION,
    TEXT_STREAM_KIND_A2UI, TEXT_STREAM_KIND_REASONING, THREAD_TOOLS_EXTENSION,
    UI_CATALOG_EXTENSION, UNKNOWN_REVISION, UPLOADS_EXTENSION, UPLOADS_INLINE_MAX_BYTES_CEILING,
    USAGE_EXTENSION, build_version, revision_of,
};
#[cfg(feature = "signed")]
pub use identity::{IdentityMode, IdentityPolicy};
pub use locale::{LOCALE_MEMBER, Locale, MAX_LOCALE_BYTES, NotALocale};
#[cfg(feature = "test-util")]
pub use memory::{InMemoryBackend, InMemoryConfig};
pub use model_pick::{MODEL_NOT_OFFERED, MODEL_PICK_MEMBER, ModelChoices};
pub use modes::{AgentModes, AgentModesError, MODE_MEMBER, MODE_NOT_OFFERED};
pub use prompt_statement::{
    PROMPT_BINDING_MEMBER, PROMPT_PLEDGE_MEMBER, PROMPT_USER_MEMBER, statement_of,
    statement_of_request,
};
// The values `prompt-statement/v1` reads, re-exported so a reader of the extension names the type
// from this crate.
pub use adam_model::PromptStatement;
pub use page::{DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE, PageToken, TaskPage, TaskQuery};
// The closed vocabulary `reasoning/v1` reads and advertises, re-exported so a caller of
// `ReasoningEfforts` names the type from this crate.
pub use adam_model::ReasoningEffort;
#[cfg(feature = "server")]
#[cfg(feature = "server")]
pub use catalog::{
    ApiSection, Catalog, CatalogDefaults, CatalogError, CatalogSection, LinkSection,
};
pub use reasoning::{REASONING_EFFORT_MEMBER, ReasoningEfforts};
#[cfg(feature = "server")]
pub use server::{A2aServer, SDK_KEEPALIVE_INTERVAL, ServerOptions};
#[cfg(all(feature = "test-util", feature = "server"))]
pub use signing::generate_signing_key_pem;
#[cfg(feature = "server")]
pub use signing::{
    CardSigner, SigningError, VerifyError, VerifyingKey, canonical_payload, canonicalize,
};
pub use tier::{AccessTier, AccessTiers, AccessTiersError, NotATier};
