# Using a store

```rust
use std::sync::Arc;
use adam_core::{DynStore, NewRun, RunStatus, RunUpdate};
use serde_json::json;

// Pick one. Both take your existing pool/database handle too.
let store: DynStore = Arc::new(adam_store_postgres::PgStore::connect(&pg_url).await?);
let store: DynStore = Arc::new(adam_store_mongodb::MongoStore::connect(&mongo_uri, "myapp").await?);

store.migrate().await?; // idempotent, safe to run from every replica at boot

let run = store.create_run(NewRun::new("support-bot", json!({"turn": 0})).conversation("chat-42")).await?;
let run = store.commit_run(run.id, run.version, RunUpdate::new(RunStatus::Parked, json!({"turn": 1}))).await?;
```

`create_run` and `commit_run` return the record **without its state** (`RunRecord::state` is `null`): the caller has the
state it wrote. And echoing it would send the record's largest member on every transition. Read the run for its document
(a store may have replaced a NUL in it).

`journal_put` is the exception: it returns the entry it stored. That includes its payload (the loop decodes the step's outcome from it) and its `signature` (the runtime checks the entry it reads back, ADR 0068).
