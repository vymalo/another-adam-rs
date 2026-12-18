# The rules are in the database (2)

| Rule | Where |
|---|---|
| the served document (the head when current, else the state) | the view `<prefix>runs_served`, and the claim's `RETURNING` |
| `sched_at` from status, wake time and update time | triggers `<prefix>runs_sched_insert`, `_sched_update` |
| a version moves by exactly one | trigger `<prefix>runs_version_step` (`adam:version_step`) |
| a journal position holds one name | trigger `<prefix>journal_determinism` (`adam:nondeterminism`); a replay is `ON CONFLICT DO UPDATE .. RETURNING`, one statement |
| a body slot is taken from a dead attempt only (older than 5 minutes), an identical message is adopted | trigger `<prefix>body_slot` (`adam:body_conflict`) and one `INSERT .. ON CONFLICT` for all the rows |
| a superseded body generation is collected an hour after, by the commit that moves the head | trigger `<prefix>runs_gc_body` |
| a blob digest is lower-case hex | trigger `<prefix>blob_digest` (`adam:blob_digest`), and a `CHECK` on the length |
| a claim: choose, lease and return in one statement; a pinned run goes to its owner | `UPDATE .. WHERE id IN (SELECT .. LIMIT ?) RETURNING` |
| a purge | one `DELETE` of the runs (the foreign keys take their children), then the blob sweep |
