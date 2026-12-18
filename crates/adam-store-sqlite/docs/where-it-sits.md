# Where it sits

An **adapter** of the store port in [`adam-core`](../../adam-core/README.md), checked by
[`adam-store-testkit`](../../adam-store-testkit/README.md). Nothing in `adam-core` or `adam-runtime`
names it; [`adam-service`](../../adam-service/README.md) picks it when `DATABASE_URL` is
`sqlite://<path>`.

## One file, one process

```rust
use std::sync::Arc;
use adam_core::{DynStore, Store};

let store = adam_store_sqlite::SqliteStore::open("/var/lib/adam/adam.sqlite")?;
store.migrate().await?;
let store: DynStore = Arc::new(store);
```

`open` takes an exclusive advisory lock on `<path>.lock` (an exclusive `flock`, named after the
file's real path so a symlink and its target share it), so a second process on the same file is
refused with `StoreError::InvalidInput` and a message that names the lock. The operating system
releases the lock when the process exits, **including a `SIGKILL`**; `migrate` then clears every
lease it finds, because the lock proves no other process is alive. A killed process's runs are
therefore claimable at once, without waiting for a lease to expire.
