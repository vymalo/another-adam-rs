# PostgreSQL store: reads and commit

- `create_run` and `commit_run` return the record with `state` `null`, since the state is the largest column.
- `load_run`, `load_head`, the claim, `open_run_for_conversation` and the listings return the **contract document**,
  the virtual column `served`: the head when it is a JSON object and either `head_version == version` or the state is
  the `null` tombstone, else the whole `state` (ADR 0055).
- `journal_put` returns the stored payload.
- `run_header` is one statement over the primary key: header columns and `lease_until`, never `state`.
- `commit_run` writes head, body rows and blob references in the **same transaction as the version CAS**, in one
  function call, after locking the run row `FOR NO KEY UPDATE`. It sends only the body rows past the length this store
  last saw, a hint the function verifies.
- `body_list` reads one generation. `gc_body` collects older ones, never the head's (schema 14).
- Schema 15 adds the generated column `<prefix>runs.replay_epoch` (the `epoch` of the head, else the state, else 0; ADR
  0076) and `<prefix>activity_epochs(agents)`. `Store::open_runs_by_epoch` answers from it. `Store::activity` never reads
  the column: it is computed from the document of every open run, several times the cost of the rest.

**A `Store` wrapper must forward `load_head`**, `keeps_bodies`, `body_list` and `gc_body`. The trait default calls the
wrapper's `load_run`, so a view reads the whole state and loses the head. The wrappers in
[`adam-store-testkit`](../../adam-store-testkit/README.md) forward them.
