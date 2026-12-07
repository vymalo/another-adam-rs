# Glossary

Each term of adam-rs in one line, with the ADR that decides it. The ideas behind the terms are in
[Concepts](../explanation/concepts.md). For agents, where the code defines each term:
[Concepts: the evidence](../../.agents/docs/explanation/concepts.md).

| Term | In one line | ADR |
|---|---|---|
| Run | One execution of an agent; `RunRecord` in `crates/adam-core/src/store/mod.rs` | [0055](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0055-a-runs-state-is-a-head-and-an-append-only-transcript.md) |
| Step | One journaled side effect, `Ctx::step` in `crates/adam-runtime/src/ctx.rs` | [0061](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0061-a-step-names-its-retry-policy.md) |
| Journal | The recorded outcome of each step, `JournalEntry` in `crates/adam-core/src/store/mod.rs`; its `signature` is the runtime's `adam-step/v1` signature of the entry ([0068](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md)) | [0076](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0076-a-run-records-the-journal-epoch-it-started-on.md) |
| Lease | A worker's time-limited claim on a due run, `Store::claim_due` in `crates/adam-core/src/store/mod.rs` | none of its own; [architecture](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#the-worker-claim-step-journal-commit) |
| Store | The durable-state port, `Store` in `crates/adam-core/src/store/mod.rs` | [0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md) |
| Notifier | The hint port between processes, `crates/adam-runtime/src/notify.rs` | none of its own; [architecture](06-runtime-view.md#across-processes-signals-and-events) |
| Role | Which components a process runs, `crates/adam-host/src/role.rs` | [0001](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0001-library-first-host-roles.md) |
| Placement | Where the files of a run live, and whether it stays on one worker, `crates/adam-host/src/placement.rs` | [0002](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0002-workspace-placement.md) |
| Agent folder | An agent as files, `AgentDef` in `crates/adam-assembly/src/def.rs` | [0004](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0004-agent-folders-at-run-time.md) |
| `#[tool]` | The attribute that makes a function a tool, `crates/adam-macros/src/lib.rs` | none of its own; [agent files](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#the-tool-contract) |
| Skill | A `SKILL.md` loaded on demand, `crates/adam-assembly/src/skills.rs` | [0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md) |
| Subagent | An agent the parent starts with `subagent_start`, as a session (`crates/adam-llm-agent/src/sessions.rs`) | [0045](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0045-a-subagent-can-run-in-the-background-as-a-session.md) |
| TaskBackend | What the A2A server calls, `crates/adam-a2a/src/backend.rs` | [0006](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0006-a2ui-and-the-vymalo-extensions-in-adam-rs.md) |
| Extension | An optional card feature by URI, `crates/adam-a2a/src/extensions.rs` | [0006](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0006-a2ui-and-the-vymalo-extensions-in-adam-rs.md) |
