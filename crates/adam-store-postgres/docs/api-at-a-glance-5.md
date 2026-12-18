# API at a glance (5)

  from every replica). On a schema that is already current it runs no DDL and takes no table
  lock, so a start cannot deadlock with live traffic (see "Schema version 3").

```rust
use std::sync::Arc;
use adam_core::{DynStore, Store};

let store = adam_store_postgres::PgStore::connect(&url).await?;
store.migrate().await?;
let store: DynStore = Arc::new(store);
```
