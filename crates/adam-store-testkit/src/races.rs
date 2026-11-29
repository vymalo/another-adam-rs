//! ADR 0095, slice T2: the store invariants under concurrency.
//!
//! [`store_races!`](crate::store_races) generates one test per case. A case takes [`Stores`] (two
//! handles on one database, built with a **small pool**, so a round has more workers than
//! connections) and a [`Load`] (workers and rounds). Every case follows one shape:
//!
//! 1. a round sets up its rows (an agent name of its own, so rounds never see each other);
//! 2. [`together`] starts `workers` tasks behind a barrier, alternating between the two handles, and
//!    bounds the round at [`ROUND_LIMIT`]: a store that deadlocks fails the case instead of hanging it;
//! 3. when the dust settles the case checks the **answers** (exactly one winner, a loser is a
//!    `Conflict`) and the **stored state** read through the other handle (what a loser must have left
//!    behind: nothing).
//!
//! A flaky case is a bug in the case or the store, never something to retry: every assertion holds for
//! every interleaving, and none depends on who wins.
//!
//! `ADAM_TEST_RACE_WORKERS` (default 32) and `ADAM_TEST_RACE_ROUNDS` (default 20) set the [`Load`].
//! A case that sweeps blobs (`purge` in its name) takes the blob suite's turn, like the conformance
//! cases of the same name, and the nextest group of the global sweeps serializes it between binaries.

use std::collections::{BTreeSet, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use adam_core::store::{add_ttl, now};
use adam_core::time::Timestamp;
use adam_core::{
    BlobId, BodyRow, BodyWrite, ClaimScope, ConversationScope, DynStore, JournalEntry,
    NewPushConfig, NewRun, PushProgress, PushState, RunId, RunQuery, RunStatus, RunUpdate,
    StoreError, WriteKey,
};
use futures::future::join_all;
use serde_json::{Value, json};
use uuid::Uuid;

/// What a round may take before it is called a deadlock.
pub const ROUND_LIMIT: Duration = Duration::from_secs(60);

/// The stores of a case: two handles on **one** database, so two pools (two processes' worth of
/// connections) contend for the same rows. A backend that has no second handle (the in-process
/// memory store) names one store twice.
#[derive(Clone)]
pub struct Stores {
    /// The first handle.
    pub first: DynStore,
    /// The second handle, over the same data.
    pub second: DynStore,
}

impl Stores {
    /// Two handles over one database.
    pub fn new(first: DynStore, second: DynStore) -> Self {
        Self { first, second }
    }

    /// One store, used as both handles (a backend that cannot be opened twice).
    pub fn one(store: DynStore) -> Self {
        Self {
            first: store.clone(),
            second: store,
        }
    }

    /// The handle worker `i` uses: the two take turns.
    pub fn pick(&self, i: usize) -> DynStore {
        if i.is_multiple_of(2) {
            self.first.clone()
        } else {
            self.second.clone()
        }
    }

    /// Create the schema through both handles (idempotent, safe to call concurrently).
    pub async fn migrate(&self) {
        self.first.migrate().await.expect("migrate");
        self.second.migrate().await.expect("migrate");
    }
}

/// How hard a case pushes.
#[derive(Clone, Copy, Debug)]
pub struct Load {
    /// Tasks started together in a round. More than the pool's connections on purpose.
    pub workers: usize,
    /// Rounds of a case (the heavy ones take a quarter, never fewer than 3).
    pub rounds: usize,
}

impl Load {
    /// The default load: 32 workers, 20 rounds.
    pub const DEFAULT: Load = Load {
        workers: 32,
        rounds: 20,
    };

    /// The load of the environment (`ADAM_TEST_RACE_WORKERS`, `ADAM_TEST_RACE_ROUNDS`).
    pub fn from_env() -> Self {
        fn read(name: &str, default: usize) -> usize {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<usize>().ok())
                .filter(|n| *n > 0)
                .unwrap_or(default)
        }
        Self {
            workers: read("ADAM_TEST_RACE_WORKERS", Self::DEFAULT.workers).max(2),
            rounds: read("ADAM_TEST_RACE_ROUNDS", Self::DEFAULT.rounds),
        }
    }

    fn heavy(self) -> usize {
        (self.rounds / 4).max(3)
    }
}

/// Run `f(0..n)` as `n` tasks that start together, and return their outputs in order. A round that
/// takes longer than [`ROUND_LIMIT`] fails: a deadlock is a failure, not a hang.
async fn together<T, F, Fut>(n: usize, f: F) -> Vec<T>
where
    T: Send + 'static,
    F: Fn(usize) -> Fut,
    Fut: Future<Output = T> + Send + 'static,
{
    let gate = Arc::new(tokio::sync::Barrier::new(n));
    let tasks: Vec<_> = (0..n)
        .map(|i| {
            let gate = gate.clone();
            let work = f(i);
            tokio::spawn(async move {
                gate.wait().await;
                work.await
            })
        })
        .collect();
    let joined = tokio::time::timeout(ROUND_LIMIT, join_all(tasks))
        .await
        .expect("a round did not finish in 60 s: the store deadlocked");
    joined
        .into_iter()
        .map(|r| r.expect("a worker task panicked"))
        .collect()
}

fn agent() -> String {
    crate::agent()
}

fn digest_of(bytes: &[u8]) -> BlobId {
    use sha2::Digest as _;
    let mut digest = [0_u8; 32];
    digest.copy_from_slice(&sha2::Sha256::digest(bytes));
    BlobId::from_sha256(&digest)
}

fn unique_bytes(what: &str) -> Vec<u8> {
    format!("{what}: {}", Uuid::new_v4()).into_bytes()
}

fn in_an_hour() -> Timestamp {
    now() + jiff::SignedDuration::from_hours(1)
}

fn head_doc(len: usize) -> Value {
    json!({ "v": 5, "agent": {}, "body": { "generation": null, "len": len } })
}

fn body(generation: Option<Uuid>, writer: Uuid, messages: &[String]) -> BodyWrite {
    BodyWrite {
        generation,
        writer,
        rows: messages
            .iter()
            .enumerate()
            .map(|(idx, message)| BodyRow {
                idx: u32::try_from(idx).expect("a short transcript"),
                message: json!(message),
            })
            .collect(),
    }
}

fn texts(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn row_texts(rows: &[BodyRow]) -> Vec<String> {
    rows.iter()
        .map(|r| r.message.as_str().expect("a text row").to_owned())
        .collect()
}

fn generation_of(head: &Value) -> Uuid {
    Uuid::parse_str(
        head["body"]["generation"]
            .as_str()
            .expect("the head names a generation"),
    )
    .expect("a uuid")
}

/// The one `Ok` of a round of commits, its worker; a loser must be a `Conflict` at `expected`
/// that names the version the winner reached.
fn the_winner<T: std::fmt::Debug>(
    what: &str,
    run: RunId,
    expected: u64,
    results: &[(usize, Result<T, StoreError>)],
) -> usize {
    let winners: Vec<usize> = results
        .iter()
        .filter(|(_, r)| r.is_ok())
        .map(|(i, _)| *i)
        .collect();
    assert_eq!(
        winners.len(),
        1,
        "{what}: exactly one commit per version may win, got {winners:?}"
    );
    for (i, result) in results {
        if let Err(err) = result {
            match err {
                StoreError::Conflict {
                    run: r,
                    expected: e,
                    actual,
                } => {
                    assert_eq!((*r, *e), (run, expected), "{what}: worker {i}: {err:?}");
                    assert_eq!(
                        *actual,
                        expected + 1,
                        "{what}: worker {i}: the loser names the version the winner reached"
                    );
                }
                other => panic!("{what}: worker {i}: a loser must see Conflict, got {other:?}"),
            }
        }
    }
    winners[0]
}

// ---------------------------------------------------------------------------------------------
// Commits
// ---------------------------------------------------------------------------------------------

/// Exactly one of N concurrent commits at one version wins, the losers are `Conflict`s that name the
/// winner's version, and the stored state is the winner's alone (three versions in a row per round).
pub async fn commits_have_one_winner_per_version(stores: Stores, load: Load) {
    for round in 0..load.rounds {
        let run = stores
            .first
            .create_run(NewRun::new(agent(), json!({ "round": round })))
            .await
            .unwrap();
        for version in (run.version..).take(3) {
            let results = together(load.workers, |i| {
                let store = stores.pick(i);
                let (id, v) = (run.id, version);
                async move {
                    let update =
                        RunUpdate::new(RunStatus::Runnable, json!({ "writer": i, "at": v }));
                    (i, store.commit_run(id, v, update).await)
                }
            })
            .await;
            let winner = the_winner(
                "commits_have_one_winner_per_version",
                run.id,
                version,
                &results,
            );
            let stored = stores.second.load_run(run.id).await.unwrap().unwrap();
            assert_eq!(stored.version, version + 1, "one version step");
            assert_eq!(
                stored.state,
                json!({ "writer": winner, "at": version }),
                "the stored state is the winner's, whole"
            );
        }
    }
}

/// N workers each read the run, append their id to its state and commit at the version they read,
/// reloading on `Conflict`: no write is lost, none applies twice, and the version counts them.
pub async fn no_lost_write(stores: Stores, load: Load) {
    for _ in 0..load.heavy() {
        let run = stores
            .first
            .create_run(NewRun::new(agent(), json!([])))
            .await
            .unwrap();
        let outcomes = together(load.workers, |i| {
            let store = stores.pick(i);
            let id = run.id;
            async move {
                let mut conflicts = 0_u32;
                loop {
                    let now = store.load_run(id).await.unwrap().unwrap();
                    let mut ids: Vec<Value> = now.state.as_array().cloned().unwrap_or_default();
                    ids.push(json!(i));
                    match store
                        .commit_run(
                            id,
                            now.version,
                            RunUpdate::new(RunStatus::Runnable, Value::Array(ids)),
                        )
                        .await
                    {
                        Ok(_) => return conflicts,
                        Err(StoreError::Conflict { .. }) => conflicts += 1,
                        Err(other) => panic!("worker {i}: {other:?}"),
                    }
                    assert!(conflicts < 10_000, "worker {i} never gets a turn");
                }
            }
        })
        .await;
        let stored = stores.second.load_run(run.id).await.unwrap().unwrap();
        let mut ids: Vec<u64> = stored
            .state
            .as_array()
            .expect("an array")
            .iter()
            .map(|v| v.as_u64().expect("an id"))
            .collect();
        ids.sort_unstable();
        let want: Vec<u64> = (0..load.workers as u64).collect();
        assert_eq!(
            ids, want,
            "every write landed once ({outcomes:?} conflicts)"
        );
        assert_eq!(stored.version, 1 + load.workers as u64);
    }
}

/// N tasks send one commit with one write key at one version: one version step, every answer is the
/// recorded record. Then N tasks with N different keys at the next version: one step, the rest
/// `Conflict`.
pub async fn a_write_key_retry_lands_once(stores: Stores, load: Load) {
    for round in 0..load.rounds {
        let run = stores
            .first
            .create_run(NewRun::new(agent(), json!({})))
            .await
            .unwrap();
        let key = WriteKey::new(format!("attempt-{round}-{}", RunId::new()));
        let wake = add_ttl(now(), Duration::from_secs(600));
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let (id, key) = (run.id, key.clone());
            async move {
                let update = RunUpdate::new(RunStatus::Parked, json!({ "turn": 1 }))
                    .write_key(key)
                    .wake_at(wake);
                (i, store.commit_run(id, 1, update).await)
            }
        })
        .await;
        let stored = stores.second.load_run(run.id).await.unwrap().unwrap();
        assert_eq!(stored.version, 2, "the key applied once, not {} times", {
            stored.version - 1
        });
        assert_eq!(stored.state, json!({ "turn": 1 }));
        let mut records = Vec::new();
        for (i, result) in &results {
            match result {
                Ok(rec) => records.push(rec.clone()),
                Err(StoreError::Conflict { actual: 2, .. }) => {}
                Err(other) => panic!("worker {i}: {other:?}"),
            }
        }
        assert!(!records.is_empty(), "somebody applied the commit");
        for rec in &records {
            assert_eq!(rec, &records[0], "every answer is the one recorded record");
        }
        assert_eq!(records[0].version, 2);
        assert_eq!(records[0].updated_at, stored.updated_at);

        // A retry after the dust: the recorded record again, nothing written.
        let again = stores
            .second
            .commit_run(
                run.id,
                1,
                RunUpdate::new(RunStatus::Parked, json!({ "turn": 1 }))
                    .write_key(key.clone())
                    .wake_at(wake),
            )
            .await
            .unwrap();
        assert_eq!(again, records[0], "the retry returns the recorded record");

        // Different keys at the next version: one step, the rest conflict.
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let id = run.id;
            async move {
                let update = RunUpdate::new(RunStatus::Runnable, json!({ "turn": 2, "w": i }))
                    .write_key(WriteKey::new(format!("w{i}-{}", Uuid::new_v4())));
                (i, store.commit_run(id, 2, update).await)
            }
        })
        .await;
        let winner = the_winner("a_write_key_retry_lands_once", run.id, 2, &results);
        let stored = stores.second.load_run(run.id).await.unwrap().unwrap();
        assert_eq!(stored.version, 3);
        assert_eq!(stored.state, json!({ "turn": 2, "w": winner }));
    }
}

/// Two instances, one key, one version: a retry that overlaps the original is the recorded record or
/// a plain `Conflict`, never a second application (the `version` is the proof).
pub async fn a_replay_overlapping_its_original_applies_once(stores: Stores, load: Load) {
    for _ in 0..load.heavy() {
        let run = stores
            .first
            .create_run(NewRun::new(agent(), json!({})))
            .await
            .unwrap();
        let key = WriteKey::new(format!("lost-ack-{}", RunId::new()));
        for (turn, version) in (0..3_u64).zip(1_u64..) {
            let results = together(4, |i| {
                let store = stores.pick(i);
                let (id, key, v) = (run.id, key.clone(), version);
                async move {
                    let update =
                        RunUpdate::new(RunStatus::Runnable, json!({ "turn": turn })).write_key(key);
                    store.commit_run(id, v, update).await
                }
            })
            .await;
            assert!(
                results.iter().any(Result::is_ok),
                "one of the attempts applied the commit: {results:?}"
            );
            let stored = stores.first.load_run(run.id).await.unwrap().unwrap();
            assert_eq!(stored.version, version + 1, "applied once");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Bodies and blob references: a refused write changes nothing
// ---------------------------------------------------------------------------------------------

/// N workers commit a **new generation** each at one version (a compaction, rows and head), then N
/// append to the winner's generation: the winner's generation holds the winner's rows and nothing
/// else, every loser's generation is empty, and the next append is not poisoned by a loser's row.
pub async fn a_loser_leaves_no_body_rows(stores: Stores, load: Load) {
    if !stores.first.keeps_bodies() {
        return;
    }
    for _ in 0..load.heavy() {
        let run = stores
            .first
            .create_run(NewRun::new(agent(), json!({})))
            .await
            .unwrap();
        let g0 = Uuid::new_v4();
        stores
            .first
            .commit_run(
                run.id,
                1,
                RunUpdate::new(RunStatus::Runnable, json!({ "split": 0 }))
                    .head(head_doc(2))
                    .body(body(Some(g0), Uuid::new_v4(), &texts(&["a", "b"]))),
            )
            .await
            .unwrap();

        // A compaction race: each attempt writes its own generation.
        let generations: Vec<Uuid> = (0..load.workers).map(|_| Uuid::new_v4()).collect();
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let (id, g) = (run.id, generations[i]);
            async move {
                let rows = texts(&["a", "b", &format!("x{i}")]);
                let update = RunUpdate::new(RunStatus::Runnable, json!({ "split": 1, "w": i }))
                    .head(head_doc(3))
                    .body(body(Some(g), Uuid::new_v4(), &rows));
                (i, store.commit_run(id, 2, update).await)
            }
        })
        .await;
        let winner = the_winner("a_loser_leaves_no_body_rows", run.id, 2, &results);
        let head = stores
            .second
            .load_head(run.id)
            .await
            .unwrap()
            .unwrap()
            .state;
        assert_eq!(
            generation_of(&head),
            generations[winner],
            "the head names the winner's"
        );
        assert_eq!(head["body"]["len"], 3);
        let rows = stores
            .second
            .body_list(run.id, generations[winner])
            .await
            .unwrap();
        assert_eq!(
            row_texts(&rows),
            texts(&["a", "b", &format!("x{winner}")]),
            "the head's generation is whole"
        );
        for (i, g) in generations.iter().enumerate().filter(|(i, _)| *i != winner) {
            let left = stores.second.body_list(run.id, *g).await.unwrap();
            assert!(left.is_empty(), "loser {i} left {} rows behind", left.len());
        }

        // An append race on the winner's generation: one row at slot 3, written by the winner.
        let g = generations[winner];
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let id = run.id;
            async move {
                let rows = texts(&["a", "b", &format!("x{winner}"), &format!("y{i}")]);
                let update = RunUpdate::new(RunStatus::Runnable, json!({ "split": 2, "w": i }))
                    .head(head_doc(4))
                    .body(body(None, Uuid::new_v4(), &rows));
                (i, store.commit_run(id, 3, update).await)
            }
        })
        .await;
        let appender = the_winner("a_loser_leaves_no_body_rows (append)", run.id, 3, &results);
        let rows = stores.second.body_list(run.id, g).await.unwrap();
        assert_eq!(
            row_texts(&rows),
            texts(&["a", "b", &format!("x{winner}"), &format!("y{appender}")]),
            "an append leaves exactly the winner's row at the slot, and no other"
        );
        // Not poisoned: the next append lands.
        stores
            .first
            .commit_run(
                run.id,
                4,
                RunUpdate::new(RunStatus::Runnable, json!({ "split": 3 }))
                    .head(head_doc(5))
                    .body(body(
                        None,
                        Uuid::new_v4(),
                        &texts(&[
                            "a",
                            "b",
                            &format!("x{winner}"),
                            &format!("y{appender}"),
                            "z",
                        ]),
                    )),
            )
            .await
            .unwrap();
        let rows = stores.second.body_list(run.id, g).await.unwrap();
        assert_eq!(rows.len(), 5, "the generation holds each row once");
    }
}

/// Every attempt of a round names a digest of its own (put before): the winner's survives a sweep and
/// every loser's is collected, which it cannot be if the loser left its reference behind. The sweep is
/// global, so the case takes the blob suite's turn (`purge` in the name).
pub async fn a_loser_leaves_no_blob_reference_purge(stores: Stores, load: Load) {
    if !stores.first.keeps_blobs() {
        return;
    }
    let _turn = crate::BLOB_SUITE.lock().await;
    for _ in 0..load.heavy() {
        let run = stores
            .first
            .create_run(NewRun::new(agent(), json!({})))
            .await
            .unwrap();
        let mut digests = Vec::new();
        for i in 0..load.workers {
            let bytes = unique_bytes(&format!("loser {i}"));
            let id = digest_of(&bytes);
            stores.pick(i).put_blob(&id, &bytes).await.unwrap();
            digests.push((id, bytes));
        }
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let (id, digest) = (run.id, digests[i].0.clone());
            async move {
                let update =
                    RunUpdate::new(RunStatus::Runnable, json!({ "w": i })).blobs(vec![digest]);
                (i, store.commit_run(id, 1, update).await)
            }
        })
        .await;
        let winner = the_winner(
            "a_loser_leaves_no_blob_reference_purge",
            run.id,
            1,
            &results,
        );
        stores.second.purge_blobs(in_an_hour()).await.unwrap();
        for (i, (id, bytes)) in digests.iter().enumerate() {
            let got = stores.first.get_blob(id).await.unwrap();
            if i == winner {
                assert_eq!(
                    got.as_ref(),
                    Some(bytes),
                    "the winner's reference keeps its blob"
                );
            } else {
                assert_eq!(
                    got, None,
                    "loser {i} left a reference that keeps its blob alive"
                );
            }
        }
        // Take it all back, so the database does not grow.
        stores
            .first
            .commit_run(run.id, 2, RunUpdate::new(RunStatus::Done, json!({})))
            .await
            .unwrap();
        stores
            .first
            .purge_finished(&run_agent(&stores, run.id).await, in_an_hour())
            .await
            .unwrap();
    }
}

async fn run_agent(stores: &Stores, run: RunId) -> String {
    stores
        .first
        .load_run(run)
        .await
        .unwrap()
        .expect("the run exists")
        .agent
}

/// N workers commit one run at one version, **all naming the same digest**: one inserts the reference,
/// the others find it present. Whoever loses must not take the reference the winner relies on: after
/// the round the digest survives a sweep. The same again for commits at a stale version when an earlier
/// commit already recorded the digest: a refusal removes only what it added.
pub async fn a_shared_digest_survives_refusals_purge(stores: Stores, load: Load) {
    if !stores.first.keeps_blobs() {
        return;
    }
    let _turn = crate::BLOB_SUITE.lock().await;
    for _ in 0..load.rounds {
        let bytes = unique_bytes("one digest, many racing commits");
        let digest = digest_of(&bytes);
        stores.first.put_blob(&digest, &bytes).await.unwrap();
        let run = stores
            .first
            .create_run(NewRun::new(agent(), json!({})))
            .await
            .unwrap();
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let (id, digest) = (run.id, digest.clone());
            async move {
                let update =
                    RunUpdate::new(RunStatus::Runnable, json!({ "w": i })).blobs(vec![digest]);
                (i, store.commit_run(id, 1, update).await)
            }
        })
        .await;
        the_winner(
            "a_shared_digest_survives_refusals_purge",
            run.id,
            1,
            &results,
        );
        stores.second.purge_blobs(in_an_hour()).await.unwrap();
        assert_eq!(
            stores.first.get_blob(&digest).await.unwrap().as_ref(),
            Some(&bytes),
            "the winner's reference was taken back by a loser"
        );

        // Stale commits naming the digest the run already references: all refused, none may drop it.
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let (id, digest) = (run.id, digest.clone());
            async move {
                let update =
                    RunUpdate::new(RunStatus::Runnable, json!({ "stale": i })).blobs(vec![digest]);
                store.commit_run(id, 1, update).await
            }
        })
        .await;
        for r in &results {
            assert!(matches!(r, Err(StoreError::Conflict { .. })), "{r:?}");
        }
        stores.second.purge_blobs(in_an_hour()).await.unwrap();
        assert_eq!(
            stores.first.get_blob(&digest).await.unwrap().as_ref(),
            Some(&bytes),
            "a refused commit took back a reference an earlier commit recorded"
        );

        stores
            .first
            .commit_run(run.id, 2, RunUpdate::new(RunStatus::Done, json!({})))
            .await
            .unwrap();
        let agent = run_agent(&stores, run.id).await;
        stores
            .first
            .purge_finished(&agent, in_an_hour())
            .await
            .unwrap();
        assert_eq!(
            stores.first.get_blob(&digest).await.unwrap(),
            None,
            "the last run took it"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Leases and claims
// ---------------------------------------------------------------------------------------------

async fn claim_ids(
    store: &DynStore,
    agent: &str,
    worker: &str,
    scope: ClaimScope,
    at: Timestamp,
    limit: usize,
) -> Vec<RunId> {
    store
        .claim_due(
            &[agent.to_owned()],
            worker,
            scope,
            &[],
            at,
            Duration::from_secs(60),
            limit,
        )
        .await
        .unwrap()
        .into_iter()
        .map(|lease| lease.run.id)
        .collect()
}

/// A claim never hands a run to two workers: N workers on two handles claim in small batches until
/// the agent has nothing due; every run is claimed once, and the lease the store reports is set.
pub async fn a_claim_never_hands_a_run_to_two_workers(stores: Stores, load: Load) {
    for _ in 0..load.heavy() {
        let agent = agent();
        let total = load.workers * 3;
        let mut all_runs = HashSet::new();
        for i in 0..total {
            let run = stores
                .first
                .create_run(NewRun::new(&agent, json!(i)))
                .await
                .unwrap();
            all_runs.insert(run.id);
        }
        let at = now() + jiff::SignedDuration::from_secs(1);
        let claimed = together(load.workers, |w| {
            let store = stores.pick(w);
            let agent = agent.clone();
            async move {
                let mut mine = Vec::new();
                loop {
                    let got = claim_ids(
                        &store,
                        &agent,
                        &format!("w{w}"),
                        ClaimScope::Any,
                        at,
                        1 + w % 4,
                    )
                    .await;
                    if got.is_empty() {
                        return mine;
                    }
                    mine.extend(got);
                }
            }
        })
        .await;
        let all: Vec<RunId> = claimed.iter().flatten().copied().collect();
        let unique: HashSet<RunId> = all.iter().copied().collect();
        assert_eq!(
            unique.len(),
            all.len(),
            "a run was leased to two workers at once"
        );
        assert_eq!(unique, all_runs, "every due run is claimed exactly once");
        for id in &all {
            let until = stores.second.lease_until(*id).await.unwrap();
            assert!(
                until.is_some_and(|u| u > at),
                "a claimed run carries its lease"
            );
        }
    }
}

/// A pinned claim gives a run to the first worker that takes it and to nobody else after: N workers
/// race for the runs, and a second round of claims by all of them returns each worker its own runs
/// only.
pub async fn a_pinned_run_has_one_owner(stores: Stores, load: Load) {
    for _ in 0..load.heavy() {
        let agent = agent();
        let total = load.workers * 2;
        for i in 0..total {
            stores
                .first
                .create_run(NewRun::new(&agent, json!(i)))
                .await
                .unwrap();
        }
        let at = now() + jiff::SignedDuration::from_secs(1);
        let split = together(load.workers, |w| {
            let store = stores.pick(w);
            let agent = agent.clone();
            async move {
                let name = format!("p{w}");
                let mut mine = Vec::new();
                loop {
                    let got = claim_ids(&store, &agent, &name, ClaimScope::Pinned, at, 3).await;
                    if got.is_empty() {
                        return (name, mine);
                    }
                    mine.extend(got);
                }
            }
        })
        .await;
        let all: Vec<RunId> = split.iter().flat_map(|(_, ids)| ids.clone()).collect();
        let unique: HashSet<RunId> = all.iter().copied().collect();
        assert_eq!(unique.len(), all.len(), "a run was claimed twice");
        assert_eq!(unique.len(), total, "every run is claimed exactly once");
        for (name, ids) in &split {
            for id in ids {
                stores.first.release_lease(*id, name).await.unwrap();
            }
        }
        // Everyone claims again at once: each gets back exactly its own.
        let again = together(load.workers, |w| {
            let store = stores.pick(w);
            let agent = agent.clone();
            let name = split[w].0.clone();
            async move {
                (
                    name.clone(),
                    claim_ids(&store, &agent, &name, ClaimScope::Pinned, at, 1000).await,
                )
            }
        })
        .await;
        for ((name, mut got), (_, want)) in again.into_iter().zip(&split) {
            let mut want = want.clone();
            got.sort();
            want.sort();
            assert_eq!(
                got, want,
                "{name} gets back its own runs and no other worker's"
            );
        }
    }
}

/// One run, one lease: N claimants at one instant give one lease; N renewals give the owner `true`
/// and nobody else; a release by a worker that is not the owner changes nothing while the owner
/// renews; and a renewal that races a takeover claim after expiry is exactly one of the two.
pub async fn a_lease_has_one_holder(stores: Stores, load: Load) {
    for _ in 0..load.rounds {
        let agent = agent();
        let run = stores
            .first
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .unwrap();
        let ttl = Duration::from_secs(60);
        let t0 = now() + jiff::SignedDuration::from_secs(1);

        // 1. One claimant wins.
        let got = together(load.workers, |w| {
            let store = stores.pick(w);
            let agent = agent.clone();
            async move {
                (
                    w,
                    claim_ids(&store, &agent, &format!("w{w}"), ClaimScope::Any, t0, 1).await,
                )
            }
        })
        .await;
        let holders: Vec<usize> = got
            .iter()
            .filter(|(_, ids)| !ids.is_empty())
            .map(|(w, _)| *w)
            .collect();
        assert_eq!(holders.len(), 1, "one lease, one holder: {holders:?}");
        let owner = holders[0];
        let owner_name = format!("w{owner}");
        assert_eq!(got[owner].1, vec![run.id]);

        // 2. Renew and release race: the owner's renew must hold against every other worker's
        // release and renew.
        let t1 = t0 + jiff::SignedDuration::from_secs(1);
        let results = together(load.workers, |w| {
            let store = stores.pick(w);
            let id = run.id;
            async move {
                let name = format!("w{w}");
                if w == owner {
                    store.renew_lease(id, &name, t1, ttl).await.unwrap()
                } else if w % 2 == 0 {
                    store.release_lease(id, &name).await.unwrap();
                    false
                } else {
                    store.renew_lease(id, &name, t1, ttl).await.unwrap()
                }
            }
        })
        .await;
        for (w, renewed) in results.iter().enumerate() {
            assert_eq!(*renewed, w == owner, "worker {w}: only the owner renews");
        }
        let until = stores.second.lease_until(run.id).await.unwrap();
        assert!(
            until.is_some_and(|u| u > t1),
            "a release by a worker that does not hold the lease cleared it: {until:?}"
        );
        let held = until.unwrap();

        // 3. The expiry race: the owner renews just inside its lease while N claimants arrive just
        // after it ended. Exactly one of the two outcomes is true.
        let inside = held - jiff::SignedDuration::from_millis(1);
        let after = held + jiff::SignedDuration::from_millis(1);
        let results = together(load.workers + 1, |w| {
            let store = stores.pick(w);
            let (id, agent, owner_name) = (run.id, agent.clone(), owner_name.clone());
            async move {
                if w == load.workers {
                    (
                        w,
                        Vec::new(),
                        store
                            .renew_lease(id, &owner_name, inside, ttl)
                            .await
                            .unwrap(),
                    )
                } else {
                    (
                        w,
                        claim_ids(&store, &agent, &format!("t{w}"), ClaimScope::Any, after, 1)
                            .await,
                        false,
                    )
                }
            }
        })
        .await;
        let takers: Vec<usize> = results
            .iter()
            .filter(|(_, ids, _)| !ids.is_empty())
            .map(|(w, _, _)| *w)
            .collect();
        let renewed = results.iter().any(|(_, _, r)| *r);
        assert!(takers.len() <= 1, "two takers hold one lease: {takers:?}");
        assert_eq!(
            renewed,
            takers.is_empty(),
            "a renewal and a takeover of one lease are exclusive (renewed {renewed}, takers {takers:?})"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Conversations
// ---------------------------------------------------------------------------------------------

fn open_statuses() -> Option<Vec<RunStatus>> {
    Some(vec![RunStatus::Runnable, RunStatus::Parked])
}

async fn open_runs(store: &DynStore, agent: &str, conversation: &str) -> Vec<RunId> {
    let mut query = RunQuery::new(
        agent,
        ConversationScope::Exact(conversation.to_owned()),
        1000,
    );
    query.statuses = open_statuses();
    store
        .list_runs(&query)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect()
}

/// A busy conversation admits one open run: N creates give one `Ok` and N-1 `ConversationBusy`; a
/// create racing the commit that closes the open run is busy or a new run, never two open; two
/// finished runs racing to re-open leave one open.
pub async fn a_busy_conversation_admits_one_open_run(stores: Stores, load: Load) {
    for round in 0..load.rounds {
        // N creates.
        let agent = agent();
        let conv = format!("hot-{round}");
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let (agent, conv) = (agent.clone(), conv.clone());
            async move {
                store
                    .create_run(NewRun::new(agent, json!({ "msg": i })).conversation(conv))
                    .await
            }
        })
        .await;
        assert_eq!(
            results.iter().filter(|r| r.is_ok()).count(),
            1,
            "one open run"
        );
        for r in results.iter().filter_map(|r| r.as_ref().err()) {
            assert!(matches!(r, StoreError::ConversationBusy { .. }), "{r:?}");
        }
        let first = results.iter().find_map(|r| r.as_ref().ok()).unwrap().id;
        assert_eq!(open_runs(&stores.second, &agent, &conv).await, vec![first]);

        // The close races the creates.
        let results = together(load.workers + 1, |i| {
            let store = stores.pick(i);
            let (agent, conv) = (agent.clone(), conv.clone());
            async move {
                if i == load.workers {
                    store
                        .commit_run(first, 1, RunUpdate::new(RunStatus::Done, json!({})))
                        .await
                        .map(|_| None)
                } else {
                    store
                        .create_run(NewRun::new(agent, json!({ "again": i })).conversation(conv))
                        .await
                        .map(|r| Some(r.id))
                }
            }
        })
        .await;
        let created: Vec<RunId> = results
            .iter()
            .filter_map(|r| r.as_ref().ok().copied().flatten())
            .collect();
        assert!(results[load.workers].is_ok(), "the close is not refused");
        for r in &results[..load.workers] {
            if let Err(e) = r {
                assert!(matches!(e, StoreError::ConversationBusy { .. }), "{e:?}");
            }
        }
        assert!(
            created.len() <= 1,
            "two creates both opened a run: {created:?}"
        );
        assert_eq!(
            open_runs(&stores.second, &agent, &conv).await,
            created,
            "the open run of the conversation is the one create that got in"
        );
        let open = stores
            .second
            .open_run_for_conversation(&agent, &conv)
            .await
            .unwrap();
        assert_eq!(open.map(|r| r.id), created.first().copied());

        // Two finished runs race to re-open.
        let conv = format!("reopen-{round}");
        let mut ids = Vec::new();
        for _ in 0..2 {
            let run = stores
                .first
                .create_run(NewRun::new(&agent, json!({})).conversation(&conv))
                .await;
            let run = match run {
                Ok(r) => r,
                Err(_) => unreachable!("the second create comes after the first was closed"),
            };
            stores
                .first
                .commit_run(run.id, 1, RunUpdate::new(RunStatus::Done, json!({})))
                .await
                .unwrap();
            ids.push(run.id);
        }
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let id = ids[i % 2];
            async move {
                store
                    .commit_run(
                        id,
                        2,
                        RunUpdate::new(RunStatus::Runnable, json!({ "again": i })),
                    )
                    .await
            }
        })
        .await;
        let ok = results.iter().filter(|r| r.is_ok()).count();
        assert_eq!(ok, 1, "two finished runs re-opened: {results:?}");
        for r in results.iter().filter_map(|r| r.as_ref().err()) {
            assert!(
                matches!(
                    r,
                    StoreError::ConversationBusy { .. } | StoreError::Conflict { .. }
                ),
                "{r:?}"
            );
        }
        assert_eq!(open_runs(&stores.second, &agent, &conv).await.len(), 1);
    }
}

// ---------------------------------------------------------------------------------------------
// The journal
// ---------------------------------------------------------------------------------------------

/// The journal keeps one entry per key: N writers on each of K positions with different payloads all
/// get the first writer's entry back, a different step name at a recorded position is
/// `NonDeterminism`, and the list is one entry per position in order.
pub async fn the_journal_keeps_one_entry_per_key(stores: Stores, load: Load) {
    for _ in 0..load.rounds {
        let run = stores
            .first
            .create_run(NewRun::new(agent(), json!({})))
            .await
            .unwrap();
        let positions = 6_u64;
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let id = run.id;
            async move {
                let seq = (i as u64) % positions;
                // Every fourth worker asks for another name at its position.
                let name = if i % 4 == 3 { "other" } else { "step" };
                let mut entry = JournalEntry::ok(seq, name, json!({ "writer": i }));
                entry.signature = Some(format!("sig-{i}"));
                (i, seq, store.journal_put(id, entry).await)
            }
        })
        .await;
        let listed = stores.second.journal_list(run.id).await.unwrap();
        let seqs: Vec<u64> = listed.iter().map(|e| e.seq).collect();
        let want: Vec<u64> = results
            .iter()
            .map(|(_, s, _)| *s)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        assert_eq!(seqs, want, "one entry per position, in order");
        for (i, seq, result) in &results {
            let stored = listed.iter().find(|e| e.seq == *seq).unwrap();
            match result {
                Ok(entry) => {
                    assert_eq!(
                        (&entry.name, entry.ok, &entry.payload, &entry.signature),
                        (&stored.name, stored.ok, &stored.payload, &stored.signature),
                        "worker {i}: the answer is the stored entry"
                    );
                }
                Err(StoreError::NonDeterminism {
                    seq: s, recorded, ..
                }) => {
                    assert_eq!(s, seq);
                    assert_eq!(recorded, &stored.name, "the recorded name is the winner's");
                    assert_ne!(stored.name, if i % 4 == 3 { "other" } else { "step" });
                }
                Err(other) => panic!("worker {i}: {other:?}"),
            }
        }
        // Whoever wrote a position is the writer of the payload everyone read back.
        for e in &listed {
            let writer = e.payload["writer"].as_u64().unwrap() as usize;
            assert_eq!(e.seq, (writer as u64) % positions);
            assert_eq!(
                e.signature.as_deref(),
                Some(format!("sig-{writer}").as_str())
            );
        }
    }
}

/// Appends racing a purge of the finished run: an append is recorded or `NotFound`, and a run that
/// is gone leaves no journal entry behind (the purge takes the journal with the run). Takes the blob
/// suite's turn: `purge_finished` sweeps blobs too.
pub async fn the_journal_and_a_purge_race_leave_no_orphan_purge(stores: Stores, load: Load) {
    let _turn = crate::BLOB_SUITE.lock().await;
    for _ in 0..load.heavy() {
        let agent = agent();
        let run = stores
            .first
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .unwrap();
        stores
            .first
            .commit_run(run.id, 1, RunUpdate::new(RunStatus::Done, json!({})))
            .await
            .unwrap();
        let results = together(load.workers + 1, |i| {
            let store = stores.pick(i);
            let (id, agent) = (run.id, agent.clone());
            async move {
                if i == load.workers {
                    store
                        .purge_finished(&agent, in_an_hour())
                        .await
                        .map(|n| (i, n, None))
                } else {
                    store
                        .journal_put(id, JournalEntry::ok(i as u64, "step", json!({ "w": i })))
                        .await
                        .map(|_| (i, 0, Some(())))
                }
            }
        })
        .await;
        for r in &results {
            if let Err(e) = r {
                assert!(
                    matches!(e, StoreError::NotFound(_)),
                    "an append beside a purge: {e:?}"
                );
            }
        }
        // A sweep skips a run another transaction holds (the run count "may be short", see
        // `Store::purge_finished`): the next call, with no writer left, takes it.
        if stores.first.load_run(run.id).await.unwrap().is_some() {
            let again = stores
                .first
                .purge_finished(&agent, in_an_hour())
                .await
                .unwrap();
            assert_eq!(again, 1, "a sweep with no writer left takes the run");
        }
        assert!(
            stores.first.load_run(run.id).await.unwrap().is_none(),
            "the run was purged"
        );
        assert!(
            stores.second.journal_list(run.id).await.unwrap().is_empty(),
            "an append that raced the purge left an entry for a run that is gone"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Push configurations
// ---------------------------------------------------------------------------------------------

fn new_push(run: RunId, agent: &str, id: &str) -> NewPushConfig {
    NewPushConfig {
        run,
        id: id.to_owned(),
        agent: agent.to_owned(),
        owner: "owner-1".to_owned(),
        config: json!({ "url": "https://hooks.example/a2a", "token": "t" }),
        cursor: json!({ "status": null }),
    }
}

fn progress(i: usize) -> PushProgress {
    PushProgress {
        state: PushState::Active,
        cursor: json!({ "by": i }),
        attempts: 0,
        last_error: None,
        next_attempt_at: add_ttl(now(), Duration::from_secs(3600)),
    }
}

/// A push claim is exclusive: N workers on two handles claim until nothing is due; every
/// configuration is leased once.
pub async fn a_push_claim_is_exclusive(stores: Stores, load: Load) {
    for _ in 0..load.heavy() {
        let agent = agent();
        let run = stores
            .first
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .unwrap();
        let total = load.workers * 2;
        for i in 0..total {
            stores
                .first
                .push_put(new_push(run.id, &agent, &format!("c{i:03}")))
                .await
                .unwrap();
        }
        let at = now() + jiff::SignedDuration::from_secs(1);
        let claimed = together(load.workers, |w| {
            let store = stores.pick(w);
            let agent = agent.clone();
            async move {
                let mut mine = Vec::new();
                loop {
                    let got = store
                        .push_claim_due(
                            std::slice::from_ref(&agent),
                            &format!("w{w}"),
                            at,
                            Duration::from_secs(60),
                            1 + w % 3,
                        )
                        .await
                        .unwrap();
                    if got.is_empty() {
                        return mine;
                    }
                    mine.extend(got.into_iter().map(|r| r.id));
                }
            }
        })
        .await;
        let all: Vec<String> = claimed.into_iter().flatten().collect();
        let unique: HashSet<&String> = all.iter().collect();
        assert_eq!(
            unique.len(),
            all.len(),
            "a config was leased to two workers at once"
        );
        assert_eq!(
            unique.len(),
            total,
            "every due config is claimed exactly once"
        );
    }
}

/// N progress commits at one version: one wins, the losers are `Conflict`s, and the stored cursor is
/// the winner's. A replacement racing a commit decides the order: the commit lands and the put
/// follows (version 3), or the put lands and the commit loses (version 2); the stored config is the
/// put's either way.
pub async fn push_commits_have_one_winner(stores: Stores, load: Load) {
    for _ in 0..load.rounds {
        let agent = agent();
        let run = stores
            .first
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .unwrap();
        stores
            .first
            .push_put(new_push(run.id, &agent, "hook"))
            .await
            .unwrap();
        let results = together(load.workers, |i| {
            let store = stores.pick(i);
            let id = run.id;
            async move { (i, store.push_commit(id, "hook", 1, progress(i)).await) }
        })
        .await;
        let winners: Vec<usize> = results
            .iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(i, _)| *i)
            .collect();
        assert_eq!(
            winners.len(),
            1,
            "exactly one progress commit per version: {winners:?}"
        );
        for (i, r) in &results {
            if let Err(e) = r {
                assert!(
                    matches!(
                        e,
                        StoreError::Conflict {
                            expected: 1,
                            actual: 2,
                            ..
                        }
                    ),
                    "worker {i}: {e:?}"
                );
            }
        }
        let stored = stores.second.push_list(run.id).await.unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].version, 2);
        assert_eq!(stored[0].cursor, json!({ "by": winners[0] }));

        // A replacement against a commit of the same version.
        let mut replacement = new_push(run.id, &agent, "hook");
        replacement.cursor = json!({ "replaced": true });
        let results = together(2, |i| {
            let store = stores.pick(i);
            let (id, replacement) = (run.id, replacement.clone());
            async move {
                if i == 0 {
                    store
                        .push_commit(id, "hook", 2, progress(99))
                        .await
                        .map(|r| r.version)
                } else {
                    store.push_put(replacement).await.map(|r| r.version)
                }
            }
        })
        .await;
        let stored = stores.second.push_list(run.id).await.unwrap();
        assert_eq!(
            stored[0].cursor,
            json!({ "replaced": true }),
            "the replacement is the last word"
        );
        match &results[0] {
            Ok(_) => assert_eq!(stored[0].version, 4, "commit then put: 2, 3, 4"),
            Err(StoreError::Conflict { .. }) => {
                assert_eq!(stored[0].version, 3, "put first: the commit lost");
            }
            Err(other) => panic!("{other:?}"),
        }
        assert!(results[1].is_ok(), "a put is never refused");
    }
}
