# adam-postgres

The `DATABASE_URL` parsing and TLS setup shared by adam-rs's two PostgreSQL adapters
([`adam-store-postgres`](../adam-store-postgres/README.md) and
[`adam-notify-postgres`](../adam-notify-postgres/README.md)). It is not a `Store` and not a
`Notifier`: it is the piece both need, in one place, so a URL means the same thing to the store and
to the listener.

## Parts

- [Why it exists, API](docs/why-it-exists.md), [more](docs/why-it-exists-2.md)
- [TLS](docs/tls.md)
- [Errors](docs/errors.md)
- [adam's own SQLSTATEs](docs/adams-own-sqlstates.md)
- [Tests](docs/tests.md)
