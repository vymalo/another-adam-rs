//! Q1 of [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md):
//! the pgmq write path. The conformance suites run through it with `ADAM_STORE_WRITE_PATH=queue`
//! (`tests/conformance.rs`); the cases here are the ones the queue adds: the fail-closed start, an
//! answer that equals the direct path's, one winner among racing committers, an ambiguous timeout
//! and its retry, a consumer that dies mid-write, and a message delivered twice.
//!
//! They need pgmq in the test database (`pgmq-extension/sql/pgmq.sql` of the pgmq repository, or
//! its extension). A database without it skips them with a reason, unless `ADAM_TEST_REQUIRE_DB=1`
//! (CI), which fails.
#![cfg(feature = "pgmq")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use std::sync::Arc;
use std::time::Duration;

use adam_core::{JournalEntry, NewRun, RunId, RunStatus, RunUpdate, Store, StoreError, WriteKey};
use adam_store_postgres::{PgStore, WritePath, WriteQueueSettings};
use deadpool_postgres::Pool;
use serde_json::json;
use uuid::Uuid;

const TASKS: usize = 16;
const ROUNDS: usize = 5;

/// Whether the test database has pgmq. Without it the case is skipped, or fails under
/// `ADAM_TEST_REQUIRE_DB=1`.
async fn has_pgmq(pool: &Pool) -> bool {
    let installed: bool = support::scalar(
        pool,
        "SELECT to_regprocedure('pgmq.send(text,jsonb)') IS NOT NULL",
        &[],
    )
    .await;
    if !installed {
        assert!(
            std::env::var("ADAM_TEST_REQUIRE_DB").as_deref() != Ok("1"),
            "ADAM_TEST_REQUIRE_DB=1 and the test database has no pgmq"
        );
        eprintln!("skipped: the test database has no pgmq (install pgmq-extension/sql/pgmq.sql)");
    }
    installed
}

struct Fixture {
    store: PgStore,
    pool: Pool,
    prefix: String,
}

async fn fixture(label: &str, settings: WriteQueueSettings) -> Option<Fixture> {
    let url = support::test_url()?;
    let pool = support::pool(&url, 24);
    if !has_pgmq(&pool).await {
        return None;
    }
    let prefix = format!(
        "adam_{label}_{}_",
        &Uuid::new_v4().simple().to_string()[..10]
    );
    let store = PgStore::from_pool(pool.clone())
        .with_table_prefix(&prefix)
        .unwrap()
        .with_write_queue(settings)
        .unwrap()
        .with_write_path(WritePath::Queue)
        .unwrap();
    store.migrate().await.unwrap();
    Some(Fixture {
        store,
        pool,
        prefix,
    })
}

async fn default_fixture(label: &str) -> Option<Fixture> {
    fixture(label, WriteQueueSettings::default()).await
}

async fn new_run(store: &PgStore) -> RunId {
    store
        .create_run(NewRun::new(
            format!("q-{}", &Uuid::new_v4().simple().to_string()[..10]),
            json!({"n": 0}),
        ))
        .await
        .unwrap()
        .id
}

/// A database without pgmq refuses the queue path when it is prepared, with the class of a
/// configuration mistake (Rule 4), and a store that was never prepared refuses a queued write.
#[tokio::test(flavor = "multi_thread")]
async fn the_queue_path_refuses_to_start_without_pgmq() {
    let Some(server) = support::test_url() else {
        return;
    };
    let name = format!("adam_nopgmq_{}", &Uuid::new_v4().simple().to_string()[..10]);
    let admin = support::pool(&server, 2);
    support::exec(&admin, &format!("CREATE DATABASE {name}")).await;
    let mut url = url::Url::parse(&server).unwrap();
    url.set_path(&format!("/{name}"));
    let pool = support::pool(url.as_str(), 4);
    let store = PgStore::from_pool(pool.clone())
        .with_write_path(WritePath::Queue)
        .unwrap();
    // Not prepared: a queued write is refused, not sent to a queue nobody reads.
    let run = Uuid::new_v4();
    let refused = store
        .journal_put(RunId(run), JournalEntry::ok(1, "step", json!(1)))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, StoreError::InvalidInput(_)),
        "{refused:?}"
    );
    let refused = store.migrate().await.unwrap_err();
    match refused {
        StoreError::InvalidInput(message) => assert!(message.contains("pgmq"), "{message}"),
        other => panic!("{other:?}"),
    }
    drop(store);
    drop(pool);
    support::exec(&admin, &format!("DROP DATABASE {name} WITH (FORCE)")).await;
}

/// The build rules: `direct` and `queue` parse, and the direct store has no queue.
#[test]
fn the_write_path_setting_parses_and_defaults_to_direct() {
    assert_eq!(WritePath::parse("direct"), Some(WritePath::Direct));
    assert_eq!(WritePath::parse(" Queue "), Some(WritePath::Queue));
    assert_eq!(WritePath::parse("pgmq"), None);
    assert_eq!(WritePath::default(), WritePath::Direct);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_setting_out_of_range_is_refused() {
    let Some(url) = support::test_url() else {
        return;
    };
    let store = PgStore::from_pool(support::pool(&url, 2));
    let mut settings = WriteQueueSettings::default();
    settings.queues = 0;
    assert!(store.clone().with_write_queue(settings).is_err());
    let mut settings = WriteQueueSettings::default();
    settings.queues = 17;
    assert!(store.clone().with_write_queue(settings).is_err());
    let mut settings = WriteQueueSettings::default();
    settings.visibility_timeout = Duration::from_millis(10);
    assert!(store.with_write_queue(settings).is_err());
}

/// A queued commit and journal append answer what the direct path answers, and each leaves one
/// archived message and one result row.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_write_answers_what_the_direct_path_answers() {
    let Some(f) = default_fixture("qround").await else {
        return;
    };
    let direct = PgStore::from_pool(f.pool.clone())
        .with_table_prefix(&f.prefix)
        .unwrap();
    let run = new_run(&f.store).await;
    let queued = f
        .store
        .commit_run(
            run,
            1,
            RunUpdate::new(RunStatus::Runnable, json!({"a": 1})).write_key(WriteKey::new("k1")),
        )
        .await
        .unwrap();
    assert_eq!(queued.version, 2);
    // The direct read of the same run is the record the queue returned.
    let read = direct.load_run(run).await.unwrap().unwrap();
    assert_eq!(
        (queued.id, queued.version, queued.status, &queued.agent),
        (read.id, read.version, read.status, &read.agent)
    );
    assert_eq!(queued.updated_at, read.updated_at);
    let entry = JournalEntry::ok(1, "step", json!({"v": 1}));
    let put = f.store.journal_put(run, entry.clone()).await.unwrap();
    assert_eq!(
        (put.seq, &put.name, &put.payload),
        (1, &entry.name, &entry.payload)
    );
    // A second append of the seq returns the winner's row (the function's rule, through the queue).
    let again = f
        .store
        .journal_put(run, JournalEntry::ok(1, "step", json!({"v": 2})))
        .await
        .unwrap();
    assert_eq!(again.payload, json!({"v": 1}));
    let answers: i64 = support::scalar(
        &f.pool,
        &format!("SELECT count(*) FROM {}write_result", f.prefix),
        &[],
    )
    .await;
    assert_eq!(answers, 3, "one answer per queued write");
    let waiting: i64 = support::scalar(
        &f.pool,
        &format!(
            "SELECT (SELECT count(*) FROM pgmq.q_{p}w0) + (SELECT count(*) FROM pgmq.q_{p}w1)
                  + (SELECT count(*) FROM pgmq.q_{p}w2) + (SELECT count(*) FROM pgmq.q_{p}w3)",
            p = f.prefix
        ),
        &[],
    )
    .await;
    assert_eq!(waiting, 0, "every message is archived");
}

/// The refusals the function raises come back as the direct path's errors.
#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_is_the_direct_paths_error() {
    let Some(f) = default_fixture("qerr").await else {
        return;
    };
    let run = new_run(&f.store).await;
    f.store
        .journal_put(run, JournalEntry::ok(1, "step", json!(1)))
        .await
        .unwrap();
    match f
        .store
        .journal_put(run, JournalEntry::ok(1, "other", json!(1)))
        .await
    {
        Err(StoreError::NonDeterminism {
            seq,
            recorded,
            requested,
            ..
        }) => assert_eq!(
            (seq, recorded.as_str(), requested.as_str()),
            (1, "step", "other")
        ),
        other => panic!("{other:?}"),
    }
    let missing = RunId(Uuid::new_v4());
    assert!(matches!(
        f.store
            .journal_put(missing, JournalEntry::ok(1, "step", json!(1)))
            .await,
        Err(StoreError::NotFound(id)) if id == missing
    ));
    assert!(matches!(
        f.store
            .commit_run(missing, 1, RunUpdate::new(RunStatus::Runnable, json!(1)))
            .await,
        Err(StoreError::NotFound(id)) if id == missing
    ));
    assert!(matches!(
        f.store
            .commit_run(run, 7, RunUpdate::new(RunStatus::Runnable, json!(1)))
            .await,
        Err(StoreError::Conflict {
            expected: 7,
            actual: 1,
            ..
        })
    ));
}

/// Sixteen committers race on one version through the queue: one winner, fifteen `Conflict` naming
/// the version that won, the versions of a run never skip.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_queued_committers_have_one_winner() {
    let Some(f) = default_fixture("qrace").await else {
        return;
    };
    let store = Arc::new(f.store.clone());
    for round in 0..ROUNDS {
        let run = new_run(&store).await;
        let mut tasks = Vec::new();
        for task in 0..TASKS {
            let store = Arc::clone(&store);
            tasks.push(tokio::spawn(async move {
                let update = RunUpdate::new(RunStatus::Runnable, json!({"winner": task}))
                    .write_key(WriteKey::new(format!("task-{task}")));
                (task, store.commit_run(run, 1, update).await)
            }));
        }
        let mut winners = 0;
        for task in tasks {
            let (n, result) = task.await.unwrap();
            match result {
                Ok(record) => {
                    assert_eq!(record.version, 2);
                    winners += 1;
                }
                Err(StoreError::Conflict {
                    expected, actual, ..
                }) => assert_eq!((expected, actual), (1, 2), "round {round}, task {n}"),
                Err(other) => panic!("round {round}, task {n}: {other:?}"),
            }
        }
        assert_eq!(winners, 1, "round {round}");
        assert_eq!(store.load_run(run).await.unwrap().unwrap().version, 2);
    }
}

/// Sixteen appenders of one journal sequence number: the first wins, every caller gets the
/// winner's row, and the journal holds one entry.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_queued_appenders_agree_on_the_first_entry() {
    let Some(f) = default_fixture("qjournal").await else {
        return;
    };
    let store = Arc::new(f.store.clone());
    let run = new_run(&store).await;
    let mut tasks = Vec::new();
    for task in 0..TASKS {
        let store = Arc::clone(&store);
        tasks.push(tokio::spawn(async move {
            store
                .journal_put(run, JournalEntry::ok(1, "step", json!({"writer": task})))
                .await
                .unwrap()
        }));
    }
    let mut seen = std::collections::BTreeSet::new();
    for task in tasks {
        seen.insert(task.await.unwrap().payload.to_string());
    }
    assert_eq!(
        seen.len(),
        1,
        "every caller sees the winner's row: {seen:?}"
    );
    assert_eq!(store.journal_list(run).await.unwrap().len(), 1);
}

/// A caller that gives up waiting does not know whether its write landed. The retry with the same
/// write key gets the recorded result, and the commit applies once.
///
/// The consumer is held by the run's row lock (the function waits for it), so the first commit's
/// answer cannot arrive within the caller's patience.
#[tokio::test(flavor = "multi_thread")]
async fn a_timeout_is_ambiguous_and_the_retry_gets_the_recorded_result() {
    let mut settings = WriteQueueSettings::default();
    settings.wait_timeout = Duration::from_millis(400);
    let Some(f) = fixture("qtimeout", settings).await else {
        return;
    };
    let run = new_run(&f.store).await;
    let holder = f.pool.get().await.unwrap();
    holder.batch_execute("BEGIN").await.unwrap();
    holder
        .query_one(
            &format!("SELECT 1 FROM {}runs WHERE id = $1 FOR UPDATE", f.prefix),
            &[&run.0],
        )
        .await
        .unwrap();
    let update = RunUpdate::new(RunStatus::Runnable, json!({"once": true}))
        .write_key(WriteKey::new("attempt-1"));
    let timed_out = f
        .store
        .commit_run(run, 1, update.clone())
        .await
        .unwrap_err();
    match &timed_out {
        StoreError::Backend { class, .. } => assert!(class.is_retryable(), "{timed_out:?}"),
        other => panic!("{other:?}"),
    }
    holder.batch_execute("COMMIT").await.unwrap();
    drop(holder);
    // The first message lands once the lock is gone; the retry's message replays it.
    let record = f.store.commit_run(run, 1, update).await.unwrap();
    assert_eq!(record.version, 2);
    let after = f.store.load_run(run).await.unwrap().unwrap();
    assert_eq!(after.version, 2, "the commit applied once");
    assert_eq!(after.state, json!({"once": true}));
}

/// The key lock: hold the advisory lock a consumer takes for a key, so it stalls after it read the
/// message. Kill its backend (a consumer that dies mid-write): its transaction rolls back and the
/// message comes back. Release the lock and the write applies once.
///
/// The probe that finds and kills the backend runs on a pool of its own. The consumers draw from
/// the fixture's pool, so a backend killed there leaves a closed connection in it, and
/// `RecyclingMethod::Fast` hands that connection out once more before the client has noticed it
/// is closed. A probe on that pool met it ("connection closed"); one on its own pool never does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_consumer_killed_mid_write_is_redelivered_and_the_write_applies_once() {
    let Some(f) = default_fixture("qkill").await else {
        return;
    };
    let probe = support::pool(&support::test_url().expect("the fixture had a URL"), 2);
    let run = new_run(&f.store).await;
    let key = Uuid::new_v4();
    let holder = f.pool.get().await.unwrap();
    holder
        .execute(
            "SELECT pg_advisory_lock(hashtextextended($1::text, 0))",
            &[&key.to_string()],
        )
        .await
        .unwrap();
    send_journal(&f, run, key, 1, "step", json!({"n": 1})).await;
    // A consumer reads the message and blocks on the key; kill it, twice.
    for _ in 0..2 {
        let pid = blocked_on_advisory(&probe).await;
        let killed: bool =
            support::scalar(&probe, "SELECT pg_terminate_backend($1)", &[&pid]).await;
        assert!(killed);
    }
    // The message was never lost: a consumer holds it again.
    let pid = blocked_on_advisory(&probe).await;
    assert!(pid > 0);
    holder
        .execute(
            "SELECT pg_advisory_unlock(hashtextextended($1::text, 0))",
            &[&key.to_string()],
        )
        .await
        .unwrap();
    wait_for_answer(&f, key).await;
    assert_eq!(f.store.journal_list(run).await.unwrap().len(), 1);
    assert_eq!(answers_of(&f, key).await, 1);
}

/// A message delivered twice (the same key) applies once: the second delivery finds the answer and
/// is archived without calling the function, so a second entry in it is never written.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_duplicate_delivery_applies_once() {
    let Some(f) = default_fixture("qdup").await else {
        return;
    };
    let run = new_run(&f.store).await;
    let key = Uuid::new_v4();
    send_journal(&f, run, key, 1, "first", json!({"n": 1})).await;
    wait_for_answer(&f, key).await;
    // The same key again, carrying a different write: the function must not be called.
    send_journal(&f, run, key, 2, "second", json!({"n": 2})).await;
    for _ in 0..100 {
        if archived(&f, &f.store.write_queue_of(run).unwrap()).await == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(archived(&f, &f.store.write_queue_of(run).unwrap()).await, 2);
    let journal = f.store.journal_list(run).await.unwrap();
    assert_eq!(journal.len(), 1, "{journal:?}");
    assert_eq!(journal[0].name, "first");
    assert_eq!(answers_of(&f, key).await, 1);
}

/// Two copies of one message racing for the same consumers apply once as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_copies_of_one_message_race_and_apply_once() {
    let Some(f) = default_fixture("qrace2").await else {
        return;
    };
    for round in 0..ROUNDS {
        let run = new_run(&f.store).await;
        let key = Uuid::new_v4();
        let (a, b) = tokio::join!(
            send_journal(
                &f,
                run,
                key,
                1,
                "step",
                json!({"copy": "a", "round": round})
            ),
            send_journal(
                &f,
                run,
                key,
                1,
                "step",
                json!({"copy": "b", "round": round})
            ),
        );
        let _ = (a, b);
        wait_for_answer(&f, key).await;
        let queue = f.store.write_queue_of(run).unwrap();
        for _ in 0..100 {
            if archived_for(&f, &queue, run).await == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(f.store.journal_list(run).await.unwrap().len(), 1);
        assert_eq!(answers_of(&f, key).await, 1);
    }
}

/// A message whose write fails for a reason that is not a refusal (here a status the table's check
/// rejects, `23514`) is not lost and not retried for ever: each try commits its read, and the fifth
/// is recorded as the answer, so a caller is not left waiting on a poison message.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_that_keeps_failing_is_given_up_after_five_reads() {
    let mut settings = WriteQueueSettings::default();
    settings.visibility_timeout = Duration::from_secs(1);
    let Some(f) = fixture("qpoison", settings).await else {
        return;
    };
    let run = new_run(&f.store).await;
    let key = Uuid::new_v4();
    let queue = f.store.write_queue_of(run).unwrap();
    let message = json!({
        "op": "commit", "key": key, "run": run.0,
        "args": {
            "id": run.0, "expected": 1, "status": "bogus", "state": {}, "wake_at": null,
            "now": jiff::Timestamp::now(), "write_key": null, "head_set": false, "head": null,
            "has_body": false, "generation": null, "writer": null, "from": 0, "idx": [],
            "messages": [], "blobs": [],
        },
    });
    f.pool
        .get()
        .await
        .unwrap()
        .query_one("SELECT pgmq.send($1::text, $2::jsonb)", &[&queue, &message])
        .await
        .unwrap();
    for _ in 0..400 {
        if answers_of(&f, key).await > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let code: String = support::scalar(
        &f.pool,
        &format!(
            "SELECT error->>'code' FROM {}write_result WHERE key = $1",
            f.prefix
        ),
        &[&key],
    )
    .await;
    assert_eq!(code, "ADQ00");
    let reads: i32 = support::scalar(
        &f.pool,
        &format!("SELECT read_ct FROM pgmq.a_{queue} WHERE message->>'key' = $1"),
        &[&key.to_string()],
    )
    .await;
    assert_eq!(reads, 5);
    // The run was never changed.
    assert_eq!(f.store.load_run(run).await.unwrap().unwrap().version, 1);
}

// --- helpers ---------------------------------------------------------------------------------

/// Send a journal message the way the store does, by hand.
async fn send_journal(
    f: &Fixture,
    run: RunId,
    key: Uuid,
    seq: i64,
    name: &str,
    payload: serde_json::Value,
) {
    let queue = f.store.write_queue_of(run).expect("a queue-mode store");
    let message = json!({
        "op": "journal",
        "key": key,
        "run": run.0,
        "args": {
            "run": run.0, "seq": seq, "name": name, "ok": true, "payload": payload,
            "signature": null, "recorded_at": jiff::Timestamp::now(),
        },
    });
    let client = f.pool.get().await.unwrap();
    client
        .query_one("SELECT pgmq.send($1::text, $2::jsonb)", &[&queue, &message])
        .await
        .unwrap();
}

/// The pid of a backend that waits on an advisory lock, once there is one. Pass a pool no consumer
/// draws from: a consumer killed on a shared pool leaves a closed connection in it.
async fn blocked_on_advisory(pool: &Pool) -> i32 {
    for _ in 0..200 {
        let pid: Option<i32> = support::optional(
            pool,
            "SELECT pid FROM pg_locks WHERE locktype = 'advisory' AND NOT granted LIMIT 1",
            &[],
        )
        .await;
        if let Some(pid) = pid {
            return pid;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no consumer blocked on the key lock");
}

async fn answers_of(f: &Fixture, key: Uuid) -> i64 {
    support::scalar(
        &f.pool,
        &format!(
            "SELECT count(*) FROM {}write_result WHERE key = $1",
            f.prefix
        ),
        &[&key],
    )
    .await
}

async fn wait_for_answer(f: &Fixture, key: Uuid) {
    for _ in 0..200 {
        if answers_of(f, key).await > 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("the message was never answered");
}

async fn archived(f: &Fixture, queue: &str) -> i64 {
    support::scalar(
        &f.pool,
        &format!("SELECT count(*) FROM pgmq.a_{queue}"),
        &[],
    )
    .await
}

async fn archived_for(f: &Fixture, queue: &str, run: RunId) -> i64 {
    support::scalar(
        &f.pool,
        &format!("SELECT count(*) FROM pgmq.a_{queue} WHERE message->>'run' = $1"),
        &[&run.0.to_string()],
    )
    .await
}
