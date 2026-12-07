//! P7 of [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md):
//! the purge, the blob sweep and the body collection are functions that do **one batch** per call.
//! The loop that repeats a batch stays in Rust (ADR 0082, decision 6), and
//! `a_committing_procedure_cannot_run_in_the_transaction_the_timeout_opens` is why: a procedure
//! that `COMMIT`s between batches runs only as a top-level `CALL` outside a transaction, and the
//! store runs every statement inside one when it has a statement timeout (`SET LOCAL`).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use adam_core::store::now;
use adam_core::{BlobId, BodyRow, BodyWrite, NewRun, RunId, RunStatus, RunUpdate, Store};
use adam_store_postgres::PgStore;
use deadpool_postgres::Pool;
use serde_json::{Value, json};
use uuid::Uuid;

async fn store(label: &str) -> Option<(PgStore, Pool, String)> {
    let url = support::test_url()?;
    let pool = support::pool(&url, 4);
    let p = format!(
        "adam_{label}_{}_",
        &Uuid::new_v4().simple().to_string()[..12]
    );
    let store = PgStore::from_pool(pool.clone())
        .with_table_prefix(&p)
        .unwrap();
    store.migrate().await.unwrap();
    Some((store, pool, p))
}

fn digest() -> BlobId {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    BlobId::from_sha256(&bytes)
}

/// A run of `agent` that finished, referencing `blob`.
async fn finished(store: &PgStore, agent: &str, blob: Option<&BlobId>) -> RunId {
    let run = store
        .create_run(NewRun::new(agent, json!({"n": 0})))
        .await
        .unwrap();
    let mut update = RunUpdate::new(RunStatus::Done, json!({"n": 1}));
    if let Some(blob) = blob {
        update = update.blobs(vec![blob.clone()]);
    }
    store.commit_run(run.id, 1, update).await.unwrap();
    run.id
}

/// A batch is `limit` runs and then the blobs those runs freed, in one call; the loop that repeats
/// it (the store's `purge_finished`) removes everything and counts the runs.
#[tokio::test]
async fn a_purge_call_is_one_batch_of_runs_and_the_blobs_they_freed() {
    let Some((store, pool, p)) = store("pg1").await else {
        return;
    };
    let agent = format!("pg-{}", &Uuid::new_v4().simple().to_string()[..12]);
    let before = now() + jiff::SignedDuration::from_secs(3600);
    let blobs: Vec<BlobId> = (0..5).map(|_| digest()).collect();
    for blob in &blobs {
        store.put_blob(blob, b"bytes").await.unwrap();
    }
    let runs: Vec<RunId> = {
        let mut runs = Vec::new();
        for blob in &blobs {
            runs.push(finished(&store, &agent, Some(blob)).await);
        }
        runs
    };
    // An unfinished run of the agent and a finished run of another agent stay.
    let open = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .unwrap();
    let other = finished(&store, "someone-else", None).await;

    let client = pool.get().await.unwrap();
    let call = format!(
        "SELECT purged_runs, purged_blobs FROM {p}purge_finished($1, $2::timestamptz, 2::bigint)"
    );
    let before_ts = before.0;
    let row = client
        .query_one(&call, &[&agent, &before_ts])
        .await
        .unwrap();
    let (r, b): (i64, i64) = (row.get(0), row.get(1));
    assert_eq!(
        (r, b),
        (2, 2),
        "two runs, then the two blobs only they referenced"
    );
    let row = client
        .query_one(&call, &[&agent, &before_ts])
        .await
        .unwrap();
    assert_eq!((row.get::<_, i64>(0), row.get::<_, i64>(1)), (2, 2));
    let row = client
        .query_one(&call, &[&agent, &before_ts])
        .await
        .unwrap();
    assert_eq!((row.get::<_, i64>(0), row.get::<_, i64>(1)), (1, 1));
    let row = client
        .query_one(&call, &[&agent, &before_ts])
        .await
        .unwrap();
    assert_eq!((row.get::<_, i64>(0), row.get::<_, i64>(1)), (0, 0));
    for run in &runs {
        assert!(store.load_run(*run).await.unwrap().is_none());
    }
    assert!(store.load_run(open.id).await.unwrap().is_some());
    assert!(store.load_run(other).await.unwrap().is_some());
    for blob in &blobs {
        assert!(!store.blob_stored(blob).await.unwrap());
    }

    // The store's loop: many batches, the runs counted, nothing referenced removed.
    let kept = digest();
    store.put_blob(&kept, b"kept").await.unwrap();
    let mut all = Vec::new();
    for _ in 0..7 {
        all.push(finished(&store, &agent, Some(&kept)).await);
    }
    assert_eq!(store.purge_finished(&agent, before).await.unwrap(), 7);
    assert!(
        !store.blob_stored(&kept).await.unwrap(),
        "its last reference went with the last run"
    );
    // Nothing of the other agent was touched, and the blob sweep alone answers its count.
    assert!(store.load_run(other).await.unwrap().is_some());
    let loose = digest();
    store.put_blob(&loose, b"loose").await.unwrap();
    assert_eq!(store.purge_blobs(before).await.unwrap(), 1);
}

/// `gc_body` removes the generations other than the one kept that are older than the cutoff.
#[tokio::test]
async fn gc_body_keeps_the_named_generation() {
    let Some((store, pool, p)) = store("pg2").await else {
        return;
    };
    let run = store
        .create_run(NewRun::new("gc", json!({})))
        .await
        .unwrap();
    let rows = |tag: &str| -> Vec<BodyRow> {
        (0..3)
            .map(|idx| BodyRow {
                idx: idx as u32,
                message: json!({"tag": tag, "idx": idx}),
            })
            .collect()
    };
    let head = || -> Value { json!({"v": 5, "body": {}}) };
    let (old, new) = (Uuid::new_v4(), Uuid::new_v4());
    for (version, generation, tag) in [(1, old, "old"), (2, new, "new")] {
        store
            .commit_run(
                run.id,
                version,
                RunUpdate::new(RunStatus::Runnable, Value::Null)
                    .head(head())
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: rows(tag),
                        writer: Uuid::new_v4(),
                    }),
            )
            .await
            .unwrap();
    }
    let future = now() + jiff::SignedDuration::from_secs(7200);
    // Too recent for a cutoff in the past: nothing goes.
    assert_eq!(
        store
            .gc_body(run.id, new, now() - jiff::SignedDuration::from_secs(3600))
            .await
            .unwrap(),
        0
    );
    assert_eq!(store.gc_body(run.id, new, future).await.unwrap(), 3);
    assert_eq!(store.body_list(run.id, old).await.unwrap().len(), 0);
    assert_eq!(store.body_list(run.id, new).await.unwrap().len(), 3);
    let left: i64 = support::scalar(
        &pool,
        &format!("SELECT count(*) FROM {p}body WHERE run_id = $1"),
        &[&run.id.0],
    )
    .await;
    assert_eq!(left, 3);
}

/// ADR 0082, decision 6, shown: a procedure that `COMMIT`s runs as a top-level `CALL` through the
/// driver's extended protocol when nothing opened a transaction, and is refused (`2D000`) inside
/// one. The store opens one around each statement when `statement_timeout_ms` is set, and a
/// transaction-mode pooler may hold one too, so the sweep's loop, which commits between batches,
/// stays in Rust.
#[tokio::test]
async fn a_committing_procedure_cannot_run_in_the_transaction_the_timeout_opens() {
    let Some(url) = support::test_url() else {
        return;
    };
    let pool = support::pool(&url, 2);
    let p = format!("adam_pc_{}_", &Uuid::new_v4().simple().to_string()[..12]);
    support::exec(
        &pool,
        &format!(
            "CREATE TABLE {p}t (n int);
             CREATE PROCEDURE {p}sweep() LANGUAGE plpgsql AS $$
             BEGIN INSERT INTO {p}t VALUES (1); COMMIT; INSERT INTO {p}t VALUES (2); END $$"
        ),
    )
    .await;
    let mut client = pool.get().await.unwrap();
    // Outside a transaction (no timeout, no pooler in transaction mode): it works.
    client
        .execute(&format!("CALL {p}sweep()"), &[])
        .await
        .expect("a top-level CALL through the extended protocol may commit");
    let n: i64 = support::scalar(&pool, &format!("SELECT count(*) FROM {p}t"), &[]).await;
    assert_eq!(n, 2);
    // Inside the transaction `SET LOCAL statement_timeout` needs: refused.
    let tx = client.transaction().await.unwrap();
    tx.batch_execute("SET LOCAL statement_timeout = 1000")
        .await
        .unwrap();
    let err = tx
        .execute(&format!("CALL {p}sweep()"), &[])
        .await
        .expect_err("a procedure cannot commit inside a transaction block");
    assert_eq!(
        err.code().map(tokio_postgres::error::SqlState::code),
        Some("2D000"),
        "{err}"
    );
    drop(tx);
    support::exec(
        &pool,
        &format!("DROP PROCEDURE {p}sweep(); DROP TABLE {p}t"),
    )
    .await;
}

/// The sweep never waits for a run another sweeper (or a delivery) holds: with one finished run
/// locked by an open transaction, a purge returns at once with the others gone and that one kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_purge_skips_a_run_another_transaction_holds() {
    let Some((store, pool, p)) = store("pg3").await else {
        return;
    };
    let agent = format!("pg-{}", &Uuid::new_v4().simple().to_string()[..12]);
    let held = finished(&store, &agent, None).await;
    let free = finished(&store, &agent, None).await;
    let mut holder = pool.get().await.unwrap();
    let tx = holder.transaction().await.unwrap();
    tx.query(
        &format!("SELECT 1 FROM {p}runs WHERE id = $1 FOR UPDATE"),
        &[&held.0],
    )
    .await
    .unwrap();
    let before = now() + jiff::SignedDuration::from_secs(3600);
    let purged = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        store.purge_finished(&agent, before),
    )
    .await
    .expect("a purge must not wait for a locked run")
    .unwrap();
    assert_eq!(purged, 1);
    assert!(store.load_run(free).await.unwrap().is_none());
    assert!(store.load_run(held).await.unwrap().is_some());
    tx.commit().await.unwrap();
    assert_eq!(store.purge_finished(&agent, before).await.unwrap(), 1);
}

/// Two generations of one run (the head names the second); the cutoff a call passes decides which
/// of them is old enough.
async fn run_with_two_generations(store: &PgStore, agent: &str) -> (RunId, Uuid) {
    let run = store
        .create_run(NewRun::new(agent, json!({})))
        .await
        .unwrap();
    let (old, new) = (Uuid::new_v4(), Uuid::new_v4());
    for (version, generation) in [(1, old), (2, new)] {
        store
            .commit_run(
                run.id,
                version,
                RunUpdate::new(RunStatus::Runnable, Value::Null)
                    .head(json!({"v": 5, "body": {}}))
                    .body(BodyWrite {
                        generation: Some(generation),
                        rows: vec![BodyRow {
                            idx: 0,
                            message: json!({"g": version}),
                        }],
                        writer: Uuid::new_v4(),
                    }),
            )
            .await
            .unwrap();
    }
    (run.id, new)
}

/// A body collection that has something to delete takes the run row first, like every write to a
/// run: while a commit's transaction holds the row it waits, then deletes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gc_body_waits_for_the_run_row_lock() {
    let Some((store, pool, p)) = store("pg4").await else {
        return;
    };
    let store = std::sync::Arc::new(store);
    let (run, keep) = run_with_two_generations(&store, "gc-lock").await;
    let mut holder = pool.get().await.unwrap();
    let tx = holder.transaction().await.unwrap();
    tx.query(
        &format!("SELECT 1 FROM {p}runs WHERE id = $1 FOR NO KEY UPDATE"),
        &[&run.0],
    )
    .await
    .unwrap();
    let collector = {
        let store = std::sync::Arc::clone(&store);
        tokio::spawn(async move {
            store
                .gc_body(run, keep, now() + jiff::SignedDuration::from_secs(7200))
                .await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert!(
        !collector.is_finished(),
        "the collection must wait for the run row"
    );
    tx.commit().await.unwrap();
    assert_eq!(collector.await.unwrap().unwrap(), 1);
}

/// A body collection with nothing to delete writes nothing, so it does not take the run row (a
/// lock is a write: an xid and a WAL flush) and does not wait for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn gc_body_with_nothing_to_delete_does_not_take_the_run_row_lock() {
    let Some((store, pool, p)) = store("pg5").await else {
        return;
    };
    let store = std::sync::Arc::new(store);
    let (run, keep) = run_with_two_generations(&store, "gc-nolock").await;
    let mut holder = pool.get().await.unwrap();
    let tx = holder.transaction().await.unwrap();
    tx.query(
        &format!("SELECT 1 FROM {p}runs WHERE id = $1 FOR NO KEY UPDATE"),
        &[&run.0],
    )
    .await
    .unwrap();
    // The cutoff is in the past: no generation is old enough.
    let collected = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        store.gc_body(run, keep, now() - jiff::SignedDuration::from_secs(7200)),
    )
    .await
    .expect("a collection with nothing to delete must not wait for the run row")
    .unwrap();
    assert_eq!(collected, 0);
    tx.commit().await.unwrap();
}
