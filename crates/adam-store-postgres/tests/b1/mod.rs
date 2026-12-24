//! The B1 workload of ADR 0094,
//! shared by two test targets: `baseline.rs` (the table, by hand) and `stronger_budgets.rs` (the gate of ADR 0095, T4).
//! [`run`] measures every `Store` operation of a fixed workload once: the statements the server runs for one call
//! (read from `pg_stat_statements`) and the latency over `n` calls. Counting is described in `baseline.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)] // a measurement asserts by unwrapping; each target uses a subset

use std::future::Future;
use std::time::{Duration, Instant};

use adam_core::store::{add_ttl, now};
use adam_core::{
    BlobId, BodyRow, BodyWrite, ClaimScope, ConversationScope, JournalEntry, NewPushConfig, NewRun,
    PushProgress, PushState, RunId, RunQuery, RunRecord, RunStatus, RunUpdate, Store,
};
use adam_store_postgres::PgStore;
use deadpool_postgres::Pool;
use serde_json::{Value, json};
use uuid::Uuid;

/// Calls run before the counted one, so every statement is prepared on its connection.
pub const WARMUP: usize = 10;

/// The journal epoch every run of the workload carries, as the runtime's runs do: reading it is most of
/// what `open_runs_by_epoch` costs, and a run without one hides that.
const EPOCH: u32 = 1;

/// One measured operation.
pub struct Row {
    pub name: String,
    /// The statements the server ran for the counted call; `None` without `pg_stat_statements`.
    pub statements: Option<i64>,
    pub p50: Duration,
    pub p99: Duration,
    pub min: Duration,
}

/// What one pass of the workload measured.
pub struct Report {
    pub version: String,
    pub n: usize,
    pub counting: bool,
    pub rows: Vec<Row>,
}

struct Bench {
    admin: Pool,
    counting: bool,
    n: usize,
    rows: Vec<Row>,
}

impl Bench {
    /// Calls per operation: warm-up, one counted, then `n` timed.
    fn total(&self) -> usize {
        WARMUP + 1 + self.n
    }

    async fn reset(&self) {
        if self.counting {
            let client = self.admin.get().await.unwrap();
            client
                .query_one("SELECT pg_stat_statements_reset() IS NOT NULL", &[])
                .await
                .unwrap();
        }
    }

    async fn calls(&self) -> Option<i64> {
        if !self.counting {
            return None;
        }
        let client = self.admin.get().await.unwrap();
        let row = client
            .query_one(
                "SELECT coalesce(sum(calls), 0)::bigint FROM pg_stat_statements
                  WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database())
                    AND query NOT LIKE '%pg_stat_statements%'",
                &[],
            )
            .await
            .unwrap();
        Some(row.get(0))
    }

    /// Measure one operation: `setup(i)` is untimed and uncounted, `op(i)` is the call.
    async fn measure<S, SF, O, OF>(&mut self, name: &str, mut setup: S, mut op: O)
    where
        S: FnMut(usize) -> SF,
        SF: Future<Output = ()>,
        O: FnMut(usize) -> OF,
        OF: Future<Output = ()>,
    {
        for i in 0..WARMUP {
            setup(i).await;
            op(i).await;
        }
        setup(WARMUP).await;
        self.reset().await;
        op(WARMUP).await;
        let statements = self.calls().await;
        let mut times = Vec::with_capacity(self.n);
        for i in WARMUP + 1..self.total() {
            setup(i).await;
            let started = Instant::now();
            op(i).await;
            times.push(started.elapsed());
        }
        times.sort();
        let p50 = times[times.len() / 2];
        let p99 = times[(times.len() * 99 / 100).min(times.len() - 1)];
        self.rows.push(Row {
            name: name.to_owned(),
            statements,
            p50,
            p99,
            min: times[0],
        });
    }
}

async fn no_setup(_: usize) {}

fn digest() -> BlobId {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    BlobId::from_sha256(&bytes)
}

/// A new run of `agent`, optionally in a conversation.
async fn make_run(store: &PgStore, agent: &str, conversation: Option<String>) -> RunRecord {
    let mut new = NewRun::new(
        agent,
        json!({"epoch": EPOCH, "turn": 0, "text": "x".repeat(200)}),
    );
    new.conversation_id = conversation;
    store.create_run(new).await.unwrap()
}

fn rows(count: usize) -> Vec<BodyRow> {
    (0..count)
        .map(|idx| BodyRow {
            idx: u32::try_from(idx).unwrap(),
            message: json!({"role": "user", "text": format!("message {idx}")}),
        })
        .collect()
}

fn head() -> Value {
    json!({"v": 5, "epoch": EPOCH, "turns": 1, "body": {}})
}

/// Whether the server counts statements: `pg_stat_statements` is in `shared_preload_libraries` and the extension is
/// created (the call creates it) in the database.
pub async fn counting_available(admin: &Pool) -> bool {
    let Ok(client) = admin.get().await else {
        return false;
    };
    client
        .batch_execute("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
        .await
        .is_ok()
        && client
            .query_one("SELECT pg_stat_statements_reset() IS NOT NULL", &[])
            .await
            .is_ok()
}

/// Run the whole workload against `url`: `n` timed calls per operation after the warm-up and one counted call.
/// Each pass uses a table prefix and agent names of its own, so passes can follow each other on one database.
pub async fn run(url: &str, n: usize) -> Report {
    let admin = crate::support::pool(url, 1);
    let counting = counting_available(&admin).await;
    let version: String = crate::support::scalar(&admin, "SHOW server_version", &[]).await;
    let prefix = format!("adam_b1_{}_", &Uuid::new_v4().simple().to_string()[..10]);
    let store = PgStore::from_pool(crate::support::pool(url, 4))
        .with_table_prefix(&prefix)
        .unwrap();
    // `ADAM_STORE_WRITE_PATH=queue` (feature `pgmq`, pgmq in the database) measures the commit and
    // the journal append through the queue; the other operations stay direct.
    #[cfg(feature = "pgmq")]
    let store = if std::env::var("ADAM_STORE_WRITE_PATH").as_deref() == Ok("queue") {
        store
            .with_write_path(adam_store_postgres::WritePath::Queue)
            .unwrap()
    } else {
        store
    };
    store.migrate().await.unwrap();
    let store = &store;
    let mut b = Bench {
        admin,
        counting,
        n,
        rows: Vec::new(),
    };
    let total = b.total();
    let agent = format!("b1-{}", &Uuid::new_v4().simple().to_string()[..10]);
    let agent = agent.as_str();

    // --- creation and reads -------------------------------------------------------------------
    b.measure("create_run", no_setup, |_| async move {
        make_run(store, agent, None).await;
    })
    .await;

    let one = make_run(store, agent, Some(format!("c-{agent}"))).await;
    let id = one.id;
    b.measure("load_run", no_setup, |_| async move {
        store.load_run(id).await.unwrap().unwrap();
    })
    .await;
    b.measure("load_head", no_setup, |_| async move {
        store.load_head(id).await.unwrap().unwrap();
    })
    .await;
    b.measure("run_header", no_setup, |_| async move {
        store.run_header(id).await.unwrap().unwrap();
    })
    .await;
    b.measure("open_run_for_conversation", no_setup, |_| async move {
        let conversation = format!("c-{agent}");
        store
            .open_run_for_conversation(agent, &conversation)
            .await
            .unwrap()
            .unwrap();
    })
    .await;
    b.measure("lease_until", no_setup, |_| async move {
        store.lease_until(id).await.unwrap();
    })
    .await;

    // --- commits ------------------------------------------------------------------------------
    // One run per call, committed once at version 1, so every call is a first commit.
    let mut fresh = Vec::new();
    for _ in 0..total {
        fresh.push(make_run(store, agent, None).await.id);
    }
    let fresh = &fresh;
    b.measure("commit_run: headless", no_setup, |i| async move {
        let update = RunUpdate::new(RunStatus::Runnable, json!({"epoch": EPOCH, "turn": 1}));
        store.commit_run(fresh[i], 1, update).await.unwrap();
    })
    .await;

    let mut fresh = Vec::new();
    for _ in 0..total {
        fresh.push(make_run(store, agent, None).await.id);
    }
    let fresh = &fresh;
    b.measure(
        "commit_run: parked with a wake time",
        no_setup,
        |i| async move {
            let mut update = RunUpdate::new(RunStatus::Parked, json!({"epoch": EPOCH, "turn": 1}));
            update = update.wake_at(add_ttl(now(), Duration::from_secs(60)));
            store.commit_run(fresh[i], 1, update).await.unwrap();
        },
    )
    .await;

    // A stale version: the second commit at version 1 conflicts.
    let mut fresh = Vec::new();
    for _ in 0..total {
        let run = make_run(store, agent, None).await;
        let update = RunUpdate::new(RunStatus::Runnable, json!({"epoch": EPOCH, "turn": 1}));
        store.commit_run(run.id, 1, update).await.unwrap();
        fresh.push(run.id);
    }
    let fresh = &fresh;
    b.measure(
        "commit_run: conflict (stale version)",
        no_setup,
        |i| async move {
            let update = RunUpdate::new(RunStatus::Runnable, json!({"epoch": EPOCH, "turn": 2}));
            store.commit_run(fresh[i], 1, update).await.unwrap_err();
        },
    )
    .await;

    b.measure("commit_run: missing run", no_setup, |_| async move {
        let update = RunUpdate::new(RunStatus::Runnable, json!({"epoch": EPOCH, "turn": 1}));
        store.commit_run(RunId::new(), 1, update).await.unwrap_err();
    })
    .await;

    let mut fresh = Vec::new();
    for _ in 0..total {
        fresh.push(make_run(store, agent, None).await.id);
    }
    let fresh = &fresh;
    b.measure("commit_run: with a head", no_setup, |i| async move {
        let update =
            RunUpdate::new(RunStatus::Runnable, Value::Null).head(json!({"v": 5, "epoch": EPOCH}));
        store.commit_run(fresh[i], 1, update).await.unwrap();
    })
    .await;

    // A first body: a new generation of 8 rows.
    let mut fresh = Vec::new();
    for _ in 0..total {
        fresh.push(make_run(store, agent, None).await.id);
    }
    let fresh = &fresh;
    b.measure(
        "commit_run: head and first body (8 rows)",
        no_setup,
        |i| async move {
            let body = BodyWrite {
                generation: None,
                rows: rows(8),
                writer: Uuid::new_v4(),
            };
            let update = RunUpdate::new(RunStatus::Runnable, Value::Null)
                .head(head())
                .body(body);
            store.commit_run(fresh[i], 1, update).await.unwrap();
        },
    )
    .await;

    // An append: one run, one more row per call, the transcript passed in full as the runtime
    // does; the store writes only the rows after the head's length.
    let appender = make_run(store, agent, None).await.id;
    {
        let body = BodyWrite {
            generation: None,
            rows: rows(8),
            writer: Uuid::new_v4(),
        };
        let update = RunUpdate::new(RunStatus::Runnable, Value::Null)
            .head(head())
            .body(body);
        store.commit_run(appender, 1, update).await.unwrap();
    }
    b.measure(
        "commit_run: head and body append (1 row)",
        no_setup,
        |i| async move {
            let body = BodyWrite {
                generation: None,
                rows: rows(9 + i),
                writer: Uuid::new_v4(),
            };
            let update = RunUpdate::new(RunStatus::Runnable, Value::Null)
                .head(head())
                .body(body);
            let expected = 2 + u64::try_from(i).unwrap();
            store.commit_run(appender, expected, update).await.unwrap();
        },
    )
    .await;

    // Blob references: two digests per commit.
    let mut fresh = Vec::new();
    for _ in 0..total {
        fresh.push(make_run(store, agent, None).await.id);
    }
    let fresh = &fresh;
    b.measure(
        "commit_run: two blob references",
        no_setup,
        |i| async move {
            let update = RunUpdate::new(RunStatus::Runnable, json!({"epoch": EPOCH, "turn": 1}))
                .blobs(vec![digest(), digest()]);
            store.commit_run(fresh[i], 1, update).await.unwrap();
        },
    )
    .await;

    // --- the journal --------------------------------------------------------------------------
    let journaled = make_run(store, agent, None).await.id;
    b.measure("journal_put: a new entry", no_setup, |i| async move {
        let mut entry = JournalEntry::ok(u64::try_from(i).unwrap(), "tool", json!({"i": i}));
        entry.signature = Some("a.b.c".to_owned());
        store.journal_put(journaled, entry).await.unwrap();
    })
    .await;
    b.measure(
        "journal_put: a replay (same name)",
        no_setup,
        |_| async move {
            let entry = JournalEntry::ok(0, "tool", json!({"i": 0}));
            store.journal_put(journaled, entry).await.unwrap();
        },
    )
    .await;
    b.measure(
        "journal_put: another name (non-determinism)",
        no_setup,
        |_| async move {
            let entry = JournalEntry::ok(0, "other", json!({"i": 0}));
            store.journal_put(journaled, entry).await.unwrap_err();
        },
    )
    .await;
    b.measure("journal_get", no_setup, |_| async move {
        store.journal_get(journaled, 0).await.unwrap().unwrap();
    })
    .await;
    b.measure(
        "journal_list (all entries of the run)",
        no_setup,
        |_| async move {
            store.journal_list(journaled).await.unwrap();
        },
    )
    .await;

    // --- claims and leases --------------------------------------------------------------------
    let claim_agent = format!("{agent}-claim");
    let claim_agent = claim_agent.as_str();
    for _ in 0..total {
        make_run(store, claim_agent, None).await;
    }
    b.measure("claim_due (limit 1)", no_setup, |_| async move {
        let leases = store
            .claim_due(
                &[claim_agent.to_owned()],
                "w1",
                ClaimScope::Any,
                &[],
                now(),
                Duration::from_secs(300),
                1,
            )
            .await
            .unwrap();
        assert_eq!(leases.len(), 1);
    })
    .await;
    let pinned_agent = format!("{agent}-pinned");
    let pinned_agent = pinned_agent.as_str();
    for _ in 0..total {
        make_run(store, pinned_agent, None).await;
    }
    b.measure("claim_due (pinned, limit 1)", no_setup, |_| async move {
        let leases = store
            .claim_due(
                &[pinned_agent.to_owned()],
                "w1",
                ClaimScope::Pinned,
                &[],
                now(),
                Duration::from_secs(300),
                1,
            )
            .await
            .unwrap();
        assert_eq!(leases.len(), 1);
    })
    .await;
    let leased = store
        .claim_due(
            &[format!("{agent}-lease")],
            "w2",
            ClaimScope::Any,
            &[],
            now(),
            Duration::from_secs(300),
            1,
        )
        .await
        .unwrap();
    assert!(leased.is_empty());
    let lease_run = make_run(store, &format!("{agent}-lease"), None).await.id;
    store
        .claim_due(
            &[format!("{agent}-lease")],
            "w2",
            ClaimScope::Any,
            &[],
            now(),
            Duration::from_secs(300),
            1,
        )
        .await
        .unwrap();
    b.measure("renew_lease", no_setup, |_| async move {
        let renewed = store
            .renew_lease(lease_run, "w2", now(), Duration::from_secs(300))
            .await
            .unwrap();
        assert!(renewed);
    })
    .await;
    b.measure("release_lease", no_setup, |_| async move {
        store.release_lease(lease_run, "w2").await.unwrap();
    })
    .await;
    b.measure("activity", no_setup, |_| async move {
        store.activity(&[agent.to_owned()], now()).await.unwrap();
    })
    .await;
    b.measure("open_runs_by_epoch", no_setup, |_| async move {
        store
            .open_runs_by_epoch(&[agent.to_owned()])
            .await
            .unwrap()
            .unwrap();
    })
    .await;

    // --- listing ------------------------------------------------------------------------------
    let list_agent = format!("{agent}-list");
    let list_agent = list_agent.as_str();
    for i in 0..40 {
        make_run(store, list_agent, Some(format!("owner/{i}"))).await;
    }
    b.measure("list_runs (prefix, page of 20)", no_setup, |_| async move {
        let query = RunQuery::new(list_agent, ConversationScope::Prefix("owner/".into()), 20);
        assert_eq!(store.list_runs(&query).await.unwrap().len(), 20);
    })
    .await;
    b.measure("count_runs (prefix)", no_setup, |_| async move {
        let query = RunQuery::new(list_agent, ConversationScope::Prefix("owner/".into()), 20);
        store.count_runs(&query).await.unwrap();
    })
    .await;

    // --- push configurations ------------------------------------------------------------------
    let push_agent = format!("{agent}-push");
    let push_agent = push_agent.as_str();
    let pushed = make_run(store, push_agent, None).await.id;
    b.measure("push_put (replace)", no_setup, |_| async move {
        store
            .push_put(NewPushConfig {
                run: pushed,
                id: "cfg".to_owned(),
                agent: push_agent.to_owned(),
                owner: "owner".to_owned(),
                config: json!({"url": "https://example.test/hook"}),
                cursor: json!({"after": 0}),
            })
            .await
            .unwrap();
    })
    .await;
    b.measure("push_list", no_setup, |_| async move {
        store.push_list(pushed).await.unwrap();
    })
    .await;
    // One config per call to claim and commit.
    let mut configs = Vec::new();
    for _ in 0..total {
        let run = make_run(store, push_agent, None).await.id;
        store
            .push_put(NewPushConfig {
                run,
                id: "cfg".to_owned(),
                agent: push_agent.to_owned(),
                owner: "owner".to_owned(),
                config: json!({}),
                cursor: json!({}),
            })
            .await
            .unwrap();
        configs.push(run);
    }
    let configs = &configs;
    b.measure("push_claim_due (limit 1)", no_setup, |_| async move {
        let claimed = store
            .push_claim_due(
                &[push_agent.to_owned()],
                "w1",
                now(),
                Duration::from_secs(300),
                1,
            )
            .await
            .unwrap();
        assert_eq!(claimed.len(), 1);
    })
    .await;
    b.measure("push_commit", no_setup, |i| async move {
        // Version 1 is the put's; the claim does not bump it.
        let progress = PushProgress {
            state: PushState::Active,
            cursor: json!({"after": 1}),
            attempts: 0,
            last_error: None,
            next_attempt_at: now(),
        };
        store
            .push_commit(configs[i], "cfg", 1, progress)
            .await
            .unwrap();
    })
    .await;
    b.measure("push_delete", no_setup, |i| async move {
        store.push_delete(configs[i], "cfg").await.unwrap();
    })
    .await;

    // --- blobs and bodies ---------------------------------------------------------------------
    let bytes = vec![7u8; 4096];
    let bytes = &bytes;
    let stored = digest();
    store.put_blob(&stored, bytes).await.unwrap();
    let stored = &stored;
    b.measure("put_blob (4 KiB, new)", no_setup, |_| async move {
        store.put_blob(&digest(), bytes).await.unwrap();
    })
    .await;
    b.measure("blob_stored", no_setup, |_| async move {
        assert!(store.blob_stored(stored).await.unwrap());
    })
    .await;
    b.measure("get_blob (4 KiB)", no_setup, |_| async move {
        store.get_blob(stored).await.unwrap().unwrap();
    })
    .await;
    let body_run = make_run(store, agent, None).await.id;
    let generation = Uuid::new_v4();
    {
        let body = BodyWrite {
            generation: Some(generation),
            rows: rows(50),
            writer: Uuid::new_v4(),
        };
        let update = RunUpdate::new(RunStatus::Runnable, Value::Null)
            .head(head())
            .body(body);
        store.commit_run(body_run, 1, update).await.unwrap();
    }
    b.measure("body_list (50 rows)", no_setup, |_| async move {
        assert_eq!(
            store.body_list(body_run, generation).await.unwrap().len(),
            50
        );
    })
    .await;
    b.measure("gc_body (nothing to collect)", no_setup, |_| async move {
        store
            .gc_body(body_run, generation, add_ttl(now(), Duration::from_secs(1)))
            .await
            .unwrap();
    })
    .await;

    // --- purge --------------------------------------------------------------------------------
    let purge_agent = format!("{agent}-purge");
    let purge_agent = purge_agent.as_str();
    b.measure(
        "purge_finished (5 finished runs per call)",
        |_| async move {
            for _ in 0..5 {
                let mut new = NewRun::new(purge_agent, json!({}));
                new.status = RunStatus::Done;
                store.create_run(new).await.unwrap();
            }
        },
        |_| async move {
            let before = add_ttl(now(), Duration::from_secs(3600));
            assert_eq!(store.purge_finished(purge_agent, before).await.unwrap(), 5);
        },
    )
    .await;
    b.measure(
        "purge_blobs (nothing old enough)",
        no_setup,
        |_| async move {
            store
                .purge_blobs(adam_core::Timestamp(jiff::Timestamp::UNIX_EPOCH))
                .await
                .unwrap();
        },
    )
    .await;

    // --- the memory (feature `memory`, ADR 0094 M1) ---------------------------------------------
    #[cfg(feature = "memory")]
    {
        use adam_memory::Memory;
        use adam_memory_testkit::{LessonPlan, audience, lesson_draft, memory_scope};
        use adam_store_postgres::PgMemory;
        let plan = LessonPlan::default();
        let memory = PgMemory::from_pool(
            crate::support::pool(url, 2),
            plan.settings.clone(),
            memory_scope(&format!("b1-{}", &Uuid::new_v4().simple().to_string()[..8])),
        )
        .with_table_prefix(&prefix)
        .unwrap();
        let memory = &memory;
        let aud = audience("b1");
        let aud = &aud;
        b.measure("memory record (a new lesson)", no_setup, |i| async move {
            // 128 lessons an audience: a new audience for each call keeps the limit out of the way.
            let own = audience(&format!("b1-{i}"));
            memory
                .record(lesson_draft(&own, &format!("lesson {i}")))
                .await
                .unwrap();
        })
        .await;
        memory
            .record(lesson_draft(aud, "the lockfile is stale"))
            .await
            .unwrap();
        b.measure("memory recall (one lesson)", no_setup, |_| async move {
            assert_eq!(memory.recall(aud).await.unwrap().len(), 1);
        })
        .await;
        b.measure(
            "memory retire (already retired)",
            no_setup,
            |_| async move {
                memory.retire(aud, "the lockfile is stale").await.unwrap();
            },
        )
        .await;
    }

    Report {
        version,
        n: b.n,
        counting: b.counting,
        rows: b.rows,
    }
}
