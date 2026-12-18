# Schema and versions (2)

`SCHEMA_VERSION` is in `<prefix>meta`. `migrate` is idempotent and refuses a file stamped with a
**newer** version (`StoreError::InvalidInput`, exit 78) instead of reading a schema this binary
does not know. It never lowers the stamp. Version 2 adds the journal's `signature` column
(ADR 0068 decision 2): SQLite has no
`ADD COLUMN IF NOT EXISTS`, so the upgrade asks `PRAGMA table_info` and runs the `ALTER TABLE` only
when the column is missing; a fresh file gets it from its `CREATE TABLE`. Version 4 adds the view and the triggers above (a file of an earlier version gets them from
`migrate`, which drops and creates them whole; no row changes). Version 3 adds
`<prefix>runs.last_write_key TEXT`, the idempotency key of the run's last commit (ADR
0094
K1, `RunUpdate::write_key`): a commit that carries the key the run's last commit carried, at the
next version, returns the recorded record and writes nothing. Both a fresh and an old file get it
from the same `ALTER TABLE`, so the columns end in the same order. Version 5 adds the virtual generated column
`<prefix>runs.replay_epoch` (ANR-1575, ADR 0076): the `epoch` of the run's head, else of its state, else 0 (a value that
