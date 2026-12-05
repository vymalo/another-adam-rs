//! The `chat` profile of `adam-agent` (ADR 0109, decision 7).

use adam_service::{AgentFolder, Profile, ToolBundle};

/// `ADAM_PROFILE=chat`, the default: the agent folder `ADAM_AGENT_DIR` names (required) and the
/// built-in tools, with [`crate::config::keys`] as its table.
pub const PROFILE: Profile = Profile {
    name: "chat",
    folder: AgentFolder::FromDir,
    tools: ToolBundle::Builtin,
    default_access_tier: None,
    table: crate::config::keys,
    schema_url: crate::config::SCHEMA_URL,
};
