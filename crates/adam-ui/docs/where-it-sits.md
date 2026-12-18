# Where it sits

The orchestration layer's chat (`vymalo/another-agentic-system`) tells an agent, in the A2A messages it sends,
**which components its screen can draw** (the UI catalog, [`ui-catalog-v2`][uicat]) and gives it **one MCP
endpoint for the conversation** (the thread tools, [`thread-tools-v1`][tt]). Both are optional A2A extensions an
agent announces on its card. This crate sits above [`adam-llm-agent`](../../adam-llm-agent/README.md) (tools, the
inbound context, tool sources), [`adam-a2a-runtime`](../../adam-a2a-runtime/README.md) (`vymalo_inbound` puts the
extensions of a message in the run's context) and [`adam-mcp`](../../adam-mcp/README.md) (`Endpoint`, one request per
connection), and it is used by [`adam-coder`](../../../crates/adam-coder/README.md) and
[`adam-agent`](../../../bin/adam-agent/README.md). The decision is
ADR 0006.

[uicat]: https://github.com/vymalo/another-agentic-system/blob/main/docs/api/ui-catalog-v2.md
[tt]: https://github.com/vymalo/another-agentic-system/blob/main/docs/api/thread-tools-v1.md
[mt]: https://github.com/vymalo/another-agentic-system/blob/main/docs/api/mentions-v1.md
