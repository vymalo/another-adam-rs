#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod activity;
pub mod config;
pub mod config_cmd;
pub mod database;
pub mod evidence;
pub mod exit;
#[cfg(feature = "export")]
pub mod export;
pub mod harden;
pub mod hooks;
mod keys;
pub mod leaf;
pub mod logging;
pub mod memory_catalog;
mod memory_scope;
pub mod metrics;
pub mod person;
pub mod profile;
pub mod promotion;
#[cfg(feature = "mcp")]
mod prompt_commands;
#[cfg(feature = "mcp")]
mod request_sign;
pub mod retention;
pub mod reviewer;
mod serve;
mod service;
pub mod settings;
pub mod store_busy;
pub mod store_pool;
pub mod verify;

pub use adam_model_anthropic::{AuthStyle as AnthropicAuth, DEFAULT_VERSION as ANTHROPIC_VERSION};
pub use adam_model_openai::{OpenAiConfigError, endpoint_for_logs};
#[cfg(feature = "mcp")]
pub use config::McpSettings;
pub use config::{
    A2aSettings, ActivitySettings, CardSigning, ConfigError, MAX_CONTEXT_WINDOW, MEMORY_URL_ENV,
    MemoryStore, ModelConfig, PromptCacheKey, PushSettings, SchedulesSettings, ServiceConfig,
    SessionSettings, WorkerSettings, default_si_memory_dir, is_worker_id, parse_access_tier,
    parse_dir, parse_file, parse_flag, parse_memory_url, parse_or,
};
pub use evidence::promotion_evidence;
pub use exit::{
    EX_CONFIG, EX_GENERAL, EX_OSERR, EX_SOFTWARE, EX_UNAVAILABLE, exit_code, exit_code_with,
};
pub use hooks::{HOOKS_ALLOW, HOOKS_FILE, HooksSettings, Program};
pub use keys::{DEPRECATED_ALIASES, KEYS, RETIRED_PREFIXES};
pub use leaf::{LeafConfig, LeafSigned, LeafSource, Signing};
pub use memory_catalog::{MemoryStores, memory_catalog};
pub use memory_scope::memory_scopes_of;
pub use person::{HttpKeys, HttpLeases, LeaseKey, PersonCa, PersonSettings};
pub use profile::{AgentFolder, PROFILE_ENV, Profile, ToolBundle};
pub use promotion::{PromotionRun, with_promotion};
#[cfg(feature = "mcp")]
pub use prompt_commands::{card_with_commands, refuse_prompt_commands, with_prompt_commands};
#[cfg(feature = "mcp")]
pub use request_sign::{LeafRequestSigner, request_signature};
pub use reviewer::{parse_reviewer_model, reviewer_model};
pub use serve::{
    Agents, Register, ServeError, card_with_reasoning, card_with_reasoning_among, claim_scope_for,
    inline_upload_threshold, open_store, open_store_with, serve, serve_on, serve_on_with_activity,
};
pub use service::{LiveSignals, RuntimeOptions, Service, router, router_with_options};
pub use verify::{IdentityConfig, RpcConfig, VerifyConfig, VerifyError};
