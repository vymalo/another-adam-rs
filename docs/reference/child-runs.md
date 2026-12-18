# Child runs and remote tasks

A subagent is a run started by a tool of another run: `subagent_start`, the only one the assembly offers (ADR 0089, slice
C4). The design of the runtime half: local case, remote (A2A) case. The picture: [Architecture](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#child-runs).
Folder declaration: [Agent files](agent-files.md). Every interleaving has a test; which, and how tests hold a step or
move the clock: [for agents](../../.agents/docs/reference/child-runs.md).

Code: `crates/adam-runtime` (`start_child`, `child_status`, `child_look`, `resume_child`), `crates/adam-llm-agent`
(`pending_wait`, `AwaitRun`, `AwaitRemote`, `AwaitSession`), `crates/adam-assembly` (session tools, `RemoteRoundAgent`).

- [A local child: id, message, answer](child-runs/local-child.md)
- [The wait and who may be asked](child-runs/wait.md)
- [A park on the model](child-runs/park-on-the-model.md)
- [Resume, 401/403, the coder's commands](child-runs/park-resume.md)
- [Overlap and cancel](child-runs/overlap-and-cancel.md)

Not moved yet: failure interleavings, cancel cascades and time limits, sessions, a child that asks the person, remote sessions, remote tasks. They are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md).
