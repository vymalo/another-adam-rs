# TLS

| `classify_pool(err)` | the same for `deadpool_postgres::PoolError` |
| `AdamSqlState`, `ADAM_SQLSTATE_CLASS` | adam's own SQLSTATEs (`AD001` to `AD004`) and their classes: [below](adams-own-sqlstates.md#adams-own-sqlstates) |

The pool's timeouts are explicit, because deadpool's default is none: a query waits at most 30 s for
a connection (`DEFAULT_WAIT_TIMEOUT`) and opening one takes at most 30 s
(`DEFAULT_CREATE_TIMEOUT`). A returned connection is recycled with a liveness check
(`RecyclingMethod::Fast`).

## TLS

| `sslmode` | driver | certificate check |
|---|---|---|
| `disable`, `allow` | no TLS | — |
| `prefer` (the default) | TLS if the server offers it | none |
| `require` | TLS required | none |
| `verify-ca` | TLS required | the chain, against `sslrootcert` or the Mozilla roots |
| `verify-full` | TLS required | the chain and the host name |

`verify-ca` deliberately skips the host-name check, as libpq does; `verify-full` uses `rustls`'s
default verifier. `sslcert` and `sslkey` (both, together) authenticate with a client certificate.
The provider is always `aws-lc-rs`, named explicitly: the tree also compiles `ring` (through
`mongodb`), so `rustls` refuses to pick a process default.
