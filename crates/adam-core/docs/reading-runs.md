# Reading runs

## Listing

`Store::list_runs(&RunQuery)` returns one page ordered by `updated_at` descending, then `id` descending (what
A2A's `ListTasks` needs), starting strictly after `query.after`. `count_runs` counts the matches, ignoring
`after` and `limit`. The scope is required, so a listing cannot leak another owner's runs:
`ConversationScope::Prefix` for an owner (A2A uses `<subject>:`), `Exact` for one conversation. Adapters serve a
page from an index (Postgres compares the id in the `"C"` collation so a prefix is a range; MongoDB uses an
anchored escaped prefix). Both are **required** methods: breaking for implementers, proved by the `list_runs_*`
and `count_runs_*` cases.

## Headers

`Store::run_header(id)` answers a `RunHeader` (id, agent, conversation, parent, status, wake time, version,
timestamps, lease, **never the state**) or `None`. Use it when only bookkeeping is needed (a parent check, a
cancel watch, a listing built from a record it has): the state is the largest part of a run, for an `LlmAgent`
the whole transcript. `RunHeader::claimed(now)` follows `RunView::claimed`: a runnable run with a live lease.

**Defaulted**: the default reads `lease_until` then `load_run` and projects (two reads, in that order, as
`Runtime::view` does). Both shipped adapters override it with one statement. Case:
`run_header_matches_the_record`.
