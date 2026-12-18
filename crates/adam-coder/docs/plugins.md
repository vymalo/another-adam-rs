# Plugins

The coder registers one compiled plugin, `audit` (`src/audit.rs`, ADR 0050 slices H6a and H6b), through
`AgentDef::plugin` in `CoderAgent::try_from_def_with_hooks`, the path every host uses. A folder lists it as
`plugins: [audit]`; a folder that does not runs no audit, and any other name is `Error::UnknownPlugin`, exit 78.
