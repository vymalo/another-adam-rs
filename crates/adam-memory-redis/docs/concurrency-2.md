# Concurrency (2)

`forget` is one `HDEL` of the lesson's field (atomic on the server; a retired lesson goes too). `record` and `retire` are **one Lua script call each** (ADR 0094
D1), atomic on the server: the script counts what the audience serves, checks the bound, keeps the creation
time and writes one field, so there is no `WATCH`, no retry loop and no read-modify-write in Rust. The
audience's hash is the script's only key, passed in `KEYS`, so the scripts are valid on a cluster. A script is
hashed when the adapter is built and called with `EVALSHA`; a server without it (a restart, `SCRIPT FLUSH`)
answers `NOSCRIPT`, the client runs `SCRIPT LOAD` and calls again. `FUNCTION` (Redis 7) is not used, so older
servers and Valkey work (*unverified* for Valkey). `recall` is one `HVALS`. The scripts do not re-encode a
lesson (Lua's JSON turns an empty list into an object): Rust sends the lesson's JSON, the script reads
`state`, `created` and `updated` with `cjson` and edits the stored text by exact replacement, and the answer is
parsed back into a `Lesson`. A script that does not find the text it expects answers `Corrupt`.
