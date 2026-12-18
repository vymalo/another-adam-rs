# Where it sits

An **adapter** for an external agent protocol; nothing in the core depends on
it, and **no crate depends on it now**: the coder stopped using OpenCode
(ADR 0038), and the owner keeps ACP for later. It is a
workspace member, so it is still built and tested (`tests/fake_agent.rs` against the scripted agent; `tests/live_opencode.rs` is
opt-in and the nightly job `live-opencode` runs it). It was used to have OpenCode change
code inside a worktree prepared by
[`adam-workspace`](../../adam-workspace/README.md). The client also *serves* the
agent's requests: file reads and writes under a policy root, and permission
prompts.

## API at a glance
