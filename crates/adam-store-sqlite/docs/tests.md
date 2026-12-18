# SQLite store: tests

```sh
cargo test -p adam-store-sqlite
```

- `tests/conformance.rs`: `store_conformance!`, `blob_conformance!`, `body_conformance!`,
  `worker_leases_conformance!`. Each case has its own file under `CARGO_TARGET_TMPDIR`. No server or variable; never
  skips.
- `tests/process.rs`: a second process is refused. A child killed with `SIGKILL` leaves a run claimable at once after
  `migrate`.
- `tests/rules.rs`: each rule with raw SQL (so another writer meets it) and through the store. Files of version 1, 2
  and 3 upgrade. The statement budget per operation. Every statement goes through the cache.
- `tests/schema.rs`: a newer file is refused and untouched, an older upgrades, a non-SQLite file is `Corrupt`.
- `tests/baseline.rs` (`#[ignore]`, B1): statements and latency per operation:
  `cargo test -p adam-store-sqlite --test baseline -- --ignored --nocapture` (`ADAM_B1_N` is the count).
- `tests/fts5.rs`: the bundled SQLite has FTS5 (ranked, prefix, column, snippet queries, `trigram` tokenizer) for the
  local code index. A workspace SQLite change that drops it fails here.

[Stronger tests](stronger.md) · [`rusqlite` range](rusqlite.md)
