# MongoDB store: schema notes

## Push collection (version 3)

`<prefix>push` holds A2A push configs. `_id` is `"<run id>:<config id>"`. Fields: `run_id`, `agent`, `owner`,
`config` (webhook credentials as given), `cursor`, `state`, `next_attempt_at`, `lease_until`, `version`.

Indexes: `(agent, state, next_attempt_at)` to claim, `(run_id, id)` to list.

- Put: one upsert, then a check that the run lives (it takes the config back out if not).
- Claim: a loop of `findOneAndUpdate`, so two workers never lease one config.
- Progress: `findOneAndUpdate({_id, version})`. A purge deletes configs after the journal.

## Listing indexes (versions 3 and 4)

- `adam_list` (`agent, conversation_id, updated_at -1, _id -1`) serves `list_runs`. A prefix is an anchored, escaped
  regex, so its page is a blocking sort of the matches.
- `adam_list_status` puts `status` before `conversation_id`. A page fetches only its rows (2,000 runs: 10 examined
  for a page of 10, against 500). It orders a listing of **one conversation**. The default `ListTasks` prefix path
  still sorts, bounded to the matches.
- Neither carries `purging`: a listing may show a tombstoned run until the sweep deletes it.
- `ensure_indexes` matches **by name only**. New keys for `adam_list_status` need a new name, or existing databases
  keep the old keys silently.

## Open runs by epoch

`Store::activity` answers `open_runs` (ADR 0076) with one aggregation over `runnable` and `parked` runs, grouped by
`head.epoch`, else `state.epoch`, else 0. A value outside `0..=u32::MAX` counts as absent. No migration.
