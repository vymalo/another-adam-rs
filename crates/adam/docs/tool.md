# `#[tool]`

The authoring layer around it (agent directories, skills, subagents) is designed in
[`docs/reference/agent-files.md`](../../../docs/reference/agent-files.md). What exists: `#[tool]`, the agent directory
embedded at build time (`adam::include_agent!()`, below), and `AgentDef`, which binds it to
`LlmAgent`s ([`adam-assembly`](../../adam-assembly/README.md), also `adam::assembly`), `adam::AgentFolder`, which
reads one agent's folder when the process starts (`ADAM_AGENT_DIR`, no feature; see
[run-time folders](../../adam-assembly/docs/run-time-folders-no-feature.md#run-time-folders-no-feature)), and, with the feature
`dev`, `adam::LiveAssembly`, which reloads the directory while the process runs (the rules for runs in flight
are in the [dev reload](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#dev-reload-feature-dev) section).

## `#[tool]`

An `async fn` becomes a tool. The function stays as it is (call it directly in a unit test), and a
unit struct named after it (`get_weather` becomes `GetWeather`) implements `Tool`.
