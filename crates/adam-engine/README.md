# adam-engine

adam-rs embedded in an application (ADR 0047): the runtime on the host's tokio runtime, with a store and a
model client the host gives, and no server, no protocol and nothing on the network of its own.

| Page | Covers |
|---|---|
| [Approvals](docs/approvals.md) | a hook asks the person before a tool call |
| [Questions](docs/questions.md) | `questions/v1`, answered as values |
| [Parts, tier, mode, effort](docs/parts-and-tier.md) | data and files in a message, access tier, mode, reasoning level |
| [MCP and features](docs/mcp-and-features.md) | `mcp`, `remote`, `uploads/v1` |

## Built from

The engine re-exports its dependencies, each with server parts off:
[`adam-a2a-runtime`](../adam-a2a-runtime/README.md) and [`adam-a2a`](../adam-a2a/README.md) (no `push`, no
`server`: data only), [`adam-ui`](../adam-ui/README.md) (no `thread-tools`),
[`adam-assembly`](../adam-assembly/README.md) (no `remote`, no `mcp` unless the engine's feature is on), and
the runtime, agent, core, model, budget, device-state, code-tools, schedule and macro crates.

## The example

`examples/chat` is a terminal chat, the smallest embedding
([guide](../../docs/how-to/embed-in-an-app.md)):

```sh
MODEL_BASE_URL=https://gateway.example.com/v1 MODEL_API_KEY=... MODEL=my-model cargo run -p adam-engine --example chat
```

A plain line is a `send`; `/steer`, `/answer`, `/approve`, `/deny`, `/cancel` are commands. `--dir <path>` adds file and command tools. Its model client is a dev-dependency, so the
engine's tree holds no HTTP client or TLS. An application ships its agent with `include_agent!`.

## Windows (ADR 0114)

The engine builds for Windows and its tests run there (`cargo xtask check windows-check`, `cargo xtask ci windows-test`).
The local agent's file tools and commands (`run_command`, `run`) work: a command runs in a Job Object, and a timeout or
a cancel ends its whole tree ([`adam-code-tools`](../adam-code-tools/README.md)). `adam-store-sqlite` builds on Windows too (slice 10). The engine's test that
resumes from a killed process runs on Windows too (slice 12).
