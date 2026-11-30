//! ADR 0095, T3a: the in-memory store against the reference model, with a fault at every call and skewed clocks.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

async fn make_store() -> Option<adam_core::DynStore> {
    Some(std::sync::Arc::new(adam_core::MemoryStore::new()))
}

adam_store_testkit::store_faults!(make_store, release_worker_leases = true);
