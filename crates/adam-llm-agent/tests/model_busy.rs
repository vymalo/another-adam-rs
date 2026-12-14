//! A model whose slots are full: the gateway answered `429` with a `Retry-After`
//! ([`ModelError::ModelBusy`]). The run waits exactly that long on a timer and asks again, at most
//! `busy_attempts` times and `busy_cap` in all; it asks again for nothing it was not told to wait
//! for; a cancel ends the wait with no further request; while it waits, its record says so
//! (`model_wait.busy`), and the answer clears it. A scripted `MockModel`, a `ManualClock` and a real
//! `Runtime` with a worker.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_core::time::span_of;
use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{Conversation, LlmAgent, ModelPark, ModelParking, user_message};
use adam_model::{DynModel, MockModel, ModelError};
use adam_runtime::{CollectingSink, ManualClock, RetryPolicy, RunView, Runtime};
use serde_json::Value;
use tokio::sync::oneshot;

fn busy(secs: Option<u64>) -> ModelError {
    ModelError::ModelBusy {
        retry_after: secs.map(Duration::from_secs),
    }
}

struct Rig {
    store: DynStore,
    mock: Arc<MockModel>,
    clock: ManualClock,
    rt: Runtime,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<tokio::task::JoinHandle<()>>,
}

impl Rig {
    fn new(parking: ModelParking) -> Self {
        let mock = Arc::new(MockModel::new());
        let model: DynModel = mock.clone();
        let agent = LlmAgent::builder("llm", model, "test-model")
            .model_parking(parking)
            .build();
        let store: DynStore = Arc::new(MemoryStore::new());
        let clock = ManualClock::new();
        let rt = Runtime::builder(store.clone())
            .clock(clock.clone())
            .event_sink(CollectingSink::new())
            .worker_id("w")
            .poll_interval(Duration::from_millis(10))
            .lease_ttl(Duration::from_secs(10))
            .retry(RetryPolicy::new(3).with_backoff(Duration::ZERO, Duration::ZERO))
            .agent(agent)
            .build();
        let (stop, rx) = oneshot::channel::<()>();
        let worker_rt = rt.clone();
        let worker = tokio::spawn(async move {
            worker_rt
                .run_worker(async {
                    let _ = rx.await;
                })
                .await
                .expect("worker result");
        });
        Self {
            store,
            mock,
            clock,
            rt,
            stop: Some(stop),
            worker: Some(worker),
        }
    }

    async fn start(&self) -> RunId {
        self.rt
            .start("llm", user_message("go"), None)
            .await
            .expect("start")
    }

    async fn wait_for(&self, run: RunId, what: &str, pred: impl Fn(&RunView) -> bool) -> RunView {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let view = self.rt.view(run).await.expect("view").expect("run exists");
            if pred(&view) {
                return view;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; last view: {view:#?}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn state(&self, run: RunId) -> Conversation {
        let state = self.rt.state(run).await.expect("state").expect("the run");
        serde_json::from_value(state).expect("a Conversation")
    }

    /// The run parked with the `attempt`-th busy wait.
    async fn waiting(&self, run: RunId, attempt: u32) -> (RunView, Conversation) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let view = self.rt.view(run).await.expect("view").expect("run exists");
            if view.status == RunStatus::Parked {
                let state = self.state(run).await;
                if state
                    .model_wait
                    .as_ref()
                    .and_then(|w| w.busy.as_ref())
                    .is_some_and(|b| b.attempt == attempt)
                {
                    return (view, state);
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for busy wait {attempt}; last view: {view:#?}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn done(&self, run: RunId) -> RunView {
        self.wait_for(run, "done", |v| v.status == RunStatus::Done)
            .await
    }

    async fn failed(&self, run: RunId) -> RunView {
        self.wait_for(run, "failed", |v| v.status == RunStatus::Failed)
            .await
    }

    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            tokio::time::timeout(Duration::from_secs(10), worker)
                .await
                .expect("worker stops in time")
                .expect("worker task");
        }
        let _ = &self.store;
    }
}

fn text_of(view: &RunView) -> Option<String> {
    view.output
        .as_ref()
        .and_then(|o| o.get("text"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// The run waits exactly what the gateway said, says it is busy while it waits, asks again after
/// the wait, and the answer clears the wait.
#[tokio::test]
async fn a_busy_model_is_waited_for_exactly_then_asked_again() {
    let rig = Rig::new(ModelParking::default());
    rig.mock.push_error(busy(Some(7))).push_text("answered");
    let run = rig.start().await;

    let (view, state) = rig.waiting(run, 1).await;
    let wait = state.model_wait.clone().unwrap();
    let busy = wait.busy.clone().unwrap();
    assert_eq!(busy.retry_after_secs, 7);
    assert_eq!(wait.park, ModelPark::Timer);
    assert_eq!(wait.reason, "busy, you're in the queue");
    assert_eq!(
        view.wake_at,
        Some(wait.parked_since + span_of(Duration::from_secs(7))),
        "exactly the Retry-After, not the backoff's 30 s"
    );
    assert_eq!(
        rig.mock.requests().len(),
        1,
        "no request before the wait ends"
    );

    rig.clock.advance(Duration::from_secs(8));
    let view = rig.done(run).await;
    assert_eq!(text_of(&view).as_deref(), Some("answered"));
    assert_eq!(rig.mock.requests().len(), 2);
    assert!(
        rig.state(run).await.model_wait.is_none(),
        "answered: cleared"
    );
    rig.stop().await;
}

/// Past the attempts the run fails with a clear message; every wait before it was the one said.
#[tokio::test]
async fn the_run_gives_up_after_its_attempts_with_a_clear_error() {
    let rig = Rig::new(ModelParking::default().busy_attempts(2));
    for _ in 0..3 {
        rig.mock.push_error(busy(Some(5)));
    }
    let run = rig.start().await;
    rig.waiting(run, 1).await;
    rig.clock.advance(Duration::from_secs(6));
    rig.waiting(run, 2).await;
    rig.clock.advance(Duration::from_secs(6));
    let view = rig.failed(run).await;
    let error = view.error.unwrap();
    assert!(error.contains("the model is busy"), "{error}");
    assert!(error.contains("try again"), "{error}");
    assert!(error.contains("2 times"), "{error}");
    assert_eq!(rig.mock.requests().len(), 3, "one request, two retries");
    rig.stop().await;
}

/// The waits in all stay under the cap: a wait that would pass it is not started.
#[tokio::test]
async fn the_run_gives_up_when_the_next_wait_would_pass_the_total_cap() {
    let rig = Rig::new(ModelParking::default().busy_cap(Duration::from_secs(20)));
    rig.mock
        .push_error(busy(Some(12)))
        .push_error(busy(Some(12)));
    let run = rig.start().await;
    rig.waiting(run, 1).await;
    rig.clock.advance(Duration::from_secs(13));
    let view = rig.failed(run).await;
    let error = view.error.unwrap();
    assert!(error.contains("the model is busy"), "{error}");
    assert!(error.contains("20 s"), "{error}");
    assert_eq!(rig.mock.requests().len(), 2);
    rig.stop().await;
}

/// A first answer longer than the cap is not waited for at all.
#[tokio::test]
async fn a_wait_longer_than_the_cap_is_not_started() {
    let rig = Rig::new(ModelParking::default());
    rig.mock.push_error(busy(Some(600)));
    let run = rig.start().await;
    let view = rig.failed(run).await;
    assert!(view.error.unwrap().contains("the model is busy"));
    assert_eq!(rig.mock.requests().len(), 1);
    rig.stop().await;
}

/// No `Retry-After`, no retry: the run fails at once and says to try again.
#[tokio::test]
async fn a_busy_answer_without_a_wait_fails_at_once_and_is_not_retried() {
    let rig = Rig::new(ModelParking::default());
    rig.mock.push_error(busy(None)).push_text("never asked");
    let run = rig.start().await;
    let view = rig.failed(run).await;
    let error = view.error.unwrap();
    assert!(error.contains("the model is busy"), "{error}");
    assert!(error.contains("try again"), "{error}");
    assert_eq!(rig.mock.requests().len(), 1, "no second request");
    rig.stop().await;
}

/// A cancel during the wait ends it at once, and no request follows.
#[tokio::test]
async fn a_cancel_during_the_wait_stops_without_another_request() {
    let rig = Rig::new(ModelParking::default());
    rig.mock.push_error(busy(Some(30))).push_text("never asked");
    let run = rig.start().await;
    rig.waiting(run, 1).await;
    rig.rt.cancel(run, "stop").await.expect("cancel");
    let view = rig.failed(run).await;
    assert_eq!(view.error.as_deref(), Some("cancelled: stop"));
    rig.clock.advance(Duration::from_secs(60));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rig.mock.requests().len(), 1, "no request after the cancel");
    rig.stop().await;
}
