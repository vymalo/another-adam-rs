# PostgreSQL store: push table and listing index

`migrate()` creates the listing index `<prefix>runs_list_status`:
`(agent, conversation_id COLLATE "C", updated_at DESC, id DESC) INCLUDE (status)`. A conversation prefix is a range
over it plus an exact `starts_with`. The index answers the status filter, not the heap.

It creates `<prefix>push` and its index **before** the statements that lock `runs` exclusively. A migration then
locks in the order `push_put` does, and the two cannot deadlock (found by the conformance suite).

- Claim: `FOR UPDATE SKIP LOCKED` in one statement. A partial index on `(agent, next_attempt_at)` for active configs
  is the scan.
- Progress: `UPDATE .. WHERE version = $expected`.
- Putting an id again: `INSERT .. ON CONFLICT DO UPDATE`, bumping the version.
- `config` holds the webhook credentials as the client gave them.
