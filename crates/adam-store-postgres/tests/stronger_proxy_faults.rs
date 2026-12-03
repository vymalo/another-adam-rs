//! ADR 0095, T3b, layer 2 (faults on the wire): the PostgreSQL store behind a toxiproxy, against the reference model. A request cut, a
//! reply cut (a lost acknowledgement) at every call and at every offset of a commit, and a stall past a deadline.
//! Skipped when `ADAM_TEST_TOXIPROXY_URL` or `ADAM_TEST_POSTGRES_URL` is unset, unless `ADAM_TEST_REQUIRE_TOXIPROXY=1` (or
//! `ADAM_TEST_REQUIRE_DB=1` for the database): then it fails. The proxy listens on `ADAM_TEST_POSTGRES_PROXY_PORT` (15432) and
//! forwards to `ADAM_TEST_POSTGRES_UPSTREAM` (the database's own address by default).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_store_postgres::PgStore;
use adam_store_testkit::proxy::{Wired, route};

async fn make_wired() -> Option<Wired> {
    let route = route("postgres", "ADAM_TEST_POSTGRES_URL", 15432).await?;
    let config = adam_postgres::PgConfig::parse(&route.url).expect("DATABASE_URL");
    let pool = config.pool(2).expect("pool");
    let prefix = std::env::var("ADAM_TEST_TABLE_PREFIX").unwrap_or_else(|_| "adam_test_".into());
    let store = PgStore::from_pool(pool)
        .with_table_prefix(&prefix)
        .expect("prefix");
    Some(Wired {
        through: Arc::new(store),
        proxy: route.proxy,
    })
}

adam_store_testkit::store_proxy_faults!(make_wired);
