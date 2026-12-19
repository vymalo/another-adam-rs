# Embed: tiers, tools and hooks

Part of [what the host gives](what-the-host-gives.md).

| The host gives | As | Today |
|---|---|---|
| the highest access tier a message may name | `AccessTier` (`EngineBuilder::max_access_tier`; a message's own: `Say::with_tier`) | `auto`. An agent refuses a tool above its message's tier (the file tools that write need `edits`; your own tools count by name, an unknown name needs `auto`) |
| the mode of a message | `Say::with_mode(name)`: a `modes/<name>.md` of the agent's folder | the folder's default mode. The mode narrows the tools; the tier still caps. An undeclared name is `Invalid` (`mode_not_offered`) ([details](../../../crates/adam-engine/docs/parts-and-tier.md)) |
| its own tools | `ToolSet` (`EngineBuilder::tools`): an `FnTool`, or `#[tool]` functions with `adam = { default-features = false, features = ["macros"] }` | none: the catalog is the screen's tools (`questions`, `show`, `ui_catalog`, plan tools); the file's `tools:` selects from it. Read a returned file with `Engine::files` and `Engine::file` |
| hooks around the loop | `HookSet` or one `Plugin` (`EngineBuilder::hooks`, `plugin`); what a step shows of a call: `step_io` | none. The host's hooks run in every agent, before the files' own. A hook that asks parks the run ([approvals](approvals.md)) |
| a local agent over a directory | `EngineBuilder::local_agent(dir)` (ADR 0047 slice 7 part 2) | none: [see the local agent](../embed-a-local-agent.md) |
| the process's pools | `DynAdmission` (`EngineBuilder::admission`) | none: every call runs. With one ([`adam-admission-local`](../../../crates/adam-admission-local/README.md) or your own, ADR 0065) a model call takes a `Pool::ModelCalls` seat, waits 5 s, then parks the run at `retry_after`; a tool call takes a `Pool::ToolCalls` seat, waits a minute, then runs anyway with a warning |
