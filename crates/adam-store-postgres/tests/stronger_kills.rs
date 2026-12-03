//! ADR 0095, T3b, layer 3 (kills): the PostgreSQL store. A backend terminated while a store function waits on a lock, a statement that
//! waits past the statement timeout, the server killed after acknowledged commits, and a client process killed in the middle of a commit.
//! Needs the database's own container: `ADAM_TEST_POSTGRES_CONTAINER` names it (the tests kill and start it, so it is the test's, not a
//! shared one). Skipped without it, unless `ADAM_TEST_REQUIRE_TOXIPROXY=1`; skipped without `ADAM_TEST_POSTGRES_URL`, unless
//! `ADAM_TEST_REQUIRE_DB=1`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_core::{DynStore, NewRun, RunStatus, RunUpdate, Store, StoreError, WriteKey};
use adam_error::{Classify, ErrorClass};
use adam_store_postgres::PgStore;
use serde_json::json;
use tokio_postgres::NoTls;

fn prefix() -> String {
    std::env::var("ADAM_TEST_TABLE_PREFIX").unwrap_or_else(|_| "adam_test_".into())
}

async fn make_store() -> Option<DynStore> {
    let url = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL")?;
    let config = adam_postgres::PgConfig::parse(&url).expect("DATABASE_URL");
    let store = PgStore::from_pool(config.pool(4).expect("pool"))
        .with_table_prefix(&prefix())
        .expect("prefix");
    Some(Arc::new(store))
}

adam_store_testkit::store_kill_faults!(make_store, container = "ADAM_TEST_POSTGRES_CONTAINER");

/// A connection of the test's own that holds the row lock of `run` until it is dropped or rolled back.
struct Holder {
    client: tokio_postgres::Client,
}

impl Holder {
    async fn lock(url: &str, run: adam_core::RunId) -> Self {
        let (client, connection) = tokio_postgres::connect(url, NoTls).await.expect("connect");
        tokio::spawn(connection);
        client.batch_execute("BEGIN").await.expect("begin");
        let table = format!("{}runs", prefix());
        client
            .execute(
                &format!("SELECT 1 FROM {table} WHERE id = $1 FOR UPDATE"),
                &[&run.0],
            )
            .await
            .expect("lock the row");
        Self { client }
    }

    /// The pids of the other backends of this database that wait on a lock.
    async fn waiters(&self) -> Vec<i32> {
        self.client
            .query(
                "SELECT pid FROM pg_stat_activity
                  WHERE datname = current_database() AND pid <> pg_backend_pid()
                    AND wait_event_type = 'Lock'",
                &[],
            )
            .await
            .expect("pg_stat_activity")
            .iter()
            .map(|r| r.get(0))
            .collect()
    }

    async fn release(self) {
        self.client
            .batch_execute("ROLLBACK")
            .await
            .expect("rollback");
    }
}

fn update(i: u64) -> RunUpdate {
    RunUpdate::new(RunStatus::Runnable, json!({ "i": i }))
        .write_key(WriteKey::new(format!("lock-{i}")))
}

/// Wait until exactly one backend waits on a lock, and say which.
async fn the_waiter(holder: &Holder) -> i32 {
    for _ in 0..60 {
        let waiters = holder.waiters().await;
        if let [pid] = waiters[..] {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("no single backend waited on the row lock within 15 s");
}

/// A backend terminated while a store function waits on a lock: the call fails with a class a caller retries, the run is as it was, and
/// the pool works at once (ADR 0095, T3b: a state before or after, never torn; the pool recovers).
#[tokio::test]
async fn a_backend_terminated_while_a_function_waits_on_a_lock_is_survived() {
    let Some(store) = make_store().await else {
        return;
    };
    let url = std::env::var("ADAM_TEST_POSTGRES_URL").expect("set: make_store returned a store");
    store.migrate().await.expect("migrate");
    let run = store
        .create_run(NewRun::new(
            format!("kill-lock-{}", uuid::Uuid::new_v4().simple()),
            json!({}),
        ))
        .await
        .expect("create_run");
    let holder = Holder::lock(&url, run.id).await;
    let waiting = {
        let store = store.clone();
        tokio::spawn(async move { store.commit_run(run.id, 1, update(1)).await })
    };
    let pid = the_waiter(&holder).await;
    let terminated: bool = holder
        .client
        .query_one("SELECT pg_terminate_backend($1)", &[&pid])
        .await
        .expect("pg_terminate_backend")
        .get(0);
    assert!(terminated, "the backend {pid} was not terminated");

    let err = tokio::time::timeout(Duration::from_secs(30), waiting)
        .await
        .expect("the call of a terminated backend must end")
        .expect("the task")
        .expect_err("the backend that ran the commit was terminated");
    assert!(
        matches!(err, StoreError::Backend { .. }) && err.is_retryable(),
        "a terminated backend is a backend failure a caller retries, class {:?}: {err}",
        err.class()
    );
    holder.release().await;

    // The state is the one before the commit: nothing of it was applied.
    // The pool recovers: the connection of the terminated backend may be handed out once before the pool sees it closed
    // (`RecyclingMethod::Fast` asks the client whether it is closed, and the client learns it a moment after the call that met the
    // termination has returned), so the first call may fail. It must fail with a class a caller retries, and the retry must work.
    let mut failures = 0;
    let after = loop {
        match store.load_run(run.id).await {
            Ok(found) => break found.expect("the run"),
            Err(e) => {
                assert!(
                    e.is_retryable(),
                    "a call on a closed connection has class {:?}: {e}",
                    e.class()
                );
                failures += 1;
                assert!(
                    failures <= 2,
                    "the pool still hands out a closed connection after {failures} failures"
                );
            }
        }
    };
    eprintln!(
        "after the terminated backend, {failures} call(s) met the closed connection before the pool recovered"
    );
    assert_eq!(
        (after.version, after.state),
        (1, json!({})),
        "a terminated function left a state"
    );
    // The retry applies once: the retry, with the same write key, applies once.
    let done = store
        .commit_run(run.id, 1, update(1))
        .await
        .expect("the retry after a terminated backend");
    assert_eq!(done.version, 2);
    let again = store
        .commit_run(run.id, 1, update(1))
        .await
        .expect("the key answers the record");
    assert_eq!(
        again.version, 2,
        "a retry with the same write key changes nothing"
    );
    assert_eq!(store.load_run(run.id).await.unwrap().unwrap().version, 2);
}

/// A statement that waits on a lock past the statement timeout is cancelled by the server: the call fails with a class a caller retries,
/// the run is as it was, the pool works once the lock is gone.
#[tokio::test]
async fn a_statement_that_waits_past_the_statement_timeout_is_cancelled_and_leaves_no_state() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let config = adam_postgres::PgConfig::parse(&url).expect("DATABASE_URL");
    let mut settings = adam_postgres::PoolSettings::with_max(2);
    settings.statement_timeout_ms = 500;
    let store = PgStore::from_settings(config, None, &settings)
        .expect("settings")
        .with_table_prefix(&prefix())
        .expect("prefix");
    store.migrate().await.expect("migrate");
    let run = store
        .create_run(NewRun::new(
            format!("kill-timeout-{}", uuid::Uuid::new_v4().simple()),
            json!({}),
        ))
        .await
        .expect("create_run");
    let holder = Holder::lock(&url, run.id).await;
    let started = std::time::Instant::now();
    let err = tokio::time::timeout(
        Duration::from_secs(30),
        store.commit_run(run.id, 1, update(1)),
    )
    .await
    .expect("a statement timeout of 500 ms ends the call well before 30 s")
    .expect_err("the lock is held past the statement timeout");
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(400),
        "it ended after {waited:?}, before the timeout"
    );
    assert!(
        err.is_retryable() && err.class() == ErrorClass::Transient,
        "a statement cancelled by the timeout has class {:?}: {err}",
        err.class()
    );
    holder.release().await;
    let after = store.load_run(run.id).await.unwrap().unwrap();
    assert_eq!(
        (after.version, after.state),
        (1, json!({})),
        "a cancelled function left a state"
    );
    let done = store
        .commit_run(run.id, 1, update(1))
        .await
        .expect("the pool works once the lock is gone");
    assert_eq!(done.version, 2);
}
