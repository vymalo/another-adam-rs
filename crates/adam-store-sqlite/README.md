# adam-store-sqlite

`adam_core::Store` on one SQLite file, for a test harness, a desktop or a client application with no database server
(ADR 0053, decisions 2 and 3; ADR 0047 decision 3).

An **adapter** of the store port in [`adam-core`](../adam-core/README.md), checked by
[`adam-store-testkit`](../adam-store-testkit/README.md). [`adam-service`](../adam-service/README.md) picks it when
`DATABASE_URL` is `sqlite://<path>`. See the [adapters reference](../../docs/reference/store-adapters.md).

```rust
use std::sync::Arc;
use adam_core::{DynStore, Store};
let store = adam_store_sqlite::SqliteStore::open("/var/lib/adam/adam.sqlite")?;
store.migrate().await?;
let store: DynStore = Arc::new(store);
```

## One file, one process

`open` takes an exclusive lock on `<path>.lock`: `flock` on Unix, `LockFileEx` on Windows (`File::try_lock`). The lock file
is named after the file's real path, so a symlink and its target share it. A second process is refused with `InvalidInput` naming the lock.

The OS releases the lock on exit, **even on `SIGKILL`** or `TerminateProcess`. `migrate` then clears every lease, because the lock proves no
other process is alive: a killed process's runs are claimable at once.

`adam-service` refuses `sqlite://` with `ROLE=worker` or `control-plane` (exit 78). Use `ROLE=all`, PostgreSQL,
MongoDB or the store service. `open(":memory:")` has no lock or WAL and is not durable.

## Pages

[API](docs/api.md) · [Concurrency](docs/concurrency.md) · [Rules in the database](docs/rules.md) ·
[What stays in Rust](docs/rules-rust.md) · [Schema](docs/schema.md) · [Errors](docs/errors.md) ·
[Tests](docs/tests.md)
