//! The rules the database holds (ADR 0082 decision 8, ADR 0094 S1 and S2, schema version 4): each
//! one is proven on the file itself with raw SQL, so that a writer other than this crate meets it
//! too, and through the store where the store maps the refusal. Every case fails when its rule is
//! removed (the mutations are on the 0094 agent page).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use adam_core::store::now;
use adam_core::{
    BlobId, BodyRow, BodyWrite, ClaimScope, JournalEntry, NewPushConfig, NewRun, PushProgress,
    PushState, RunStatus, RunUpdate, Store, StoreError,
};
use adam_store_sqlite::SqliteStore;
use rusqlite::Connection;
use serde_json::{Value, json};
use uuid::Uuid;

fn unique(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(dir).expect("the test target directory");
    dir.join(format!("{name}-{}.sqlite", Uuid::new_v4()))
}

async fn store(name: &str) -> (SqliteStore, PathBuf) {
    let path = unique(name);
    let store = SqliteStore::open(&path).expect("open");
    store.migrate().await.expect("migrate");
    (store, path)
}

fn raw(path: &Path) -> Connection {
    let conn = Connection::open(path).expect("a raw connection");
    conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    conn
}

/// The code of a trigger's refusal.
fn refusal(result: rusqlite::Result<usize>) -> String {
    match result.expect_err("the database must refuse") {
        rusqlite::Error::SqliteFailure(_, Some(message)) => message,
        other => panic!("not a trigger's refusal: {other:?}"),
    }
}

fn insert_run(conn: &Connection, id: &str, status: &str, wake_at: Option<i64>, updated_at: i64) {
    conn.execute(
        "INSERT INTO adam_runs (id, agent, status, state, wake_at, version, created_at, updated_at)
         VALUES (?1, 'a', ?2, '{}', ?3, 1, ?4, ?4)",
        rusqlite::params![id, status, wake_at, updated_at],
    )
    .unwrap();
}

fn sched_at(conn: &Connection, id: &str) -> Option<i64> {
    conn.query_row("SELECT sched_at FROM adam_runs WHERE id = ?1", [id], |r| {
        r.get(0)
    })
    .unwrap()
}

/// The core's `sched_at`, kept by a trigger on insert and on a change of status, wake time or
/// update time: runnable is due at its wake time or its update time, parked at its wake time (never
/// without one), finished never.
#[tokio::test]
async fn sched_at_follows_status_wake_time_and_update_time() {
    let (_store, path) = store("sched").await;
    let conn = raw(&path);
    insert_run(&conn, "runnable", "runnable", None, 1_000);
    insert_run(&conn, "woken", "runnable", Some(5_000), 1_000);
    insert_run(&conn, "parked", "parked", Some(7_000), 1_000);
    insert_run(&conn, "asleep", "parked", None, 1_000);
    insert_run(&conn, "done", "done", Some(9_000), 1_000);
    assert_eq!(sched_at(&conn, "runnable"), Some(1_000));
    assert_eq!(sched_at(&conn, "woken"), Some(5_000));
    assert_eq!(sched_at(&conn, "parked"), Some(7_000));
    assert_eq!(sched_at(&conn, "asleep"), None);
    assert_eq!(sched_at(&conn, "done"), None);

    // A change of status, of the wake time or of the update time recomputes it.
    conn.execute(
        "UPDATE adam_runs SET status = 'parked', wake_at = 8000 WHERE id = 'runnable'",
        [],
    )
    .unwrap();
    assert_eq!(sched_at(&conn, "runnable"), Some(8_000));
    conn.execute(
        "UPDATE adam_runs SET status = 'runnable', wake_at = NULL, updated_at = 2000 WHERE id = 'runnable'",
        [],
    )
    .unwrap();
    assert_eq!(sched_at(&conn, "runnable"), Some(2_000));
    conn.execute(
        "UPDATE adam_runs SET status = 'done' WHERE id = 'woken'",
        [],
    )
    .unwrap();
    assert_eq!(sched_at(&conn, "woken"), None);
    // A lease does not move it.
    conn.execute(
        "UPDATE adam_runs SET lease_owner = 'w', lease_until = 99 WHERE id = 'parked'",
        [],
    )
    .unwrap();
    assert_eq!(sched_at(&conn, "parked"), Some(7_000));
}

/// A version moves by one, never back and never by more (the order of one run's commits).
#[tokio::test]
async fn a_version_moves_by_one_and_only_one() {
    let (_store, path) = store("version").await;
    let conn = raw(&path);
    insert_run(&conn, "r", "runnable", None, 1);
    for jump in ["version + 2", "version - 1", "version", "5"] {
        let message = refusal(conn.execute(
            &format!("UPDATE adam_runs SET version = {jump} WHERE id = 'r'"),
            [],
        ));
        assert_eq!(message, "adam:version_step", "{jump}");
    }
    conn.execute(
        "UPDATE adam_runs SET version = version + 1 WHERE id = 'r'",
        [],
    )
    .unwrap();
    let version: i64 = conn
        .query_row("SELECT version FROM adam_runs WHERE id = 'r'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(version, 2);
}

/// A position of the journal holds one name for ever: another name is refused by the file (and the
/// store maps it to `NonDeterminism`), the same name is not.
#[tokio::test]
async fn a_journal_position_holds_one_name() {
    let (store, path) = store("journal").await;
    let run = store
        .create_run(NewRun::new("a", json!({})))
        .await
        .unwrap()
        .id;
    let conn = raw(&path);
    let insert = |name: &str| {
        conn.execute(
            "INSERT INTO adam_journal (run_id, seq, name, ok, payload, recorded_at)
             VALUES (?1, 0, ?2, 1, '{}', 0)",
            rusqlite::params![run.to_string(), name],
        )
    };
    insert("tool").unwrap();
    assert_eq!(refusal(insert("other")), "adam:nondeterminism");

    let error = store
        .journal_put(run, JournalEntry::ok(0, "other", json!({})))
        .await
        .expect_err("another name");
    match error {
        StoreError::NonDeterminism {
            seq,
            recorded,
            requested,
            ..
        } => {
            assert_eq!(
                (seq, recorded.as_str(), requested.as_str()),
                (0, "tool", "other")
            );
        }
        other => panic!("{other:?}"),
    }
    // The same name answers the stored entry, and writes nothing.
    let again = store
        .journal_put(run, JournalEntry::ok(0, "tool", json!({"later": 1})))
        .await
        .unwrap();
    assert_eq!(again.payload, json!({}), "the first writer's entry");
    assert_eq!(store.journal_list(run).await.unwrap().len(), 1);
}

/// A journal entry of no run is `NotFound`, from the foreign key.
#[tokio::test]
async fn a_journal_entry_of_no_run_is_not_found() {
    let (store, _path) = store("journal-orphan").await;
    let run = adam_core::RunId::new();
    let error = store
        .journal_put(run, JournalEntry::ok(0, "tool", json!({})))
        .await
        .expect_err("no such run");
    assert!(
        matches!(error, StoreError::NotFound(id) if id == run),
        "{error:?}"
    );
}

/// A digest is 64 characters of lower-case hex: the length is a `CHECK`, the alphabet a trigger.
#[tokio::test]
async fn a_blob_digest_is_lower_case_hex() {
    let (_store, path) = store("digest").await;
    let conn = raw(&path);
    let insert = |digest: &str| {
        conn.execute(
            "INSERT INTO adam_blob (digest, bytes, size, created_at) VALUES (?1, x'00', 1, 0)",
            [digest],
        )
    };
    for bad in [
        format!("{}g", "a".repeat(63)),
        "A".repeat(64),
        format!("{} ", "a".repeat(63)),
    ] {
        assert_eq!(refusal(insert(&bad)), "adam:blob_digest", "{bad}");
    }
    insert(&"0123456789abcdef".repeat(4)).unwrap();
    assert!(insert(&"a".repeat(63)).is_err(), "the length is a CHECK");
}

/// The body slot: a live attempt's different row is not taken (`Conflict`), an identical message
/// is adopted, one older than five minutes (a dead attempt) is taken over.
#[tokio::test]
async fn a_body_slot_is_taken_over_only_from_a_dead_attempt() {
    let (store, path) = store("slot").await;
    let run = store
        .create_run(NewRun::new("a", json!({})))
        .await
        .unwrap()
        .id;
    let generation = Uuid::new_v4();
    let rows = |text: &str| {
        vec![BodyRow {
            idx: 0,
            message: json!({"text": text}),
        }]
    };
    let commit = |version: u64, writer: Uuid, text: &str| {
        let body = BodyWrite {
            generation: Some(generation),
            rows: rows(text),
            writer,
        };
        let update = RunUpdate::new(RunStatus::Runnable, Value::Null)
            .head(json!({"v": 5, "body": {}}))
            .body(body);
        let store = store.clone();
        async move { store.commit_run(run, version, update).await }
    };
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    commit(1, first, "a").await.unwrap();

    // The same writer again, with another message: its slot stays as it was.
    commit(2, first, "changed").await.unwrap();
    let held = store.body_list(run, generation).await.unwrap();
    assert_eq!(held[0].message, json!({"text": "a"}));

    // Another writer, the same message: adopted. A different one: refused, and the run does not move.
    commit(3, second, "a").await.unwrap();
    let error = commit(4, second, "b").await.expect_err("a live row");
    assert!(
        matches!(error, StoreError::Conflict { run: r, expected: 4, .. } if r == run),
        "{error:?}"
    );
    assert_eq!(store.load_run(run).await.unwrap().unwrap().version, 4);

    // The row ages past five minutes: the attempt that wrote it is dead, and the slot is taken.
    let conn = raw(&path);
    conn.execute("UPDATE adam_body SET written_at = written_at - 301000", [])
        .unwrap();
    commit(4, second, "b").await.unwrap();
    let held = store.body_list(run, generation).await.unwrap();
    assert_eq!(held[0].message, json!({"text": "b"}));
}

/// A generation the head no longer names is collected, an hour after it was written, by the commit
/// that moves the head; the generation the head names never is.
#[tokio::test]
async fn a_superseded_generation_is_collected_by_the_commit_that_supersedes_it() {
    let (store, path) = store("collect").await;
    let run = store
        .create_run(NewRun::new("a", json!({})))
        .await
        .unwrap()
        .id;
    let message = |n: u32| BodyRow {
        idx: n,
        message: json!({"n": n}),
    };
    let write = |version: u64, generation: Option<Uuid>, len: u32| {
        let body = BodyWrite {
            generation,
            rows: (0..len).map(message).collect(),
            writer: Uuid::new_v4(),
        };
        let update = RunUpdate::new(RunStatus::Runnable, Value::Null)
            .head(json!({"v": 5, "body": {}}))
            .body(body);
        let store = store.clone();
        async move { store.commit_run(run, version, update).await.unwrap() }
    };
    let (old, new) = (Uuid::new_v4(), Uuid::new_v4());
    write(1, Some(old), 3).await;
    // A compaction starts a new generation; the old one is minutes old, so it stays.
    write(2, Some(new), 2).await;
    assert_eq!(store.body_list(run, old).await.unwrap().len(), 3);

    // It ages past the hour; the next commit that moves the head collects it, and only it.
    let conn = raw(&path);
    conn.execute(
        "UPDATE adam_body SET written_at = written_at - 3700000 WHERE generation = ?1",
        [old.to_string()],
    )
    .unwrap();
    write(3, None, 3).await;
    assert!(store.body_list(run, old).await.unwrap().is_empty());
    assert_eq!(store.body_list(run, new).await.unwrap().len(), 3);
    // The head's own generation is never collected, whatever its age.
    conn.execute("UPDATE adam_body SET written_at = 0", [])
        .unwrap();
    write(4, None, 3).await;
    assert_eq!(store.body_list(run, new).await.unwrap().len(), 3);
}

/// The served view is the head when it is current (or the state is the tombstone), the whole state
/// otherwise.
#[tokio::test]
async fn the_served_view_answers_the_head_only_when_it_is_current() {
    let (_store, path) = store("served").await;
    let conn = raw(&path);
    let served = |id: &str| -> String {
        conn.query_row(
            "SELECT state FROM adam_runs_served WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap()
    };
    let insert = |id: &str, state: &str, head: Option<&str>, head_version: Option<i64>| {
        conn.execute(
            "INSERT INTO adam_runs (id, agent, status, state, head, head_version, version, created_at, updated_at)
             VALUES (?1, 'a', 'done', ?2, ?3, ?4, 2, 0, 0)",
            rusqlite::params![id, state, head, head_version],
        )
        .unwrap();
    };
    insert("current", r#"{"whole":1}"#, Some(r#"{"head":1}"#), Some(2));
    insert("stale", r#"{"whole":1}"#, Some(r#"{"head":1}"#), Some(1));
    insert("none", r#"{"whole":1}"#, None, None);
    insert("tombstone", "null", Some(r#"{"head":1}"#), Some(1));
    assert_eq!(served("current"), r#"{"head":1}"#);
    assert_eq!(served("stale"), r#"{"whole":1}"#);
    assert_eq!(served("none"), r#"{"whole":1}"#);
    assert_eq!(served("tombstone"), r#"{"head":1}"#);
}

/// A create under an id that exists is `AlreadyExists` even when its conversation is also busy; a
/// second open run of a conversation is `ConversationBusy`.
#[tokio::test]
async fn a_create_names_which_constraint_refused_it() {
    let (store, _path) = store("create").await;
    let mut first = NewRun::new("a", json!({}));
    first.conversation_id = Some("c".into());
    let id = first.id;
    store.create_run(first).await.unwrap();

    let mut same_id = NewRun::new("a", json!({}));
    same_id.id = id;
    same_id.conversation_id = Some("c".into());
    let error = store.create_run(same_id).await.expect_err("the id exists");
    assert!(
        matches!(error, StoreError::AlreadyExists(i) if i == id),
        "{error:?}"
    );

    let mut busy = NewRun::new("a", json!({}));
    busy.conversation_id = Some("c".into());
    let error = store.create_run(busy).await.expect_err("one open run");
    assert!(
        matches!(error, StoreError::ConversationBusy { .. }),
        "{error:?}"
    );
}

/// A push configuration of no run is `NotFound`, from the foreign key.
#[tokio::test]
async fn a_push_configuration_of_no_run_is_not_found() {
    let (store, _path) = store("push-orphan").await;
    let run = adam_core::RunId::new();
    let error = store
        .push_put(NewPushConfig {
            run,
            id: "cfg".into(),
            agent: "a".into(),
            owner: "o".into(),
            config: json!({}),
            cursor: json!({}),
        })
        .await
        .expect_err("no such run");
    assert!(
        matches!(error, StoreError::NotFound(id) if id == run),
        "{error:?}"
    );
}

/// Every file of an earlier version upgrades: its rows keep their `sched_at`, and the view and the
/// triggers appear. A version 3 file is a version 4 file without them.
#[tokio::test]
async fn files_of_every_earlier_version_get_the_rules() {
    for version in [3, 2, 1] {
        let (store, path) = store("upgrade").await;
        let run = store
            .create_run(NewRun::new("a", json!({"kept": true})))
            .await
            .unwrap()
            .id;
        drop(store);
        {
            let conn = raw(&path);
            for kind in ["TRIGGER", "VIEW"] {
                let names: Vec<String> = conn
                    .prepare("SELECT name FROM sqlite_master WHERE type = lower(?1)")
                    .unwrap()
                    .query_map([kind], |r| r.get(0))
                    .unwrap()
                    .map(Result::unwrap)
                    .collect();
                for name in names {
                    conn.execute_batch(&format!("DROP {kind} {name}")).unwrap();
                }
            }
            if version <= 2 {
                conn.execute_batch("ALTER TABLE adam_runs DROP COLUMN last_write_key")
                    .unwrap();
            }
            if version <= 1 {
                conn.execute_batch("ALTER TABLE adam_journal DROP COLUMN signature")
                    .unwrap();
            }
            conn.execute(
                "UPDATE adam_meta SET value = ?1 WHERE key = 'schema_version'",
                [version.to_string()],
            )
            .unwrap();
        }
        let store = SqliteStore::open(&path).unwrap();
        store.migrate().await.unwrap();
        let loaded = store.load_run(run).await.unwrap().unwrap();
        assert_eq!(loaded.state, json!({"kept": true}), "version {version}");
        let objects: i64 = raw(&path)
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type IN ('trigger', 'view')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(objects, 8, "version {version}: the view and seven triggers");
        // The rules work on the upgraded file.
        let leases = store
            .claim_due(
                &["a".to_owned()],
                "w",
                ClaimScope::Any,
                &[],
                now(),
                std::time::Duration::from_secs(60),
                5,
            )
            .await
            .unwrap();
        assert_eq!(leases.len(), 1, "version {version}");
        store
            .commit_run(run, 1, RunUpdate::new(RunStatus::Done, json!({})))
            .await
            .unwrap();
        assert_eq!(sched_at(&raw(&path), &run.to_string()), None);
    }
}

/// `trace_statements` counts the statements of the store it was called on, and no other store's in the same process
/// (the callback is a `fn` pointer, so it reads its counter from the thread that runs the call).
#[tokio::test]
async fn a_counter_sees_only_its_own_store() {
    let (traced, _) = store("traced").await;
    let (other, _) = store("other").await;
    let counter = Arc::new(AtomicU64::new(0));
    traced.trace_statements(counter.clone()).await.unwrap();
    counter.store(0, Ordering::Relaxed);

    other.create_run(NewRun::new("a", json!({}))).await.unwrap();
    assert_eq!(counter.load(Ordering::Relaxed), 0, "another store's call");
    traced
        .create_run(NewRun::new("a", json!({})))
        .await
        .unwrap();
    assert_eq!(counter.load(Ordering::Relaxed), 1, "its own call");

    let replaced = Arc::new(AtomicU64::new(0));
    traced.trace_statements(replaced.clone()).await.unwrap();
    traced.ping().await.unwrap();
    assert_eq!(counter.load(Ordering::Relaxed), 1, "the replaced counter");
    assert_eq!(replaced.load(Ordering::Relaxed), 1, "the new counter");
}

/// The budget of ADR 0094: the statements SQLite starts for one call (`BEGIN` and `COMMIT`
/// included, a trigger's statements not). A count that rises is a finding.
#[tokio::test]
async fn statements_per_operation_stay_within_the_budget() {
    let (store, _path) = store("budget").await;
    let counter = Arc::new(AtomicU64::new(0));
    store.trace_statements(counter.clone()).await.unwrap();
    let count = || counter.swap(0, Ordering::Relaxed);

    let run = store
        .create_run(NewRun::new("a", json!({})))
        .await
        .unwrap()
        .id;
    assert_eq!(count(), 1, "create_run");
    store.load_run(run).await.unwrap();
    assert_eq!(count(), 1, "load_run");
    store
        .commit_run(run, 1, RunUpdate::new(RunStatus::Runnable, json!({})))
        .await
        .unwrap();
    assert_eq!(count(), 1, "a headless commit");
    store
        .commit_run(run, 1, RunUpdate::new(RunStatus::Runnable, json!({})))
        .await
        .unwrap_err();
    assert_eq!(
        count(),
        2,
        "a lost commit: the attempt and the read that names the winner"
    );
    store
        .journal_put(run, JournalEntry::ok(0, "tool", json!({})))
        .await
        .unwrap();
    assert_eq!(count(), 1, "journal_put");
    store
        .claim_due(
            &["a".to_owned()],
            "w",
            ClaimScope::Pinned,
            &[],
            now(),
            std::time::Duration::from_secs(60),
            3,
        )
        .await
        .unwrap();
    assert_eq!(count(), 1, "claim_due");
    store
        .renew_lease(run, "w", now(), std::time::Duration::from_secs(60))
        .await
        .unwrap();
    assert_eq!(count(), 1, "renew_lease");
    store.release_lease(run, "w").await.unwrap();
    assert_eq!(count(), 1, "release_lease");
    store
        .push_put(NewPushConfig {
            run,
            id: "cfg".into(),
            agent: "a".into(),
            owner: "o".into(),
            config: json!({}),
            cursor: json!({}),
        })
        .await
        .unwrap();
    assert_eq!(count(), 1, "push_put");
    store
        .push_claim_due(
            &["a".to_owned()],
            "w",
            now(),
            std::time::Duration::from_secs(60),
            3,
        )
        .await
        .unwrap();
    assert_eq!(count(), 1, "push_claim_due");
    store
        .push_commit(
            run,
            "cfg",
            1,
            PushProgress {
                state: PushState::Active,
                cursor: json!({}),
                attempts: 0,
                last_error: None,
                next_attempt_at: now(),
            },
        )
        .await
        .unwrap();
    assert_eq!(count(), 1, "push_commit");
    let digest = BlobId::from_sha256(&[7; 32]);
    store.put_blob(&digest, b"bytes").await.unwrap();
    assert_eq!(count(), 1, "put_blob");
    store.purge_blobs(now()).await.unwrap();
    assert_eq!(count(), 1, "purge_blobs");
}

/// L2: a statement is prepared once. The one `prepare` of the crate is the migration's catalogue
/// question; everything else goes through `prepare_cached`, whose cache holds the whole set.
#[test]
fn every_statement_is_prepared_through_the_cache() {
    let source = include_str!("../src/lib.rs");
    assert_eq!(
        source.matches(".prepare(").count(),
        1,
        "only has_column prepares"
    );
    assert!(source.matches("prepare_cached(").count() >= 3);
}

/// A claim and the activity read one agent as `agent = ?` and several as a JSON list, and a claim
/// without busy runs leaves the list out: the four claim statements and the two activity ones
/// answer alike.
#[tokio::test]
async fn one_agent_and_many_agents_claim_and_count_alike() {
    let (store, _path) = store("agents").await;
    let ttl = std::time::Duration::from_secs(60);
    let mut ids = Vec::new();
    for agent in ["x", "y", "z"] {
        for _ in 0..2 {
            let run = store
                .create_run(NewRun::new(agent, json!({})))
                .await
                .unwrap();
            ids.push((agent, run.id));
        }
    }
    let agents = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    // One agent, no busy list.
    let got = store
        .claim_due(&agents(&["x"]), "w", ClaimScope::Any, &[], now(), ttl, 10)
        .await
        .unwrap();
    assert_eq!(got.len(), 2);
    assert!(got.iter().all(|l| l.run.agent == "x"));
    // One agent, a busy list that holds one of its runs.
    let y: Vec<_> = ids.iter().filter(|(a, _)| *a == "y").collect();
    let got = store
        .claim_due(
            &agents(&["y"]),
            "w",
            ClaimScope::Any,
            &[y[0].1],
            now(),
            ttl,
            10,
        )
        .await
        .unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].run.id, y[1].1);
    // Several agents, with and without a busy list: only z's two runs and y's busy one are left.
    let got = store
        .claim_due(
            &agents(&["y", "z"]),
            "w",
            ClaimScope::Any,
            &[y[0].1],
            now(),
            ttl,
            10,
        )
        .await
        .unwrap();
    assert_eq!(got.len(), 2);
    assert!(got.iter().all(|l| l.run.agent == "z"));
    let got = store
        .claim_due(
            &agents(&["x", "y", "z"]),
            "w",
            ClaimScope::Any,
            &[],
            now(),
            ttl,
            10,
        )
        .await
        .unwrap();
    assert_eq!(got.len(), 1, "the one run nobody leased");
    assert_eq!(got[0].run.id, y[0].1);
    // The activity: x's two runs are leased, none is due.
    let one = store.activity(&agents(&["x"]), now()).await.unwrap();
    assert_eq!((one.busy, one.next_due_at), (2, None));
    let many = store.activity(&agents(&["x", "y"]), now()).await.unwrap();
    assert_eq!((many.busy, many.next_due_at), (4, None));
    let none = store.activity(&[], now()).await.unwrap();
    assert_eq!(none.busy, 0);
}
