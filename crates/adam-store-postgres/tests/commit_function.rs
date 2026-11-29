//! The commit and `sched_at` functions beside the conformance suite (ADR 0082 P3, P5; ADR 0094 K1):
//! what the testkit cannot see through the `Store` trait: the stored key, a retry that carries a
//! body and blobs, concurrent retries of one commit, and the `sched_at` rule against the core's.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use adam_core::store::{now, sched_at};
use adam_core::{BlobId, BodyRow, BodyWrite, NewRun, RunStatus, RunUpdate, Store, WriteKey};
use adam_store_postgres::PgStore;
use deadpool_postgres::Pool;
use serde_json::{Value, json};
use uuid::Uuid;

async fn setup(url: &str) -> (Pool, PgStore, String) {
    let pool = support::pool(url, 8);
    let prefix = format!("adam_cf_{}_", &Uuid::new_v4().simple().to_string()[..12]);
    let store = PgStore::from_pool(pool.clone())
        .with_table_prefix(&prefix)
        .unwrap();
    store.migrate().await.unwrap();
    (pool, store, prefix)
}

fn rows(count: usize) -> Vec<BodyRow> {
    (0..count)
        .map(|idx| BodyRow {
            idx: u32::try_from(idx).unwrap(),
            message: json!({"m": idx}),
        })
        .collect()
}

#[tokio::test]
async fn the_key_is_stored_with_the_commit_and_replaced_by_the_next() {
    let Some(url) = support::test_url() else {
        return;
    };
    let (pool, store, p) = setup(&url).await;
    let run = store.create_run(NewRun::new("a", json!({}))).await.unwrap();
    let key = |id: Uuid| format!("SELECT last_write_key FROM {p}runs WHERE id = '{id}'");
    let stored: Option<String> = support::scalar(&pool, &key(run.id.0), &[]).await;
    assert_eq!(stored, None, "a created run has no key");
    store
        .commit_run(
            run.id,
            1,
            RunUpdate::new(RunStatus::Runnable, json!(1)).write_key(WriteKey::new("k1")),
        )
        .await
        .unwrap();
    let stored: Option<String> = support::scalar(&pool, &key(run.id.0), &[]).await;
    assert_eq!(stored.as_deref(), Some("k1"));
    store
        .commit_run(run.id, 2, RunUpdate::new(RunStatus::Runnable, json!(2)))
        .await
        .unwrap();
    let stored: Option<String> = support::scalar(&pool, &key(run.id.0), &[]).await;
    assert_eq!(
        stored, None,
        "a commit without a key clears the previous one"
    );
}

#[tokio::test]
async fn a_retried_commit_with_a_body_and_blobs_writes_nothing_again() {
    let Some(url) = support::test_url() else {
        return;
    };
    let (pool, store, p) = setup(&url).await;
    let run = store.create_run(NewRun::new("a", json!({}))).await.unwrap();
    let writer = Uuid::new_v4();
    let blob = BlobId::from_sha256(&[7u8; 32]);
    let update = || {
        RunUpdate::new(RunStatus::Runnable, Value::Null)
            .head(json!({"v": 5, "body": {}}))
            .body(BodyWrite {
                generation: None,
                rows: rows(3),
                writer,
            })
            .blobs(vec![blob.clone()])
            .write_key(WriteKey::new("attempt-1"))
    };
    let first = store.commit_run(run.id, 1, update()).await.unwrap();
    let count = |table: &str| {
        format!(
            "SELECT count(*) FROM {p}{table} WHERE run_id = '{}'",
            run.id.0
        )
    };
    let body_rows: i64 = support::scalar(&pool, &count("body"), &[]).await;
    assert_eq!(body_rows, 3);
    let again = store.commit_run(run.id, 1, update()).await.unwrap();
    assert_eq!(again, first);
    let body_rows: i64 = support::scalar(&pool, &count("body"), &[]).await;
    let refs: i64 = support::scalar(&pool, &count("run_blob"), &[]).await;
    assert_eq!((body_rows, refs), (3, 1));
    let head = store.load_head(run.id).await.unwrap().unwrap();
    assert_eq!(head.version, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_retries_of_one_commit_land_once() {
    let Some(url) = support::test_url() else {
        return;
    };
    let (_pool, store, _p) = setup(&url).await;
    let store = std::sync::Arc::new(store);
    let run = store.create_run(NewRun::new("a", json!({}))).await.unwrap();
    // Sixteen copies of one intended commit (the same key): the first lands, the rest are its
    // retries and receive the recorded record (the testkit's concurrent case covers sixteen
    // different commits, which leave one winner).
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..16 {
        let store = store.clone();
        tasks.spawn(async move {
            let update = RunUpdate::new(RunStatus::Runnable, json!({"same": true}))
                .write_key(WriteKey::new("one-commit"));
            store.commit_run(run.id, 1, update).await
        });
    }
    let mut results = Vec::new();
    while let Some(result) = tasks.join_next().await {
        results.push(result.unwrap());
    }
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    let versions: Vec<u64> = results
        .iter()
        .map(|r| r.as_ref().unwrap().version)
        .collect();
    assert!(versions.iter().all(|v| *v == 2), "{versions:?}");
    assert_eq!(store.load_run(run.id).await.unwrap().unwrap().version, 2);
}

#[tokio::test]
async fn the_sched_at_function_is_the_cores_rule() {
    let Some(url) = support::test_url() else {
        return;
    };
    let (pool, _store, p) = setup(&url).await;
    let updated = now();
    let wake = adam_core::store::add_ttl(updated, std::time::Duration::from_secs(60));
    for status in [
        RunStatus::Runnable,
        RunStatus::Parked,
        RunStatus::Done,
        RunStatus::Failed,
    ] {
        for wake_at in [None, Some(wake)] {
            let expected = sched_at(status, wake_at, updated).map(|t| t.0);
            let got: Option<jiff::Timestamp> = support::scalar(
                &pool,
                &format!("SELECT {p}sched_at($1::text, $2::timestamptz, $3::timestamptz)"),
                &[&status.as_str(), &wake_at.map(|t| t.0), &updated.0],
            )
            .await;
            assert_eq!(got, expected, "{status:?} wake {wake_at:?}");
        }
    }
}
