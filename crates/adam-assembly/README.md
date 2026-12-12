# adam-assembly

Bind an agent manifest to [`LlmAgent`](../adam-llm-agent/README.md)s. An agent written as files
(`agent/instructions.md`, subagents, skills, `mcp.json`; see [`docs/reference/agent-files.md`](../../docs/reference/agent-files.md))
is read into a manifest by [`adam-agent-fs`](../adam-agent-fs/README.md). This crate gives the
manifest its meaning at run time: the tools it names, the `{{placeholders}}` of its prompt, the model
it talks to and the state its tools need. Every mistake in that is found **when the process starts**,
with the agent and the file in the message, and never in the middle of a run.

## Where it sits

Slices S6, S7, S9, S9b, S10 and S11 of the authoring layer, the meeting point of the "macro" track (`#[tool]`, `ToolSet`)
and the "files" track (`adam-agent-fs`).

```text
adam-agent-fs  (files -> manifest) ─┐
adam-llm-agent (ToolSet, LlmAgent) ─┼─> adam-assembly ─> adam (facade)
adam-model, adam-runtime ───────────┘        ▲
adam-a2a, adam-a2a-runtime (feature a2a) ───┤
adam-mcp  (feature mcp) ─────────────────────┘
```

It depends on `adam-agent-fs`, `adam-llm-agent`, `adam-model`, `adam-runtime`, `adam-error`,
`adam-core`, `async-trait`, `jiff`, `serde`, `serde_json`, `thiserror`, `tokio` (a lock and a timeout), `secrecy` (the tokens)
and `tracing`, on the A2A client for remote subagents (`a2a-client-lf`, `a2a-lf`, `reqwest`, `url`) behind the feature
`remote`, **on by default** (see [Without remote subagents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#without-remote-subagents-feature-remote)), on `adam-a2a` and
`adam-a2a-runtime` (its `ChildSessions` type, both without their defaults) behind the feature `sessions` (the
sessions of local subagents alone: no A2A server or client, what `adam-engine` turns on), and with their defaults behind
the feature `a2a` (which turns `remote` and `sessions` on), on [`adam-mcp`](../adam-mcp/README.md) behind the feature `mcp` (the MCP client; see
[MCP tools](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#mcp-tools-feature-mcp)), and, behind the feature `dev` only, on [`notify`](https://crates.io/crates/notify) (see
[Dev reload](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#dev-reload-feature-dev)). It has no `unsafe`. Its I/O is the skill tools (the bytes are read once at startup, or come
from the binary) and the remote subagents' tool: the environment variable of `auth: bearer:VAR` at `bind`, and
the network (agent card, `SendMessage`, `GetTask`) only when a call needs it.

## Use

```rust
use adam::prelude::*; // AgentDef and friends are in the facade prelude

adam::include_agent!(); // AGENT: the agent build.rs embedded (a `&'static EmbeddedAgent`)

let assembly = AgentDef::from_manifest(AGENT)?    // or an `AgentManifest` a `Dir` loaded
    .var("repo", "acme/widgets")                   // a value for a `{{repo}}` placeholder
    .bind(tools![PrepareWorkspace, RunChecks])?    // tools: names checked, prompts rendered
    .state(Arc::new(env))                          // what the tools read with State<T>
    .model(model, "coder-large")?;                 // one client, and the default gateway alias

let runtime = assembly.register(Runtime::builder(store)).build(); // root and subagents
let card = assembly.card(public_url, env!("CARGO_PKG_VERSION"))?;   // feature a2a
```

The embedded agent and the directory read at run time are the same `AgentManifest`, so they take the
same code path here and bind to equal agents (`Assembly::info()` compares equal). The facade calls the
first `AgentDef::from_manifest(AGENT)`; note that `AGENT` is already a reference, so no `&`.

## The stages

Each step is a type, so a step cannot be skipped: the state comes before the model because the model
step is the one that builds the agents and finds a missing state.

```mermaid
sequenceDiagram
  participant M as main.rs
  participant D as AgentDef
  participant B as BoundDef
  participant A as Assembly
  participant R as Runtime
  M->>D: from_manifest(AGENT)
  M->>D: var(name, value)
  M->>D: bind(tools)
  D->>D: resolve tools, render prompts, check vars
  D-->>M: Err(UnknownTool, UnknownVar, UnusedVar, ...) or BoundDef
  M->>B: state(env)
  M->>B: model_profiles(profiles)
  M->>B: model(client, alias)
  B->>B: resolve aliases, efforts and caps, LlmAgent try_build for each agent
  B-->>M: Err(ModelAlias, ReasoningEffort, OutputCap, Build) or Assembly
  M->>A: register(Runtime builder)
  A->>R: one agent per definition, root first
```

```mermaid
stateDiagram-v2
  [*] --> Defined: from_manifest
  Defined --> Defined: var, agent_var
  Defined --> Bound: bind, tools and vars are consistent
  Defined --> Refused: bind, a mistake in the files or the tools
  Bound --> Bound: state, model_aliases, model_profiles
  Bound --> Assembled: model, every agent built
  Bound --> Refused: model, a bad alias, effort or a missing state
  Assembled --> [*]: registered on a Runtime
  Refused --> [*]: the process does not start
```

## Run-time folders (no feature)

An agent does not have to be embedded. `AgentFolder::load(path)` reads one agent's folder when the process
starts, with the same loader `build.rs` uses (lenient: a warning is returned, an error is an `Err`), so a
deployment can change the instructions, the card, the skills or the `mcp.json` of an agent by changing
a mounted folder, without a build. It is read once, and a change on disk is picked up by the next start.

```rust
use adam::{AgentFolder, agent_dir_from_env};

// ADAM_AGENT_DIR=/etc/adam/agent; unset or blank: the copy embedded at build time.
let def = match agent_dir_from_env() {
    Some(path) => {
        let folder = AgentFolder::load(path)?;             // exit 78 on `Err`: the files are wrong
        for warning in &folder.warnings { tracing::warn!("{warning}"); }
        tracing::info!(root = %folder.root.display(), digest = %folder.digest, "agent files");
        folder.def
    }
    None => AgentDef::from_manifest(AGENT)?,
};
let assembly = def.var("max_check_cycles", 3).bind(tools)?.model(model, "alias")?;
```

```mermaid
sequenceDiagram
  participant P as process (main)
  participant F as AgentFolder::load
  participant D as Dir (adam-agent-fs)
  P->>P: agent_dir_from_env()
  alt ADAM_AGENT_DIR is set
    P->>F: load(path)
    F->>D: Dir::new(project_root(path)).load()
    D-->>F: Report: package and diagnostics
    F->>F: into_package(Lenient): an error is Error::Manifest
    F->>F: exactly one agent, else Error::NotOneAgent
    F->>D: digest(manifest), resources_from(dir)
    F-->>P: AgentFolder { root, def, warnings, digest }
  else unset or blank
    P->>P: AgentDef::from_manifest(AGENT)
  end
  P->>P: def.var(..).bind(tools).model(..): what the files and the code disagree on fails here
```

```mermaid
stateDiagram-v2
  [*] --> Unset
  Unset --> Embedded: ADAM_AGENT_DIR unset or blank
  Unset --> Reading: ADAM_AGENT_DIR names a path
  Reading --> Folder: one agent, no error
  Reading --> Refused: not found, an error in the files, or not exactly one agent
  Embedded --> [*]: the process binds and serves it
  Folder --> [*]: the process binds and serves it
  Refused --> [*]: the process does not start
```

A path may name the directory that holds `agent/` (or `agents/`), or that directory itself. `agents/` is
accepted when it holds exactly one agent: a process serves one. `digest` is the digest of the manifest and
the bytes of the files its skills bundle, so the same files read from a folder and embedded by `build.rs`
have the same digest (a test compares them on the fixture); a startup log line with it says which files a
process runs. `AgentDef::from_dir(path)` is the one-shot `from_source(&Dir::new(root), Strictness::Lenient)`
for a path that may hold several agents, with `ADAM_AGENT_DIR` replacing the path.

## Urgency (ADR 0098, slice D10)

`BoundDef::urgency_policy(UrgencyPolicy)` gives every agent the deployment's `MODEL_URGENCY_*` (ceiling, fallback, retention);
without it the policy that asks nothing. The `urgency:` key of an agent's file (`interactive`, `deferred` or `bulk`, any case;
a subagent without one takes its parent's) becomes `AgentInfo::urgency` and `LlmAgentBuilder::folder_urgency`, which applies
to a run nobody waits on (a firing of a schedule) and **never to a person's turn**. A word that is not one is refused by the
loader and, for a definition made in code, by `model` with `Error::InvalidUrgency`. `AgentInfo` gains the public field
`urgency`. Tests: `tests/urgency.rs`.

## The conversation's attached tools (ADR 0066, slice S2)

`BoundDef::attached_tools(source)` gives every agent the tools of the servers attached to the conversation (the thread
tools, `adam_ui::Ui::source()`), in the same place among the sources as `tool_source` would. What the agent sees follows its
`tools_loading`:

| `tools_loading` | First request | The rest |
|---|---|---|
| `eager` | every tool the source lists, as `tool_source` gives them | nothing to load |
| `lazy` (the default), `searchable` | the tools the source marks eager (`Listing::eager`; the thread tools mark the contract's own tools and every tool the endpoint lists with `loading: eager`) and, when the source lists anything else, the loader `load__group__mine` | behind `load__group__mine` |

## Groups the host defines

`AgentDef::tool_group(name, note, members)` makes a group of the host's own tools, as the built-in `screen`, `plan` and `web`
groups are: the root of a `searchable` agent has the loader `load__group__<name>` and `find_tools` finds the group by its note; a load
adds the members to the end of the next request. Only members the agent has count, and a group with none is not made. A member the
instructions name still waits for its load (the host chose the group). A name another group has is `Error::GroupName`, a tool in two
groups is `Error::GroupOverlap`, both at `bind`. A `lazy` or `eager` agent offers the members in every request. Tests:
`tests/host_groups.rs`.

`AttachedGroup` is the wrapper (public, with `ATTACHED_GROUP`, `ATTACHED_LOADER`, `ATTACHED_PAGE` and `ATTACHED_MAX_PAGE`). Its
loader is **searchable**: `{query?, offset?, limit?, list_only?}` finds the tools whose name and description hold the most words
of `query` (none: every tool, by name), pages them (10 by default, at most 25), and either lists the page (`list_only: true`) or
loads it. A load records the tools' **names** in the run's loaded set, never the query, and they are offered from the next call;
its schema and description are constant bytes, so the tools array does not move with what a thread attached. A call to a tool
the run did not load is refused with what to do. A tool the run loaded is kept loaded on a turn its source cannot list it (an
expired grant): it is not offered that turn, and it is not journaled as removed. An agent's own tool of the same name is never
a member. A lean agent that already has a tool named `load__group__mine` (an `mcp.json` server called `mine` with a `when`) is
refused at `model` with `Error::ReservedLoaderName`. Tests: `src/attached.rs` and `tests/attached.rs`.

## Access tier (`access-tier/v1`, feature `sessions`)

`adam_assembly::AccessTierSource::new(max)` is the tier a folder agent keeps to (ADR 0036; the coder has its own, `adam_coder::TierSource`).
Add it once with `tool_source` and every agent of the assembly, subagents included, works under the tier its message names (the
context key `vymalo.accessTier`, put there by the A2A backend or by `adam-engine`'s `Say::with_tier`), never above `max`; a message
that names none works under `auto`. It offers no tool: a call to a tool above the tier is refused with the reason as the tool's
result and never runs (the tool stays in the request's array, ADR 0097). What a tool needs is `tier::needs`: the file tools that
write need `edits`, the tools that look, read or ask need `plan`, a server's tool (`<server>__<tool>`) is `plan` when its name starts
with a reading word and `auto` otherwise, and **any tool it does not know needs `auto`** (an unknown tool is never offered to a person
who asked only for a plan). No tool needs `bypass`. A new public module `tier` and type `AccessTierSource`, nothing changed for an
implementer. Tests: `tier::tests`, and `adam-engine`'s `tests/access_tier.rs` end to end.

## The `general` subagent (ADR 0115)

A root whose manifest declares no subagent is bound with one, `general`: [`GENERAL_SUBAGENT`], a copy of the root with a
context of its own. `session_targets` (one function, so the session tools, `session_bounds`, `session_defaults`,
`child_sessions`, `session_starters` and the card agree) names it, and the walk makes its node from the root's: the same
tools (an MCP server is the root's connection, not a new one), prompt, skills, model, limits and plugins; no session tool, so a
copy has no copy, and no self-improvement memory. The manifest and its digest are untouched. A root that declares a subagent
has exactly those, and a subagent that declares none has none. A tool named like a session tool refuses the bind
([`Error::SubagentToolClash`]) in either case. Rounds of the copy work on the model the person picked for the parent's message
(`SessionTools::as_copies`).

## The window and the answer

The output cap of a model with a known window is what the window leaves after a margin and the agent's history: the margin is `min(20,000, window / 4)` (`adam_llm_agent::window_margin`, the one compaction's budget uses too) and the history at most half the window, so a window of 4,096 tokens or more leaves an answer of at least a quarter of itself (a 32,768-token window leaves 8,192). A window that leaves under 1,024 tokens (below 4,093) is refused at `model`, naming the numbers (`Error::WindowTooSmall`), never served as answers of one token. A model a message may pick or a fallback is judged the same: a pick that leaves no answer is not offered.

## Errors

`Error` is a closed enum (`InvalidUrgency`, `UnknownRetryTool` and `InvalidRetry` are the newest variants; `RemoteNotEnabled` is one in every build: see
[Without remote subagents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#without-remote-subagents-feature-remote)); every variant about the files carries an `Origin { agent, file }`, printed as
``agent `coder/reviewer` (agent/subagents/reviewer.md)``. All are `ErrorClass::Invalid` (the same input
never succeeds) except `Manifest`, which keeps its source's class (a folder that is not there is `NotFound`), and `Mcp`, which keeps the class of the MCP
client's error in its `class` field (a server that is down is transient). `Mcp` is a variant of every build, with
or without the feature `mcp`, and its `source` is an opaque `Box<dyn Error + Send + Sync>` (with the feature, an
`adam_mcp::Error`: `source.downcast_ref::<adam_mcp::Error>()`), so that the feature adds nothing to the enum. `bind` and `model` return the first
problem found, in the order of the tables above.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#api-at-a-glance)
- [What binding checks](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#what-binding-checks)
- [Skills](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#skills)
- [Dev reload (feature `dev`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#dev-reload-feature-dev)
- [Subagents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#subagents)
- [Remote subagents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#remote-subagents)
- [MCP tools (feature `mcp`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#mcp-tools-feature-mcp)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#tests)
