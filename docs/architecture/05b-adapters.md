# The adapter blocks

Each adapter sits behind a port and has a crate of its own, so a binary links only what it uses. The ports are in [ports](crosscutting/01-ports-of-the-core.md). Every adapter passes its port's conformance suite.

## Stores and signals

| Crate | What it is |
|---|---|
| `adam-store-postgres` | `Store` on PostgreSQL. Feature `memory` adds L2 `Memory`; `pgmq` adds the queue write path. |
| `adam-store-mongodb` | `Store` on MongoDB. Feature `memory` adds L2 `Memory`. |
| `adam-store-sqlite` | `Store` on one SQLite file: a desktop, a client app, a test harness. |
| `adam-postgres` | `DATABASE_URL` parsing and TLS, shared by the store and the listener. Not a `Store`. |
| `adam-notify-postgres` | `Notifier` and `EventSink` over `LISTEN`/`NOTIFY`, across processes. |

`adam-service` picks the store from the scheme of `DATABASE_URL`. SQLite uses the in-process `LocalNotifier`; MongoDB polls.

## Model wires

| Crate | What it is |
|---|---|
| `adam-model-openai` | `OpenAiCompatible`: chat-completions (`MODEL_WIRE=chat`). |
| `adam-model-responses` | `ResponsesClient`: the Responses wire, the default. |
| `adam-model-anthropic` | `AnthropicClient`: the Messages wire (`MODEL_WIRE=anthropic`). |
| `adam-model-http` | The HTTP the three wires share. |
| `adam-model-oauth` | `DeviceGrant`: `ModelCredentials` by OAuth 2.0 device grant, with token renewal. |

More adapters: [the workspace and its environments](building-blocks/02-workspace-and-environments.md), [agents and authoring](building-blocks/03-agents-and-authoring.md).
