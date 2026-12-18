# Embed adam: pitfalls

Part of [embed adam](../embed-adam.md).

* `Role` is a closed enum, so a new role at a later rev is a compile error in your `match`, on purpose. Use `runs_control_plane()` and `runs_workers()` to avoid it. `Placement` and `ClaimScope` are closed too.
* A required trait method added at a later rev breaks implementers; the `adam-upgrade` skill walks through a bump.
* A tool is a plain `async fn`: unit-test it by calling it. Tools must be **safe to repeat**.

A worked consumer: `vymalo/another-agentic-system`, crate `orchestrator/crates/agent-adam`, behind the off-by-default
feature `agent-local`.

For an AI assistant, use the `adam-embed` skill (`npx skills add vymalo/another-adam-rs --skill adam-embed`).
