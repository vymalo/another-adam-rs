# Tests (2)

* `tests/conformance.rs`: `store_conformance!`, `blob_conformance!`, `body_conformance!` and
  `worker_leases_conformance!`, each case on its own file under `CARGO_TARGET_TMPDIR` (no database
  server and no environment variable; the suite never skips).
* `tests/process.rs`: a second process is refused, and a child killed with `SIGKILL` leaves a run
  this process can claim at once after `migrate`.
* `tests/rules.rs`: each rule above on the file with raw SQL (so another writer meets it too) and
  through the store, a file of version 1, 2 and 3 upgrades, the statement budget per operation
  (`trace_statements`), and that every statement goes through the cache.
* `tests/baseline.rs` (`#[ignore]`d, B1): statements and latency per operation,
  `cargo test -p adam-store-sqlite --test baseline -- --ignored --nocapture`; `ADAM_B1_N` is the
  count.
* `tests/fts5.rs`: the spike for the local code index: the bundled SQLite has FTS5 (`ENABLE_FTS5`), ranked, prefix, column and snippet queries, the `trigram` tokenizer and a recent enough version. It holds the fact so a change of the workspace's SQLite that drops it fails here.
* `tests/schema.rs`: a file stamped with a newer schema is refused and left untouched, an older one
