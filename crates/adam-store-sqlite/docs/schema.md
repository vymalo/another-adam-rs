# SQLite store: schema and versions

The tables are the PostgreSQL ones with SQLite types. `<prefix>runs` keeps `state` and `head` as JSON text and
timestamps as whole milliseconds since the epoch. The others: `journal`, `push`, `blob`, `run_blob`, `body`, `meta`. A
listing is a keyset page on `(updated_at, id)`.

`migrate` is idempotent. It refuses a file stamped **newer** (`InvalidInput`, exit 78) and never lowers the stamp.

| Version | Adds |
|---|---|
| 2 | `journal.signature TEXT`, the `adam-step/v1` signature (ADR 0068). SQLite has no `ADD COLUMN IF NOT EXISTS`, so the upgrade asks `PRAGMA table_info` |
| 3 | `runs.last_write_key TEXT` (ADR 0094 K1): a commit with the last key, at the next version, returns the recorded record and writes nothing |
| 4 | the view and triggers ([rules](rules.md)). `migrate` drops and recreates them; no row changes |
| 5 | virtual column `runs.replay_epoch` (ADR 0076): the head's `epoch`, else the state's, else 0. `Store::open_runs_by_epoch` groups open runs by it. The upgrade asks `PRAGMA table_xinfo`, since `table_info` hides generated columns |

Time is cut to milliseconds with `adam_core::truncate_ms`, floored (never rounded toward zero) before 1970. Every JSON
value goes through `adam_core::storable` (NUL becomes U+FFFD).
