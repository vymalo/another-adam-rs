# MongoDB store: evidence (feature `memory`)

`MongoEvidence` is the L2 [`Evidence`](../../adam-memory/README.md) port (ADR 0093, 0096) over
`adam_memory_evidence`: one document per scope, `{_id: "ev:<len>:<scope>", scope, wrote, records, tombstones}`.

The bound `records_per_scope` lives in that document, where every writer of the scope meets it. At the default 4096
records it stays far under 16 MiB. A larger bound meets MongoDB's own error.

- `submit`: one upserting `findOneAndUpdate` with an update pipeline that decides and writes.
- `gather`: one `find`, filtered on `last_observed` in Rust.
- `forget`: one `findOneAndUpdate` that filters the records out and adds the promotion id to `tombstones`.

`tests/evidence.rs` runs `evidence_conformance!`.
