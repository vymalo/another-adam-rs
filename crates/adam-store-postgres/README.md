# adam-store-postgres

`adam_core::Store` on PostgreSQL 18 or later through `tokio-postgres`, pooled by `deadpool-postgres` (ADR 0053). With
the `memory` feature it adds `PgMemory` (ADR 0081) and `PgEvidence`.

An **adapter** of the store port in [`adam-core`](../adam-core/README.md), checked by
[`adam-store-testkit`](../adam-store-testkit/README.md). Nothing in `adam-core` or `adam-runtime` names it; a binary
chooses it, for example [`adam-coder`](../adam-coder/README.md). The other adapter is
[`adam-store-mongodb`](../adam-store-mongodb/README.md).

```rust
use std::sync::Arc;
use adam_core::{DynStore, Store};
let store = adam_store_postgres::PgStore::connect(&url).await?;
store.migrate().await?; // idempotent, safe from every replica
let store: DynStore = Arc::new(store);
```

On a current schema `migrate()` runs no DDL and takes no table lock, so a start cannot deadlock with live traffic. No
transaction stays open while agent code runs. `JSONB` cannot hold `\u0000`: the adapter writes U+FFFD
(`adam_core::storable`, ADR 0051).

## Pages

[Constructors](docs/constructors.md) · [Reads and commit](docs/reads.md) · [Pool](docs/pool.md) ·
[Tables](docs/tables.md) · [Push and listing index](docs/push.md) · [Memory and evidence](docs/memory.md) ·
[Tests](docs/tests.md) · [Fault and race tests](docs/stronger.md)

[Guarantees](../../docs/reference/store-adapters.md#how-each-adapter-keeps-the-contract). Older sections:
[last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-postgres/README.md).
