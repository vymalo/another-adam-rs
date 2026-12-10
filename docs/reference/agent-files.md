# Agent files and `#[tool]`

The reference for agents authored as Markdown folders plus `#[tool]` functions: layout, formats, what is
validated, and how each piece behaves at run time. The task-oriented version is
[Write an agent](../how-to/write-an-agent.md). The owner's decisions D1 to D6 behind the format (accepted 2026-09-29) are on
[the agent page](../../.agents/docs/reference/agent-files.md).
Facts about third parties are marked *verified* (date and source) or *unverified*.

The goal, in the owner's words: agents, skills and more configured through plain Markdown files, and tools
configured in code, very easily, through macros. Where a standard exists, adam-rs follows the standard.

## On this page

* [The idea in six lines](#the-idea-in-six-lines)
* [Layout](#layout)
* [File formats](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#file-formats)
* [Parsing and validation](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#parsing-and-validation)
* [Build time: `build.rs` and `include_agent!`](#build-time-buildrs-and-include_agent)
* [The `#[tool]` contract](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#the-tool-contract)
* [Binding: manifest to agents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#binding-manifest-to-agents)
* [Skills at run time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#skills-at-run-time)
* [Subagents at run time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#subagents-at-run-time)
* [MCP tools at run time (feature `mcp`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#mcp-tools-at-run-time-feature-mcp)
* [Dev reload (feature `dev`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#dev-reload-feature-dev)
* [Run-time folders](#run-time-folders)
* [Mapping: eve to adam-rs to standard](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#mapping-eve-to-adam-rs-to-standard)
* [Why this format](#why-this-format)
* [Open questions](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#open-questions)

## The idea in six lines

1. **Markdown for what the model reads, Rust for what runs.** `agent/` holds Markdown and JSON only:
   instructions, skills, subagents, `mcp.json`. Tools are Rust functions annotated `#[tool]`, in
   `src/`, so `cargo fmt`, clippy and rust-analyzer work on them.
2. **The layout is [eve](https://eve.dev)'s.** `agent/instructions.md`, `agent/subagents/`,
   `agent/skills/`, and `agents/<name>/` for several agents in one package.
3. **The file format of an agent, and of a subagent, is the Claude Code / GitHub Copilot custom-agent
   format:** Markdown with YAML frontmatter (`name`, `description`, `tools`, `model`, ...), body = system
   prompt. A file copied from `.claude/agents/x.md` or `.github/agents/x.agent.md` parses unchanged.
4. **Skills are the [Agent Skills](https://agentskills.io/specification) format, unchanged.**
5. **`build.rs` compiles the directory into a static manifest;** the same directory can be read at run
   time instead (`ADAM_AGENT_DIR`, once, at startup, with no feature) and a `dev` feature watches it and
   reloads. One parser and one validator serve all three.
6. **Skills and subagents add no durability mechanism.** They run inside the existing journaled
   `tool:CALL_ID` step; a subagent is a durable child run.

## Layout

```text
my-agent/                       # a normal Cargo package
├── Cargo.toml                  # adam = { features = ["macros"] }; [build-dependencies] adam-agent-fs
├── build.rs                    # adam_agent_fs::build("agent").emit()?;
├── agent/
│   ├── instructions.md         # optional YAML frontmatter + the system prompt
│   ├── instructions/           # optional: more .md files, appended in filename order
│   ├── skills/
│   │   ├── release-notes/SKILL.md      # Agent Skills spec (+ scripts/ references/ assets/)
│   │   └── triage.md                    # flat skill (eve convenience), name = file stem
│   ├── subagents/
│   │   ├── reviewer.md                  # or reviewer.agent.md: a Claude Code / Copilot agent file
│   │   ├── researcher/instructions.md   # directory form: own skills/, mcp.json, subagents/
│   │   └── billing.md                   # `a2a: <agent-card URL>` makes it a remote subagent
│   ├── commands/review.md      # a prompt template a message invokes by name (`/review ...`)
│   ├── modes/build.md          # a mode a person picks per message (`agent-mode/v1`, ADR 0039)
│   ├── modes/plan.md           # its own prompt and `tools:`; the tier still caps it
│   ├── mcp.json                # {"mcpServers": {...}}; secrets only as ${VAR}
│   └── schedules/daily.md      # frontmatter `cron:`, `at:` or `after:`; body = prompt (ADR 0060)
└── src/
    ├── main.rs                 # adam::include_agent!(); compose store + model + tools + serve
    └── tools/weather.rs        # #[tool] async fn get_weather(...)
```

Several agents in one package: `agents/<name>/...` with the same slots and no nested `agent/`. Having
both `agent/` and `agents/` is a **build error** (eve silently prefers `agent/`).

### Discovery rules

* `agent/` exists: one agent, named by frontmatter `name`, else `CARGO_PKG_NAME`.
* Else `agents/<name>/` for each direct child that holds `instructions.md`, named by its directory (it
  must match `name` when one is given).
* Neither: a build error, unless `build()` was given `.optional()`.
* Ignored: dotfiles, `*.test.md`, `__tests__/`, and a directory under `skills/` without `SKILL.md`.
* Names come from paths: `skills/<name>/SKILL.md` or `skills/<name>.md` is skill `<name>`;
  `subagents/<name>.md`, `subagents/<name>.agent.md` or `subagents/<name>/instructions.md` is subagent
  `<name>`; `schedules/a/b.md` is schedule `a/b`; `commands/<name>.md` is command `<name>`; `modes/<name>.md`
  is mode `<name>`. For a subagent file, the name is the file name minus
  `.md` or `.agent.md` (as Copilot does), unless the frontmatter sets `name`.
* Subagents nest through `subagents/<name>/subagents/...`. Cycles are impossible by construction.

### The `general` subagent

An agent whose folder declares no subagent still has one: `general`, a copy of itself with a context of its own. The
assembly makes it when the agent binds. There is no file for it, so the folder, its digest and a run that was parked
before it existed are as they were. An agent that declares a subagent has exactly the ones it declares, and no
`general`; one it declares under that name is the declared one. Only the root has a copy: a subagent that declares
none has none, and the copy has none.

| | In `general` |
|---|---|
| Same as the agent | instructions, model and effort, skills, limits, tools (an MCP server's too, over the agent's own connection), plugins, the host's hooks, and the access tier, the person's identity and the mode of the message |
| The model | the one the person picked for the message, else the agent's own |
| Not the agent's | the six session tools (a copy never starts a copy), the self-improvement memory, and what only the addressed agent is given for a message: the thread-tools grant, so no `turn_output`, no `ask_agent` and none of the servers a person attached |
| A call that waits for the person's yes, or `questions` | refused at once, in any mode: nothing shows a helper's question to the person yet, so it would hold the parent for ever. The model reads "a helper can't ask the person" and leaves the step to the main agent |

The six session tools and their guide sit behind one loader, `load__group__helpers` ("start a helper, a copy of yourself, to look into something on the side"), so the first request grows by about 450 bytes and the model still knows it can. A folder that declares a helper, or sets `tools_loading: eager`, has them in every request.

A tool of the folder that has the name of a session tool (`subagent_start`...) stops the load, as in a folder that declares
a subagent.

## Build time: `build.rs` and `include_agent!`

`adam_agent_fs::build("agent").emit()` in `build.rs` and `adam::include_agent!()` in the crate are the
default way to ship an agent: the directory is parsed, validated and embedded at build time, so a mistake
stops the build before rustc runs and nothing is parsed at startup. The same `Dir` source reads the same
files at run time; both give a `Package`, and tests assert the embedded one equals the directory's.

```mermaid
sequenceDiagram
  participant C as cargo
  participant B as build.rs
  participant D as Dir source
  participant O as OUT_DIR
  participant R as rustc
  C->>B: run (first build, or a watched path changed)
  B->>D: load agent or agents
  D-->>B: Report with the package and every diagnostic
  B-->>C: cargo::rerun-if-changed for the directory and each file
  B-->>C: cargo::warning and cargo::error with path and line
  alt an error, or a warning under strict
    B-->>C: Err, the build stops before rustc
  else valid
    B->>O: adam_agent.rs and adam_manifest.json, only when changed
    C->>R: compile the crate
    R->>O: include_agent! includes adam_agent.rs
    R->>R: include_bytes! and include_str! read the files
  end
```

```mermaid
stateDiagram-v2
  [*] --> Watching: first build
  Watching --> Loading: a watched path changed, or build.rs changed
  Loading --> Refused: an error, or a warning under strict
  Loading --> Generated: the package is valid
  Refused --> Loading: the file is fixed (its path is still watched)
  Generated --> Watching: adam_agent.rs written only if its bytes changed
```

* **Diagnostics are build errors**: `cargo::error=path:line: message` (or `cargo::warning=`); a warning fails
  the build under `.strict()`. Nothing is written for a refused directory, and the watch list is printed anyway
  so that fixing the file rebuilds.
* **Rerun tracking**: `cargo::rerun-if-changed` for the directory and every file in it. `OUT_DIR/adam_agent.rs`
  is rewritten only when its bytes change. *Verified 2026-09-29* with cargo 1.94.1.
* **The generated file** defines `AGENTS`, `AGENT` (the single agent of an `agent/` package) and `PACKAGE`:
  `'static` data. `mcp.json` is `include_str!` and stays unexpanded, so no secret passes through the build;
  skill resources are `include_bytes!` (at most 1 MiB per skill). Every agent carries a SHA-256 `digest`, the
  same for a directory (`Dir::digest`) and its embedded copy (`EmbeddedAgent::verify`).
* **Versions must match**: the crate that runs `build()` and the one that runs the binary must use the same
  `adam-agent-fs`.

Details: [`adam-agent-fs` README](../../crates/adam-agent-fs/README.md#embedding-at-build-time).

## Run-time folders

A deployment can change what an agent says and offers (instructions, card, skills, subagents, `mcp.json`)
without a build: the binary reads a folder when it starts ([ADR 0004](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0004-agent-folders-at-run-time.md)).
`AgentFolder::load(path)` in `adam-assembly` is the mechanism (one agent; warnings returned, errors refused,
plus the digest), `agent_dir_from_env()` reads `ADAM_AGENT_DIR`, and a binary that embeds a copy falls back to
it when the variable is unset (`adam-coder`). The folder is read **once**: no watcher, so a release image stays
as it was and the next start applies an edit.

`adam-agent` ([ADR 0005](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0005-one-binary-serves-any-agent-folder.md)) serves *any* folder: a chat
assistant or a researcher on a web-search MCP server is a folder (`dev/agents/assistant/agent/`), not a crate,
and its only deployment step is mounting it.

## Why this format

The layout is eve's, the file format is the Claude Code and Copilot custom agent, and the owner's six decisions
behind it (with the alternatives rejected) are on [agent files, for agents](../../.agents/docs/reference/agent-files.md).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md):

- [File formats](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#file-formats)
- [Parsing and validation](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#parsing-and-validation)
- [The `#[tool]` contract](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#the-tool-contract)
- [Binding: manifest to agents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#binding-manifest-to-agents)
- [The self-improvement memory (`si_memory:`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#the-self-improvement-memory-si_memory)
- [Skills at run time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#skills-at-run-time)
- [Subagents at run time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#subagents-at-run-time)
- [MCP tools at run time (feature `mcp`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#mcp-tools-at-run-time-feature-mcp)
- [Dev reload (feature `dev`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#dev-reload-feature-dev)
- [Mapping: eve to adam-rs to standard](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#mapping-eve-to-adam-rs-to-standard)
- [Open questions](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#open-questions)
