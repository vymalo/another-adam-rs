//! L1 of [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md):
//! the cases that hold the database's own serialisation: a version compare-and-swap with one
//! winner, a lease with one owner, a claim that never waits for a row another claimer holds, the
//! run row locked *before* anything is written, and the lock mode each write function takes.
//!
//! Every lock the review adds has a case here that fails when the lock is removed on purpose; the
//! mutation list is on the 0094 agent page. A case that needs a transaction held open drives the
//! function by hand on a pooled connection (`BEGIN`, the call, a probe from another connection,
//! `COMMIT`); the probe uses `NOWAIT`, so a conflict is an immediate `55P03`, not a wait.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use std::sync::Arc;
use std::time::Duration;

use adam_core::store::now;
use adam_core::{
    BodyRow, BodyWrite, ClaimScope, NewPushConfig, NewRun, PushProgress, PushState, RunId,
    RunStatus, RunUpdate, Store, StoreError, WriteKey,
};
use adam_store_postgres::PgStore;
use deadpool_postgres::Pool;
use serde_json::{Value, json};
use tokio_postgres::error::SqlState;
use uuid::Uuid;

const TASKS: usize = 16;
const ROUNDS: usize = 5;

async fn store(label: &str, connections: usize) -> Option<(PgStore, Pool, String)> {
    let url = support::test_url()?;
    let pool = support::pool(&url, connections);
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

fn agent() -> String {
    format!("cc-{}", &Uuid::new_v4().simple().to_string()[..12])
}

async fn run_of(store: &PgStore, agent: &str) -> RunId {
    store
        .create_run(NewRun::new(agent, json!({"n": 0})))
        .await
        .unwrap()
        .id
}

fn body(writer: Uuid, tag: usize, rows: usize) -> BodyWrite {
    BodyWrite {
        generation: None,
        rows: (0..rows)
            .map(|idx| BodyRow {
                idx: u32::try_from(idx).unwrap(),
                message: json!({"by": tag, "idx": idx}),
            })
            .collect(),
        writer,
    }
}

fn head() -> Value {
    json!({"v": 5, "turns": 1, "body": {}})
}

/// Sixteen tasks commit the same version of one run, each with its own state, key, body rows and
/// blob: exactly one wins; every other gets `Conflict` with the version that won; the run holds
/// the winner's state and only the winner's body rows (a loser writes nothing).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_commits_single_winner() {
    let Some((store, pool, p)) = store("ccw", TASKS).await else {
        return;
    };
    let store = Arc::new(store);
    let agent = agent();
    for round in 0..ROUNDS {
        let run = run_of(&store, &agent).await;
        let mut tasks = Vec::new();
        for task in 0..TASKS {
            let store = Arc::clone(&store);
            tasks.push(tokio::spawn(async move {
                let update = RunUpdate::new(RunStatus::Runnable, json!({"winner": task}))
                    .head(head())
                    .body(body(Uuid::new_v4(), task, 3))
                    .write_key(WriteKey::new(format!("task-{task}")));
                (task, store.commit_run(run, 1, update).await)
            }));
        }
        let mut winners = Vec::new();
        for task in tasks {
            let (n, result) = task.await.unwrap();
            match result {
                Ok(record) => {
                    assert_eq!(record.version, 2);
                    winners.push(n);
                }
                Err(StoreError::Conflict {
                    expected, actual, ..
                }) => assert_eq!((expected, actual), (1, 2), "round {round}, task {n}"),
                Err(other) => panic!("round {round}, task {n}: {other:?}"),
            }
        }
        assert_eq!(
            winners.len(),
            1,
            "round {round}: one winner, got {winners:?}"
        );
        let stored = store.load_run(run).await.unwrap().unwrap();
        assert_eq!(stored.version, 2);
        let winner = winners[0];
        let generation: Uuid = support::scalar(
            &pool,
            &format!("SELECT generation FROM {p}body WHERE run_id = $1 LIMIT 1"),
            &[&run.0],
        )
        .await;
        let rows = store.body_list(run, generation).await.unwrap();
        assert_eq!(rows.len(), 3, "round {round}: only the winner's rows");
        assert!(rows.iter().all(|row| row.message["by"] == json!(winner)));
        let all: i64 = support::scalar(
            &pool,
            &format!("SELECT count(*) FROM {p}body WHERE run_id = $1"),
            &[&run.0],
        )
        .await;
        assert_eq!(all, 3, "round {round}: a loser left rows behind");
    }
}

/// Sixteen workers claim one due run at once: exactly one owns its lease.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_claimers_never_both_own_a_lease() {
    let Some((store, _pool, _p)) = store("ccl", TASKS).await else {
        return;
    };
    let store = Arc::new(store);
    for round in 0..ROUNDS * 4 {
        let agent = agent();
        let run = run_of(&store, &agent).await;
        let at = now() + jiff::SignedDuration::from_secs(1);
        let mut tasks = Vec::new();
        for worker in 0..TASKS {
            let store = Arc::clone(&store);
            let agent = agent.clone();
            tasks.push(tokio::spawn(async move {
                store
                    .claim_due(
                        &[agent],
                        &format!("w{worker}"),
                        ClaimScope::Any,
                        &[],
                        at,
                        Duration::from_secs(60),
                        1,
                    )
                    .await
                    .unwrap()
            }));
        }
        let mut owners = Vec::new();
        for task in tasks {
            for lease in task.await.unwrap() {
                assert_eq!(lease.run.id, run);
                owners.push(lease.worker);
            }
        }
        assert_eq!(owners.len(), 1, "round {round}: owners {owners:?}");
        let until = store.lease_until(run).await.unwrap();
        assert!(until.is_some());
        assert!(
            store
                .renew_lease(run, &owners[0], at, Duration::from_secs(60))
                .await
                .unwrap(),
            "the one owner renews"
        );
    }
}

/// A claim never waits for a row another claimer holds: with one due run locked by an open
/// transaction, a second claim returns the other one at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_claim_skips_a_run_another_claim_holds() {
    let Some((store, pool, p)) = store("ccs", 4).await else {
        return;
    };
    let agent = agent();
    let first = run_of(&store, &agent).await;
    let second = run_of(&store, &agent).await;
    let at = now() + jiff::SignedDuration::from_secs(1);
    // The holder: a claim of one run inside a transaction that stays open.
    let mut holder = pool.get().await.unwrap();
    let tx = holder.transaction().await.unwrap();
    let held: Vec<tokio_postgres::Row> = tx
        .query(
            &format!(
                "SELECT id FROM {p}claim_due(ARRAY[$1::text], 'holder', false, ARRAY[]::uuid[], $2::timestamptz, $2::timestamptz + interval '1 minute', 1::bigint)"
            ),
            &[&agent, &at.0],
        )
        .await
        .unwrap();
    assert_eq!(held.len(), 1);
    let held_id: Uuid = held[0].get(0);
    let other = if held_id == first.0 { second } else { first };
    let claimed = tokio::time::timeout(
        Duration::from_secs(3),
        store.claim_due(
            std::slice::from_ref(&agent),
            "second",
            ClaimScope::Any,
            &[],
            at,
            Duration::from_secs(60),
            1,
        ),
    )
    .await
    .expect("a claim must not wait for a row another claim holds")
    .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].run.id, other);
    tx.commit().await.unwrap();
}

/// A held commit (an open transaction that has bumped the version) makes a second commit of the
/// same version wait **at the run row's lock, before it writes anything**; when the first commits
/// the second reads the new version and answers `Conflict`, with no body row of its own.
///
/// The case that fails when the lock is taken after the body is written: the second commit would
/// read the old version, write its rows, and find no row to update (`AD003`, a `Corrupt` error).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_commit_locks_the_run_before_it_writes() {
    let Some((store, pool, p)) = store("ccf", 4).await else {
        return;
    };
    let store = Arc::new(store);
    let run = run_of(&store, &agent()).await;
    let mut holder = pool.get().await.unwrap();
    let tx = holder.transaction().await.unwrap();
    tx.query_one(
        &format!(
            "SELECT outcome FROM {p}commit_run($1, 1, 'runnable', '{{}}', NULL, now(), NULL, NULL, false, NULL, NULL, 0, '{{}}', '{{}}', '{{}}')"
        ),
        &[&run.0],
    )
    .await
    .unwrap();
    let second = {
        let store = Arc::clone(&store);
        tokio::spawn(async move {
            let update = RunUpdate::new(RunStatus::Runnable, json!({"second": true}))
                .head(head())
                .body(body(Uuid::new_v4(), 2, 4));
            store.commit_run(run, 1, update).await
        })
    };
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(
        !second.is_finished(),
        "the second commit must wait for the first's lock"
    );
    tx.commit().await.unwrap();
    match second.await.unwrap() {
        Err(StoreError::Conflict {
            expected, actual, ..
        }) => assert_eq!((expected, actual), (1, 2)),
        other => panic!("the second commit must lose cleanly: {other:?}"),
    }
    let rows: i64 = support::scalar(
        &pool,
        &format!("SELECT count(*) FROM {p}body WHERE run_id = $1"),
        &[&run.0],
    )
    .await;
    assert_eq!(rows, 0, "the loser wrote body rows");
}

fn progress(n: i64) -> PushProgress {
    PushProgress {
        state: PushState::Active,
        cursor: json!({"after": n}),
        attempts: 0,
        last_error: None,
        next_attempt_at: now(),
    }
}

async fn push_config(store: &PgStore, agent: &str) -> RunId {
    let run = run_of(store, agent).await;
    store
        .push_put(NewPushConfig {
            run,
            id: "cfg".to_owned(),
            agent: agent.to_owned(),
            owner: "owner".to_owned(),
            config: json!({}),
            cursor: json!({}),
        })
        .await
        .unwrap();
    run
}

/// Sixteen deliveries commit the same version of one push configuration: one wins, the rest are
/// `Conflict` with the winner's version. Sixteen workers claim one due configuration: one owns it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn push_commits_and_claims_have_one_winner() {
    let Some((store, _pool, _p)) = store("ccp", TASKS).await else {
        return;
    };
    let store = Arc::new(store);
    for round in 0..ROUNDS {
        let agent = agent();
        let run = push_config(&store, &agent).await;
        let mut tasks = Vec::new();
        for task in 0..TASKS {
            let store = Arc::clone(&store);
            tasks.push(tokio::spawn(async move {
                store
                    .push_commit(run, "cfg", 1, progress(i64::try_from(task).unwrap()))
                    .await
            }));
        }
        let (mut won, mut lost) = (0, 0);
        for task in tasks {
            match task.await.unwrap() {
                Ok(record) => {
                    assert_eq!(record.version, 2);
                    won += 1;
                }
                Err(StoreError::Conflict {
                    expected, actual, ..
                }) => {
                    assert_eq!((expected, actual), (1, 2));
                    lost += 1;
                }
                Err(other) => panic!("round {round}: {other:?}"),
            }
        }
        assert_eq!((won, lost), (1, TASKS - 1), "round {round}");
    }
    for round in 0..ROUNDS {
        let agent = agent();
        let run = push_config(&store, &agent).await;
        let mut tasks = Vec::new();
        for worker in 0..TASKS {
            let store = Arc::clone(&store);
            let agent = agent.clone();
            tasks.push(tokio::spawn(async move {
                store
                    .push_claim_due(
                        &[agent],
                        &format!("w{worker}"),
                        now() + jiff::SignedDuration::from_secs(1),
                        Duration::from_secs(60),
                        1,
                    )
                    .await
                    .unwrap()
            }));
        }
        let mut claimed = 0;
        for task in tasks {
            for record in task.await.unwrap() {
                assert_eq!(record.run, run);
                claimed += 1;
            }
        }
        assert_eq!(claimed, 1, "round {round}");
    }
}

/// The push twin of [`a_commit_locks_the_run_before_it_writes`]: a delivery that finds the row
/// locked waits at the lock and then reports the version that won; it never reaches its update.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_push_commit_locks_its_row_first() {
    let Some((store, pool, p)) = store("ccq", 4).await else {
        return;
    };
    let store = Arc::new(store);
    let run = push_config(&store, &agent()).await;
    let mut holder = pool.get().await.unwrap();
    let tx = holder.transaction().await.unwrap();
    tx.query_one(
        &format!(
            "SELECT outcome FROM {p}push_commit($1, 'cfg', 1, 'active', '{{}}', 0, NULL, now(), now())"
        ),
        &[&run.0],
    )
    .await
    .unwrap();
    let second = {
        let store = Arc::clone(&store);
        tokio::spawn(async move { store.push_commit(run, "cfg", 1, progress(9)).await })
    };
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(
        !second.is_finished(),
        "the second commit must wait for the first's lock"
    );
    tx.commit().await.unwrap();
    match second.await.unwrap() {
        Err(StoreError::Conflict {
            expected, actual, ..
        }) => assert_eq!((expected, actual), (1, 2)),
        other => panic!("the second push commit must lose cleanly: {other:?}"),
    }
}

/// Whether `probe` (a `SELECT .. FOR <mode> NOWAIT` of one row) is refused as `55P03` while the
/// holder's transaction is open.
async fn blocked(pool: &Pool, probe: &str, id: &Uuid) -> bool {
    let mut client = pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let result = tx.query(probe, &[id]).await;
    let _ = tx.rollback().await;
    match result {
        Ok(_) => false,
        Err(err) if err.code() == Some(&SqlState::LOCK_NOT_AVAILABLE) => true,
        Err(err) => panic!("{probe}: {err}"),
    }
}

/// The lock mode each write function takes on its row, by what it blocks. Inside an open
/// transaction the function runs; another connection then probes the row with `NOWAIT`:
///
/// * a write to a run (commit, renew, release, claim) holds `FOR NO KEY UPDATE`: it blocks another
///   `FOR NO KEY UPDATE` and does **not** block `FOR KEY SHARE`, so a journal append (whose foreign
///   key takes `KEY SHARE`) never waits for a commit;
/// * a journal append holds `FOR KEY SHARE`: it blocks neither a commit's `NO KEY UPDATE` nor
///   another append, and it does block `FOR UPDATE`;
/// * a push commit and a push claim hold `FOR NO KEY UPDATE` on the configuration.
///
/// A function that took `FOR UPDATE` instead fails the `KEY SHARE` probe.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_write_function_takes_the_weakest_lock_that_serialises_it() {
    let Some((store, pool, p)) = store("ccm", 6).await else {
        return;
    };
    let agent = agent();
    let at = now() + jiff::SignedDuration::from_secs(1);
    let run_probe = |mode: &str| format!("SELECT 1 FROM {p}runs WHERE id = $1 FOR {mode} NOWAIT");
    let push_probe =
        |mode: &str| format!("SELECT 1 FROM {p}push WHERE run_id = $1 FOR {mode} NOWAIT");
    let calls: Vec<(&str, String)> = vec![
        (
            "commit_run",
            format!(
                "SELECT outcome FROM {p}commit_run($1, 1, 'runnable', '{{}}', NULL, now(), NULL, NULL, false, NULL, NULL, 0, '{{}}', '{{}}', '{{}}')"
            ),
        ),
        (
            "renew_lease",
            format!("SELECT {p}renew_lease($1, 'w', now(), now() + interval '1 minute')"),
        ),
        ("release_lease", format!("SELECT {p}release_lease($1, 'w')")),
    ];
    for (name, call) in &calls {
        let run = run_of(&store, &agent).await;
        // A lease for `w`, so renew and release have a row to change.
        let leased = store
            .claim_due(
                std::slice::from_ref(&agent),
                "w",
                ClaimScope::Any,
                &[],
                at,
                Duration::from_secs(60),
                10,
            )
            .await
            .unwrap();
        assert!(leased.iter().any(|lease| lease.run.id == run));
        let mut holder = pool.get().await.unwrap();
        let tx = holder.transaction().await.unwrap();
        tx.query(call.as_str(), &[&run.0]).await.unwrap();
        assert!(
            !blocked(&pool, &run_probe("KEY SHARE"), &run.0).await,
            "{name} blocks a foreign-key check (it took more than FOR NO KEY UPDATE)"
        );
        assert!(
            blocked(&pool, &run_probe("NO KEY UPDATE"), &run.0).await,
            "{name} did not lock the run row"
        );
        tx.rollback().await.unwrap();
    }

    // A claim: the claimed run is held `FOR NO KEY UPDATE`.
    let agent2 = self::agent();
    let run = run_of(&store, &agent2).await;
    let mut holder = pool.get().await.unwrap();
    let tx = holder.transaction().await.unwrap();
    tx.query(
        &format!(
            "SELECT id FROM {p}claim_due(ARRAY[$1::text], 'w', false, ARRAY[]::uuid[], $2::timestamptz, $2::timestamptz + interval '1 minute', 1::bigint)"
        ),
        &[&agent2, &at.0],
    )
    .await
    .unwrap();
    assert!(
        !blocked(&pool, &run_probe("KEY SHARE"), &run.0).await,
        "claim_due blocks KEY SHARE"
    );
    assert!(
        blocked(&pool, &run_probe("NO KEY UPDATE"), &run.0).await,
        "claim_due did not lock"
    );
    tx.rollback().await.unwrap();

    // A journal append: `KEY SHARE`, so a commit's `NO KEY UPDATE` goes through.
    let run = run_of(&store, &self::agent()).await;
    let mut holder = pool.get().await.unwrap();
    let tx = holder.transaction().await.unwrap();
    tx.query(
        &format!("SELECT seq FROM {p}journal_put($1, 0, 'step', true, '{{}}', NULL, now())"),
        &[&run.0],
    )
    .await
    .unwrap();
    assert!(
        !blocked(&pool, &run_probe("NO KEY UPDATE"), &run.0).await,
        "a journal append blocks a commit"
    );
    assert!(
        blocked(&pool, &run_probe("UPDATE"), &run.0).await,
        "a journal append left the run row unlocked"
    );
    tx.rollback().await.unwrap();

    // The push functions lock the configuration, in the weak mode.
    let run = push_config(&store, &self::agent()).await;
    let mut holder = pool.get().await.unwrap();
    let tx = holder.transaction().await.unwrap();
    tx.query(
        &format!("SELECT outcome FROM {p}push_commit($1, 'cfg', 1, 'active', '{{}}', 0, NULL, now(), now())"),
        &[&run.0],
    )
    .await
    .unwrap();
    assert!(!blocked(&pool, &push_probe("KEY SHARE"), &run.0).await);
    assert!(blocked(&pool, &push_probe("NO KEY UPDATE"), &run.0).await);
    tx.rollback().await.unwrap();

    let agent3 = self::agent();
    let run = push_config(&store, &agent3).await;
    // Taken after the configuration exists: on a loaded machine the `at` above can be older than
    // the configuration's due time, and the claim would then find nothing to lock.
    let at = now() + jiff::SignedDuration::from_secs(1);
    let mut holder = pool.get().await.unwrap();
    let tx = holder.transaction().await.unwrap();
    tx.query(
        &format!("SELECT run_id FROM {p}push_claim_due(ARRAY[$1::text], $2::timestamptz, 1::bigint, 'w', $2::timestamptz + interval '1 minute')"),
        &[&agent3, &at.0],
    )
    .await
    .unwrap();
    assert!(!blocked(&pool, &push_probe("KEY SHARE"), &run.0).await);
    assert!(blocked(&pool, &push_probe("NO KEY UPDATE"), &run.0).await);
    tx.rollback().await.unwrap();
}

/// A lease belongs to the worker that took it: another worker can neither renew nor release it,
/// and an ended lease cannot be renewed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lease_calls_check_the_owner() {
    let Some((store, _pool, _p)) = store("cco", 2).await else {
        return;
    };
    let agent = agent();
    let run = run_of(&store, &agent).await;
    let at = now() + jiff::SignedDuration::from_secs(1);
    let ttl = Duration::from_secs(60);
    let lease = store
        .claim_due(
            std::slice::from_ref(&agent),
            "owner",
            ClaimScope::Any,
            &[],
            at,
            ttl,
            1,
        )
        .await
        .unwrap();
    assert_eq!(lease.len(), 1);
    assert!(!store.renew_lease(run, "thief", at, ttl).await.unwrap());
    store.release_lease(run, "thief").await.unwrap();
    assert!(
        store.lease_until(run).await.unwrap().is_some(),
        "a stranger's release must not free the lease"
    );
    let after = at + jiff::SignedDuration::from_secs(120);
    assert!(
        !store.renew_lease(run, "owner", after, ttl).await.unwrap(),
        "an ended lease is not renewed"
    );
    assert!(store.renew_lease(run, "owner", at, ttl).await.unwrap());
    store.release_lease(run, "owner").await.unwrap();
    assert!(store.lease_until(run).await.unwrap().is_none());
}
