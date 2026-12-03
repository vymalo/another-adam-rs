//! ADR 0095, T3b, layer 3 (kills): the MongoDB store. The server killed after acknowledged commits, and a client process killed in the
//! middle of a commit (which MongoDB writes as several commands).
//! Needs the database's own container: `ADAM_TEST_MONGODB_CONTAINER` names it (the tests kill and start it, so it is the test's, not a
//! shared one). Skipped without it, unless `ADAM_TEST_REQUIRE_TOXIPROXY=1`; skipped without `ADAM_TEST_MONGODB_URI`, unless
//! `ADAM_TEST_REQUIRE_DB=1`.
//!
//! The store gives up selecting a server after 3 s (`serverSelectionTimeoutMS`), so a call while the server is down fails instead of
//! waiting for the driver's default 30 s; the polling for the server's return is the test's, not the store's.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_store_mongodb::MongoStore;

async fn make_store() -> Option<adam_core::DynStore> {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
    let uri = format!(
        "{}/?serverSelectionTimeoutMS=3000",
        uri.trim_end_matches('/')
    );
    let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let prefix =
        std::env::var("ADAM_TEST_MONGO_COLLECTION_PREFIX").unwrap_or_else(|_| "adam_".into());
    let store = MongoStore::connect(&uri, &db)
        .await
        .expect("connect")
        .with_collection_prefix(&prefix)
        .expect("prefix");
    Some(Arc::new(store))
}

adam_store_testkit::store_kill_faults!(make_store, container = "ADAM_TEST_MONGODB_CONTAINER");
