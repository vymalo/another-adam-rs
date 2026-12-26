# PostgreSQL store: memory and evidence (feature `memory`)

`PgMemory` is the L2 [`Memory`](../../adam-memory/README.md) adapter (ADR 0081), checked by
[`adam-memory-testkit`](../../adam-memory-testkit/README.md). Its lessons live in `<prefix>memory_lesson`.

`PgEvidence` is the L2 [`Evidence`](../../adam-memory/README.md) adapter (ADR 0093, 0096): one table,
`<prefix>memory_evidence`, one `JSONB` document per record.

- `submit` calls `<prefix>memory_evidence_submit`: the scope's advisory lock, the bound, an upsert.
- `forget` calls `<prefix>memory_evidence_forget`: a tombstone row (`<prefix>memory_evidence_tombstone`) and the
  delete, under the same lock.
- `gather` filters on `last_observed` in Rust, to the nanosecond.

`PgEvidence::migrate` creates the table and functions idempotently. They are not part of `PgStore::migrate` and do not
move the schema version. `tests/evidence.rs` runs `evidence_conformance!`.

`PgShelfRows` holds an agent's own L1 as rows of `<prefix>si_memory`, for `RowSiMemory`. A change is one transaction
under an advisory lock of the scope, so replicas write in turn and count as one copy. It is private to one agent: a
store that agents share is L2. `migrate` creates the table. `tests/si_memory.rs` runs `si_memory_conformance!` and, with
`stronger`, its races.
