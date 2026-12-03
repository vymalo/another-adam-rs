//! Which urgency a run's model calls ask for (ADR 0098, slice D10): the default of a firing of a
//! schedule, a folder that overrides it, the floor that keeps a person's turn interactive, the
//! deployment's ceiling, and the path of a client that cannot serve what was asked. Each test
//! reads the urgency on the **request the fake client receives**: a submitted job's request for a
//! served mechanism, the streamed request for a call that runs interactive.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{LlmAgent, LlmAgentBuilder, UNATTENDED_URGENCY, user_message};
use adam_model::{
    Downgrade, DynModel, Fallback, Mechanism, MockJobs, MockModel, Urgency, UrgencyNote,
    UrgencyPolicy,
};
use adam_runtime::{
    CallUrgency, CollectingSink, Inbound, RunEvent, RunView, Runtime, UNATTENDED_CONTEXT_KEY,
};
use serde_json::json;
use tokio::sync::oneshot;

/// What the scheduler's firing sends (ADR 0060): the prompt, and the key that says nobody answers.
fn firing() -> Inbound {
    Inbound::new(
        "message",
        json!({ "text": "go", "context": { UNATTENDED_CONTEXT_KEY: true } }),
    )
}

/// The conversation a firing runs in.
const FIRING_CONVERSATION: &str = "adam.schedule:nightly";

fn builder(mock: &Arc<MockModel>) -> LlmAgentBuilder {
    let model: DynModel = mock.clone();
    LlmAgent::builder("llm", model, "test-model").job_poll(Duration::from_millis(20))
}

struct Harness {
    rt: Runtime,
    sink: CollectingSink,
    stop: Option<oneshot::Sender<()>>,
    worker: tokio::task::JoinHandle<()>,
}

impl Harness {
    fn start(agent: LlmAgent) -> Self {
        let store: DynStore = Arc::new(MemoryStore::new());
        let sink = CollectingSink::new();
        let rt = Runtime::builder(store)
            .agent(agent)
            .event_sink(sink.clone())
            .worker_id("w")
            .poll_interval(Duration::from_millis(10))
            .build();
        let (stop, rx) = oneshot::channel::<()>();
        let worker = {
            let rt = rt.clone();
            tokio::spawn(async move {
                rt.run_worker(async {
                    let _ = rx.await;
                })
                .await
                .expect("worker result");
            })
        };
        Self {
            rt,
            sink,
            stop: Some(stop),
            worker,
        }
    }

    async fn finished(&self, run: RunId) -> RunView {
        until("a finished run", async || {
            let view = self.rt.view(run).await.expect("view")?;
            matches!(view.status, RunStatus::Done | RunStatus::Failed).then_some(view)
        })
        .await
    }

    /// The urgency notes of the usage reports of `run`, one per completed call.
    fn notes(&self, run: RunId) -> Vec<Option<UrgencyNote>> {
        self.sink
            .events_for(run)
            .into_iter()
            .filter_map(|e| match e {
                RunEvent::Usage(u) => Some(u.usage.urgency),
                _ => None,
            })
            .collect()
    }

    /// The `urgency` of the usage events of `run`, one per completed call.
    fn call_urgencies(&self, run: RunId) -> Vec<Option<CallUrgency>> {
        self.sink
            .events_for(run)
            .into_iter()
            .filter_map(|e| match e {
                RunEvent::Usage(u) => Some(u.urgency),
                _ => None,
            })
            .collect()
    }

    async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        tokio::time::timeout(Duration::from_secs(10), self.worker)
            .await
            .expect("worker stops in time")
            .expect("worker task");
    }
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

/// A client that serves a background job: the run parks on it; the urgency its request carries is
/// the mechanism's.
async fn submitted_urgency(
    agent: LlmAgent,
    jobs: &Arc<MockJobs>,
    input: Inbound,
    conv: Option<&str>,
) -> Urgency {
    let h = Harness::start(agent);
    h.rt.start("llm", input, conv).await.unwrap();
    until("the submit", async || {
        (jobs.submits().len() == 1).then_some(())
    })
    .await;
    let urgency = jobs.submits()[0].1.urgency;
    h.stop().await;
    urgency
}

fn with_jobs() -> (Arc<MockModel>, Arc<MockJobs>) {
    let jobs = Arc::new(MockJobs::new());
    (Arc::new(MockModel::new().with_jobs(jobs.clone())), jobs)
}

/// A firing of a schedule asks for [`UNATTENDED_URGENCY`] (`Deferred`) when nothing else says.
#[tokio::test]
async fn a_scheduled_firing_defaults_to_deferred() {
    assert_eq!(UNATTENDED_URGENCY, Urgency::Deferred);
    let (mock, jobs) = with_jobs();
    let urgency = submitted_urgency(
        builder(&mock).build(),
        &jobs,
        firing(),
        Some(FIRING_CONVERSATION),
    )
    .await;
    assert_eq!(urgency, Urgency::Deferred);
    assert!(mock.requests().is_empty(), "no synchronous call was made");
}

/// The key alone (a child of a firing has no conversation of its own) makes a run unattended.
#[tokio::test]
async fn a_child_of_a_firing_is_unattended_by_the_context_key_alone() {
    let (mock, jobs) = with_jobs();
    let urgency = submitted_urgency(builder(&mock).build(), &jobs, firing(), None).await;
    assert_eq!(urgency, Urgency::Deferred);
}

/// A folder that says `interactive` makes a firing stream: the request the client receives is
/// interactive and no job was made.
#[tokio::test]
async fn a_folder_overrides_a_firing_to_interactive() {
    let (mock, jobs) = with_jobs();
    mock.push_text("done");
    let h = Harness::start(
        builder(&mock)
            .folder_urgency(Some(Urgency::Interactive))
            .build(),
    );
    let run =
        h.rt.start("llm", firing(), Some(FIRING_CONVERSATION))
            .await
            .unwrap();
    assert_eq!(h.finished(run).await.status, RunStatus::Done);
    assert_eq!(mock.requests().len(), 1);
    assert_eq!(mock.requests()[0].urgency, Urgency::Interactive);
    assert!(
        jobs.submits().is_empty(),
        "a folder's interactive is no job"
    );
    assert_eq!(h.notes(run), vec![None], "it ran as asked: no note");
    h.stop().await;
}

/// A folder's `bulk` asks a firing for a batch; a client that serves only a background job gets the
/// nearest level it serves, `Deferred`, and the request says so.
#[tokio::test]
async fn a_folder_can_ask_a_firing_for_bulk() {
    let (mock, jobs) = with_jobs();
    let urgency = submitted_urgency(
        builder(&mock).folder_urgency(Some(Urgency::Bulk)).build(),
        &jobs,
        firing(),
        Some(FIRING_CONVERSATION),
    )
    .await;
    assert_eq!(
        urgency,
        Urgency::Deferred,
        "the nearest more immediate level"
    );
}

/// The floor: a person's turn is never deferred by a folder, whatever the folder says.
#[tokio::test]
async fn an_interactive_chat_turn_with_a_folder_saying_bulk_stays_interactive() {
    for word in [Urgency::Deferred, Urgency::Bulk] {
        let (mock, jobs) = with_jobs();
        mock.push_text("hello");
        let h = Harness::start(builder(&mock).folder_urgency(Some(word)).build());
        let run = h.rt.start("llm", user_message("hi"), None).await.unwrap();
        assert_eq!(h.finished(run).await.status, RunStatus::Done, "{word}");
        assert_eq!(mock.requests().len(), 1, "{word}: the turn streamed");
        assert_eq!(mock.requests()[0].urgency, Urgency::Interactive, "{word}");
        assert!(
            jobs.submits().is_empty(),
            "{word}: no job for a person's turn"
        );
        assert_eq!(h.notes(run), vec![None], "{word}");
        h.stop().await;
    }
}

/// A person's turn with no folder setting and no code setting is interactive, as before.
#[tokio::test]
async fn a_chat_turn_is_interactive_by_default() {
    let (mock, jobs) = with_jobs();
    mock.push_text("hello");
    let h = Harness::start(builder(&mock).build());
    let run = h.rt.start("llm", user_message("hi"), None).await.unwrap();
    assert_eq!(h.finished(run).await.status, RunStatus::Done);
    assert_eq!(mock.requests()[0].urgency, Urgency::Interactive);
    assert!(jobs.submits().is_empty());
    h.stop().await;
}

/// The code that builds the agent is the most specific setting: it can defer a turn a folder
/// cannot (a batch host), and it wins over the folder on a firing.
#[tokio::test]
async fn the_code_that_builds_the_agent_wins_over_the_folder() {
    let (mock, jobs) = with_jobs();
    let urgency = submitted_urgency(
        builder(&mock)
            .urgency(Urgency::Deferred)
            .folder_urgency(Some(Urgency::Interactive))
            .build(),
        &jobs,
        firing(),
        Some(FIRING_CONVERSATION),
    )
    .await;
    assert_eq!(urgency, Urgency::Deferred);
}

/// The deployment's ceiling caps what a folder asks for: a ceiling of `interactive` makes a
/// firing stream, with a note that says the ceiling did it.
#[tokio::test]
async fn the_ceiling_caps_a_firing() {
    let (mock, jobs) = with_jobs();
    mock.push_text("done");
    let h = Harness::start(
        builder(&mock)
            .folder_urgency(Some(Urgency::Bulk))
            .urgency_policy(UrgencyPolicy {
                ceiling: Urgency::Interactive,
                ..UrgencyPolicy::default()
            })
            .build(),
    );
    let run =
        h.rt.start("llm", firing(), Some(FIRING_CONVERSATION))
            .await
            .unwrap();
    assert_eq!(h.finished(run).await.status, RunStatus::Done);
    assert_eq!(mock.requests()[0].urgency, Urgency::Interactive);
    assert!(jobs.submits().is_empty());
    let notes = h.notes(run);
    assert_eq!(notes.len(), 1);
    let note = notes[0].expect("the ceiling lowered the call: a note");
    assert_eq!(
        (note.asked, note.served, note.cause),
        (Urgency::Bulk, Urgency::Interactive, Downgrade::Ceiling)
    );
    h.stop().await;
}

/// A ceiling of `deferred` lowers a folder's `bulk` to a deferred job.
#[tokio::test]
async fn a_ceiling_of_deferred_lowers_bulk_to_deferred() {
    let (mock, jobs) = with_jobs();
    let urgency = submitted_urgency(
        builder(&mock)
            .folder_urgency(Some(Urgency::Bulk))
            .urgency_policy(UrgencyPolicy {
                ceiling: Urgency::Deferred,
                ..UrgencyPolicy::default()
            })
            .build(),
        &jobs,
        firing(),
        Some(FIRING_CONVERSATION),
    )
    .await;
    assert_eq!(urgency, Urgency::Deferred);
}

/// A client that serves the stream only (no background support, the deployment's default): a firing
/// asks for `Deferred`, is served as a person's turn would be, and the request is the one it always
/// was. The only differences are the usage note (and the log line `resolve` writes).
#[tokio::test]
async fn a_client_that_cannot_defer_runs_the_firing_interactive_with_a_note() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let h = Harness::start(builder(&mock).build());
    let run =
        h.rt.start("llm", firing(), Some(FIRING_CONVERSATION))
            .await
            .unwrap();
    assert_eq!(h.finished(run).await.status, RunStatus::Done);
    let requests = mock.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].urgency, Urgency::Interactive, "as before");
    let notes = h.notes(run);
    let note = notes[0].expect("it ran dearer than asked: a note");
    assert_eq!(
        (note.asked, note.served, note.cause),
        (
            Urgency::Deferred,
            Urgency::Interactive,
            Downgrade::NotServed
        )
    );
    h.stop().await;
}

/// The same firing with the fallback `fail` is refused with class `Unsupported`: the run fails and
/// nothing was sent.
#[tokio::test]
async fn a_client_that_cannot_defer_refuses_the_firing_under_fail() {
    let mock = Arc::new(MockModel::new());
    let h = Harness::start(
        builder(&mock)
            .urgency_policy(UrgencyPolicy {
                fallback: Fallback::Fail,
                ..UrgencyPolicy::default()
            })
            .build(),
    );
    let run =
        h.rt.start("llm", firing(), Some(FIRING_CONVERSATION))
            .await
            .unwrap();
    let view = h.finished(run).await;
    assert_eq!(view.status, RunStatus::Failed);
    assert!(view.error.as_deref().unwrap_or("").contains("unsupported"));
    assert!(mock.requests().is_empty());
    h.stop().await;
}

/// With `fail`, a person's turn is not affected: it asks nothing of the client but the stream.
#[tokio::test]
async fn the_fail_fallback_never_touches_a_chat_turn() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("hello");
    let h = Harness::start(
        builder(&mock)
            .folder_urgency(Some(Urgency::Bulk))
            .urgency_policy(UrgencyPolicy {
                fallback: Fallback::Fail,
                ..UrgencyPolicy::default()
            })
            .build(),
    );
    let run = h.rt.start("llm", user_message("hi"), None).await.unwrap();
    assert_eq!(h.finished(run).await.status, RunStatus::Done);
    assert_eq!(mock.requests()[0].urgency, Urgency::Interactive);
    h.stop().await;
}

/// An interactive call's usage event says nothing of urgency: its report is the one it always was.
#[tokio::test]
async fn an_interactive_calls_usage_event_has_no_urgency() {
    let (mock, _jobs) = with_jobs();
    mock.push_text("hello");
    let h = Harness::start(builder(&mock).build());
    let run = h.rt.start("llm", user_message("hi"), None).await.unwrap();
    assert_eq!(h.finished(run).await.status, RunStatus::Done);
    assert_eq!(h.call_urgencies(run), vec![None]);
    h.stop().await;
}

/// A deferred call served by a job says what it asked for and the mechanism, with no note: it
/// ran as asked. The usage is reported when the job's answer arrives, on a later transition.
#[tokio::test]
async fn a_deferred_call_served_by_a_job_reports_asked_and_mechanism() {
    let (mock, jobs) = with_jobs();
    let h = Harness::start(builder(&mock).build());
    let run =
        h.rt.start("llm", firing(), Some(FIRING_CONVERSATION))
            .await
            .unwrap();
    until("the submit", async || {
        (jobs.submits().len() == 1).then_some(())
    })
    .await;
    let id = until("the job", async || jobs.created().first().cloned()).await;
    jobs.finish_text(&id, "the answer");
    assert_eq!(h.finished(run).await.status, RunStatus::Done);
    let urgencies = h.call_urgencies(run);
    assert_eq!(urgencies.len(), 1);
    let urgency = urgencies[0].expect("a deferred call says its urgency");
    assert_eq!(urgency.asked, Urgency::Deferred);
    assert_eq!(urgency.mechanism.urgency(), Urgency::Deferred);
    assert_eq!(urgency.note, None, "it ran as asked");
    h.stop().await;
}

/// A call served more immediately than asked reports the note beside what it asked and how it
/// was served.
#[tokio::test]
async fn a_downgraded_call_reports_the_note() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let h = Harness::start(builder(&mock).build());
    let run =
        h.rt.start("llm", firing(), Some(FIRING_CONVERSATION))
            .await
            .unwrap();
    assert_eq!(h.finished(run).await.status, RunStatus::Done);
    let urgency = h.call_urgencies(run)[0].expect("a deferred call says its urgency");
    assert_eq!(urgency.asked, Urgency::Deferred);
    assert_eq!(urgency.mechanism, Mechanism::Stream);
    let note = urgency.note.expect("it ran dearer than asked");
    assert_eq!(
        (note.served, note.cause),
        (Urgency::Interactive, Downgrade::NotServed)
    );
    h.stop().await;
}

/// A client that serves a tier (ADR 0098 slice D7): the firing makes one ordinary call, no job, and
/// the request carries the `Deferred` the client's tier reads.
#[tokio::test]
async fn a_tier_is_one_ordinary_call_that_carries_the_urgency() {
    let mock = Arc::new(MockModel::new().serving_tier());
    mock.push_text("done");
    let h = Harness::start(builder(&mock).build());
    let run =
        h.rt.start("llm", firing(), Some(FIRING_CONVERSATION))
            .await
            .unwrap();
    h.finished(run).await;
    let requests = mock.requests();
    assert_eq!(requests.len(), 1, "no job, no second call");
    assert_eq!(requests[0].urgency, Urgency::Deferred);
    assert_eq!(h.notes(run), vec![None], "served as asked: no note");
    h.stop().await;
}

/// The note of a tier that had no capacity and made the call again (the client's own) reaches the
/// report, and keeps what the call first asked for.
#[tokio::test]
async fn a_tier_that_fell_back_reports_its_note() {
    let mock = Arc::new(MockModel::new().serving_tier());
    let mut answer = adam_model::ModelResponse::text("done");
    answer.usage.urgency = Some(UrgencyNote {
        asked: Urgency::Deferred,
        served: Urgency::Interactive,
        mechanism: adam_model::Mechanism::Stream,
        cause: Downgrade::NoCapacity,
    });
    mock.push_response(answer);
    let h = Harness::start(builder(&mock).build());
    let run =
        h.rt.start("llm", firing(), Some(FIRING_CONVERSATION))
            .await
            .unwrap();
    h.finished(run).await;
    let notes = h.notes(run);
    assert_eq!(notes.len(), 1);
    let note = notes[0].expect("the client's note");
    assert_eq!(note.cause, Downgrade::NoCapacity);
    assert_eq!(note.asked, Urgency::Deferred);
    assert_eq!(note.served, Urgency::Interactive);
    h.stop().await;
}
