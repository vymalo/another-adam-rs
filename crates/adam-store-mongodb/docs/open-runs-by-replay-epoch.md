# Open runs by replay epoch

`ensure_indexes` matches an existing index **by name only**, so a future change to `adam_list_status`'s keys needs a new
name: reusing the name would leave every existing database on the old keys, silently.

## Open runs by replay epoch

`Store::activity` answers `open_runs` (ANR-1575, ADR 0076) with one aggregation: the `runnable` and `parked` runs of the
named agents, grouped by the run's `head.epoch`, else `state.epoch`, else 0. A value that is not an integer in
`0..=u32::MAX` counts as absent, as in the SQL adapters. MongoDB has no generated fields, and the epoch is already in
the stored document, so nothing is written twice and no migration runs.

## The commit's write key

`RunUpdate::write_key` (ADR 0094
K1; see [`adam-core`](../../adam-core/docs/the-commits-write-key.md#the-commits-write-key)) is stored as the run
document's `last_write_key` member (`null` for a commit without a key). `commit_run` reads it with
the rest of the commit context: a commit whose key equals it, at `version = expected + 1`, returns
the document's record and writes nothing. No migration: a document without the member reads as no
key. **A break for code that destructures `RunUpdate`** (it must name the field).
