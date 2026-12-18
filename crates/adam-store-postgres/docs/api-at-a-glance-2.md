# API at a glance (2)

* `PgStore::connect(url)`: a pool of `DEFAULT_POOL_SIZE` (16) connections; no environment variable is read here. The
  host (`adam-service`) reads `ADAM_DATABASE_*` and calls `from_settings`.
* `PgStore::connect_with_pool_size(url, n)`: the same with an explicit size (2 to 65535).
* `PgStore::connect_lazy(url)`: the same pool, opening no connection until first use, and `ping()` opens one.
* `PgStore::from_config(config, n)`: an already parsed [`adam-postgres`](../../adam-postgres/README.md) `PgConfig`, opening no connection.
* `PgStore::from_settings(config, direct, &PoolSettings)`: the full contract: max and min connections, acquire, idle and lifetime
  timeouts, and `statement_timeout_ms`, applied as `SET LOCAL statement_timeout` in each transaction (never a start-up option, so a
  pooler keeps it; `0` adds nothing). `direct` is the database itself: `migrate()` takes its session advisory lock there. The
  minimum, idle timeout and lifetime are enforced by a task that holds the pool weakly (`adam_postgres::spawn_maintenance`).
  A cancelled statement is a transient error (`57014`); `migrate` is exempt. Needs a pooler with `max_prepared_statements` above 0
  (ADR 0092).
* `PgStore::from_pool(pool)`: reuse your application's `deadpool_postgres::Pool`.
