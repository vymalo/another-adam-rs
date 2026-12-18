# The procedures on `/rpc`

The same methods are CrateStack procedures (ADR 0108; schema `crates/adam-a2a/schema/a2a.cstack`):
`POST /rpc/procedure.<name>` on the compact signed wire (`application/vnd.another.cose+cbor-seq; v=1`). A bearer token is
no credential there; an unsigned call is `401` before any task exists. The agent serves `/rpc` only when `VERIFY_REDIS_URL`
is set ([settings](../environment/04-the-check-of-a-call-on-rpc-01.md#the-check-of-a-call-on-rpc-and-who-the-user-is)). A
`@stream` procedure answers a CBOR sequence, one item per event. All bindings share one handler, so a call gives the same
result on each (`crates/adam-a2a/tests/rpc_conformance.rs`).

| A2A method | Procedure | Answer |
|---|---|---|
| `SendMessage` | `sendMessage` | `SendMessageResult` (`task` or `message`) |
| `SendStreamingMessage` | `sendStreamingMessage` (`@stream`) | `StreamEvent[]` |
| `GetTask`, `ListTasks`, `CancelTask` | `getTask`, `listTasks`, `cancelTask` | `Task`, `TaskList`, `Task` |
| `SubscribeToTask` | `subscribeToTask` (`@stream`) | `StreamEvent[]` |
| push-config methods | `createPushConfig`, `getPushConfig`, `listPushConfigs`, `deletePushConfig` | `PushConfig`, `PushConfig`, `PushConfigList`, `Deleted` |
| `GetExtendedAgentCard` | `getAgentCard` | `AgentCardResult`: extended card, else the public card |

Values, inputs, errors and the client: [the schema's shape](rpc-schema.md).
