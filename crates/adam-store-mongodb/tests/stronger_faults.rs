//! ADR 0095, T3a (the fault sweep and clock skew): the MongoDB store against the reference model, with a fault at every call and skewed clocks.
//! Skipped when `ADAM_TEST_MONGODB_URI` is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_store_mongodb::MongoStore;

async fn make_store() -> Option<adam_core::DynStore> {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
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

adam_store_testkit::store_faults!(make_store);
