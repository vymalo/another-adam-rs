# The agent's endpoints

| Endpoint | Today | Target for first-party callers |
|---|---|---|
| `POST /rpc/procedure.<name>`, 11 procedures | compact signed wire only, inner CBOR; parts are JSON values, so bytes are base64 text; a refusal before the service is JSON. Not served on the standard bindings | same wire; parts typed, bytes as byte strings; refusals as CBOR |
| `POST /`, JSON-RPC | JSON in, JSON or SSE out, bearer. Unchanged | not used |
| HTTP+JSON, 11 routes (`/message:send`, `/tasks/{id}`, ...) | JSON in, JSON or SSE out, bearer. Unchanged | not used |
| `GET /.well-known/agent-card.json` | JSON | unchanged; the signed binding is named by a URI |
| `/.well-known/jwks.json`, `/openapi.json`, `/docs/`, `/.well-known/api-catalog` | JSON or HTML | unchanged |
| `GET /healthz`, `/readyz` | text | unchanged |
| `GET /internal/activity`, `/internal/activity/revision` (own listener) | JSON, bearer; first-party only | CBOR when `Accept` asks |
| The egress proxy | a TCP tunnel | unchanged: not an API |
