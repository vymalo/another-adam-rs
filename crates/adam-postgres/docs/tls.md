# adam-postgres: TLS

| `sslmode` | Driver | Certificate check |
|---|---|---|
| `disable`, `allow` | no TLS | none |
| `prefer` (default) | TLS if offered | none |
| `require` | TLS required | none |
| `verify-ca` | TLS required | the chain, against `sslrootcert` or the Mozilla roots |
| `verify-full` | TLS required | the chain and the host name |

`verify-ca` skips the host-name check on purpose, as libpq does. `verify-full` uses `rustls`'s default verifier.
`sslcert` and `sslkey`, together, authenticate with a client certificate. The provider is always `aws-lc-rs`, named
explicitly: the tree also compiles `ring` (through `mongodb`), so `rustls` refuses to pick one.

## Tests

`cargo test -p adam-postgres` runs offline: the `AD` table, every `DATABASE_URL` form checked in under `docs/`,
`deploy/`, `dev/` and `compose.yaml`, the `sslmode` table, the client certificate, and both verifiers against
`tests/fixtures/tls/` (a CA, a server certificate with SAN `db.example.internal`, a client certificate, and a CA that
signed neither).

`verify-full` rejects a name mismatch and a wrong CA. `verify-ca` accepts the name mismatch but rejects the wrong CA.
`require` accepts both.
