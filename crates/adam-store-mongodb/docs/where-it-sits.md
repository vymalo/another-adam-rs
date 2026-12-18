# Where it sits

An **adapter** of the store port in [`adam-core`](../../adam-core/README.md),
checked by [`adam-store-testkit`](../../adam-store-testkit/README.md). It is the
alternative to [`adam-store-postgres`](../../adam-store-postgres/README.md); a
binary picks one at composition time.

## Evidence (feature `memory`)

`MongoEvidence` is the L2 [`Evidence`](../../adam-memory/README.md) port (ADR 0093 decision 3, ADR 0096) over the collection
`adam_memory_evidence`: **one document per configured scope**, `{_id: "ev:<len>:<scope>", scope, wrote, records: [...]}`, so the
bound (`records_per_scope`) lives in the one document every writer of the scope meets, as `MongoMemory`'s audience limit does.
`submit` is one `findOneAndUpdate` (upsert) with an update pipeline that decides and writes; `gather` is one `find`, filtered on
`last_observed` in Rust. At the default 4096 records the document stays far under 16 MiB; a larger bound meets MongoDB's own
error. The document also holds `tombstones`, the promotion ids the scope forgot: `forget` is one `findOneAndUpdate` that filters the records out and adds the id.
`tests/evidence.rs` runs `evidence_conformance!` against it.
