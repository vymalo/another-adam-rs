# Why it exists

`tokio-postgres` understands `sslmode=disable|prefer|require` and rejects every parameter it does
not know. `DATABASE_URL` in the wild carries `verify-ca`, `verify-full`, `sslrootcert`, `sslcert`
and `sslkey`, and `sqlx` also accepted aliases (`ssl-mode`, `ssl-root-cert`, `ssl-ca`, `ssl-cert`,
`ssl-key`), `options[key]` and `statement-cache-capacity`. `PgConfig::parse` strips the TLS keys,
applies them to a `rustls` connector, folds `options[key]` into `options` and drops the rest with a
warning, so **every `DATABASE_URL` that worked with `sqlx` keeps working**
(ADR 0053,
decision 1).

## API
