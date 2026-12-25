# adam-ui

The screen's UI catalog as model tools for an adam-rs agent: ask questions the person answers a step at a time, show
cards and diagrams, read which components exist, and call the tools of the conversation.

The orchestration layer's chat tells an agent which components its screen can draw ([`ui-catalog-v2`][uicat]) and
gives it one MCP endpoint for the conversation ([`thread-tools-v1`][tt]). Both are optional A2A extensions on the
card (ADR 0006). The crate sits above [`adam-llm-agent`](../adam-llm-agent/README.md),
[`adam-a2a-runtime`](../adam-a2a-runtime/README.md) and [`adam-mcp`](../adam-mcp/README.md), and
[`adam-coder`](../adam-coder/README.md) and [`adam-agent`](../../bin/adam-agent/README.md) use it.

[uicat]: https://github.com/vymalo/another-agentic-system/blob/main/docs/api/ui-catalog-v2.md
[tt]: https://github.com/vymalo/another-agentic-system/blob/main/docs/api/thread-tools-v1.md

## Pages

[Wiring](docs/wiring.md) · [Tools](docs/tools.md) · [`Ui::source`](docs/source.md) · [`questions`](docs/questions.md) ·
[Drawing early](docs/drawing-early.md) · [Answers](docs/answers.md) · [Uploads](docs/uploads.md) · [Catalogs and the card](docs/catalog.md)
