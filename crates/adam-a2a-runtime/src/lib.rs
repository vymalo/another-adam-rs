//! [`adam_a2a::TaskBackend`] over the durable [`adam_runtime::Runtime`]:
//! serve any adam-rs agent as an A2A agent.
//!
//! ```no_run
//! # use std::sync::Arc;
//! # use adam_a2a::{A2aServer, AgentCardConfig, AuthConfig};
//! # use adam_a2a_runtime::RuntimeTaskBackend;
//! # use adam_runtime::{BroadcastSink, Runtime};
//! # async fn demo(store: adam_core::DynStore, agent: impl adam_runtime::Agent) {
//! let events = BroadcastSink::default();
//! let runtime = Runtime::builder(store)
//!     .agent(agent)
//!     .event_sink(events.clone())
//!     .build();
//! let backend = RuntimeTaskBackend::new(runtime.clone(), events, "my-agent");
//! let card = AgentCardConfig::new("my-agent", "Does things", "http://localhost:8080/".parse().unwrap(), "0.1.0");
//! let app = A2aServer::standard_router(card, Arc::new(backend), AuthConfig::AllowAnonymous);
//! // serve `app` with axum, and run `runtime.run_worker(shutdown)` next to it
//! # let _ = app;
//! # }
//! ```
//!
//! A front process that only accepts tasks can register the agent's
//! `AgentStarter` (`RuntimeBuilder::starter`) instead of the agent: the backend
//! never steps a run, so a worker with the full agent elsewhere does.
//!
//! See [`RuntimeTaskBackend`] for the mapping (tasks are runs), how a new task that
//! references a finished one continues its conversation, ownership and why
//! subscriptions survive restarts.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod approval;
mod backend;
mod caller;
mod child_sessions;
mod cited;
mod commands;
mod convert;
mod files_in;
mod ids;
mod list;
mod memory;
mod mode;
mod model_park;
mod model_pick;
mod person;
mod prompt_statement;
#[cfg(feature = "push")]
mod push;
mod reasoning;
mod resources;
mod schedules;
mod session_events;
mod steps;
mod subscribe;
mod text_stream;
mod tier;
mod uncounted;
mod uploads;
mod usage;
mod verified_person;
mod vymalo;
mod words;

pub use adam_a2a::RESUME_METADATA_KEY;
pub use approval::{
    APPROVAL_NOT_WAITING, APPROVAL_PENDING, PAYLOAD_APPROVAL_ANSWER, PAYLOAD_APPROVALS_ACTIVE,
};
pub use backend::{DEFAULT_POLL_INTERVAL, MAX_REFERENCES, RuntimeTaskBackend};
pub use caller::{CONTEXT_CALLER, UNREADABLE_CALLER, asked_by_an_agent};
pub use child_sessions::{
    CONTEXT_CHILD_SESSIONS, CONTEXT_SESSION_TOOLS, ChildSessionAgent, ChildSessions,
    MAX_DESCRIPTION_CHARS, MAX_SESSION_ROUNDS,
};
pub use commands::{
    CommandRefusal, Commands, MAX_COMMAND_ARGUMENTS, MAX_COMMAND_EXPANSION, RemoteCommand,
};
pub use convert::{
    InboundFn, PromptFn, artifact_id, artifact_of, default_inbound, default_prompt, task_state,
};
pub use files_in::{
    FILE_REF_TYPE, MAX_DATA_LINE_BYTES, MAX_INBOUND_FILE_REFS, MAX_INBOUND_IMAGE_BYTES,
    MAX_INBOUND_IMAGES,
};
pub use ids::task_id_for;
pub use list::MAX_SCAN;
pub use memory::{MemoryPages, context_of_conversation};
pub use mode::CONTEXT_MODE;
pub use model_park::NOT_PARKED;
pub use model_pick::CONTEXT_MODEL;
pub use person::{CONTEXT_PERSON, person_said};
pub use prompt_statement::PAYLOAD_PROMPT_STATEMENT;
#[cfg(feature = "push")]
pub use push::StorePushStore;
pub use reasoning::CONTEXT_REASONING_EFFORT;
pub use resources::{
    INTERVAL as RESOURCES_INTERVAL, Resources, UsageSource, admission_source as admission_usage,
    report as resources_report, unlimited as unlimited_usage,
};
pub use schedules::Schedules;
pub use tier::CONTEXT_ACCESS_TIER;
pub use uploads::CONTEXT_UPLOADS;
pub use usage::MAX_TOKEN_COUNT;
pub use verified_person::{CONTEXT_VERIFIED_PERSON, verified_person};
pub use vymalo::{
    ANSWER_HEAD, ASK_ID_PREFIX, CONTEXT_A2UI_RENDERER, CONTEXT_LOCALE, CONTEXT_MENTIONS,
    CONTEXT_QUESTIONS, CONTEXT_THREAD_TOOLS, CONTEXT_UI_CATALOG, CONTEXT_UI_REF,
    MAX_ACTION_CONTEXT_CHARS, MAX_MENTIONS, MAX_OFFERED_CATALOG_IDS, PAYLOAD_QUESTIONS_ANSWER,
    answered_set, carries_questions_answer, integral_numbers, vymalo_inbound,
};
pub use words::{comparable, is_format_or_control};
