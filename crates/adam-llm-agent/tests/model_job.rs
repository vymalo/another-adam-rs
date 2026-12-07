//! A model call served as a provider job (ADR 0098, slice D3): the run submits it, journals the
//! provider's id, parks with a wake time, and polls once per wake. Gate lines of the slice, each
//! one a test below:
//!
//! * a crash between the provider accepting the job and the journal never submits twice
//!   (`a_crash_after_the_provider_accepted_the_job_*`);
//! * a replay after the id is journaled polls (`a_restart_mid_wait_resumes_polling_the_same_job`);
//! * a restart mid-wait resumes (the same test);
//! * a cancelled run cancels the job (`a_cancelled_run_cancels_its_job_once`).
//!
//! A scripted `MockModel` that carries a `MockJobs`, `MemoryStore`, and a real `Runtime`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_core::time::span_of;
use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{Conversation, LlmAgent, user_message};
use adam_model::{
    DynModel, JobId, JobKey, MockJobs, MockModel, ModelClient, Urgency, UrgencyPolicy,
};
use adam_runtime::{CollectingSink, ManualClock, RunView, Runtime};
use serde_json::Value;
use tokio::sync::oneshot;

const POLL: Duration = Duration::from_secs(30);

fn agent(mock: &Arc<MockModel>, urgency: Urgency, poll: Duration) -> LlmAgent {
    let model: DynModel = mock.clone();
    LlmAgent::builder("llm", model, "test-model")
        .urgency(urgency)
        .job_poll(poll)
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

    /// Kill the worker as a crash does: mid-step, with no shutdown.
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

fn runtime(store: &DynStore, agent: LlmAgent, worker: &str, clock: Option<ManualClock>) -> Runtime {
    let mut builder = Runtime::builder(store.clone())
        .agent(agent)
        .event_sink(CollectingSink::new())
        .worker_id(worker)
        .poll_interval(Duration::from_millis(10))
        .lease_ttl(Duration::from_millis(300));
    if let Some(clock) = clock {
        builder = builder.clock(clock);
    }
    builder.build()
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

/// The run, parked on a job that was polled `polls` times (its recorded count).
async fn parked_on_job(rt: &Runtime, run: RunId, polls: u32) -> (RunView, Conversation) {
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
            .then_some((view, state))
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

/// A deferred call is submitted once and the run parks with the wake the poll interval says; each
/// wake polls the same job once and parks again while it is pending; the answer is the call's
/// answer, the job is cleared, and nothing was submitted twice.
#[tokio::test]
async fn a_deferred_call_parks_on_its_job_and_each_wake_polls_once() {
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = ManualClock::new();
    let rt = runtime(
        &store,
        agent(&mock, Urgency::Deferred, POLL),
        "w",
        Some(clock.clone()),
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();

    let (view, first) = parked_on_job(&rt, run, 0).await;
    let job = first.model_job.clone().unwrap();
    assert_eq!(
        job.key,
        JobKey::for_call(run, 0),
        "the key is the run and the turn"
    );
    assert_eq!(job.id, JobId::new("job-1"));
    assert_eq!(
        view.wake_at,
        Some(job.parked_since + span_of(POLL)),
        "the wake is the journaled clock plus the poll interval"
    );
    assert!(!view.waiting, "a park on a timer is not a question");
    assert_eq!(jobs.submits().len(), 1);
    assert!(jobs.polls().is_empty(), "the submit does not poll");
    assert_eq!(
        first.turns, 0,
        "the conversation is as it was before the call"
    );
    assert!(mock.requests().is_empty(), "no synchronous call was made");
    assert_eq!(jobs.submits()[0].0, job.key, "the submit carried the key");

    // A wake polls once, finds it pending, and parks again.
    clock.advance(POLL + Duration::from_secs(1));
    let (_, second) = parked_on_job(&rt, run, 1).await;
    assert_eq!(second.model_job.unwrap().id, job.id);
    assert_eq!(jobs.polls(), vec![job.id.clone()], "one poll for the wake");
    assert_eq!(jobs.submits().len(), 1, "a wake never submits");

    // The provider ends the job; the next wake polls it and the run goes on.
    jobs.finish_text(&job.id, "the answer");
    clock.advance(POLL + Duration::from_secs(1));
    let view = done(&rt, run).await;
    assert_eq!(text_of(&view).as_deref(), Some("the answer"));
    assert_eq!(jobs.polls().len(), 2);
    assert_eq!(jobs.submits().len(), 1);
    assert_eq!(jobs.created().len(), 1);
    assert!(
        state(&rt, run).await.model_job.is_none(),
        "an answer ends the job"
    );
    worker.stop().await;
}

/// The journal of the submit holds the provider's id: the step is recorded as pending on it.
#[tokio::test]
async fn the_submit_is_journaled_with_the_providers_id() {
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    let store: DynStore = Arc::new(MemoryStore::new());
    let rt = runtime(
        &store,
        agent(&mock, Urgency::Bulk, POLL),
        "w",
        Some(ManualClock::new()),
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    parked_on_job(&rt, run, 0).await;
    let entries = store.journal_list(run).await.unwrap();
    let model = entries
        .iter()
        .find(|e| e.name == "model:0")
        .expect("the turn's step is journaled");
    assert_eq!(model.payload["job"]["id"], "job-1", "{:?}", model.payload);
    assert_eq!(
        model.payload["job"]["key"],
        JobKey::for_call(run, 0).as_str()
    );
    worker.stop().await;
}

/// A client that cannot serve the urgency runs the call more immediately, as `resolve` says: the
/// stream, and no job.
#[tokio::test]
async fn a_client_without_jobs_streams_and_a_policy_that_fails_refuses() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("streamed");
    let store: DynStore = Arc::new(MemoryStore::new());
    let rt = runtime(&store, agent(&mock, Urgency::Deferred, POLL), "w", None);
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    let view = done(&rt, run).await;
    assert_eq!(text_of(&view).as_deref(), Some("streamed"));
    worker.stop().await;

    let model: DynModel = Arc::new(MockModel::new());
    let strict = LlmAgent::builder("llm", model, "m")
        .urgency(Urgency::Deferred)
        .urgency_policy(UrgencyPolicy {
            fallback: adam_model::Fallback::Fail,
            ..UrgencyPolicy::default()
        })
        .build();
    let store: DynStore = Arc::new(MemoryStore::new());
    let rt = runtime(&store, strict, "w", None);
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    let failed = until("a failed run", async || {
        let view = rt.view(run).await.expect("view")?;
        (view.status == RunStatus::Failed).then_some(view)
    })
    .await;
    assert!(
        failed
            .error
            .as_deref()
            .unwrap_or("")
            .contains("unsupported"),
        "{failed:?}"
    );
    worker.stop().await;
}

/// A crash after the provider accepted the job and before the step was journaled: the next worker
/// derives the same key. A provider that can look a job up by its key is asked first, so there is
/// **one submit** and one job.
#[tokio::test]
async fn a_crash_after_the_provider_accepted_the_job_finds_it_by_its_key_and_submits_once() {
    let jobs = Arc::new(MockJobs::new().found_by_key());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    let store: DynStore = Arc::new(MemoryStore::new());
    let a = runtime(
        &store,
        agent(&mock, Urgency::Deferred, Duration::from_millis(20)),
        "a",
        None,
    );
    let b = runtime(
        &store,
        agent(&mock, Urgency::Deferred, Duration::from_millis(20)),
        "b",
        None,
    );
    jobs.hang_after_accept_once();
    let doomed = Worker::spawn(&a);
    let run = a.start("llm", user_message("go"), None).await.unwrap();
    until("the submit", async || {
        (jobs.submits().len() == 1).then_some(())
    })
    .await;
    assert_eq!(jobs.created().len(), 1, "the provider has the job");
    assert!(
        state(&a, run).await.model_job.is_none(),
        "the id was never written down"
    );
    doomed.crash().await;

    let survivor = Worker::spawn(&b);
    let id = until("a park on the job", async || {
        state(&b, run).await.model_job.map(|j| j.id)
    })
    .await;
    assert_eq!(id, JobId::new("job-1"), "the job the first worker made");
    assert_eq!(jobs.submits().len(), 1, "the replay did not submit again");
    assert_eq!(jobs.created().len(), 1);
    let key = JobKey::for_call(run, 0);
    assert_eq!(
        jobs.finds(),
        vec![key.clone(), key],
        "each worker asked before it submitted; the second found the job"
    );
    jobs.finish_text(&id, "the answer");
    assert_eq!(text_of(&done(&b, run).await).as_deref(), Some("the answer"));
    assert_eq!(jobs.submits().len(), 1);
    survivor.stop().await;
}

/// The same crash with a provider that cannot look a job up but honours the key: the replay submits
/// again, with the same key, and the provider makes **no second job**.
#[tokio::test]
async fn a_crash_after_the_provider_accepted_the_job_resubmits_the_same_key_to_a_provider_that_dedups()
 {
    let jobs = Arc::new(MockJobs::new().idempotent_submit());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    let store: DynStore = Arc::new(MemoryStore::new());
    let a = runtime(
        &store,
        agent(&mock, Urgency::Deferred, Duration::from_millis(20)),
        "a",
        None,
    );
    let b = runtime(
        &store,
        agent(&mock, Urgency::Deferred, Duration::from_millis(20)),
        "b",
        None,
    );
    jobs.hang_after_accept_once();
    let doomed = Worker::spawn(&a);
    let run = a.start("llm", user_message("go"), None).await.unwrap();
    until("the submit", async || {
        (jobs.submits().len() == 1).then_some(())
    })
    .await;
    doomed.crash().await;

    let survivor = Worker::spawn(&b);
    let id = until("a park on the job", async || {
        state(&b, run).await.model_job.map(|j| j.id)
    })
    .await;
    let submits = jobs.submits();
    assert_eq!(submits.len(), 2, "the replay submits again");
    assert_eq!(submits[0].0, submits[1].0, "under the same key");
    assert_eq!(jobs.created().len(), 1, "and the provider made one job");
    assert_eq!(id, JobId::new("job-1"));
    jobs.finish_text(&id, "the answer");
    done(&b, run).await;
    survivor.stop().await;
}

/// The same crash with a provider that does neither: the one case a duplicate is possible. It is
/// accepted (ADR 0098 decision 5): the run still polls the job it recorded and finishes.
#[tokio::test]
async fn a_crash_with_a_provider_that_does_neither_may_leave_one_duplicate_and_the_run_finishes() {
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    let store: DynStore = Arc::new(MemoryStore::new());
    let a = runtime(
        &store,
        agent(&mock, Urgency::Deferred, Duration::from_millis(20)),
        "a",
        None,
    );
    let b = runtime(
        &store,
        agent(&mock, Urgency::Deferred, Duration::from_millis(20)),
        "b",
        None,
    );
    jobs.hang_after_accept_once();
    let doomed = Worker::spawn(&a);
    let run = a.start("llm", user_message("go"), None).await.unwrap();
    until("the submit", async || {
        (jobs.submits().len() == 1).then_some(())
    })
    .await;
    doomed.crash().await;

    let survivor = Worker::spawn(&b);
    let id = until("a park on the job", async || {
        state(&b, run).await.model_job.map(|j| j.id)
    })
    .await;
    assert_eq!(
        jobs.created().len(),
        2,
        "one duplicate job, which only costs"
    );
    assert_eq!(
        id,
        JobId::new("job-2"),
        "the run waits on the job it recorded"
    );
    jobs.finish_text(&id, "the answer");
    assert_eq!(text_of(&done(&b, run).await).as_deref(), Some("the answer"));
    survivor.stop().await;
}

/// A process that ends while the run waits: the next one finds the id in the run's state and polls
/// it, never submitting again, and the answer ends the run.
#[tokio::test]
async fn a_restart_mid_wait_resumes_polling_the_same_job() {
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    let store: DynStore = Arc::new(MemoryStore::new());
    let a = runtime(
        &store,
        agent(&mock, Urgency::Deferred, Duration::from_millis(20)),
        "a",
        None,
    );
    let first = Worker::spawn(&a);
    let run = a.start("llm", user_message("go"), None).await.unwrap();
    let (_, parked) = parked_on_job(&a, run, 1).await;
    let id = parked.model_job.unwrap().id;
    first.crash().await;
    let polled_before = jobs.polls().len();

    // A new process: new runtime, new agent, same store.
    let b = runtime(
        &store,
        agent(&mock, Urgency::Deferred, Duration::from_millis(20)),
        "b",
        None,
    );
    let second = Worker::spawn(&b);
    until("polls by the new process", async || {
        (jobs.polls().len() > polled_before).then_some(())
    })
    .await;
    jobs.finish_text(&id, "the answer");
    assert_eq!(text_of(&done(&b, run).await).as_deref(), Some("the answer"));
    assert_eq!(jobs.submits().len(), 1, "never submitted again");
    assert!(jobs.polls().iter().all(|p| p == &id), "always the same job");
    second.stop().await;
}

/// Cancelling a parked run cancels its job, once.
#[tokio::test]
async fn a_cancelled_run_cancels_its_job_once() {
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    let store: DynStore = Arc::new(MemoryStore::new());
    let rt = runtime(
        &store,
        agent(&mock, Urgency::Bulk, POLL),
        "w",
        Some(ManualClock::new()),
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    let (_, parked) = parked_on_job(&rt, run, 0).await;
    let id = parked.model_job.unwrap().id;
    assert!(jobs.cancels().is_empty());

    rt.cancel(run, "no longer needed").await.unwrap();
    until("the job's cancel", async || {
        (!jobs.cancels().is_empty()).then_some(())
    })
    .await;
    rt.cancel(run, "again").await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(jobs.cancels(), vec![id], "the job is cancelled once");
    worker.stop().await;
}

/// An interactive agent never touches the job port, whatever the client offers.
#[tokio::test]
async fn an_interactive_call_streams_even_when_the_client_has_jobs() {
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    mock.push_text("now");
    let store: DynStore = Arc::new(MemoryStore::new());
    let rt = runtime(&store, agent(&mock, Urgency::Interactive, POLL), "w", None);
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    assert_eq!(text_of(&done(&rt, run).await).as_deref(), Some("now"));
    assert!(jobs.submits().is_empty());
    assert!(mock.requests().len() == 1 && mock.requests()[0].urgency == Urgency::Interactive);
    worker.stop().await;
}

/// A bulk call whose batch expired is not a failure: the run submits it again one level more
/// immediate (a background job under a new key), parks on that, and its answer is the call's.
#[tokio::test]
async fn an_expired_bulk_job_is_submitted_again_one_level_up() {
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()).serving_batches());
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = ManualClock::new();
    let rt = runtime(
        &store,
        agent(&mock, Urgency::Bulk, POLL),
        "w",
        Some(clock.clone()),
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    let (_, first) = parked_on_job(&rt, run, 0).await;
    let batch = first.model_job.unwrap();
    assert_eq!(batch.mechanism, adam_model::Mechanism::Batch);
    assert_eq!(jobs.submits()[0].1.urgency, Urgency::Bulk);

    jobs.expire(&batch.id);
    clock.advance(POLL + Duration::from_secs(1));
    let (_, second) = until("a park on the new job", async || {
        let state = state(&rt, run).await;
        let job = state.model_job.clone()?;
        (job.id != batch.id).then_some(((), state))
    })
    .await;
    let up = second.model_job.unwrap();
    assert_eq!(
        up.mechanism,
        adam_model::Mechanism::Background,
        "one level up"
    );
    assert_eq!(up.key, JobKey::new(format!("{}/up:deferred", batch.key)));
    assert_eq!(jobs.submits().len(), 2, "one submit more, never a replay");
    assert_eq!(jobs.submits()[1].1.urgency, Urgency::Deferred);
    assert_eq!(
        jobs.cancels(),
        Vec::<JobId>::new(),
        "an expired job needs no cancel"
    );

    jobs.finish_text(&up.id, "late but here");
    clock.advance(POLL + Duration::from_secs(1));
    let view = done(&rt, run).await;
    assert_eq!(text_of(&view).as_deref(), Some("late but here"));
    worker.stop().await;
}

/// An expired deferred job goes to the stream, the last level, and the run goes on with its answer.
#[tokio::test]
async fn an_expired_deferred_job_is_asked_of_the_stream() {
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    mock.push_text("now");
    let store: DynStore = Arc::new(MemoryStore::new());
    let clock = ManualClock::new();
    let rt = runtime(
        &store,
        agent(&mock, Urgency::Deferred, POLL),
        "w",
        Some(clock.clone()),
    );
    let worker = Worker::spawn(&rt);
    let run = rt.start("llm", user_message("go"), None).await.unwrap();
    let (_, first) = parked_on_job(&rt, run, 0).await;
    jobs.expire(&first.model_job.unwrap().id);
    clock.advance(POLL + Duration::from_secs(1));
    let view = done(&rt, run).await;
    assert_eq!(text_of(&view).as_deref(), Some("now"));
    assert_eq!(jobs.submits().len(), 1, "no second job");
    assert_eq!(mock.requests().len(), 1);
    assert_eq!(mock.requests()[0].urgency, Urgency::Interactive);
    worker.stop().await;
}

#[allow(dead_code)]
fn _uses(_: &dyn ModelClient) {}
