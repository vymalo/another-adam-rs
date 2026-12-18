# Ports of the core

A port is a trait. The core holds a `dyn` handle (`DynStore`, `DynModel`, `DynTaskBackend`, ...) and never names an implementation. Swapping happens in `Cargo.toml` and in the composition root.

| Port | Defined in | Implementations | Doubles |
|---|---|---|---|
| `Store` | `adam-core` | `PgStore`, `MongoStore`, `SqliteStore` | `MemoryStore` (reference) |
| `ModelClient` | `adam-model` | `OpenAiCompatible` (chat), `ResponsesClient` (default `MODEL_WIRE`), `AnthropicClient` (ADR 0097), over `adam-model-http` | `MockModel` |
| `ModelCredentials` | `adam-model` | `StaticBearer` (`MODEL_API_KEY`), `DeviceGrant` (`MODEL_AUTH=device`), a host's own (ADR 0058) | `RenewingCredentials` |
| `TaskBackend` | `adam-a2a` | `RuntimeTaskBackend` | `InMemoryBackend` (`test-util`) |
| `PushStore` | `adam-a2a` | `StorePushStore` | `InMemoryPushStore` |
| `Notifier`, `EventSink` | `adam-runtime` | `PgNotifier`, `PgEventSink`, `BroadcastSink` | `LocalNotifier`, `NoopSink`, `CollectingSink` |
| `Clock` | `adam-runtime` | `SystemClock` | `ManualClock` |
| `Agent`, `AgentStarter` | `adam-runtime` | `LlmAgent`, `CoderAgent` and their starters | test agents |
| `Tool`, `ToolSource` | `adam-llm-agent` | coder tools, `FnTool`, MCP tools, `Groups` | test tools |

`AgentStarter` is the start-only half of `Agent`: a process that only accepts requests holds no model or credentials.

The rules every port follows: [cross-cutting concepts](../08-crosscutting-concepts.md#rules-every-port-follows).
