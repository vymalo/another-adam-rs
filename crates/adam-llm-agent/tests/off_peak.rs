//! A deferred call served by waiting for the provider's off-peak hours (ADR 0098, slice D8):
//! inside the peak hours the run parks, with the end of the window as its wake time (the run's due
//! time, ADR 0060); on waking it calls as any run does. Gate lines of the slice, each a test below:
//!
//! * the wake time is the run's due time (`a_deferred_call_in_the_peak_parks_until_the_window_ends`);
//! * the hours are the deployment's setting, never built in (`without_hours_nothing_is_declared_and_nothing_waits`);
//! * an interactive call never waits, and a ceiling caps the wait.
//! * a deployment that turns on a tier too chooses which is tried first (`off_peak_first_parks_for_the_hours_though_a_tier_is_served`, `the_default_order_makes_one_tier_call_and_never_parks`).
//!
//! The clock of the runtime is the wall clock plus an offset, so each test builds hours around the
//! real now (minute-aligned, an hour and a half before and after it).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_core::time::Timestamp;
use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{Conversation, LlmAgent, user_message};
use adam_model::{
    DeferredOrder, DynModel, Fallback, MockModel, ModelClient, OffPeakClient, PeakHours, Urgency,
    UrgencyPolicy,
};
use adam_runtime::{CollectingSink, ManualClock, RunEvent, RunView, Runtime};
use serde_json::Value;
use tokio::sync::oneshot;

/// A window of three hours that began 90 minutes ago, every day: `(hours, the instant it ends)`.
fn peak_around_now() -> (PeakHours, Timestamp) {
    window(-90)
}

/// The same window, beginning `from_now_minutes` from now (minute-aligned).
fn window(from_now_minutes: i64) -> (PeakHours, Timestamp) {
    let now = Timestamp::now().as_second();
    let start = now - now.rem_euclid(60) + from_now_minutes * 60;
    let end = start + 3 * 3600;
    let hhmm = |s: i64| {
        let m = s.rem_euclid(86_400) / 60;
        format!("{:02}:{:02}", m / 60, m % 60)
    };
    let hours = PeakHours::parse(&format!("* {}-{} UTC", hhmm(start), hhmm(end))).unwrap();
    (hours, Timestamp::from_second(end).unwrap())
}

fn agent(
    mock: &Arc<MockModel>,
    hours: Option<PeakHours>,
    urgency: Urgency,
    policy: UrgencyPolicy,
) -> LlmAgent {
    let model: DynModel = match hours {
        Some(hours) => Arc::new(OffPeakClient::new(mock.clone(), hours)),
        None => mock.clone(),
    };
    LlmAgent::builder("llm", model, "test-model")
        .urgency(urgency)
        .urgency_policy(policy)
        .build()
}

struct Worker {
    stop: Option<oneshot::Sender<()>>,
    handle: tokio::task::JoinHandle<()>,
}

impl Worker {
    fn spawn(rt: &Runtime) -> Self {
        let (stop, rx) = oneshot::channel::<()>();
        let rt = rt.clone();
        let handle = tokio::spawn(async move {
            rt.run_worker(async {
                let _ = rx.await;
            })
            .await
            .expect("worker result");
        });
        Self {
            stop: Some(stop),
            handle,
        }
    }

    async fn crash(self) {
        self.handle.abort();
        let _ = self.handle.await;
    }

    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        tokio::time::timeout(Duration::from_secs(10), self.handle)
            .await
            .expect("worker stops in time")
            .expect("worker task");
    }
}

fn runtime(
    store: &DynStore,
    agent: LlmAgent,
    worker: &str,
    clock: &ManualClock,
    sink: &CollectingSink,
) -> Runtime {
    Runtime::builder(store.clone())
        .agent(agent)
        .event_sink(sink.clone())
        .worker_id(worker)
        .poll_interval(Duration::from_millis(10))
        .lease_ttl(Duration::from_millis(300))
        .clock(clock.clone())
        .build()
}

async fn until<T>(what: &str, mut look: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(found) = look().await {
            return found;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn parked(rt: &Runtime, run: RunId) -> RunView {
    until("a parked run", async || {
        let view = rt.view(run).await.expect("view")?;
        (view.status == RunStatus::Parked && view.wake_at.is_some()).then_some(view)
    })
    .await
}

async fn done(rt: &Runtime, run: RunId) -> RunView {
    until("done", async || {
        let view = rt.view(run).await.expect("view")?;
        (view.status == RunStatus::Done).then_some(view)
    })
    .await
}

fn text_of(view: &RunView) -> Option<String> {
    view.output
        .as_ref()
        .and_then(|o| o.get("text"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// A deferred call inside the peak hours makes no call: the run parks with the end of the window
/// as its due time (the store's `wake_at`), the conversation as it was; once the time comes the
/// call is made as any call is, once.
#[tokio::test]
async fn a_deferred_call_in_the_peak_parks_until_the_window_ends() {
    let (hours, ends) = peak_around_now();
    assert!(hours.is_peak(Timestamp::now()));
    let mock = Arc::new(MockModel::new());
    mock.push_text("off-peak answer");
    let store: DynStore = Arc::new(MemoryStore::new());
    let (clock, sink) = (ManualClock::new(), CollectingSink::new());
    let rt = runtime(
        &store,
        agent(
            &mock,
            Some(hours),
            Urgency::Deferred,
            UrgencyPolicy::default(),
        ),
        "w",
        &clock,
        &sink,
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();

    let view = parked(&rt, run).await;
    assert_eq!(
        view.wake_at,
        Some(ends),
        "the due time is the end of the peak window"
    );
    assert!(!view.waiting, "a park on a timer is not a question");
    assert!(mock.requests().is_empty(), "no call during the peak");
    let state: Conversation =
        serde_json::from_value(rt.state(run).await.unwrap().unwrap()).unwrap();
    assert_eq!(
        state.turns, 0,
        "the conversation is as it was before the call"
    );
    assert!(
        sink.events_for(run)
            .iter()
            .any(|e| matches!(e, RunEvent::Step(s) if s.id.starts_with("off-peak:")))
    );

    // Still inside the window: it stays parked, nothing is called.
    clock.advance(Duration::from_secs(3600));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(mock.requests().is_empty());

    // The window is over: one ordinary call.
    clock.advance(Duration::from_secs(3 * 3600));
    let view = done(&rt, run).await;
    assert_eq!(text_of(&view).as_deref(), Some("off-peak answer"));
    assert_eq!(mock.requests().len(), 1, "one call, after the wait");
    worker.stop().await;
}

/// A restart while parked keeps the same due time and the same single call afterwards: the wake
/// derives from the journaled clock, not from the time a replay reads.
#[tokio::test]
async fn a_restart_keeps_the_wake_time_and_calls_once() {
    let (hours, ends) = peak_around_now();
    let mock = Arc::new(MockModel::new());
    mock.push_text("answer");
    let store: DynStore = Arc::new(MemoryStore::new());
    let (clock, sink) = (ManualClock::new(), CollectingSink::new());
    let a = runtime(
        &store,
        agent(
            &mock,
            Some(hours.clone()),
            Urgency::Deferred,
            UrgencyPolicy::default(),
        ),
        "a",
        &clock,
        &sink,
    );
    let first = Worker::spawn(&a);
    let run = a.start("llm", user_message("go"), None).await.unwrap();
    assert_eq!(parked(&a, run).await.wake_at, Some(ends));
    first.crash().await;

    clock.advance(Duration::from_secs(600));
    let b = runtime(
        &store,
        agent(
            &mock,
            Some(hours),
            Urgency::Deferred,
            UrgencyPolicy::default(),
        ),
        "b",
        &clock,
        &sink,
    );
    let second = Worker::spawn(&b);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let view = b.view(run).await.unwrap().unwrap();
    assert_eq!(
        view.wake_at,
        Some(ends),
        "the same due time after the restart"
    );
    assert!(mock.requests().is_empty());
    clock.advance(Duration::from_secs(4 * 3600));
    done(&b, run).await;
    assert_eq!(mock.requests().len(), 1);
    second.stop().await;
}

/// Already off-peak: the call is made now.
#[tokio::test]
async fn a_deferred_call_outside_the_peak_calls_now() {
    let (hours, _) = window(120);
    assert!(!hours.is_peak(Timestamp::now()));
    let mock = Arc::new(MockModel::new());
    mock.push_text("now");
    let store: DynStore = Arc::new(MemoryStore::new());
    let (clock, sink) = (ManualClock::new(), CollectingSink::new());
    let rt = runtime(
        &store,
        agent(
            &mock,
            Some(hours),
            Urgency::Deferred,
            UrgencyPolicy::default(),
        ),
        "w",
        &clock,
        &sink,
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    assert_eq!(text_of(&done(&rt, run).await).as_deref(), Some("now"));
    assert_eq!(mock.requests().len(), 1);
    worker.stop().await;
}

/// An interactive call is never delayed, peak or not.
#[tokio::test]
async fn an_interactive_call_in_the_peak_calls_now() {
    let (hours, _) = peak_around_now();
    let mock = Arc::new(MockModel::new());
    mock.push_text("now");
    let store: DynStore = Arc::new(MemoryStore::new());
    let (clock, sink) = (ManualClock::new(), CollectingSink::new());
    let rt = runtime(
        &store,
        agent(
            &mock,
            Some(hours),
            Urgency::Interactive,
            UrgencyPolicy::default(),
        ),
        "w",
        &clock,
        &sink,
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    assert_eq!(text_of(&done(&rt, run).await).as_deref(), Some("now"));
    assert_eq!(mock.requests().len(), 1);
    worker.stop().await;
}

/// A ceiling of `interactive` caps the wait: the deferred call runs now, with the note.
#[tokio::test]
async fn a_ceiling_below_deferred_caps_the_wait() {
    let (hours, _) = peak_around_now();
    let mock = Arc::new(MockModel::new());
    mock.push_text("now");
    let store: DynStore = Arc::new(MemoryStore::new());
    let (clock, sink) = (ManualClock::new(), CollectingSink::new());
    let policy = UrgencyPolicy {
        ceiling: Urgency::Interactive,
        ..UrgencyPolicy::default()
    };
    let rt = runtime(
        &store,
        agent(&mock, Some(hours), Urgency::Deferred, policy),
        "w",
        &clock,
        &sink,
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    assert_eq!(text_of(&done(&rt, run).await).as_deref(), Some("now"));
    assert_eq!(mock.requests().len(), 1);
    worker.stop().await;
}

/// No hours: the client never declares the mechanism, and a deferred call runs as it did before
/// (the nearest more immediate level), or is refused under the `fail` fallback.
#[tokio::test]
async fn without_hours_nothing_is_declared_and_nothing_waits() {
    let mock = Arc::new(MockModel::new());
    assert!(!mock.serves("m").serves(Urgency::Deferred));
    mock.push_text("now");
    let store: DynStore = Arc::new(MemoryStore::new());
    let (clock, sink) = (ManualClock::new(), CollectingSink::new());
    let rt = runtime(
        &store,
        agent(&mock, None, Urgency::Deferred, UrgencyPolicy::default()),
        "w",
        &clock,
        &sink,
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    assert_eq!(text_of(&done(&rt, run).await).as_deref(), Some("now"));
    worker.stop().await;

    let strict = UrgencyPolicy {
        fallback: Fallback::Fail,
        ..UrgencyPolicy::default()
    };
    let rt = runtime(
        &store,
        agent(&mock, None, Urgency::Deferred, strict),
        "w2",
        &clock,
        &sink,
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    until("a failed run", async || {
        let view = rt.view(run).await.expect("view")?;
        (view.status == RunStatus::Failed).then_some(())
    })
    .await;
    worker.stop().await;
}

/// A client that serves both a tier and the off-peak hours (the mock serves the tier, the hours
/// wrap it): `MODEL_URGENCY_DEFERRED_ORDER=off-peak-first` parks the run for the hours, as without
/// a tier; the tier is not asked for, so the mock sees no call until the window ends.
#[tokio::test]
async fn off_peak_first_parks_for_the_hours_though_a_tier_is_served() {
    let (hours, ends) = peak_around_now();
    let mock = Arc::new(MockModel::new().serving_tier());
    mock.push_text("off-peak answer");
    let store: DynStore = Arc::new(MemoryStore::new());
    let (clock, sink) = (ManualClock::new(), CollectingSink::new());
    let policy = UrgencyPolicy {
        deferred_order: DeferredOrder::OffPeakFirst,
        ..UrgencyPolicy::default()
    };
    let rt = runtime(
        &store,
        agent(&mock, Some(hours), Urgency::Deferred, policy),
        "w",
        &clock,
        &sink,
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    assert_eq!(parked(&rt, run).await.wake_at, Some(ends));
    assert!(mock.requests().is_empty(), "no tier call during the peak");

    clock.advance(Duration::from_secs(4 * 3600));
    let view = done(&rt, run).await;
    assert_eq!(text_of(&view).as_deref(), Some("off-peak answer"));
    let requests = mock.requests();
    assert_eq!(requests.len(), 1, "one call, after the wait");
    assert_eq!(
        requests[0].urgency,
        Urgency::Interactive,
        "waiting was the mechanism: no tier is asked of the client as well"
    );
    worker.stop().await;
}

/// The default order is today's: with the same client, inside the peak hours, the call is one tier
/// request at once and the run never parks.
#[tokio::test]
async fn the_default_order_makes_one_tier_call_and_never_parks() {
    let (hours, _) = peak_around_now();
    assert!(hours.is_peak(Timestamp::now()));
    let mock = Arc::new(MockModel::new().serving_tier());
    mock.push_text("tier answer");
    let store: DynStore = Arc::new(MemoryStore::new());
    let (clock, sink) = (ManualClock::new(), CollectingSink::new());
    let rt = runtime(
        &store,
        agent(
            &mock,
            Some(hours),
            Urgency::Deferred,
            UrgencyPolicy::default(),
        ),
        "w",
        &clock,
        &sink,
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    assert_eq!(
        text_of(&done(&rt, run).await).as_deref(),
        Some("tier answer")
    );
    let requests = mock.requests();
    assert_eq!(requests.len(), 1, "one call, no wait");
    assert_eq!(requests[0].urgency, Urgency::Deferred, "the tier's request");
    worker.stop().await;
}
