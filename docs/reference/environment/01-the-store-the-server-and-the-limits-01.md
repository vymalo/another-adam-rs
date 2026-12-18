# Environment variables: the store, the server and the limits

One part of the [environment variables](../environment.md) reference.

## Both binaries (`adam-service`)

| Variable | Meaning | Default |
|---|---|---|
| `ROLE` | `all`, `control-plane` or `worker` | `all` |
| `DATABASE_URL` | the run store: `postgres://` or `postgresql://` (PostgreSQL **18 or later**; an older server is refused at startup with exit 78, before any DDL, ADR 0082), `mongodb://` or `mongodb+srv://` (MongoDB; its path is the database, `adam` when absent), or `sqlite://<path>` (one SQLite file, one process). Any other scheme is exit 78, and so is `sqlite://` with `ROLE=worker` or `ROLE=control-plane` ([the store each scheme selects](00-environment-03.md#the-store-database_url-selects)) | required |
| `ADAM_DATABASE_DIRECT_URL` | **Postgres only**: the database itself, for what a transaction-mode pooler cannot carry: the migration's session advisory lock and the notification listener's `LISTEN`. Never equal to `DATABASE_URL`. Secret | unset: `DATABASE_URL` |
| `ADAM_DATABASE_POOL_MAX_CONNECTIONS` | **Postgres only**: the most connections the pool opens, **per process** (2 to 65535; one is refused: the pool also serves the notification publisher). Alias: `ADAM_PG_POOL_SIZE` (deprecated) | `16` |
| `ADAM_DATABASE_POOL_MIN_CONNECTIONS` | **Postgres only**: connections kept open while idle, 0 to the maximum | `0` |
