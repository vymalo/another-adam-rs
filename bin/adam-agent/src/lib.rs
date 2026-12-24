#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod agent;
pub mod approvals;
pub mod config;
mod error;
pub mod exit;
pub mod export;
pub mod folder;
pub mod profile;
pub mod redact;
mod serve;

pub use agent::{
    BUILD_REVISION, VERSION, WorkerParts, agents, assemble, assemble_limited,
    assemble_limited_with_profiles, assemble_with, build_version, card_of, card_of_folder,
};
pub use approvals::ApprovalTools;
pub use config::{Config, ConfigError, McpSettings, WorkerConfig};
pub use error::AgentError;
pub use exit::exit_code;
pub use serve::serve;
