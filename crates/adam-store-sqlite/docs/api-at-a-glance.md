# API at a glance

`sqlite://` with `ROLE=worker` or `ROLE=control-plane` is refused by `adam-service` (exit 78): a
split deployment needs a store several processes share. Use `ROLE=all`, Postgres, MongoDB or the
store service.

`SqliteStore::open(":memory:")` is supported for a test that wants no file; it has no lock and no
WAL, and is not durable.

## API at a glance
