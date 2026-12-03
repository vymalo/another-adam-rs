//! The cap on a run's wait on one provider job (ADR 0098, slice D4, the owner's decision "both":
//! a setting that defaults to the provider's window). Past the cap the job is cancelled and the
//! call is made again one level more immediate, with a warning in the log and **no note** in the
//! usage report. The cap is measured from the job's journaled first park, so a restart does not
//! reset it. A job under the cap is left alone.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_cell::Cell;
use std::time::{Duration, Instant};

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{Conversation, LlmAgent, user_message};
use adam_model::{
    DynModel, JobKey, Mechanism, MockJobs, MockModel, Urgency, UrgencyNote, UrgencyPolicy,
};
use adam_runtime::{CollectingSink, ManualClock, RunEvent, RunView, Runtime};
use serde_json::Value;
use tokio::sync::oneshot;
use tracing_subscriber::fmt::MakeWriter;

/// The tests run one at a time: one of them reads the log, and a callsite that another thread
/// reaches while it has no subscriber is cached as uninteresting for every thread.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const POLL: Duration = Duration::from_secs(30);
const CAP: Duration = Duration::from_secs(2 * 3600);

fn agent(mock: &Arc<MockModel>, policy: UrgencyPolicy) -> LlmAgent {
    let model: DynModel = mock.clone();
    LlmAgent::builder("llm", model, "test-model")
        .urgency(Urgency::Bulk)
        .urgency_policy(policy)
        .job_poll(POLL)
        .build()
}

fn capped(cap: Option<Duration>) -> UrgencyPolicy {
    UrgencyPolicy {
        job_max_wait: cap,
        ..UrgencyPolicy::default()
    }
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

    /// Kill the worker as a crash does: no shutdown.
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

async fn state(rt: &Runtime, run: RunId) -> Conversation {
    let state = rt.state(run).await.expect("state").expect("the run");
    serde_json::from_value(state).expect("a Conversation")
}

/// The run, parked on a job that was polled `polls` times.
async fn parked_after(rt: &Runtime, run: RunId, polls: u32) -> Conversation {
    until("a park on a job", async || {
        let view = rt.view(run).await.expect("view")?;
        if view.status != RunStatus::Parked {
            return None;
        }
        let state = state(rt, run).await;
        state
            .model_job
            .as_ref()
            .is_some_and(|j| j.polls == polls)
            .then_some(state)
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

fn notes(sink: &CollectingSink, run: RunId) -> Vec<Option<UrgencyNote>> {
    sink.events_for(run)
        .into_iter()
        .filter_map(|e| match e {
            RunEvent::Usage(u) => Some(u.usage.urgency),
            _ => None,
        })
        .collect()
}

#[derive(Clone, Default)]
struct Captured(Arc<Cell<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.with(|state| state.extend_from_slice(buf));
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Captured {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Capture what the current thread logs (a `#[tokio::test]` runs on one) at `WARN` and above.
fn capture() -> (Captured, tracing::subscriber::DefaultGuard) {
    let sink = Captured::default();
    let guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_writer(sink.clone())
            .with_max_level(tracing::Level::WARN)
            .finish(),
    );
    (sink, guard)
}

fn logged(sink: &Captured) -> String {
    String::from_utf8(sink.0.get()).expect("utf-8")
}

fn text_of(view: &RunView) -> Option<String> {
    view.output
        .as_ref()
        .and_then(|o| o.get("text"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Under the cap the job is polled and left alone; past it, the next poll that finds it pending
/// cancels it and submits the call again one level more immediate, with a warning and no note.
#[tokio::test]
async fn a_job_past_the_cap_is_cancelled_and_escalated_with_a_warning_and_no_note() {
    let _serial = SERIAL.lock().await;
    let (log, _guard) = capture();
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()).serving_batches());
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = ManualClock::new();
    let sink = CollectingSink::new();
    let rt = runtime(&store, agent(&mock, capped(Some(CAP))), "w", &clock, &sink);
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    let first = parked_after(&rt, run, 0).await.model_job.unwrap();
    assert_eq!(first.mechanism, Mechanism::Batch);

    // A wake well under the cap: polled, pending, untouched.
    clock.advance(POLL + Duration::from_secs(1));
    let under = parked_after(&rt, run, 1).await.model_job.unwrap();
    assert_eq!(under.id, first.id, "the same job");
    assert!(
        jobs.cancels().is_empty(),
        "under the cap: nothing cancelled"
    );
    assert_eq!(jobs.submits().len(), 1);
    let early = logged(&log);
    assert!(
        !early.contains("waited longer"),
        "under the cap: nothing warned: {early}"
    );

    // Past it.
    clock.advance(CAP);
    let up = until("a park on the escalated job", async || {
        let job = state(&rt, run).await.model_job?;
        (job.id != first.id).then_some(job)
    })
    .await;
    assert_eq!(
        up.mechanism,
        Mechanism::Background,
        "one level more immediate"
    );
    assert_eq!(up.key, JobKey::new(format!("{}/up:deferred", first.key)));
    assert_eq!(
        jobs.cancels(),
        vec![first.id.clone()],
        "the late job is cancelled"
    );
    assert_eq!(jobs.submits().len(), 2);
    assert_eq!(jobs.submits()[1].1.urgency, Urgency::Deferred);

    jobs.finish_text(&up.id, "late but here");
    clock.advance(POLL + Duration::from_secs(1));
    assert_eq!(
        text_of(&done(&rt, run).await).as_deref(),
        Some("late but here")
    );
    assert_eq!(notes(&sink, run), vec![None], "log only: no usage note");
    let log = logged(&log);
    assert!(log.contains("WARN"), "{log}");
    assert!(log.contains("waited longer than the cap"), "{log}");
    assert!(log.contains("one level more immediate"), "{log}");
    worker.stop().await;
}

/// The cap is measured from the journaled first park: a process that dies while the run waits
/// does not give the job a new cap, and the next one enforces it.
#[tokio::test]
async fn the_cap_survives_a_restart() {
    let _serial = SERIAL.lock().await;
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()).serving_batches());
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = ManualClock::new();
    let sink = CollectingSink::new();
    let a = runtime(&store, agent(&mock, capped(Some(CAP))), "a", &clock, &sink);
    let first_worker = Worker::spawn(&a);
    let run = a.start("llm", user_message("go"), None).await.unwrap();
    let first = parked_after(&a, run, 0).await.model_job.unwrap();
    first_worker.crash().await;
    assert!(jobs.cancels().is_empty());

    // The time passes while no process runs; a new process, new runtime and agent, same store.
    clock.advance(CAP + POLL);
    let b = runtime(&store, agent(&mock, capped(Some(CAP))), "b", &clock, &sink);
    let second_worker = Worker::spawn(&b);
    let up = until("the escalated job", async || {
        let job = state(&b, run).await.model_job?;
        (job.id != first.id).then_some(job)
    })
    .await;
    assert_eq!(up.mechanism, Mechanism::Background);
    assert_eq!(
        jobs.cancels(),
        vec![first.id],
        "the cap did not start again"
    );
    second_worker.stop().await;
}

/// With no setting the cap is the provider's declared window: a job that has waited out the window
/// is cancelled and escalated, one inside it is not; a provider that declares no window has no cap.
#[tokio::test]
async fn without_a_setting_the_cap_is_the_providers_window() {
    let _serial = SERIAL.lock().await;
    let window = Duration::from_secs(3600);
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(
        MockModel::new()
            .with_jobs(jobs.clone())
            .serving_batches()
            .with_job_window(window),
    );
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = ManualClock::new();
    let sink = CollectingSink::new();
    let rt = runtime(&store, agent(&mock, capped(None)), "w", &clock, &sink);
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    let first = parked_after(&rt, run, 0).await.model_job.unwrap();

    clock.advance(window / 2);
    let under = parked_after(&rt, run, 1).await.model_job.unwrap();
    assert_eq!(under.id, first.id);
    assert!(jobs.cancels().is_empty());

    clock.advance(window);
    until("the escalated job", async || {
        let job = state(&rt, run).await.model_job?;
        (job.id != first.id).then_some(())
    })
    .await;
    assert_eq!(jobs.cancels(), vec![first.id]);
    worker.stop().await;

    // No window declared and no setting: the run waits as long as the provider takes.
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()).serving_batches());
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = ManualClock::new();
    let rt = runtime(&store, agent(&mock, capped(None)), "w", &clock, &sink);
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    parked_after(&rt, run, 0).await;
    clock.advance(Duration::from_secs(30 * 86_400));
    let still = parked_after(&rt, run, 1).await.model_job.unwrap();
    assert_eq!(still.mechanism, Mechanism::Batch, "no cap: the same batch");
    assert!(jobs.cancels().is_empty());
    worker.stop().await;
}

/// A job that has finished by the time the run looks is taken, even past the cap.
#[tokio::test]
async fn a_finished_job_past_the_cap_is_still_taken() {
    let _serial = SERIAL.lock().await;
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()).serving_batches());
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = ManualClock::new();
    let sink = CollectingSink::new();
    let rt = runtime(&store, agent(&mock, capped(Some(CAP))), "w", &clock, &sink);
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    let first = parked_after(&rt, run, 0).await.model_job.unwrap();
    jobs.finish_text(&first.id, "just in time");
    clock.advance(CAP + POLL);
    assert_eq!(
        text_of(&done(&rt, run).await).as_deref(),
        Some("just in time")
    );
    assert!(jobs.cancels().is_empty());
    assert_eq!(jobs.submits().len(), 1);
    worker.stop().await;
}
