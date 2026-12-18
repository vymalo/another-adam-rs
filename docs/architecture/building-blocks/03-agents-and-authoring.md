# Agents and authoring

| Crate | What it is |
|---|---|
| `adam-agent-fs` | Parses an agent folder into an `AgentManifest`; each mistake is a diagnostic with file and line. |
| `adam-mcp` | The servers of an agent's `mcp.json` as tools. Behind feature `mcp` of its users. |
| `adam-ui` | The screen's tools: ask questions, show cards and diagrams, read the UI catalog, call the conversation's tools. |
| `adam-macros` | The `#[tool]` attribute macro. |
| `adam` | The facade for embedders: assembly, loop and folder parser in one dependency. |
| `adam-engine` | adam-rs in an app with no server and no network of its own (ADR 0047). It turns off `adam-a2a`'s `server`, `adam-a2a-runtime`'s `push` and `adam-ui`'s `thread-tools`, checked by `cargo xtask check embedded-deps`. Send, steer, answer, cancel and list are built; its event stream is not. |

How these fit: [Write an agent](../../how-to/write-an-agent.md).
