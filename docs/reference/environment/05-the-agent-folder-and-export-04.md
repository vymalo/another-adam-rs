# The agent folder and export (4)

| Variable | Meaning | Default |
|---|---|---|
| `MEMORY_URL` | the deployment's L2 store (ADR 0081 decisions 4 and 11), named by the scheme its adapter takes: `mongodb://`/`mongodb+srv://` selects the MongoDB adapter, `redis://`/`rediss://` (TLS) the Redis one ([`adam-memory-redis`](../../../crates/adam-memory-redis/README.md): the server needs AOF and `maxmemory-policy noeviction`; the adapter connects per call, so an unreachable Redis shows as a failed recall or record, not as a startup warning), `postgres://`/`postgresql://` the PostgreSQL one (whose `memory_lesson` table is schema version 10 of the run store's database; the adapter creates it idempotently at startup when the deployment's own migration did not). Details follow the table. | (none) |
| `MEMORY_PROMOTION` | the promotion pass between L1 and L2 (ADR 0096 decision 7): `off`, `builtin` or `a2a`, case ignored. Details follow the table. | `off` |
| `MEMORY_PROMOTION_SCHEDULE` | a five-field cron expression for the pass, evaluated in UTC (the syntax of a schedule's `cron:`, ADR 0060 decision 7); a bad one is exit 78. File key `memory.promotion.schedule`. Read with `builtin` or `a2a`. A downtime runs one pass, not one for each missed due time | `0 */6 * * *` (every six hours) |
