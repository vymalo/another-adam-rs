//! ADR 0095, T2: the concurrency cases against SQLite. One store, one connection, 32 workers on it:
//! the store refuses a second process on a file (a lock file, ADR 0094 phase C), so there is no second
//! handle to open. Needs no server, so it never skips.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::path::Path;
use std::sync::Arc;

use adam_store_sqlite::SqliteStore;
use adam_store_testkit::races::Stores;
use uuid::Uuid;

async fn make_stores() -> Option<Stores> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(dir).expect("the test target directory");
    let path = dir.join(format!("races-{}.sqlite", Uuid::new_v4()));
    let store = SqliteStore::open(&path).expect("open the SQLite store");
    Some(Stores::one(Arc::new(store)))
}

adam_store_testkit::store_races!(make_stores);
