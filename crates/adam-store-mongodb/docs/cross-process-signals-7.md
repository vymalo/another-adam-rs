# Cross-process signals (7)

ADR 0068 decision 2); a document written
before the member existed reads as `None`, so no migration is needed. `lease_until` reads one field.

```rust
use std::sync::Arc;
use adam_core::{DynStore, Store};

let store = adam_store_mongodb::MongoStore::connect(&uri, "myapp").await?;
store.migrate().await?;
let store: DynStore = Arc::new(store);
```

Every operation is a single-document atomic write, so a standalone `mongod`
is enough (no multi-document transactions). Integers above `i64::MAX` are
rejected with `StoreError::InvalidInput`. A NUL in a string or a key is stored
as U+FFFD (`adam_core::storable`), as in every adapter. Time is truncated to
milliseconds and kept as a BSON date: `Bson::DateTime::from_millis(timestamp.as_millisecond())` on
the way in, `Timestamp::from_millisecond(..)` on the way out, so the stored dates are the ones the
adapter wrote before ADR 0057.
The guarantee table is in the [store adapters reference](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#how-each-adapter-keeps-the-contract).
