# The store, the server and the limits (2)

| Variable | Meaning | Default |
|---|---|---|
| `ADAM_DATABASE_POOL_ACQUIRE_TIMEOUT_MS` | **Postgres only**: how long a request waits for a connection before it fails (a transient error), 1 to 2592000000 | `30000` |
| `ADAM_DATABASE_POOL_IDLE_TIMEOUT_MS` | **Postgres only**: an idle connection above the minimum is closed after this; `0` never, up to 2592000000 | `0` |
| `ADAM_DATABASE_POOL_MAX_LIFETIME_MS` | **Postgres only**: a connection is replaced after this; `0` never, up to 2592000000 | `0` |
| `ADAM_DATABASE_STATEMENT_TIMEOUT_MS` | **Postgres only**: `SET LOCAL statement_timeout` in each transaction the store opens (0 to 86400000; `0` none), never a start-up option, so a pooler keeps it. A longer statement is cancelled (SQLSTATE `57014`, transient). Migrations are exempt. Alias: `ADAM_PG_STATEMENT_TIMEOUT_MS` (deprecated) | `0` |
| `ADAM_STORE_WRITE_PATH` | **Postgres only**: `direct` (the commit and the journal append call the database function from the caller) or `queue` (they are [pgmq](https://github.com/pgmq/pgmq) messages that a consumer applies by calling the same function, ADR 0094). `queue` needs a binary built with the `pgmq` feature of `adam-service` (the published image is not) and pgmq in the database; without either the process exits 78. Any other value is exit 78 | `direct` |
