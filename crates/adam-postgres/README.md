# adam-postgres

The `DATABASE_URL` parsing and TLS setup shared by the two PostgreSQL adapters,
[`adam-store-postgres`](../adam-store-postgres/README.md) and
[`adam-notify-postgres`](../adam-notify-postgres/README.md). It is not a `Store` or a `Notifier`: it is the piece both
need, so a URL means the same to the store and the listener.

`tokio-postgres` knows `sslmode=disable|prefer|require` and rejects every parameter it does not know. Real
`DATABASE_URL`s carry `verify-ca`, `verify-full`, `sslrootcert`, `sslcert`, `sslkey`, `sqlx` aliases (`ssl-mode`,
`ssl-root-cert`, `ssl-ca`, `ssl-cert`, `ssl-key`), `options[key]` and `statement-cache-capacity`. `PgConfig::parse`
strips the TLS keys into a `rustls` connector, folds `options[key]` into `options`, and drops the rest with a warning.
**Every `DATABASE_URL` that worked with `sqlx` keeps working** (ADR 0053 decision 1).

Pool timeouts are explicit, since deadpool's default is none: a query waits at most 30 s for a connection
(`DEFAULT_WAIT_TIMEOUT`), and opening one takes at most 30 s (`DEFAULT_CREATE_TIMEOUT`). A returned connection is
recycled with a liveness check (`RecyclingMethod::Fast`).

## Pages

[API](docs/api.md) · [TLS](docs/tls.md) · [Errors](docs/errors.md) · [adam's SQLSTATEs](docs/sqlstate.md)
