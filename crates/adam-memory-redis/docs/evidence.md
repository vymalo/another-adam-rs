# Evidence

The field is the lesson's stored (scrubbed) root cause, the value the lesson as JSON. The length
prefix makes the scope unambiguous whatever bytes it or the audience hold, so two adapters with
two scopes over one Redis never share a hash, and the audience is the rest of the key. Override the
prefix with `with_key_prefix` when one Redis is shared with other applications.

## Evidence

`RedisEvidence` is the L2 [`Evidence`](../../adam-memory/README.md) port (ADR 0093 decision 3, ADR 0096) on the same server: one
hash per configured scope, `<prefix>:ev:<scope_len>:<scope>`, whose field is the promotion id and the L1 scope's label and whose
value is the record as JSON. `submit` is one Lua script call (the bound, then `HSET`), `gather` one `HVALS` filtered on
`last_observed` in Rust. The durability notes below apply to it. A tombstone is a field `!<promotion id>` of the same hash; `forget` is one Lua script call. `tests/evidence_conformance.rs` runs `evidence_conformance!`
against it (`ADAM_TEST_REDIS_URL`).
