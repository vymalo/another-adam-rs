# PostgreSQL store: tables

| Table | Holds |
|---|---|
| `<prefix>runs` | the run; state as `JSONB` |
| `<prefix>journal` | key `(run_id, seq)`, `ON DELETE CASCADE`; nullable `signature TEXT`, the `adam-step/v1` signature (version 11) |
| `<prefix>push` | A2A push configs, key `(run_id, id)`, `ON DELETE CASCADE` (version 3) |
| `<prefix>blob`, `<prefix>run_blob` | file bytes out of a run (version 5) |
| `<prefix>memory_lesson` | L2 memory lessons (version 10), present even with `memory` off |
| `<prefix>meta` | the schema version |

Claiming is `FOR UPDATE SKIP LOCKED`. It leaves out runs the caller is stepping (`AND id <> ALL($busy)`, see
[`adam-core`](../../adam-core/README.md#runs-the-caller-is-stepping)). One open run per conversation is a partial
unique index.

Time columns are `TIMESTAMPTZ`. `adam_core::time::Timestamp` wraps `jiff::Timestamp`, bound natively by
`postgres-types` `with-jiff-0_2`: microseconds since 2000, the bytes chrono wrote (ADR 0057). The store converts at the
edge.
