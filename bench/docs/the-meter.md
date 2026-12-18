# The meter

Part of the [bench guide](../README.md). `bench/lib/meter.mjs` is the only way to the model.

It serves `POST /r/<token>/v1/chat/completions`, `/responses` or `/messages`: the one wire the run was opened with (adam's is the configuration's `wire`, OpenCode's is chat; ADR 0097 W7). An unknown token or another wire's path is `404` and nothing leaves. It writes a `pending` record before it forwards, and everything after settles the call. It logs no body, key, token or URL; it listens on `127.0.0.1`.

* **`n`** must be absent or exactly 1 (the integer) and is forwarded as 1. Anything else is a `400`. One completion per call keeps it fair.
* **An upstream error** (any non-2xx) is never relayed, not its body, header or URL. The agent gets `{"error":{"message":"upstream error","type":"upstream_error","status":<upstream status>}}`. `429` stays `429` (agents back off), `5xx` is `502`, other `4xx` is `400`. The call costs nothing and the ledger has the upstream status alone.
* **Limits per call** (`LIMITS` in `meter.mjs`). `maxRequestBytes` 8 MiB (over it is a `413`; the upload is read and dropped), `maxResponseBytes` 64 MiB, and `maxCallMs` 20 minutes (request to last byte). First-byte and idle timeouts apply too. A call over a limit is cut, the upstream destroyed, the call charged its worst case.
* **A client that closes at `[DONE]`** is charged the usage already read. Only a client that closes before any usage is charged the worst case.
* **Backpressure.** An SSE stream is relayed chunk by chunk; the upstream is paused while the client does not read.
