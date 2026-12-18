# adam-memory-redis: concurrency

`Memory` is async (ADR 0093 decision 1). The adapter uses the client's async API (`redis` with `tokio-rustls-comp`), owns no runtime and blocks no thread. One multiplexed connection serves every call. It opens on first use and is dropped after a connection error, so the next call reconnects.

- `record` and `retire` are **one Lua script call each** (ADR 0094 D1), atomic on the server. The script counts what the audience serves, checks the bound, keeps the creation time and writes one field. There is no `WATCH`, retry loop or read-modify-write in Rust.
- `forget` is one `HDEL`, atomic. `recall` is one `HVALS`. For `RedisEvidence`, `submit` is one script (bound, then `HSET`), `gather` is one `HVALS` filtered in Rust, and `forget` is one script.
- The audience's hash is the script's only key, in `KEYS`, so scripts are valid on a cluster.
- Scripts are hashed at build and called with `EVALSHA`. On `NOSCRIPT` (a restart or `SCRIPT FLUSH`) the client runs `SCRIPT LOAD` and calls again.
- `FUNCTION` (Redis 7) is not used, so older servers and Valkey work (*unverified* for Valkey).
- Scripts do not re-encode a lesson, because Lua's JSON turns an empty list into an object. Rust sends the lesson's JSON. The script reads `state`, `created` and `updated` with `cjson` and edits the stored text by exact replacement. A script that does not find the text it expects answers `Corrupt`.

Redis 7.0 and 8.2 were run.
