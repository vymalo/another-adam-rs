//! ADR 0095, T3a: a notification is never the truth (Rule 5). Two runtimes over one store share a
//! [`LossyNotifier`] that drops, delays or duplicates every signal; the runs must still complete,
//! once, with the right answer, because the workers poll the store.
//!
//! Every case also checks that the fault bit (`dropped`, `delayed`, `duplicated` count something),
//! and one case shows the other half: with a slow poll and every signal dropped, the run does *not*
//! move, so the wrapper really silences the notifier and the other cases prove what they say.
//! No server is needed: the store is the in-memory one, which has the same contract.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_notify_testkit::{Fault, LossyNotifier};
use adam_runtime::{Agent, AgentError, Ctx, Inbound, LocalNotifier, RunView, Runtime, Transition};
use async_trait::async_trait;
use futures::FutureExt;
use futures::future::BoxFuture;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use uuid::Uuid;

type StepResult = Result<Transition<Value>, AgentError>;
type StepFn = dyn for<'a> Fn(&'a mut Ctx, Value) -> BoxFuture<'a, StepResult> + Send + Sync;

/// An agent whose state is JSON and whose step is a closure.
#[derive(Clone)]
struct FnAgent {
    name: String,
    step: Arc<StepFn>,
}

#[async_trait]
impl Agent for FnAgent {
    type State = Value;

    fn name(&self) -> &str {
        &self.name
    }

    fn init(&self, input: Inbound) -> Result<Value, AgentError> {
        Ok(input.payload)
    }

    async fn step(&self, ctx: &mut Ctx, state: Value) -> StepResult {
        (self.step)(ctx, state).await
    }
}

fn uniq(prefix: &str) -> String {
    format!("{prefix}-{}", &Uuid::new_v4().simple().to_string()[..8])
}

fn inbound() -> Inbound {
    Inbound::new("start", json!({}))
}

fn phase(state: &Value) -> u64 {
    state.get("phase").and_then(Value::as_u64).unwrap_or(0)
}

/// Parks once, then finishes with the number of messages it was given. `steps` counts every step.
fn parks_then_finishes(name: &str, steps: Arc<AtomicUsize>) -> FnAgent {
    FnAgent {
        name: name.to_owned(),
        step: Arc::new(move |ctx, state| {
            let steps = steps.clone();
            async move {
                steps.fetch_add(1, SeqCst);
                if phase(&state) == 0 {
                    return Ok(Transition::Park {
                        state: json!({"phase": 1}),
                        wake_at: None,
                    });
                }
                Ok(Transition::Done {
                    state,
                    output: json!(ctx.take_inbox().len()),
                })
            }
            .boxed()
        }),
    }
}

fn runtime(store: &DynStore, lossy: &LossyNotifier, agent: &FnAgent, poll: Duration) -> Runtime {
    Runtime::builder(store.clone())
        .agent(agent.clone())
        .worker_id(uniq("w"))
        .poll_interval(poll)
        // The cancel watch is the other fallback: as slow or as fast as the poll, so that a case
        // with a slow poll shows what the signal alone does.
        .cancel_poll_interval(poll)
        .lease_ttl(Duration::from_secs(10))
        .notifier(lossy.clone())
        .build()
}

struct Worker {
    stop: oneshot::Sender<()>,
    handle: tokio::task::JoinHandle<()>,
}

fn spawn_worker(rt: &Runtime) -> Worker {
    let (stop, rx) = oneshot::channel::<()>();
    let rt = rt.clone();
    let handle = tokio::spawn(async move {
        rt.run_worker(async {
            let _ = rx.await;
        })
        .await
        .expect("run_worker");
    });
    Worker { stop, handle }
}

impl Worker {
    async fn stop(self) {
        let _ = self.stop.send(());
        tokio::time::timeout(Duration::from_secs(10), self.handle)
            .await
            .expect("the worker stops in time")
            .expect("the worker task");
    }
}

async fn wait_for(
    rt: &Runtime,
    run: RunId,
    within: Duration,
    what: &str,
    pred: impl Fn(&RunView) -> bool,
) -> RunView {
    let deadline = Instant::now() + within;
    loop {
        let view = rt.view(run).await.expect("view").expect("run exists");
        if pred(&view) {
            return view;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; last view: {view:#?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// With every signal dropped, a run that is started, parks, gets a message and finishes still does,
/// by polling, and every step ran once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_completes_with_every_signal_dropped() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let lossy = LossyNotifier::new(LocalNotifier::default());
    lossy.set(Fault::DropAll);
    let steps = Arc::new(AtomicUsize::new(0));
    let name = uniq("lossy-drop");
    let agent = parks_then_finishes(&name, steps.clone());
    let poll = Duration::from_millis(25);
    let (front, back) = (
        runtime(&store, &lossy, &agent, poll),
        runtime(&store, &lossy, &agent, poll),
    );
    let worker = spawn_worker(&back);

    let run = front.start(&name, inbound(), None).await.expect("start");
    wait_for(&front, run, Duration::from_secs(10), "parked", |v| {
        v.waiting
    })
    .await;
    front.deliver(run, inbound()).await.expect("deliver");
    let done = wait_for(&front, run, Duration::from_secs(10), "done", |v| {
        v.status == RunStatus::Done
    })
    .await;
    worker.stop().await;

    assert_eq!(done.output, Some(json!(1)));
    assert_eq!(steps.load(SeqCst), 2, "one step per phase, none twice");
    assert!(
        lossy.published() >= 2 && lossy.dropped() == lossy.published(),
        "the start and the message were signalled, and every signal was lost: published {}, dropped {}",
        lossy.published(),
        lossy.dropped()
    );
}

/// The other half: with a slow poll and every signal dropped, nothing moves. This is what makes
/// the case above mean something: the signal is a latency optimisation, and without it only the
/// poll finds the run.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_a_slow_poll_a_dropped_signal_leaves_the_run_waiting() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let lossy = LossyNotifier::new(LocalNotifier::default());
    lossy.set(Fault::DropAll);
    let steps = Arc::new(AtomicUsize::new(0));
    let name = uniq("lossy-slow");
    let agent = parks_then_finishes(&name, steps.clone());
    let slow = Duration::from_secs(30);
    let (front, back) = (
        runtime(&store, &lossy, &agent, slow),
        runtime(&store, &lossy, &agent, slow),
    );
    let worker = spawn_worker(&back);
    // Let the worker find nothing and go idle on its 30 s poll.
    tokio::time::sleep(Duration::from_millis(300)).await;

    let run = front.start(&name, inbound(), None).await.expect("start");
    tokio::time::sleep(Duration::from_millis(700)).await;
    let view = front.view(run).await.expect("view").expect("run");
    worker.stop().await;

    assert_eq!(
        steps.load(SeqCst),
        0,
        "no step ran: the worker was not told"
    );
    assert_eq!(view.status, RunStatus::Runnable);
    assert!(lossy.dropped() >= 1);
}

/// A signal that arrives late still wakes the worker, once, and the late signal does no harm.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_late_signal_still_wakes_the_worker() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let lossy = LossyNotifier::new(LocalNotifier::default());
    lossy.set(Fault::Delay(Duration::from_millis(300)));
    let steps = Arc::new(AtomicUsize::new(0));
    let name = uniq("lossy-late");
    let agent = parks_then_finishes(&name, steps.clone());
    let slow = Duration::from_secs(30);
    let (front, back) = (
        runtime(&store, &lossy, &agent, slow),
        runtime(&store, &lossy, &agent, slow),
    );
    let worker = spawn_worker(&back);
    tokio::time::sleep(Duration::from_millis(300)).await;

    let started = Instant::now();
    let run = front.start(&name, inbound(), None).await.expect("start");
    wait_for(&front, run, Duration::from_secs(10), "parked", |v| {
        v.waiting
    })
    .await;
    assert!(
        started.elapsed() >= Duration::from_millis(250),
        "the signal was late, and the poll is 30 s: nothing else could wake the worker ({:?})",
        started.elapsed()
    );
    front.deliver(run, inbound()).await.expect("deliver");
    let done = wait_for(&front, run, Duration::from_secs(10), "done", |v| {
        v.status == RunStatus::Done
    })
    .await;
    worker.stop().await;

    assert_eq!(done.output, Some(json!(1)));
    assert_eq!(steps.load(SeqCst), 2);
    assert!(lossy.delayed() >= 2);
}

/// Five copies of every signal, two workers racing for the runs: each run is stepped once per
/// phase and finishes once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn duplicated_signals_do_not_apply_a_step_twice() {
    const RUNS: usize = 8;
    let store: DynStore = Arc::new(MemoryStore::new());
    let lossy = LossyNotifier::new(LocalNotifier::default());
    lossy.set(Fault::Duplicate(5));
    let steps = Arc::new(AtomicUsize::new(0));
    let name = uniq("lossy-dup");
    let agent = parks_then_finishes(&name, steps.clone());
    let poll = Duration::from_millis(25);
    let front = runtime(&store, &lossy, &agent, poll);
    let workers: Vec<_> = (0..2)
        .map(|_| spawn_worker(&runtime(&store, &lossy, &agent, poll)))
        .collect();

    let mut runs = Vec::new();
    for _ in 0..RUNS {
        runs.push(front.start(&name, inbound(), None).await.expect("start"));
    }
    for run in &runs {
        wait_for(&front, *run, Duration::from_secs(10), "parked", |v| {
            v.waiting
        })
        .await;
        front.deliver(*run, inbound()).await.expect("deliver");
    }
    for run in &runs {
        let done = wait_for(&front, *run, Duration::from_secs(10), "done", |v| {
            v.status == RunStatus::Done
        })
        .await;
        assert_eq!(done.output, Some(json!(1)), "one message, read once");
    }
    for worker in workers {
        worker.stop().await;
    }

    assert_eq!(
        steps.load(SeqCst),
        2 * RUNS,
        "two steps per run, no step twice"
    );
    assert!(
        lossy.duplicated() >= 4 * u64::try_from(RUNS).unwrap(),
        "the wrapper duplicated: {}",
        lossy.duplicated()
    );
}

/// A seeded half of the signals is lost, across many runs and two workers: every run completes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn half_of_the_signals_lost_leaves_every_run_complete() {
    const RUNS: usize = 12;
    let store: DynStore = Arc::new(MemoryStore::new());
    let lossy = LossyNotifier::new(LocalNotifier::default());
    lossy.set(Fault::Drop {
        per_mille: 500,
        seed: 20_261_130,
    });
    let steps = Arc::new(AtomicUsize::new(0));
    let name = uniq("lossy-half");
    let agent = parks_then_finishes(&name, steps.clone());
    let poll = Duration::from_millis(25);
    let front = runtime(&store, &lossy, &agent, poll);
    let workers: Vec<_> = (0..2)
        .map(|_| spawn_worker(&runtime(&store, &lossy, &agent, poll)))
        .collect();

    let mut runs = Vec::new();
    for _ in 0..RUNS {
        runs.push(front.start(&name, inbound(), None).await.expect("start"));
    }
    for run in &runs {
        wait_for(&front, *run, Duration::from_secs(10), "parked", |v| {
            v.waiting
        })
        .await;
        front.deliver(*run, inbound()).await.expect("deliver");
    }
    for run in &runs {
        let done = wait_for(&front, *run, Duration::from_secs(10), "done", |v| {
            v.status == RunStatus::Done
        })
        .await;
        assert_eq!(done.output, Some(json!(1)));
    }
    for worker in workers {
        worker.stop().await;
    }

    assert_eq!(steps.load(SeqCst), 2 * RUNS);
    assert!(
        lossy.dropped() > 0 && lossy.dropped() < lossy.published(),
        "some signals were lost and some arrived: dropped {} of {}",
        lossy.dropped(),
        lossy.published()
    );
}

/// A cancel issued by another runtime, with every signal dropped, reaches the step that is
/// running through the cancel watch, which reads the store.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_with_every_signal_dropped_is_found_by_the_watch() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let lossy = LossyNotifier::new(LocalNotifier::default());
    lossy.set(Fault::DropAll);
    let name = uniq("lossy-cancel");
    let started = Arc::new(tokio::sync::Notify::new());
    let agent = FnAgent {
        name: name.clone(),
        step: Arc::new({
            let started = started.clone();
            move |ctx, state| {
                let started = started.clone();
                async move {
                    started.notify_one();
                    tokio::select! {
                        () = ctx.cancelled() => Ok(Transition::Done { state, output: json!("stopped early") }),
                        () = tokio::time::sleep(Duration::from_secs(60)) => {
                            Ok(Transition::Done { state, output: json!("ran to the end") })
                        }
                    }
                }
                .boxed()
            }
        }),
    };
    let poll = Duration::from_millis(25);
    let (a, b) = (
        runtime(&store, &lossy, &agent, poll),
        runtime(&store, &lossy, &agent, poll),
    );
    let run = a.start(&name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&a);
    tokio::time::timeout(Duration::from_secs(10), started.notified())
        .await
        .expect("the step starts");

    b.cancel(run, "from b").await.expect("cancel on b");
    let view = wait_for(&a, run, Duration::from_secs(10), "the cancelled run", |v| {
        v.status.is_terminal()
    })
    .await;
    worker.stop().await;

    assert_eq!(view.error.as_deref(), Some("cancelled: from b"));
    assert!(lossy.dropped() >= 1, "the cancel's signal was lost");
}
