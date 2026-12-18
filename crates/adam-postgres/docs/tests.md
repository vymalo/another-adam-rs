# Tests

`cargo test -p adam-postgres` runs offline: the `AD` table (each code's class, its format, that no
other SQLSTATE reads as one), every `DATABASE_URL` form checked in to `docs/`,
`deploy/`, `dev/` and `compose.yaml`, the `sslmode` table, the client certificate, and the
`verify-ca`/`verify-full` verifiers against checked-in test certificates
(`tests/fixtures/tls/`: a CA, a server certificate whose SAN is `db.example.internal`, a client
certificate, and a CA that did not sign them). `verify-full` rejects a name mismatch and a wrong
CA; `verify-ca` accepts the name mismatch but still rejects the wrong CA; `require` accepts both.
