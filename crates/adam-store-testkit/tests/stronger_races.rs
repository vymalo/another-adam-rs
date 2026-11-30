//! ADR 0095, T2: the concurrency cases against the in-memory store (one store, named twice).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_store_testkit::races::Stores;

async fn make_stores() -> Option<Stores> {
    Some(Stores::one(std::sync::Arc::new(
        adam_core::MemoryStore::new(),
    )))
}

adam_store_testkit::store_races!(make_stores);
