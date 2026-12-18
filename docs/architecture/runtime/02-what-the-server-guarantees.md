# What the server guarantees

* **Fail closed.** Public routes: `GET /.well-known/agent-card.json`, `GET /healthz`, the docs (`/docs`, its files, `/openapi.json`; only with `A2A_BINDINGS=standard` and `A2A_DOCS=true`), and `GET /.well-known/jwks.json` when the card is signed. An empty token list rejects everything (`crates/adam-a2a/src/auth.rs`).
* **Errors are HTTP 200** with a JSON-RPC error object ([errors](../crosscutting/03-errors.md)).
* **Ownership needs no side table.** The caller's subject is part of the conversation id (`subject:context id`). Someone else's task looks like a task that does not exist.
* **A request names the extensions it wants; the card decides.** The handler passes the backend only those the card declares, so each extension is optional on both sides.
* **Streams survive restarts.** The snapshot is `Runtime::view`, the durable record, polled every 2 s. A `Status` event (a commit) polls at once, so live events cut latency and the interval is a fallback.
* **Late subscribers keep the input.** `BroadcastSink` replays a run's recent live events: the newest 64, none older than 30 s, dropped at each status change. A repeat is possible and harmless.
* **Dropping the stream drops only the subscription.** Only `CancelTask` cancels.
