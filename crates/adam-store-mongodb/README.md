# adam-store-mongodb

`adam_core::Store` on MongoDB 5.0+ through the official driver. An **adapter** of the store port in
[`adam-core`](../adam-core/README.md), checked by [`adam-store-testkit`](../adam-store-testkit/README.md).
The other adapter is [`adam-store-postgres`](../adam-store-postgres/README.md).

```rust
use std::sync::Arc;
use adam_core::{DynStore, Store};
let store = adam_store_mongodb::MongoStore::connect(&uri, "myapp").await?;
store.migrate().await?; // once at boot
let store: DynStore = Arc::new(store);
```

Every operation is one atomic single-document write, so a standalone `mongod` is enough. Integers above `i64::MAX`
are `InvalidInput`. A NUL becomes U+FFFD (ADR 0051). Time is a BSON date in milliseconds.

**No cross-process signals.** A standalone `mongod` has no change streams. Workers poll `claim_due`
(`poll_interval`); a cancel from another process lands at the next cancel poll (`cancel_poll_interval`, 1 s).

**No pool numbers.** The `mongodb` 3.9.1 driver keeps its pool private, so `adam_core::PoolStats` is not
implemented. A missing series beats a confident zero.

*Unverified:* "5.0+" is the oldest server CI runs. The `mongodb` requirement is `3.9` (verified 2026-09-29).

## Pages

[API](docs/api.md) · [Journal and commit](docs/journal.md) · [Blob sweep](docs/blobs.md) ·
[Schema](docs/schema.md) · [Evidence](docs/evidence.md) · [Durability](docs/durability.md) · [Tests](docs/tests.md)

[Guarantees](../../docs/reference/store-adapters.md#how-each-adapter-keeps-the-contract).
