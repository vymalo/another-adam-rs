# Schema version 4: the status-filtered listing index

`adam_list_status` (`agent, status, conversation_id, updated_at -1, _id -1`) is the same listing with a status filter.
`status` is an equality bound before `conversation_id`, so the index yields the runs of that status and the prefix is a
range inside it: a page fetches its own rows instead of every candidate the filter excludes (`explain` on 2 000 runs:
10 documents examined for a page of 10, against 500 fetched to test the filter without it). It serves the order of a
listing of **one conversation** (`agent`, `status` and `conversation_id` are equalities, so `updated_at, _id` is the
index's order and no sort runs); a **prefix** listing — the default `ListTasks` path — still sorts its matches, because
the range on `conversation_id` breaks the order. The index bounds that sort to the matching entries and keeps the state
of the ones it drops out of it. Neither listing index carries `purging`: a tombstoned run is left out of `commit_run`,
and a listing may show one until the sweep deletes it — up to a batch of deletes, or the next sweep after a crash.
