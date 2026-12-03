//! ADR 0095, T3b, layer 2 (faults on the wire): the MongoDB store behind a toxiproxy, against the reference model. A request cut, a
//! reply cut (a lost acknowledgement) at every call and at every offset of a commit (so between the commands of one commit), and a
//! stall past a deadline.
//! Skipped when `ADAM_TEST_TOXIPROXY_URL` or `ADAM_TEST_MONGODB_URI` is unset, unless `ADAM_TEST_REQUIRE_TOXIPROXY=1` (or
//! `ADAM_TEST_REQUIRE_DB=1` for the database): then it fails. The proxy listens on `ADAM_TEST_MONGODB_PROXY_PORT` (17017) and
//! forwards to `ADAM_TEST_MONGODB_UPSTREAM` (the database's own address by default).
//!
//! The proxied client does not retry a read on its own (`retryReads=false`): a read the cut hits fails at once, as the adapter sees it,
//! instead of waiting for the driver's second try; and it selects a server for 3 s at most, which is more than the driver needs to
//! find the server again when the cut is lifted.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_store_mongodb::MongoStore;
use adam_store_testkit::proxy::{Wired, route};

async fn make_wired() -> Option<Wired> {
    let route = route("mongodb", "ADAM_TEST_MONGODB_URI", 17017).await?;
    let uri = format!(
        "{}/?serverSelectionTimeoutMS=3000&retryReads=false",
        route.url.trim_end_matches('/')
    );
    let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let prefix =
        std::env::var("ADAM_TEST_MONGO_COLLECTION_PREFIX").unwrap_or_else(|_| "adam_".into());
    let store = MongoStore::connect(&uri, &db)
        .await
        .expect("connect")
        .with_collection_prefix(&prefix)
        .expect("prefix");
    Some(Wired {
        through: Arc::new(store),
        proxy: route.proxy,
    })
}

adam_store_testkit::store_proxy_faults!(make_wired, between_commands = true);
