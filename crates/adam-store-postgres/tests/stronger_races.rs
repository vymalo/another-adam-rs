//! ADR 0095, T2: the concurrency cases against PostgreSQL. Two stores over two pools of four
//! connections each, against 32 workers. Skipped when `ADAM_TEST_POSTGRES_URL` is unset, unless
//! `ADAM_TEST_REQUIRE_DB=1` (then it fails). `ADAM_TEST_TABLE_PREFIX` names the tables.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::DynStore;
use adam_store_postgres::PgStore;
use adam_store_testkit::races::Stores;

fn handle(config: &adam_postgres::PgConfig, prefix: &str) -> DynStore {
    let pool = config.pool(4).expect("pool");
    Arc::new(
        PgStore::from_pool(pool)
            .with_table_prefix(prefix)
            .expect("prefix"),
    )
}

async fn make_stores() -> Option<Stores> {
    let url = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL")?;
    let config = adam_postgres::PgConfig::parse(&url).expect("DATABASE_URL");
    let prefix = std::env::var("ADAM_TEST_TABLE_PREFIX").unwrap_or_else(|_| "adam_test_".into());
    Some(Stores::new(
        handle(&config, &prefix),
        handle(&config, &prefix),
    ))
}

adam_store_testkit::store_races!(make_stores);
