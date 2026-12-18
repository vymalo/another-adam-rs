# Why it exists (2)

| Item | What |
|---|---|
| `PgConfig::parse(url)` | the driver's configuration and the `rustls` connector. Reads `sslrootcert`, `sslcert` and `sslkey` here, so a missing file fails at startup (`Invalid`), not at the first connection |
| `.pool(max_size)` | a `deadpool-postgres` pool; no connection is opened until the first query |
| `.pool_with(&PoolSettings)` | the same from the validated settings (max, acquire timeout); `PoolSettings`, `spawn_maintenance` (minimum, idle timeout, lifetime) are in the crate root. The statement timeout is the store's, per transaction: this crate no longer sets it as a start-up option |
| `.connect()` | one standalone connection, its driver spawned (a `SELECT 1`, a statement) |
| `.connect_raw()` | one standalone connection **and** its driver, for `LISTEN`/`NOTIFY`: `tokio-postgres`'s `Connection` future ignores asynchronous messages, so a listener polls `MessageDriver::poll_message` itself |
| `.ping()` | open a connection and run `SELECT 1` |
| `.with_application_name(name)` | name the process in `pg_stat_activity` |
| `.tls_mode()` | the mode the URL asked for, for logs and tests |
| `classify(err)` | a `tokio_postgres::Error` as `adam_core::StoreError`, with its class |
