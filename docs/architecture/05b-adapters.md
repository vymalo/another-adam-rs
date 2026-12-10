# The adapter blocks

Each adapter sits behind a port and has a crate of its own, so a binary links only what it uses. The ports are in [ports and implementations](08-crosscutting-concepts.md#ports-and-implementations). Every adapter passes the conformance suite of its port.

## Stores and signals

| Crate | What it is | Used by |
|---|---|---|
| [`adam-store-postgres`](../../crates/adam-store-postgres/README.md) | `Store` on PostgreSQL. Feature `memory` adds the L2 `Memory`; feature `pgmq` adds the queue write path. | `adam-service`, optional; `adam-coder`, `adam-agent` |
| [`adam-store-mongodb`](../../crates/adam-store-mongodb/README.md) | `Store` on MongoDB. Feature `memory` adds the L2 `Memory`. | `adam-service`, optional; `adam-coder`, `adam-agent` |
| [`adam-store-sqlite`](../../crates/adam-store-sqlite/README.md) | `Store` on one SQLite file, for a desktop, a client application or a test harness. | `adam-service`, optional |
| [`adam-postgres`](../../crates/adam-postgres/README.md) | `DATABASE_URL` parsing and TLS setup, shared so a URL means the same to the store and to the listener. It is not a `Store`. | `adam-store-postgres`, `adam-notify-postgres` |
| [`adam-notify-postgres`](../../crates/adam-notify-postgres/README.md) | `Notifier` and `EventSink` over `LISTEN`/`NOTIFY`: wake-ups, cancels and run events across processes. | `adam-service`, optional |

`adam-service` picks the store from the scheme of `DATABASE_URL`. SQLite uses the in-process `LocalNotifier`; MongoDB polls.

## Model wires

| Crate | What it is | Used by |
|---|---|---|
| [`adam-model-openai`](../../crates/adam-model-openai/README.md) | `OpenAiCompatible`: the chat-completions wire (`MODEL_WIRE=chat`). | `adam-service` |
| [`adam-model-responses`](../../crates/adam-model-responses/README.md) | `ResponsesClient`: the Responses wire, the default. | `adam-service` |
| [`adam-model-anthropic`](../../crates/adam-model-anthropic/README.md) | `AnthropicClient`: the Messages wire (`MODEL_WIRE=anthropic`). | `adam-service` |
| [`adam-model-http`](../../crates/adam-model-http/README.md) | The HTTP the three wires share. | the three wires |
| [`adam-model-oauth`](../../crates/adam-model-oauth/README.md) | `DeviceGrant`: a `ModelCredentials` that signs in with the OAuth 2.0 device grant and renews its token. | `adam-service` |

## The workspace and its environments

| Crate | What it is | Used by |
|---|---|---|
| [`adam-workspace`](../../crates/adam-workspace/README.md) | Git workspaces, the `CodeHost`, `GitCredentials`, `Environment` and `Confine` ports. The GitHub adapter moved to `adam-code-host-github`, so it compiles no HTTP client. | `adam-coder`, `adam-code-tools`, `adam-confine`, `adam-env-kubernetes`, `adam-code-host-github` |
| [`adam-code-host-github`](../../crates/adam-code-host-github/README.md) | `GitHub`, the `CodeHost` over the GitHub REST API, and `GitHubApp`, the `GitCredentials` of a GitHub App installation. | `adam-coder` |
| [`adam-code-tools`](../../crates/adam-code-tools/README.md) | The file and command tools as a library ([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md)). It is moving out of the coder in steps. | `adam-coder`, `adam-engine` |
| [`adam-git-sandbox`](../../crates/adam-git-sandbox/README.md) | The server `adam-git-sandbox` and the relay `adam-git`. The git commands that carry no credential run in a container that holds no secret, because git runs what a repository's configuration names. Off unless `GIT_SANDBOX_SOCKET` is set. See [the chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#the-git-sandbox). | `adam-workspace` |
| [`adam-lsp`](../../crates/adam-lsp/README.md) | The coder's language-server client: the table of servers, JSON-RPC, positions and the per-run server registry, over `adam-code-tools`. The three LSP tools stay in `adam-coder`. | `adam-coder` |
| [`adam-env-kubernetes`](../../crates/adam-env-kubernetes/README.md) | `KubeEnvironment`: run pods as the `Environment`. It also ships the `adam-kube-exec` binary. | `adam-coder` |
| [`adam-acp`](../../crates/adam-acp/README.md) | An Agent Client Protocol client that drives a coding agent over stdio, first of all `opencode acp`. No other crate of the workspace depends on it yet. | none |

## Agents and authoring

| Crate | What it is | Used by |
|---|---|---|
| [`adam-agent-fs`](../../crates/adam-agent-fs/README.md) | Parses and validates an agent folder into an `AgentManifest`, with every mistake as a diagnostic that names file and line. | `adam-assembly`, `adam-a2a-runtime`, `adam-schedule` |
| [`adam-mcp`](../../crates/adam-mcp/README.md) | The servers of an agent's `mcp.json` as tools. Optional behind the feature `mcp` of the crates that use it. | `adam-ui`, `adam-assembly`, `adam-service`, `adam-engine`, `adam` |
| [`adam-ui`](../../crates/adam-ui/README.md) | The screen's tools: ask questions, show cards and diagrams, read the UI catalog, call the conversation's tools. | `adam-coder`, `adam-agent`, `adam-engine` |
| [`adam-macros`](../../crates/adam-macros/README.md) | The `#[tool]` attribute macro. | `adam`, `adam-engine` |
| [`adam`](../../crates/adam/README.md) | The facade for embedders: assembly, loop and folder parser in one dependency. | `adam-agent`, `adam-coder` |
| [`adam-engine`](../../crates/adam-engine/README.md) | adam-rs in an application with no server and nothing on the network of its own ([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md)). It takes the runtime and the agent crates with `adam-a2a`'s `server`, `adam-a2a-runtime`'s `push` and `adam-ui`'s `thread-tools` off, checked by `tools/embedded-deps/check.sh`. Its API (send, steer, answer, cancel, list over `RuntimeTaskBackend`, and a store and model the host gives) is built; its stream of events is not yet. | applications |

See [Write an agent](../how-to/write-an-agent.md) for how these fit together.
