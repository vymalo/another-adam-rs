# PostgreSQL store: constructors

- `connect(url)`: a pool of `DEFAULT_POOL_SIZE` (16). No environment variable is read: `adam-service` reads
  `ADAM_DATABASE_*` and calls `from_settings`.
- `connect_with_pool_size(url, n)`: 2 to 65535.
- `connect_lazy(url)`: no connection until first use. `ping()` opens one.
- `from_config(config, n)`: a parsed [`adam-postgres`](../../adam-postgres/README.md) `PgConfig`.
- `from_pool(pool)`: reuse your `deadpool_postgres::Pool`.
- `with_table_prefix(prefix)`: default `adam_`, only `[a-z0-9_]`, at most 40 characters.
- `pool()`, `SCHEMA_VERSION` (16), `MIN_SERVER_VERSION_NUM` (`180000`: `migrate()` refuses an older server).

## `from_settings(config, direct, &PoolSettings)`

The full contract: max and min connections; acquire, idle and lifetime timeouts; `statement_timeout_ms`.

- The statement timeout is `SET LOCAL` in each transaction, so a pooler keeps it. `0` adds nothing.
- `direct` is the database itself. `migrate()` takes its session advisory lock there.
- A task holding the pool weakly enforces the minimum, idle timeout and lifetime
  (`adam_postgres::spawn_maintenance`).
- A cancelled statement is a transient error (`57014`). `migrate` is exempt.
- Needs a pooler with `max_prepared_statements` above 0 (ADR 0092).
