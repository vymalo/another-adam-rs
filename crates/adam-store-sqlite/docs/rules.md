# SQLite store: the rules are in the database

Since schema 4 (ADR 0082 decision 8; ADR 0094 S1, S2, L2) the Rust layer binds parameters, runs one statement, and
maps rows and errors.

| Rule | Where |
|---|---|
| the served document (head when current, else state) | view `<prefix>runs_served`, and the claim's `RETURNING` |
| `sched_at` from status, wake time, update time | triggers `runs_sched_insert`, `_sched_update` |
| a version moves by exactly one | trigger `runs_version_step` (`adam:version_step`) |
| a journal position holds one name | trigger `journal_determinism` (`adam:nondeterminism`); a replay is one `ON CONFLICT DO UPDATE .. RETURNING` |
| a body slot is taken from a dead attempt only (over 5 minutes); an identical message is adopted | trigger `body_slot` (`adam:body_conflict`); one `INSERT .. ON CONFLICT` for all rows |
| a superseded body generation goes an hour later, in the commit that moves the head | trigger `runs_gc_body` |
| a blob digest is lower-case hex | trigger `blob_digest` (`adam:blob_digest`), and a `CHECK` on length |
| a claim chooses, leases and returns in one statement; a pinned run goes to its owner | `UPDATE .. WHERE id IN (SELECT .. LIMIT ?) RETURNING` |
| one open run per conversation; no config or entry without a run | partial unique index, foreign keys |

A purge is one `DELETE` of the runs (foreign keys take the children), then the blob sweep. A trigger refuses with `RAISE(ABORT, 'adam:<code>')`. The crate maps `nondeterminism`
to `NonDeterminism`, a body slot to `Conflict`, any other code to `InvalidInput`.
