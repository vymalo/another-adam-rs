# Glossary

Each term of adam-rs in one line, with the ADR that decides it. The ideas are in [Concepts](../explanation/concepts.md). Where the code defines each term: [the evidence](../../.agents/docs/explanation/concepts.md). Agents and A2A: [the second page](glossary/agents-and-a2a.md).

| Term | In one line | ADR |
|---|---|---|
| Step | One journaled side effect, `Ctx::step` in `crates/adam-runtime/src/ctx.rs` | 0061 |
| Journal | The recorded outcome of each step, `JournalEntry` in `crates/adam-core/src/store/mod.rs`; its `signature` is the runtime's `adam-step/v1` signature of the entry (0068) | 0076 |
| Lease | A worker's time-limited claim on a due run, `Store::claim_due` in `crates/adam-core/src/store/mod.rs` | none of its own; [architecture](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#the-worker-claim-step-journal-commit) |
| Store | The durable-state port, `Store` in `crates/adam-core/src/store/mod.rs` | 0053 |
| Notifier | The hint port between processes, `crates/adam-runtime/src/notify.rs` | none of its own; [architecture](runtime/06-signals-and-events.md) |
| Role | Which components a process runs, `crates/adam-host/src/role.rs` | 0001 |
| Placement | Where the files of a run live, and whether it stays on one worker, `crates/adam-host/src/placement.rs` | 0002 |
| Agent folder | An agent as files, `AgentDef` in `crates/adam-assembly/src/def.rs` | 0004 |
