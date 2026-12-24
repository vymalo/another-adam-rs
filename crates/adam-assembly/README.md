# adam-assembly

Bind an agent manifest to [`LlmAgent`](../adam-llm-agent/README.md)s. An agent written as files
([`agent-files.md`](../../docs/reference/agent-files.md)) is read into a manifest by
[`adam-agent-fs`](../adam-agent-fs/README.md). This crate binds its tools, `{{placeholders}}`, model and
state. Every mistake is found **at process start**, naming the agent and file, never mid-run.

Features: `remote` (default: `a2a:` subagents; off, `bind` returns `RemoteNotEnabled`), `sessions` (sessions
of local subagents, what `adam-engine` turns on), `a2a` (both, with `adam-a2a` defaults), `mcp`
([`adam-mcp`](../adam-mcp/README.md) tools) and `dev` (reload with `notify`). No `unsafe`.

## Use

```rust
adam::include_agent!(); // AGENT, a `&'static EmbeddedAgent`

let assembly = AgentDef::from_manifest(AGENT)?   // AGENT is already a reference
    .var("repo", "acme/widgets")                 // a `{{repo}}` placeholder
    .bind(tools![PrepareWorkspace, RunChecks])?  // names checked, prompts rendered
    .state(Arc::new(env))                        // read with State<T>
    .model(model, "coder-large")?;               // client, default alias
let runtime = assembly.register(Runtime::builder(store)).build();
```

![The four stages: AgentDef, BoundDef, BoundDef with state and model profiles, Assembly. Each can refuse.](docs/stages.svg)

Each stage is a type, so none can be skipped; `model` builds the agents and finds a missing state.

A folder's `subagents/compaction.md` is bound as the agent's summary prompt, with the agent's vars
(`AgentInfo::compaction_prompt`, `tests/compaction.rs`).

More: [run-time folders](docs/run-time-folders.md), [attached tools](docs/attached-tools.md),
[urgency and groups](docs/tools-and-groups.md), [tier and subagents](docs/tier-subagents-errors.md),
[errors](docs/errors.md).
