# adam-postgres: API

| Item | What |
|---|---|
| `PgConfig::parse(url)` | the driver configuration and the `rustls` connector. A missing `sslrootcert`, `sslcert` or `sslkey` file fails here (`Invalid`), not at the first connection |
| `.pool(max_size)` | a `deadpool-postgres` pool. No connection opens until the first query |
| `.pool_with(&PoolSettings)` | the same from validated settings (max, acquire timeout). `PoolSettings` and `spawn_maintenance` (minimum, idle timeout, lifetime) are in the crate root. The statement timeout is the store's, per transaction |
| `.connect()` | one standalone connection, its driver spawned |
| `.connect_raw()` | one connection **and** its driver, for `LISTEN`/`NOTIFY`. The `Connection` future ignores asynchronous messages, so a listener polls `MessageDriver::poll_message` itself |
| `.ping()` | open a connection, run `SELECT 1` |
| `.with_application_name(name)` | name the process in `pg_stat_activity` |
| `.tls_mode()` | the mode the URL asked for |
| `classify(err)`, `classify_pool(err)` | a driver or pool error as `adam_core::StoreError`, with its class |
| `AdamSqlState`, `ADAM_SQLSTATE_CLASS` | adam's own SQLSTATEs |
