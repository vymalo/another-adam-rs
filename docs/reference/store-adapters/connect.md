# Connecting PostgreSQL

- `PgStore::connect` builds a pool of 16. The host sets it with `ADAM_DATABASE_POOL_MAX_CONNECTIONS` (2 to 65535, per
  process). One is refused: it serializes every store call, and a migration holds its connection. A value that is not an
  integer in range fails the connect rather than falling back to 16.
- `connect_with_pool_size` takes the size explicitly.
- `from_config` takes a parsed [`adam-postgres`](../../../crates/adam-postgres/README.md) `PgConfig`. `adam-service` uses
  it, so `DATABASE_URL` is parsed once for the store and the notification listener.
- `from_pool` uses the `deadpool_postgres::Pool` you pass.
- TLS comes from `DATABASE_URL` (`sslmode`, `sslrootcert`, `sslcert`, `sslkey`). There are no Cargo features for it.
