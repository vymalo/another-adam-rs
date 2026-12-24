# What is in the box

| Piece | What it is | Try it |
|---|---|---|
| **Assistant** | A chat-only agent: [`adam-agent`](../../bin/adam-agent/README.md) serving [`dev/agents/assistant`](../../dev/agents/assistant/agent/instructions.md) | `cargo xtask dev chat` |
| **Adam** | The `coder` profile of [`adam-agent`](../../crates/adam-coder/README.md). It takes a coding task to a checked pull request | `cargo xtask dev chat http://127.0.0.1:8080` |
| **Your agent** | `adam-agent` serves any agent folder with no build. The [Painter](../../dev/agents/painter/agent/instructions.md) has tools | [write an agent](../how-to/write-an-agent.md) |
| [`adam-egress`](../../bin/adam-egress/README.md) | An HTTPS-only forward proxy with an allow-list, for run sandboxes | its README |
| The library | [`crates/`](../architecture/05-building-block-view.md#the-crate-map): host agents in your Rust program | [embed adam](../how-to/embed-adam.md) |

Two images, one per class of binary (ADR 0102):

| Image | For | Contents |
|---|---|---|
| `ghcr.io/vymalo/another-adam-rs/agent` | A folder agent | `adam-agent` and `tini` on distroless: no shell, no git ([docker/agent](../../docker/agent/README.md)) |
| `ghcr.io/vymalo/another-adam-rs/coder` | The coder and its run pods | Every binary, on the workspace image (Rust, Flutter, Node, git) |
