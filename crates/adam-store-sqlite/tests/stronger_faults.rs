//! ADR 0095, T3a (the fault sweep and clock skew): the SQLite store against the reference model, with a fault at every call and skewed clocks. Needs no server, so it never skips.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::path::Path;
use std::sync::Arc;

use adam_core::DynStore;
use adam_store_sqlite::SqliteStore;
use uuid::Uuid;

async fn make_store() -> Option<DynStore> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(dir).expect("the test target directory");
    let path = dir.join(format!("faults-{}.sqlite", Uuid::new_v4()));
    Some(Arc::new(
        SqliteStore::open(&path).expect("open the SQLite store"),
    ))
}

adam_store_testkit::store_faults!(make_store, release_worker_leases = true);
