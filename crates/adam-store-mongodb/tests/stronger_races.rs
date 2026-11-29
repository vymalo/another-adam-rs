//! ADR 0095, T2: the concurrency cases against MongoDB. Two clients with a pool of four connections
//! each, against 32 workers. Skipped when `ADAM_TEST_MONGODB_URI` is unset, unless
//! `ADAM_TEST_REQUIRE_DB=1` (then it fails).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::DynStore;
use adam_store_mongodb::MongoStore;
use adam_store_testkit::races::Stores;
use mongodb::Client;
use mongodb::options::ClientOptions;

async fn handle(uri: &str, db: &str, prefix: &str) -> DynStore {
    let mut options = ClientOptions::parse(uri).await.expect("uri");
    options.max_pool_size = Some(4);
    let client = Client::with_options(options).expect("client");
    Arc::new(
        MongoStore::new(client.database(db))
            .with_collection_prefix(prefix)
            .expect("prefix"),
    )
}

async fn make_stores() -> Option<Stores> {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
    let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let prefix =
        std::env::var("ADAM_TEST_MONGO_COLLECTION_PREFIX").unwrap_or_else(|_| "adam_".into());
    Some(Stores::new(
        handle(&uri, &db, &prefix).await,
        handle(&uri, &db, &prefix).await,
    ))
}

adam_store_testkit::store_races!(make_stores);
