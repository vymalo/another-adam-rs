//! The promotion pass as a scheduled run (ADR 0096 slice P2), on the memory store with a manual
//! clock and a real worker: a pass runs at each due time and not before, the watermark lives in the
//! run's state and moves only when a pass answers `Ok`, a timeout is a failed pass, a downtime runs
//! one pass, two processes sharing a store run one pass per due time, and a changed cron restarts
//! the run with no watermark.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use adam_cell::Cell;
use adam_core::time::Timestamp;
use adam_core::{ConversationScope, DynStore, MemoryStore, RunQuery, RunRecord, RunStatus};
use adam_error::ErrorClass;
use adam_memory::{DynPromotionPass, MemoryError, PassError, PassInput, PassReport, PromotionPass};
use adam_runtime::{Clock, ManualClock, Runtime, RuntimeError};
use adam_schedule::{
    PROMOTION_CHANGED_REASON, PromotionAgent, PromotionReconciled, PromotionState,
    promotion_agent_name, promotion_conversation_id, promotion_until_stopped, reconcile_promotion,
};
use async_trait::async_trait;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const AGENT: &str = "coder";
const SIX_HOURS: &str = "0 */6 * * *";

/// What a scripted pass does when it is asked.
#[derive(Clone, Copy)]
enum Do {
    Succeed,
    Fail,
    Hang,
}

/// A pass that records what it was given and does what the test says next.
#[derive(Default)]
struct Scripted {
    inputs: Cell<Vec<PassInput>>,
    fail: Cell<bool>,
    hang: Cell<bool>,
    calls: AtomicUsize,
}

impl Scripted {
    fn set(&self, what: Do) {
        self.fail.set(matches!(what, Do::Fail));
        self.hang.set(matches!(what, Do::Hang));
    }

    fn inputs(&self) -> Vec<PassInput> {
        self.inputs.get()
    }
}

#[async_trait]
impl PromotionPass for Scripted {
    async fn run(&self, input: &PassInput) -> Result<PassReport, PassError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inputs.with(|inputs| inputs.push(input.clone()));
        if self.hang.get() {
            std::future::pending::<()>().await;
        }
        if self.fail.get() {
            return Err(PassError::from(MemoryError::backend(
                std::io::Error::other("L2 is down"),
            )));
        }
        let mut report = PassReport::new(3, input.now);
        report.promoted.push(adam_memory::PromotionId::of(
            "a cause",
            &adam_memory::Audience::new("coder"),
        ));
        Ok(report)
    }
}

fn runtime(store: &DynStore, clock: &ManualClock, pass: &Arc<Scripted>) -> Runtime {
    let dyn_pass: DynPromotionPass = pass.clone();
    Runtime::builder(store.clone())
        .agent(PromotionAgent::new(AGENT, dyn_pass).timeout(Duration::from_millis(300)))
        .clock(clock.clone())
        .poll_interval(Duration::from_millis(10))
        .lease_ttl(Duration::from_secs(10))
        .build()
}

struct Worker {
    stop: oneshot::Sender<()>,
    handle: tokio::task::JoinHandle<Result<(), RuntimeError>>,
}

fn spawn_worker(rt: &Runtime) -> Worker {
    let (stop, rx) = oneshot::channel::<()>();
    let rt = rt.clone();
    let handle = tokio::spawn(async move {
        rt.run_worker(async {
            let _ = rx.await;
        })
        .await
    });
    Worker { stop, handle }
}

impl Worker {
    async fn stop(self) {
        let _ = self.stop.send(());
        tokio::time::timeout(Duration::from_secs(10), self.handle)
            .await
            .expect("worker stops in time")
            .expect("worker task")
            .expect("worker result");
    }
}

async fn runs(store: &DynStore) -> Vec<RunRecord> {
    store
        .list_runs(&RunQuery::new(
            promotion_agent_name(AGENT),
            ConversationScope::Exact(promotion_conversation_id(AGENT)),
            100,
        ))
        .await
        .unwrap()
}

async fn until<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !check().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn state(rt: &Runtime, store: &DynStore) -> PromotionState {
    let open = runs(store)
        .await
        .into_iter()
        .find(|r| r.status.is_open())
        .expect("an open promotion run");
    let view = rt.view(open.id).await.unwrap().unwrap();
    serde_json::from_value(view.state).unwrap()
}

/// Wait for `n` passes to be recorded in the run's state (the run parks after each).
async fn passes_recorded(rt: &Runtime, store: &DynStore, n: usize) {
    until("the passes to be recorded", || async {
        let open = runs(store).await.into_iter().find(|r| r.status.is_open());
        match open {
            Some(rec) if rec.status == RunStatus::Parked => {
                let view = rt.view(rec.id).await.unwrap().unwrap();
                serde_json::from_value::<PromotionState>(view.state)
                    .map(|s| s.passes.len() == n)
                    .unwrap_or(false)
            }
            _ => false,
        }
    })
    .await;
}

/// A clock at half past the current hour. `ManualClock` follows the wall clock plus what a test advanced, so a test
/// that started a moment before a due time (every six hours, or 03:00) would see the pass fire early when the wall
/// clock crossed it while the test ran. Thirty minutes from any hour, no test run crosses one.
fn half_past_clock() -> ManualClock {
    let clock = ManualClock::new();
    let into_hour = clock.now().0.as_second().rem_euclid(3600);
    clock.advance(Duration::from_secs(
        u64::try_from((1800 - into_hour).rem_euclid(3600)).expect("non-negative"),
    ));
    clock
}

const SIX: Duration = Duration::from_secs(6 * 3600);

/// The pass runs at each due time and not before; its first input has no watermark and the next
/// one is the previous report's `next_watermark`, read from the run's state.
#[tokio::test]
async fn a_pass_runs_at_each_due_time_with_the_watermark_in_the_state() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let pass = Arc::new(Scripted::default());
    let rt = runtime(&store, &clock, &pass);
    let worker = spawn_worker(&rt);
    assert_eq!(
        reconcile_promotion(&rt, AGENT, SIX_HOURS, "coder")
            .await
            .unwrap(),
        PromotionReconciled::Started
    );

    // Not before it is due.
    clock.advance(Duration::from_secs(60));
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(pass.calls.load(Ordering::SeqCst), 0);
    assert!(state(&rt, &store).await.watermark.is_none());

    clock.advance(SIX);
    passes_recorded(&rt, &store, 1).await;
    let first = state(&rt, &store).await;
    assert!(first.passes[0].ok && first.passes[0].promoted == 1);
    assert_eq!(first.passes[0].evidence_submitted, 3);
    assert_eq!(first.watermark, Some(first.passes[0].at));

    clock.advance(SIX);
    passes_recorded(&rt, &store, 2).await;
    let inputs = pass.inputs();
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0].watermark, None);
    assert_eq!(inputs[1].watermark, first.watermark);
    assert_eq!(inputs[0].audience, adam_memory::Audience::new("coder"));
    let second = state(&rt, &store).await;
    assert!(second.watermark > first.watermark);
    worker.stop().await;
}

/// A failed pass moves no watermark, is recorded with why, and the next due time tries again with
/// the watermark it had.
#[tokio::test]
async fn a_failed_pass_keeps_the_watermark_and_the_next_due_time_tries_again() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let pass = Arc::new(Scripted::default());
    let rt = runtime(&store, &clock, &pass);
    let worker = spawn_worker(&rt);
    reconcile_promotion(&rt, AGENT, SIX_HOURS, "coder")
        .await
        .unwrap();

    clock.advance(SIX);
    passes_recorded(&rt, &store, 1).await;
    let held = state(&rt, &store).await.watermark;
    assert!(held.is_some());

    pass.set(Do::Fail);
    clock.advance(SIX);
    passes_recorded(&rt, &store, 2).await;
    let failed = state(&rt, &store).await;
    assert_eq!(failed.watermark, held, "a failed pass moves nothing");
    let record = &failed.passes[1];
    assert!(!record.ok && record.retryable);
    assert!(record.error.as_deref().unwrap().contains("L2 is down"));

    pass.set(Do::Succeed);
    clock.advance(SIX);
    passes_recorded(&rt, &store, 3).await;
    let inputs = pass.inputs();
    assert_eq!(
        inputs[2].watermark, held,
        "the retry starts from the held watermark"
    );
    assert!(state(&rt, &store).await.watermark > held);
    worker.stop().await;
}

/// A pass that never answers is abandoned at its timeout and counted as failed.
#[tokio::test]
async fn a_pass_that_hangs_is_a_failed_pass() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let pass = Arc::new(Scripted::default());
    pass.set(Do::Hang);
    let rt = runtime(&store, &clock, &pass);
    let worker = spawn_worker(&rt);
    reconcile_promotion(&rt, AGENT, SIX_HOURS, "coder")
        .await
        .unwrap();

    clock.advance(SIX);
    passes_recorded(&rt, &store, 1).await;
    let s = state(&rt, &store).await;
    assert!(!s.passes[0].ok && s.passes[0].retryable);
    assert!(
        s.passes[0]
            .error
            .as_deref()
            .unwrap()
            .contains("took longer")
    );
    assert!(s.watermark.is_none());
    worker.stop().await;
}

/// A downtime of a day runs one pass, not four, and counts the due times it skipped.
#[tokio::test]
async fn a_downtime_runs_one_pass_and_counts_what_it_missed() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let pass = Arc::new(Scripted::default());
    let rt = runtime(&store, &clock, &pass);
    reconcile_promotion(&rt, AGENT, SIX_HOURS, "coder")
        .await
        .unwrap();

    clock.advance(Duration::from_secs(24 * 3600));
    let worker = spawn_worker(&rt);
    passes_recorded(&rt, &store, 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(pass.calls.load(Ordering::SeqCst), 1);
    let s = state(&rt, &store).await;
    assert!(s.passes[0].missed >= 2, "{:?}", s.passes[0]);
    worker.stop().await;
}

/// Two processes of one agent over one store: one open run, one pass per due time.
#[tokio::test]
async fn two_processes_sharing_a_store_run_one_pass_per_due_time() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let (pass_a, pass_b) = (Arc::new(Scripted::default()), Arc::new(Scripted::default()));
    let (a, b) = (
        runtime(&store, &clock, &pass_a),
        runtime(&store, &clock, &pass_b),
    );
    assert_eq!(
        reconcile_promotion(&a, AGENT, SIX_HOURS, "coder")
            .await
            .unwrap(),
        PromotionReconciled::Started
    );
    assert_eq!(
        reconcile_promotion(&b, AGENT, SIX_HOURS, "coder")
            .await
            .unwrap(),
        PromotionReconciled::Kept
    );
    assert_eq!(runs(&store).await.len(), 1);
    let (wa, wb) = (spawn_worker(&a), spawn_worker(&b));

    for n in 1..=3 {
        clock.advance(SIX);
        passes_recorded(&a, &store, n).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let total = pass_a.calls.load(Ordering::SeqCst) + pass_b.calls.load(Ordering::SeqCst);
    assert_eq!(total, 3);
    assert_eq!(runs(&store).await.len(), 1);
    wa.stop().await;
    wb.stop().await;
}

/// A changed cron cancels the open run and starts one with no watermark; an unchanged one is kept.
#[tokio::test]
async fn a_changed_schedule_restarts_the_run_with_no_watermark() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let pass = Arc::new(Scripted::default());
    let rt = runtime(&store, &clock, &pass);
    let worker = spawn_worker(&rt);
    reconcile_promotion(&rt, AGENT, SIX_HOURS, "coder")
        .await
        .unwrap();
    clock.advance(SIX);
    passes_recorded(&rt, &store, 1).await;
    assert!(state(&rt, &store).await.watermark.is_some());

    assert_eq!(
        reconcile_promotion(&rt, AGENT, SIX_HOURS, "coder")
            .await
            .unwrap(),
        PromotionReconciled::Kept
    );
    assert_eq!(runs(&store).await.len(), 1);

    assert_eq!(
        reconcile_promotion(&rt, AGENT, "0 3 * * *", "coder")
            .await
            .unwrap(),
        PromotionReconciled::Started
    );
    let all = runs(&store).await;
    assert_eq!(all.len(), 2);
    assert_eq!(all.iter().filter(|r| r.status.is_open()).count(), 1);
    let cancelled = all.iter().find(|r| !r.status.is_open()).unwrap();
    assert_eq!(cancelled.status, RunStatus::Failed);
    let s = state(&rt, &store).await;
    assert_eq!(s.cron, "0 3 * * *");
    assert!(s.watermark.is_none() && s.passes.is_empty());
    let _ = PROMOTION_CHANGED_REASON;
    worker.stop().await;
}

/// A cron that does not evaluate is `Invalid` and changes nothing.
#[tokio::test]
async fn a_bad_cron_is_refused_before_anything_changes() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = half_past_clock();
    let pass = Arc::new(Scripted::default());
    let rt = runtime(&store, &clock, &pass);
    let err = reconcile_promotion(&rt, AGENT, "not a cron", "coder")
        .await
        .unwrap_err();
    assert_eq!(adam_runtime::Classify::class(&err), ErrorClass::Invalid);
    assert!(runs(&store).await.is_empty());
}

/// The component starts the run on a runtime of its own, then waits for the stop.
#[tokio::test]
async fn the_component_schedules_the_pass_and_waits_for_the_stop() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let pass: DynPromotionPass = Arc::new(Scripted::default());
    let stop = CancellationToken::new();
    let task = tokio::spawn(promotion_until_stopped(
        store.clone(),
        AGENT.to_owned(),
        pass,
        SIX_HOURS.to_owned(),
        "coder".to_owned(),
        stop.clone(),
    ));
    until("the run to be started", || async {
        runs(&store).await.len() == 1
    })
    .await;
    assert!(!task.is_finished());
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let _ = Timestamp::now();
}
