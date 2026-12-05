//! The `coder` profile of `adam-agent` (ADR 0109, decision 7).

use adam_service::{AgentFolder, Profile, ToolBundle};

/// `ADAM_PROFILE=coder`: the embedded coder folder (or the one `ADAM_AGENT_DIR` names), the coder's
/// tool bundle, the access tiers of ADR 0106 starting from `auto`, and [`crate::config::keys`] as
/// its table. `adam-egress` and the git sandbox are its sidecars, separate processes.
pub const PROFILE: Profile = Profile {
    name: "coder",
    folder: AgentFolder::Embedded,
    tools: ToolBundle::Coder,
    default_access_tier: Some("auto"),
    table: crate::config::keys,
    schema_url: crate::config::SCHEMA_URL,
};

#[cfg(test)]
mod tests {
    use super::*;

    /// The tier the profile starts from is the default of the setting that caps it.
    #[test]
    fn the_default_tier_is_the_one_max_access_tier_defaults_to() {
        let key = crate::config::keys()
            .iter()
            .find(|k| k.var == "MAX_ACCESS_TIER")
            .expect("the key");
        assert_eq!(PROFILE.default_access_tier, key.default);
    }
}
