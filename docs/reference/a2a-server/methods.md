# Methods and what turns them on

All A2A 1.0 methods are served on `/rpc` and, with `A2A_BINDINGS=standard`, over JSON-RPC and HTTP+JSON
(`crates/adam-a2a/src/handler.rs`). An optional method is off until a deployment turns it on, and the card says so. A capability that is false or absent makes its operations answer the matching error (*verified 2026-10-07*, <https://a2a-protocol.org/latest/specification/> §3.3.4).

| Method | Needs | Off or missing |
|---|---|---|
| `SendMessage`, `SendStreamingMessage`, `GetTask`, `CancelTask`, `SubscribeToTask`, `ListTasks` | nothing | |
| The four push-config methods, and `configuration.taskPushNotificationConfig` of a send | `A2A_PUSH_ALLOWED_URLS` | `PushNotificationNotSupported`; `capabilities.pushNotifications` is false |
| `GetExtendedAgentCard` | `card.extended` in the agent folder **and** bearer authentication | `UnsupportedOperation`; `capabilities.extendedAgentCard` is false |
| The card's `signatures` and `GET /.well-known/jwks.json` | `A2A_CARD_SIGNING_KEY_FILE` | no signature, no key set |
| `GET`, `HEAD /.well-known/api-catalog` ([reference](../api-catalog.md)) | always | other methods `405`; no token needed |
| Swagger UI `GET /docs`, OpenAPI `GET /openapi.json` (public) | `A2A_DOCS=true` and `A2A_BINDINGS=standard` | `401` without a token, `404` with one |
