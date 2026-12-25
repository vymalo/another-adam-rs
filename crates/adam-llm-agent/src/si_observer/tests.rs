#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use adam_core::{RunId, Timestamp};
use adam_memory::{
    AttemptDraft, Change, Changes, Cursor, InProcessSiMemory, MemoryError, MemoryResult, Problem,
    Provenance, REDACTION_MARKER, Scrubber, Settings,
};
use adam_plugin::EventHeader;
use async_trait::async_trait;

use super::*;

/// An L1 that counts the observations it is asked for, and can be made to fail them.
struct Counting {
    inner: InProcessSiMemory,
    observes: AtomicUsize,
    fail: bool,
}

impl Counting {
    fn new(fail: bool) -> Arc<Self> {
        Arc::new(Self {
            inner: InProcessSiMemory::new(Settings::new(Scrubber::new(|text: &str| {
                if text.contains("sk-live") {
                    format!("{text} {REDACTION_MARKER}")
                } else {
                    text.to_owned()
                }
            }))),
            observes: AtomicUsize::new(0),
            fail,
        })
    }
}

#[async_trait]
impl SiMemory for Counting {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        self.inner.record(scope, draft).await
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        self.observes.fetch_add(1, SeqCst);
        if self.fail {
            return Err(MemoryError::backend(std::io::Error::other(
                "the memory is down",
            )));
        }
        self.inner.observe(scope, attempt, observation).await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        self.inner.recall(scope).await
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        self.inner.sweep(scope, before).await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        self.inner.forget(scope, root_cause).await
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        self.inner.scopes().await
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        self.inner.changes(scope, since).await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        self.inner.apply(scope, change).await
    }
}

fn scope() -> Scope {
    Scope::agent("dep", "-", "adam-coder").with_caller("caller")
}

fn header(run: RunId, key: &str) -> EventHeader {
    EventHeader {
        key: format!("{run}/{key}"),
        run: run.to_string(),
        root_run: run.to_string(),
        agent: "adam-coder".to_owned(),
        at: "2026-11-29T00:00:00Z".to_owned(),
    }
}

fn identity(text: &str) -> String {
    text.to_owned()
}

/// `si_record`'s call `call` completed.
fn record_completed(run: RunId, call: &str) -> HookEvent {
    HookEvent::new(
        EventKind::ToolCompleted,
        header(run, &format!("tool:{call}")),
    )
    .text("tool", SI_RECORD, &identity)
    .text("call_id", call, &identity)
    .text("output", "recorded", &identity)
}

/// The check tool reported `data`.
fn check(run: RunId, call: &str, data: &Value) -> HookEvent {
    HookEvent::custom(
        SI_CHECK_EVENT,
        1,
        header(run, &format!("tool:{call}/si.check")),
        data,
        &identity,
    )
}

fn passed(run: RunId, call: &str) -> HookEvent {
    check(
        run,
        call,
        &json!({"passed": true, "preexisting": false, "call_id": call}),
    )
}

fn failed(run: RunId, call: &str) -> HookEvent {
    check(
        run,
        call,
        &json!({"passed": false, "preexisting": false, "call_id": call}),
    )
}

fn ended(run: RunId) -> HookEvent {
    HookEvent::new(EventKind::RunEnded, header(run, "commit:3"))
}

struct Fixture {
    memory: Arc<Counting>,
    observer: SiOutcomeObserver,
    tracker: Arc<Tracker>,
}

impl Fixture {
    fn new(fail: bool) -> Self {
        let memory = Counting::new(fail);
        let tracker = Arc::new(Tracker::default());
        Self {
            observer: SiOutcomeObserver::new(memory.clone(), tracker.clone()),
            memory,
            tracker,
        }
    }

    /// `si_record` wrote an attempt for `run` as call `call`: the memory holds it, the tracker follows it.
    async fn record(&self, run: RunId, call: &str) -> AttemptId {
        let id = AttemptId::for_call(run, call);
        self.memory
            .record(
                &scope(),
                AttemptDraft::new(
                    format!("root cause {call}"),
                    id.clone(),
                    Provenance::new(run, "caller:ctx"),
                )
                .predicted("the build passes"),
            )
            .await
            .unwrap();
        self.tracker
            .recorded(&run.to_string(), call, id.clone(), scope());
        id
    }

    /// What the memory says about `attempt`.
    async fn observed(&self, attempt: &AttemptId) -> Option<Observation> {
        self.memory
            .recall(&scope())
            .await
            .unwrap()
            .into_iter()
            .flat_map(|problem| problem.attempts)
            .find(|a| &a.id == attempt)
            .and_then(|a| a.observed)
    }

    /// Wait for the spawned write to land (or for `observes` to reach `n`).
    async fn settle(&self, n: usize) {
        for _ in 0..200 {
            if self.memory.observes.load(SeqCst) >= n {
                tokio::time::sleep(Duration::from_millis(10)).await;
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!(
            "the observer asked for {} observations",
            self.memory.observes.load(SeqCst)
        );
    }

    /// Give a write that must not happen time to happen.
    async fn quiet(&self) {
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
}

#[tokio::test]
async fn a_passing_check_stamps_a_success() {
    let f = Fixture::new(false);
    let run = RunId::new();
    let attempt = f.record(run, "c1").await;
    f.observer.observe(&record_completed(run, "c1")).unwrap();
    f.observer.observe(&passed(run, "c2")).unwrap();
    f.settle(1).await;
    let seen = f.observed(&attempt).await.expect("stamped");
    assert_eq!(seen.outcome, Outcome::Success);
    assert!(seen.detail.contains("passed"), "{}", seen.detail);
}

#[tokio::test]
async fn a_failing_check_stamps_a_failure() {
    let f = Fixture::new(false);
    let run = RunId::new();
    let attempt = f.record(run, "c1").await;
    f.observer.observe(&record_completed(run, "c1")).unwrap();
    f.observer.observe(&failed(run, "c2")).unwrap();
    f.settle(1).await;
    assert_eq!(
        f.observed(&attempt).await.unwrap().outcome,
        Outcome::Failure
    );
}

#[tokio::test]
async fn a_failure_that_is_the_bases_stamps_nothing() {
    let f = Fixture::new(false);
    let run = RunId::new();
    let attempt = f.record(run, "c1").await;
    f.observer.observe(&record_completed(run, "c1")).unwrap();
    let base = check(run, "c2", &json!({"passed": false, "preexisting": true}));
    f.observer.observe(&base).unwrap();
    f.quiet().await;
    assert_eq!(f.memory.observes.load(SeqCst), 0);
    assert!(f.observed(&attempt).await.is_none());
    // And the attempt is still waiting for a check that is the run's.
    f.observer.observe(&passed(run, "c3")).unwrap();
    f.settle(1).await;
    assert_eq!(
        f.observed(&attempt).await.unwrap().outcome,
        Outcome::Success
    );
}

/// The model saying it worked is not a signal: no check, no stamp, however the run ends.
#[tokio::test]
async fn a_claim_without_a_check_stamps_nothing() {
    let f = Fixture::new(false);
    let run = RunId::new();
    let attempt = f.record(run, "c1").await;
    f.observer.observe(&record_completed(run, "c1")).unwrap();
    // The model's words arrive as the completion of any other tool, and as the end of the run.
    let claim = HookEvent::new(EventKind::ToolCompleted, header(run, "tool:c2"))
        .text("tool", "run_command", &identity)
        .text("call_id", "c2", &identity)
        .text("output", "it works, all tests pass", &identity);
    f.observer.observe(&claim).unwrap();
    f.observer.observe(&ended(run)).unwrap();
    f.quiet().await;
    assert_eq!(f.memory.observes.load(SeqCst), 0);
    assert!(f.observed(&attempt).await.is_none());
    assert_eq!(f.tracker.len(), 0, "the run's end forgets what it tracked");
}

/// A check that ran before the attempt was recorded, or in another run, says nothing about it.
#[tokio::test]
async fn only_a_later_check_of_the_same_run_stamps() {
    let f = Fixture::new(false);
    let (run, other) = (RunId::new(), RunId::new());
    f.observer.observe(&passed(run, "c0")).unwrap();
    let attempt = f.record(run, "c1").await;
    // Recorded, but its call has not completed: a check now is not after it.
    f.observer.observe(&passed(run, "c2")).unwrap();
    f.observer.observe(&record_completed(run, "c1")).unwrap();
    f.observer.observe(&passed(other, "c3")).unwrap();
    f.quiet().await;
    assert!(f.observed(&attempt).await.is_none());
    f.observer.observe(&failed(run, "c4")).unwrap();
    f.settle(1).await;
    assert_eq!(
        f.observed(&attempt).await.unwrap().outcome,
        Outcome::Failure
    );
}

/// A step the loop replays delivers its events again; the attempt is stamped once.
#[tokio::test]
async fn a_replay_stamps_once() {
    let f = Fixture::new(false);
    let run = RunId::new();
    let attempt = f.record(run, "c1").await;
    for _ in 0..3 {
        f.observer.observe(&record_completed(run, "c1")).unwrap();
        f.observer.observe(&passed(run, "c2")).unwrap();
    }
    f.settle(1).await;
    f.quiet().await;
    assert_eq!(f.memory.observes.load(SeqCst), 1);
    assert_eq!(
        f.observed(&attempt).await.unwrap().outcome,
        Outcome::Success
    );
    // A later check of the run does not move it either.
    f.observer.observe(&failed(run, "c9")).unwrap();
    f.quiet().await;
    assert_eq!(f.memory.observes.load(SeqCst), 1);
    assert_eq!(
        f.observed(&attempt).await.unwrap().outcome,
        Outcome::Success
    );
}

/// A memory that fails, a runtime that is not there: the observer says Ok and the run goes on.
#[tokio::test]
async fn an_observer_error_never_reaches_the_run() {
    let f = Fixture::new(true);
    let run = RunId::new();
    f.record(run, "c1").await;
    f.observer.observe(&record_completed(run, "c1")).unwrap();
    assert!(f.observer.observe(&passed(run, "c2")).is_ok());
    f.settle(1).await;
}

#[test]
fn no_runtime_is_a_warning_and_not_an_error() {
    let f = Fixture::new(false);
    let run = RunId::new();
    f.tracker.recorded(
        &run.to_string(),
        "c1",
        AttemptId::for_call(run, "c1"),
        scope(),
    );
    assert!(f.observer.observe(&record_completed(run, "c1")).is_ok());
    assert!(f.observer.observe(&passed(run, "c2")).is_ok());
}

/// An event that does not say whether the check passed is no evidence.
#[tokio::test]
async fn an_event_without_a_verdict_stamps_nothing() {
    let f = Fixture::new(false);
    let run = RunId::new();
    f.record(run, "c1").await;
    f.observer.observe(&record_completed(run, "c1")).unwrap();
    f.observer
        .observe(&check(run, "c2", &json!({"call_id": "c2"})))
        .unwrap();
    f.observer
        .observe(&check(run, "c3", &json!({"passed": "yes"})))
        .unwrap();
    f.quiet().await;
    assert_eq!(f.memory.observes.load(SeqCst), 0);
}

/// What is written is fixed text, whatever the events carried.
#[tokio::test]
async fn a_secret_in_an_event_never_reaches_the_observation() {
    let f = Fixture::new(false);
    let run = RunId::new();
    let attempt = f.record(run, "c1").await;
    f.observer.observe(&record_completed(run, "c1")).unwrap();
    f.observer
        .observe(&check(
            run,
            "c2",
            &json!({"passed": true, "call_id": "sk-live-abc", "note": "sk-live-abc"}),
        ))
        .unwrap();
    f.settle(1).await;
    let seen = f.observed(&attempt).await.expect("stamped");
    assert!(!seen.detail.contains("sk-live"), "{}", seen.detail);
    assert!(!seen.detail.contains(REDACTION_MARKER), "{}", seen.detail);
}

#[test]
fn the_tracker_is_bounded() {
    let tracker = Tracker::default();
    let run = RunId::new();
    for n in 0..(MAX_PER_RUN + 10) {
        let call = format!("c{n}");
        tracker.recorded(
            &run.to_string(),
            &call,
            AttemptId::for_call(run, &call),
            scope(),
        );
    }
    assert_eq!(tracker.len(), MAX_PER_RUN);
    for _ in 0..(MAX_RUNS + 10) {
        let other = RunId::new();
        tracker.recorded(
            &other.to_string(),
            "c",
            AttemptId::for_call(other, "c"),
            scope(),
        );
    }
    assert!(tracker.runs.read(|runs| runs.len()) <= MAX_RUNS);
}

#[test]
fn it_subscribes_to_what_it_reads_and_declares_its_event() {
    let f = Fixture::new(false);
    let run = RunId::new();
    let subs = f.observer.subscriptions();
    assert!(subs.matches(&passed(run, "c")));
    assert!(subs.matches(&ended(run)));
    assert!(subs.matches(&record_completed(run, "c")));
    let other = HookEvent::new(EventKind::TurnStarted, header(run, "turn:1"));
    assert!(!subs.matches(&other));
    let events = f.observer.events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].name, SI_CHECK_EVENT);
}
