# API at a glance (3)

* `PgStore::with_table_prefix(prefix)`: table-name prefix (default `adam_`,
  only `[a-z0-9_]`, at most 40 characters).
* Schema version 15 adds the virtual generated column `<prefix>runs.replay_epoch` (ANR-1575, ADR 0076: the `epoch` of
  the run's head, else its state, else 0) and the function `<prefix>activity_epochs(agents)`, which counts the open runs
  by it. `Store::activity` answers `open_runs: Some(..)` from it.
* `PgStore::pool()`, `SCHEMA_VERSION` (16), `MIN_SERVER_VERSION_NUM` (`180000`: `migrate()` refuses an older server).
* `create_run` and `commit_run` return the record with `state` set to `null`: the caller supplied the
  state, and the state is the largest column, so a `RETURNING` that echoed it would parse it back on
  every transition. `load_run`, `load_head`, the claim, `open_run_for_conversation` and the listings
  answer the **contract document**, the virtual column `served`: the head when it is a JSON object
  and either `head_version == version` or the state is the JSON `null` tombstone, the whole `state`
  otherwise (ADR 0055, the contract release). `journal_put` returns the stored payload (the loop
  decodes the step's outcome from it).
* `run_header` is one statement over the primary key that selects the header columns and
