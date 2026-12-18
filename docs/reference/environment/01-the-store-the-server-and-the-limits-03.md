# The store, the server and the limits (3)

A deprecated alias is read only when its new name is unset, with a warning at startup; both set to different values, a bad value or a minimum above the maximum is exit 78 naming the variable. Behind a pooler, see the next paragraph.

**Behind a pooler.** `DATABASE_URL` may name PgBouncer or a CloudNativePG `Pooler` in transaction mode (ADR 0092). The pooler must be PgBouncer 1.21 or later with `max_prepared_statements` above 0, because the store prepares its statements. Set `ADAM_DATABASE_DIRECT_URL` (the chart's `database.directUrlSecret`) for the session lock and `LISTEN`. CI proves the store: the `postgres-pooler` job runs `cargo xtask ci pooler`, which starts PgBouncer in transaction mode and runs the store conformance suites through it. A pooler on a real cluster is not yet proven.

| Variable | Meaning | Default |
|---|---|---|
| `A2A_BEARER_TOKENS` | comma-separated accepted tokens; **none = no server** | required by `all`, `control-plane` |
| `PUBLIC_URL` | where clients reach the JSON-RPC endpoint (goes in the agent card) | required by `all`, `control-plane` |
| `LISTEN_ADDR` | the A2A server, or a worker's `/healthz`; also `GET /internal/activity` (behind the A2A tokens) while `ACTIVITY_LISTEN_ADDR` is unset, a form that is **deprecated** | `0.0.0.0:8080` |
