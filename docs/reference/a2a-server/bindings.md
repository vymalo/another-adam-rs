# Two bindings, one handler

![The three bindings reach one handler](bindings.svg)

`A2A_BINDINGS` picks the bindings: `signed`, `standard`, both or none (ADR 0108). Without it the router has no `POST /` and no path below, the card lists no interface of them, and the docs are off.
The card lists exactly what is served: `JSONRPC` and `HTTP+JSON` with `standard`, then `COMPACT-COSE` (`/rpc`) with
`signed`.

`standard` serves every method over JSON-RPC (`POST /`) and HTTP+JSON (A2A 1.0 §11, *verified 2026-10-07*), by the SDK's
`rest_router` (ADR 0031), at `PUBLIC_URL`.

| Method | HTTP+JSON |
|---|---|
| `SendMessage`, `SendStreamingMessage` | `POST /message:send`, `POST /message:stream` (SSE) |
| `GetTask`, `ListTasks` | `GET /tasks/{id}?historyLength=`, `GET /tasks?contextId=&status=&pageSize=&pageToken=` |
| `CancelTask`, `SubscribeToTask` | `POST /tasks/{id}:cancel`, `POST /tasks/{id}:subscribe` (SSE) |
| push-config methods | `POST`, `GET /tasks/{id}/pushNotificationConfigs`; `GET`, `DELETE …/{configId}` |
| `GetExtendedAgentCard` | `GET /extendedAgentCard` |

Errors, content types and Swagger UI: [HTTP details](http-details.md).
