//! The backend against a real `Runtime` over the in-memory store, with a tiny
//! scripted agent. Restart cases build a second runtime + backend over the same
//! store, which is what a replica or a restarted process looks like.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::Cell;
use std::sync::Arc;
use std::time::Duration;

use a2a::{Message, Part, Role, Task, TaskState};
use adam_a2a::{
    A2aServer, AgentCardConfig, AuthConfig, BackendError, Caller, TaskBackend, TaskEvent, TaskQuery,
};
use adam_a2a_runtime::RuntimeTaskBackend;
use adam_core::{DynStore, MemoryStore, RunId};
use adam_llm_agent::{Conversation, LlmAgent, LlmStarter};
use adam_model::{Message as ModelMessage, MockModel};
use adam_runtime::{
    Agent, AgentError, AgentStarter, Artifact as RunArtifact, BroadcastSink, Ctx, Inbound,
    RunEvent, Runtime, Transition,
};
use adam_store_testkit::fault::{FaultyStore, Method};
use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::{Value, json};
use tokio::sync::oneshot;

/// The file `[file]` shares.
const SVG: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' width='2' height='2'/>";

/// Behaviour is chosen by markers in the first message:
///
/// * (none): progress, artifact `report`, then done with `finished`;
/// * `[input]`: asks "which colour?", parks; the answer completes the run;
/// * `[hold]`: parks on a far timer (so it is `working` until cancelled);
/// * `[fail]`: fails with `boom`;
/// * `[file]`: like (none), and also shares the file `logo.svg`;
/// * `[reject]`: `init` refuses the start message, like an agent that cannot read it;
/// * `[slow]`: waits 1 s in its first step, before it does what the other markers say.
///
/// A task started as the continuation of another lists the texts of the tasks before it in
/// `state.earlier`.
struct Scripted(String);

/// The start-only half of [`Scripted`], for a front that never steps a run.
struct ScriptedStarter(String);

impl AgentStarter for ScriptedStarter {
    type State = Value;

    fn name(&self) -> &str {
        &self.0
    }

    fn init(&self, input: Inbound) -> Result<Value, AgentError> {
        scripted_init(input)
    }

    fn init_continuing(
        &self,
        input: Inbound,
        prior: &Value,
        _prior_run: RunId,
    ) -> Result<Value, AgentError> {
        scripted_continue(input, prior)
    }
}

fn scripted_init(input: Inbound) -> Result<Value, AgentError> {
    let text = input.payload["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if text.contains("[reject]") {
        return Err(AgentError::permanent(
            "unusable start message: it asks for something this agent cannot do",
        ));
    }
    Ok(json!({"text": text, "phase": 0}))
}

/// A task that continues another remembers what the tasks before it were asked, oldest first, in
/// `earlier`. A task that continues nothing has an empty (absent) `earlier`.
fn scripted_continue(input: Inbound, prior: &Value) -> Result<Value, AgentError> {
    let mut state = scripted_init(input)?;
    let mut earlier = prior["earlier"].as_array().cloned().unwrap_or_default();
    earlier.push(prior["text"].clone());
    state["earlier"] = Value::Array(earlier);
    Ok(state)
}

#[async_trait]
impl Agent for Scripted {
    type State = Value;

    fn name(&self) -> &str {
        &self.0
    }

    fn init(&self, input: Inbound) -> Result<Value, AgentError> {
        scripted_init(input)
    }

    fn init_continuing(
        &self,
        input: Inbound,
        prior: &Value,
        _prior_run: RunId,
    ) -> Result<Value, AgentError> {
        scripted_continue(input, prior)
    }

    async fn step(&self, ctx: &mut Ctx, mut state: Value) -> Result<Transition<Value>, AgentError> {
        let text = state["text"].as_str().unwrap_or_default().to_owned();
        let phase = state["phase"].as_u64().unwrap_or(0);
        if text.contains("[slow]") && phase == 0 {
            // Long enough that a client that registers a webhook with its message does so while the
            // task is still running, whatever the speed of the machine.
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        if text.contains("[fail]") {
            return Ok(Transition::Fail {
                state,
                error: "boom".into(),
            });
        }
        if text.contains("[hold]") {
            let wake_at = ctx.now() + jiff::SignedDuration::from_hours(1);
            return Ok(Transition::Park {
                state,
                wake_at: Some(wake_at),
            });
        }
        if text.contains("[input]") {
            if phase == 0 {
                ctx.emit(RunEvent::Progress {
                    message: "asking".into(),
                })
                .await;
                state["phase"] = json!(1);
                state["pending_question"] = json!({"question": "which colour?"});
                return Ok(Transition::Park {
                    state,
                    wake_at: None,
                });
            }
            let answers = ctx.take_inbox();
            let Some(answer) = answers.first() else {
                return Ok(Transition::Park {
                    state,
                    wake_at: None,
                });
            };
            let answer = answer.payload["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            state["pending_question"] = Value::Null;
            ctx.emit(RunEvent::Artifact {
                id: None,
                name: "answer".into(),
                mime_type: Some("text/plain".into()),
                data: json!(answer),
                file: None,
            })
            .await;
            return Ok(Transition::Done {
                state,
                output: json!({"text": format!("answered: {answer}")}),
            });
        }
        if text.contains("[turns]") {
            // Five turns: the first outlives the subscription's 2 s fallback and the watch's 1 s
            // interval, so a counting test sees both loops tick; the rest are short, so the run is
            // about four seconds and its commits are what the stream reads it for.
            let hold = if phase == 0 { 2000 } else { 500 };
            tokio::time::sleep(Duration::from_millis(hold)).await;
            if phase < 4 {
                state["phase"] = json!(phase + 1);
                return Ok(Transition::Continue(state));
            }
            return Ok(Transition::Done {
                state,
                output: json!({"text": "finished"}),
            });
        }
        if text.contains("[flip]") {
            // A, then B, then A again, all under one id.
            if let Some(v) = ["A", "B", "A"].get(usize::try_from(phase).unwrap_or(3)) {
                ctx.emit(RunEvent::Artifact {
                    id: Some("plan-x".into()),
                    name: "plan".into(),
                    mime_type: None,
                    data: json!({"v": v}),
                    file: None,
                })
                .await;
                state["phase"] = json!(phase + 1);
                return Ok(Transition::Continue(state));
            }
            return Ok(Transition::Done {
                state,
                output: json!({"text": "finished"}),
            });
        }
        if text.contains("[plan]") {
            // A thing that changes while the run works: three drawings, one id.
            if phase < 3 {
                ctx.emit(RunEvent::Artifact {
                    id: Some("plan-x".into()),
                    name: "plan".into(),
                    mime_type: None,
                    data: json!({"v": phase}),
                    file: None,
                })
                .await;
                state["phase"] = json!(phase + 1);
                return Ok(Transition::Continue(state));
            }
            return Ok(Transition::Done {
                state,
                output: json!({"text": "finished"}),
            });
        }
        if phase == 0 {
            ctx.emit(RunEvent::Progress {
                message: "working".into(),
            })
            .await;
            ctx.emit(RunEvent::Artifact {
                id: None,
                name: "report".into(),
                mime_type: Some("text/markdown".into()),
                data: json!("# done"),
                file: None,
            })
            .await;
            if text.contains("[file]") {
                ctx.emit(RunEvent::from(
                    RunArtifact::file("logo", "image/svg+xml", "logo.svg", SVG.to_vec()).unwrap(),
                ))
                .await;
            }
            if text.contains("[big]") {
                // A 4 MiB inline file: the v4 path serves it from the state, with no blob read.
                ctx.emit(RunEvent::from(
                    RunArtifact::file(
                        "big",
                        "application/octet-stream",
                        "big.bin",
                        vec![0x5a_u8; 4 * 1024 * 1024],
                    )
                    .unwrap(),
                ))
                .await;
            }
            state["phase"] = json!(1);
            return Ok(Transition::Continue(state));
        }
        Ok(Transition::Done {
            state,
            output: json!({"text": "finished"}),
        })
    }
}

struct Rig {
    store: DynStore,
    agent: String,
    runtime: Runtime,
    backend: RuntimeTaskBackend,
}

/// What every case but the database ones calls its agent. A case on a database shared with
/// others takes a name of its own (`over_as`), so that another case's worker never steps its runs.
const AGENT: &str = "scripted";

impl Rig {
    fn new() -> Self {
        Self::over(Arc::new(MemoryStore::new()))
    }

    /// A runtime + backend over `store` (a replica).
    fn over(store: DynStore) -> Self {
        Self::over_as(store, AGENT)
    }

    fn over_as(store: DynStore, agent: &str) -> Self {
        let events = BroadcastSink::default();
        let runtime = Runtime::builder(store.clone())
            .agent(Scripted(agent.to_owned()))
            .event_sink(events.clone())
            .poll_interval(Duration::from_millis(10))
            .build();
        let backend = RuntimeTaskBackend::new(runtime.clone(), events, agent)
            .with_poll_interval(Duration::from_millis(10));
        Self {
            store,
            agent: agent.to_owned(),
            runtime,
            backend,
        }
    }

    /// A rig whose three intervals are explicit: the worker's idle poll, a step's cancel watch and
    /// a subscription's re-read. `over` uses 10 ms for all of them, which measures a test rather
    /// than what a deployment pays.
    fn over_with_polls(
        store: DynStore,
        poll: Duration,
        cancel_poll: Duration,
        view_poll: Duration,
    ) -> Self {
        let events = BroadcastSink::default();
        let runtime = Runtime::builder(store.clone())
            .agent(Scripted(AGENT.to_owned()))
            .event_sink(events.clone())
            .poll_interval(poll)
            .cancel_poll_interval(cancel_poll)
            .build();
        let backend =
            RuntimeTaskBackend::new(runtime.clone(), events, AGENT).with_poll_interval(view_poll);
        Self {
            store,
            agent: AGENT.to_owned(),
            runtime,
            backend,
        }
    }

    /// A front that only accepts tasks: its runtime registers the start-only
    /// half of the agent, so it can start runs but never steps them.
    fn front_only(store: DynStore) -> Self {
        Self::front_only_as(store, AGENT)
    }

    fn front_only_as(store: DynStore, agent: &str) -> Self {
        let events = BroadcastSink::default();
        let runtime = Runtime::builder(store.clone())
            .starter(ScriptedStarter(agent.to_owned()))
            .event_sink(events.clone())
            .poll_interval(Duration::from_millis(10))
            .build();
        let backend = RuntimeTaskBackend::new(runtime.clone(), events, agent)
            .with_poll_interval(Duration::from_millis(10));
        Self {
            store,
            agent: agent.to_owned(),
            runtime,
            backend,
        }
    }

    /// A replica whose backend hears nothing live: it has to rely on the store.
    fn deaf_replica(&self) -> Self {
        let runtime = Runtime::builder(self.store.clone())
            .agent(Scripted(self.agent.clone()))
            .poll_interval(Duration::from_millis(10))
            .build();
        let backend = RuntimeTaskBackend::new(
            runtime.clone(),
            BroadcastSink::default(),
            self.agent.clone(),
        )
        .with_poll_interval(Duration::from_millis(10));
        Self {
            store: self.store.clone(),
            agent: self.agent.clone(),
            runtime,
            backend,
        }
    }

    fn worker(&self) -> Worker {
        spawn_worker(self.runtime.clone())
    }
}

fn spawn_worker(rt: Runtime) -> Worker {
    let (stop, rx) = oneshot::channel::<()>();
    let handle = tokio::spawn(async move {
        let _ = rt
            .run_worker(async {
                let _ = rx.await;
            })
            .await;
    });
    Worker { stop, handle }
}

struct Worker {
    stop: oneshot::Sender<()>,
    handle: tokio::task::JoinHandle<()>,
}

impl Worker {
    async fn stop(self) {
        let _ = self.stop.send(());
        tokio::time::timeout(Duration::from_secs(10), self.handle)
            .await
            .expect("worker stops")
            .expect("worker task");
    }
}

fn alice() -> Caller {
    Caller::new("token-0")
}

fn bob() -> Caller {
    Caller::new("token-1")
}

fn user(text: &str) -> Message {
    Message::new(Role::User, vec![Part::text(text)])
}

type Events = BoxStream<'static, Result<TaskEvent, BackendError>>;

async fn next(events: &mut Events) -> TaskEvent {
    tokio::time::timeout(Duration::from_secs(10), events.next())
        .await
        .expect("timed out waiting for an event")
        .expect("stream ended early")
        .expect("stream item was an error")
}

/// Everything until the stream ends.
async fn rest(events: &mut Events) -> Vec<TaskEvent> {
    let mut out = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(10), events.next()).await {
            Ok(Some(item)) => out.push(item.expect("stream item was an error")),
            Ok(None) => return out,
            Err(_) => panic!("timed out draining the stream; got {out:?}"),
        }
    }
}

fn label(e: &TaskEvent) -> String {
    match e {
        TaskEvent::Snapshot(t) => format!("task:{:?}", t.status.state),
        TaskEvent::Status(u) => format!("status:{:?}", u.status.state),
        TaskEvent::Artifact(u) => {
            format!("artifact:{}", u.artifact.name.clone().unwrap_or_default())
        }
    }
}

fn status_text(e: &TaskEvent) -> Option<String> {
    match e {
        TaskEvent::Status(u) => u.status.message.as_ref()?.text().map(str::to_owned),
        TaskEvent::Snapshot(t) => t.status.message.as_ref()?.text().map(str::to_owned),
        TaskEvent::Artifact(_) => None,
    }
}

async fn wait_state(rig: &Rig, caller: &Caller, id: &str, state: TaskState) -> Task {
    wait_task(&rig.backend, caller, id, state).await
}

async fn wait_task(
    backend: &RuntimeTaskBackend,
    caller: &Caller,
    id: &str,
    state: TaskState,
) -> Task {
    for _ in 0..1000 {
        let task = backend
            .get(caller, id)
            .await
            .expect("get")
            .expect("task exists");
        if task.status.state == state {
            return task;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("task {id} never reached {state:?}");
}

#[tokio::test]
async fn a_new_task_is_a_run_and_streams_snapshot_progress_artifact_completed() {
    let rig = Rig::new();
    let task = rig
        .backend
        .submit(alice(), user("do it"), None, Some("ctx-1".into()))
        .await
        .expect("submit");
    assert_eq!(task.status.state, TaskState::Submitted);
    assert_eq!(task.context_id, "ctx-1");
    // task id = run id
    let run = adam_core::RunId(task.id.parse().expect("task id is a run id"));
    let view = rig.runtime.view(run).await.unwrap().expect("run exists");
    assert_eq!(view.agent, "scripted");
    assert_eq!(task.history.as_ref().map(Vec::len), Some(1));

    let mut events = rig.backend.subscribe(&alice(), &task.id);
    // The snapshot arrives first, and only after the subscription attached, so
    // starting the worker now cannot race the live progress event.
    let first = next(&mut events).await;
    assert_eq!(label(&first), "task:Submitted");
    let worker = rig.worker();
    let events = rest(&mut events).await;
    worker.stop().await;

    let labels: Vec<String> = events.iter().map(label).collect();
    let pos = |wanted: &str| {
        labels
            .iter()
            .position(|l| l == wanted)
            .unwrap_or_else(|| panic!("{wanted} missing from {labels:?}"))
    };
    assert!(
        pos("artifact:report") < pos("status:Completed"),
        "{labels:?}"
    );
    assert_eq!(labels.last().map(String::as_str), Some("status:Completed"));
    assert_eq!(
        labels.iter().filter(|l| l.starts_with("artifact:")).count(),
        1,
        "the live and the durable copy of an artifact are one event: {labels:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| status_text(e).as_deref() == Some("working")),
        "live progress is streamed as a working status: {labels:?}"
    );
    assert_eq!(
        status_text(events.last().unwrap()).as_deref(),
        Some("finished")
    );

    let done = rig.backend.get(&alice(), &task.id).await.unwrap().unwrap();
    assert_eq!(done.status.state, TaskState::Completed);
    // The status message is the same message wherever it is read: in the
    // stream, and in any number of snapshots.
    let streamed = match events.last().unwrap() {
        TaskEvent::Status(u) => u.status.message.clone().expect("completed message"),
        other => panic!("not a status: {other:?}"),
    };
    let polled = done.status.message.clone().expect("completed message");
    assert_eq!(streamed.message_id, polled.message_id);
    let again = rig.backend.get(&alice(), &task.id).await.unwrap().unwrap();
    assert_eq!(
        again.status.message.map(|m| m.message_id),
        Some(polled.message_id)
    );
    let artifacts = done.artifacts.expect("artifacts on the task");
    assert_eq!(artifacts[0].name.as_deref(), Some("report"));
    assert_eq!(artifacts[0].parts[0].as_text(), Some("# done"));
}

/// A subscriber reads the run once per commit (a `Status` event makes it poll at once) and on its
/// fallback interval, not on the worker's: a five-turn run of a few seconds costs a handful of
/// record reads where the 250 ms fallback of both loops cost tens.
///
/// What the counters see is what crosses the `FaultyStore` seam: the stream's `view` calls
/// (`LoadHead`) and the watch's `run_header` calls (`RunHeader`). The reads a store's own default
/// `run_header` makes inside itself are below the wrapper and are not counted here.
#[tokio::test]
async fn a_stream_reads_the_run_once_per_commit_not_once_per_poll() {
    let faulty = Arc::new(FaultyStore::new(Arc::new(MemoryStore::new())));
    let rig = Rig::over_with_polls(
        faulty.clone(),
        Duration::from_millis(10),
        Duration::from_secs(1),
        Duration::from_secs(2),
    );
    let task = rig
        .backend
        .submit(alice(), user("[turns]"), None, Some("ctx-turns".into()))
        .await
        .expect("submit");
    let mut events = rig.backend.subscribe(&alice(), &task.id);
    let _snapshot = next(&mut events).await;
    let before_loads = faulty.calls(Method::LoadHead);
    let before_headers = faulty.calls(Method::RunHeader);
    let worker = rig.worker();
    let events = rest(&mut events).await;
    worker.stop().await;

    assert_eq!(label(events.last().unwrap()), "status:Completed");
    let loads = faulty.calls(Method::LoadHead) - before_loads;
    let headers = faulty.calls(Method::RunHeader) - before_headers;
    // Five steps commit five times: one poll each, plus the first tick of the interval (which
    // `tokio::time::interval` fires at once) and the tick at 2 s. The 250 ms fallback would be
    // ~10 polls of the stream alone.
    assert!(loads <= 12, "the stream read the record {loads} times");
    // The first step outlives the 1 s cancel interval by a second (and the 2 s fallback), so the
    // watch reads it at least once; the rest do not. The 250 ms interval it used to share read the
    // whole record instead, once per tick while the step ran.
    assert!(
        (1..=3).contains(&headers),
        "the cancel watch read {headers} headers"
    );
}

/// `ListTasks` builds a task from the record the listing already returned: one count, one list and
/// one lease read per runnable run at version 1 (the only row whose state can still turn from
/// `submitted` to `working`), and no record read per task. A 50-task page was 1 count + 1 list +
/// 50 views (two calls each) = 102 store calls; it is 52 now. The tasks are exactly what `GetTask`
/// answers for the same runs.
#[tokio::test]
async fn a_listed_task_is_built_from_the_record_the_listing_has() {
    let faulty = Arc::new(FaultyStore::new(Arc::new(MemoryStore::new())));
    let store: DynStore = faulty.clone();
    let rig = Rig::front_only(store);
    let caller = alice();
    for n in 0..50 {
        rig.backend
            .submit(
                caller.clone(),
                user(&format!("task {n}")),
                None,
                Some(format!("ctx-{n}")),
            )
            .await
            .expect("submit");
    }
    let before = (
        faulty.calls(Method::CountRuns),
        faulty.calls(Method::ListRuns),
        faulty.calls(Method::LeaseUntil),
        faulty.calls(Method::LoadRun),
    );
    let mut query = TaskQuery::new();
    query.page_size = 50;
    let page = rig.backend.list(&caller, &query).await.expect("list");
    assert_eq!(page.tasks.len(), 50);
    assert_eq!(
        (
            faulty.calls(Method::CountRuns) - before.0,
            faulty.calls(Method::ListRuns) - before.1,
            faulty.calls(Method::LeaseUntil) - before.2,
            faulty.calls(Method::LoadRun) - before.3,
        ),
        (1, 1, 50, 0),
        "one count, one page, one lease per submitted task, and no record read"
    );
    for task in &page.tasks {
        let got = rig
            .backend
            .get(&caller, &task.id)
            .await
            .expect("get")
            .expect("task");
        assert_eq!(
            serde_json::to_value(&got).expect("json"),
            serde_json::to_value(task).expect("json"),
            "the listed task is the task GetTask answers"
        );
    }
}

/// A file the agent shares reaches an A2A client as a standard artifact: one `raw` part with its
/// media type and filename, once in the stream (the live event and the durable copy are one) and
/// in the task a client reads afterwards.
#[tokio::test]
async fn a_shared_file_is_a_raw_part_in_the_stream_and_in_the_task() {
    use a2a::PartContent;

    let rig = Rig::new();
    let task = rig
        .backend
        .submit(alice(), user("[file] draw it"), None, None)
        .await
        .expect("submit");
    let mut events = rig.backend.subscribe(&alice(), &task.id);
    let _snapshot = next(&mut events).await;
    let worker = rig.worker();
    let events = rest(&mut events).await;
    worker.stop().await;

    let streamed: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            TaskEvent::Artifact(u) if u.artifact.name.as_deref() == Some("logo") => {
                Some(u.artifact.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(streamed.len(), 1, "one event for the file: {events:?}");
    let part = &streamed[0].parts[0];
    assert_eq!(part.content, PartContent::Raw(SVG.to_vec()));
    assert_eq!(part.media_type.as_deref(), Some("image/svg+xml"));
    assert_eq!(part.filename.as_deref(), Some("logo.svg"));

    let done = rig.backend.get(&alice(), &task.id).await.unwrap().unwrap();
    let artifacts = done.artifacts.expect("artifacts on the task");
    let kept = artifacts
        .iter()
        .find(|a| a.name.as_deref() == Some("logo"))
        .expect("the file is on the task");
    assert_eq!(kept, &streamed[0], "the same artifact, id included");
}

/// An artifact of a v5 run is served from its blob, once: ten polls of the finished task read the
/// head ten times, no state and no body, and fetch the file once (the runtime's cache answers the
/// rest).
#[tokio::test]
async fn a_blob_backed_artifact_is_fetched_once_across_ten_polls() {
    use a2a::PartContent;
    use adam_llm_agent::{Tool, ToolCtx, ToolError, ToolOutput};
    use adam_model::{ToolCall, ToolSpec};
    use adam_store_testkit::counting::CountingStore;

    struct Chart;

    #[async_trait]
    impl Tool for Chart {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "chart".into(),
                description: "draws the chart".into(),
                parameters: json!({"type": "object"}),
            }
        }

        async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
            let file = RunArtifact::file("logo", "image/svg+xml", "logo.svg", SVG.to_vec())
                .expect("a file");
            Ok(ToolOutput::text("drew it").with_artifact(file))
        }
    }

    let inner: DynStore = Arc::new(MemoryStore::new());
    let counting = Arc::new(CountingStore::new(inner.clone()));
    let model = Arc::new(MockModel::new());
    model
        .push_tool_calls(vec![ToolCall {
            id: "c1".into(),
            name: "chart".into(),
            arguments: json!({}),
            ..Default::default()
        }])
        .push_text("done");
    let agent = LlmAgent::builder("llm", model, "test-model")
        .tool(Chart)
        .build();
    let runtime = Runtime::builder(counting.clone())
        .agent(agent)
        .event_sink(BroadcastSink::default())
        .poll_interval(Duration::from_millis(10))
        .build();
    let backend = RuntimeTaskBackend::new(runtime.clone(), BroadcastSink::default(), "llm")
        .with_poll_interval(Duration::from_millis(10));
    let task = backend
        .submit(alice(), user("draw it"), None, None)
        .await
        .expect("submit");
    let run = RunId(task.id.parse().unwrap());
    let worker = spawn_worker(runtime.clone());
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    // Wait on the view, not the task: a task read fetches the file, and the ten polls below must
    // include the first fetch.
    loop {
        let view = runtime.view(run).await.unwrap().unwrap();
        if view.status == adam_core::RunStatus::Done {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "timed out: {view:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    worker.stop().await;

    // The run is v5: its view is the head, with no message in it.
    let view = runtime.view(run).await.unwrap().unwrap();
    assert_eq!(
        view.state["messages"].as_array().map(Vec::len),
        Some(0),
        "a splitting agent's head keeps no message"
    );

    counting.reset();
    let mut first_id = None;
    for poll in 0..10 {
        let task = backend.get(&alice(), &task.id).await.unwrap().unwrap();
        let logo = task
            .artifacts
            .as_ref()
            .and_then(|artifacts| artifacts.iter().find(|a| a.name.as_deref() == Some("logo")))
            .unwrap_or_else(|| panic!("poll {poll} has the file: {task:?}"));
        assert_eq!(logo.parts[0].content, PartContent::Raw(SVG.to_vec()));
        assert_eq!(logo.parts[0].filename.as_deref(), Some("logo.svg"));
        match &first_id {
            Some(id) => assert_eq!(&logo.artifact_id, id, "one id across polls"),
            None => first_id = Some(logo.artifact_id.clone()),
        }
    }
    assert_eq!(
        counting.calls(Method::GetBlob),
        1,
        "ten polls fetched the file once"
    );
    assert_eq!(
        counting.calls(Method::LoadHead),
        10,
        "one head per poll, and no state"
    );
    assert_eq!(counting.calls(Method::LoadRun), 0);
    assert_eq!(counting.calls(Method::BodyList), 0, "a task reads no body");
}

/// A v4 run carries a file's bytes inline; `GetTask` serves them whole, with no blob read and no
/// body read. (The backend's own hook, a unit test, proves it never calls `artifact_bytes` for an
/// inline file.)
#[tokio::test]
async fn a_four_mib_inline_file_is_served_whole_without_a_blob_read() {
    use a2a::PartContent;
    use adam_store_testkit::counting::CountingStore;

    let counting = Arc::new(CountingStore::new(Arc::new(MemoryStore::new())));
    let rig = Rig::over(counting.clone());
    let task = rig
        .backend
        .submit(alice(), user("[big] draw it"), None, None)
        .await
        .expect("submit");
    let run = RunId(task.id.parse().unwrap());
    let worker = rig.worker();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let view = rig.runtime.view(run).await.unwrap().unwrap();
        if view.status == adam_core::RunStatus::Done {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "timed out: {view:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    worker.stop().await;

    counting.reset();
    let task = rig.backend.get(&alice(), &task.id).await.unwrap().unwrap();
    let big = task
        .artifacts
        .as_ref()
        .and_then(|artifacts| artifacts.iter().find(|a| a.name.as_deref() == Some("big")))
        .expect("the file is on the task");
    assert_eq!(
        big.parts[0].content,
        PartContent::Raw(vec![0x5a_u8; 4 * 1024 * 1024]),
        "the whole file, byte for byte"
    );
    assert_eq!(big.parts[0].filename.as_deref(), Some("big.bin"));
    assert_eq!(
        counting.calls(Method::GetBlob),
        0,
        "an inline file reads no blob"
    );
    assert_eq!(counting.calls(Method::BodyList), 0);
}

/// An artifact with an id of its own is one artifact however often it changes: the task lists it
/// once, holding the newest, and each change is sent under that id with no `append`, which in A2A
/// replaces the artifact with that id.
#[tokio::test]
async fn an_artifact_with_an_id_is_replaced_in_the_task_and_in_the_stream() {
    use a2a::PartContent;

    let rig = Rig::new();
    let task = rig
        .backend
        .submit(alice(), user("[plan] draw it three times"), None, None)
        .await
        .expect("submit");
    let mut events = rig.backend.subscribe(&alice(), &task.id);
    let _snapshot = next(&mut events).await;
    let worker = rig.worker();
    let events = rest(&mut events).await;
    worker.stop().await;

    let streamed: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            TaskEvent::Artifact(u) if u.artifact.name.as_deref() == Some("plan") => Some(u),
            _ => None,
        })
        .collect();
    assert!(!streamed.is_empty(), "{events:?}");
    for update in &streamed {
        assert_eq!(update.artifact.artifact_id, "plan-x");
        assert_eq!(update.append, None, "an update with no `append` replaces");
        assert_eq!(update.last_chunk, Some(true));
    }
    // Each drawing is said once, and the last is the newest.
    let drawings: Vec<_> = streamed
        .iter()
        .map(|u| u.artifact.parts[0].content.clone())
        .collect();
    let mut once = drawings.clone();
    once.dedup();
    assert_eq!(drawings, once, "no drawing twice: {drawings:?}");
    assert_eq!(
        drawings.last(),
        Some(&PartContent::Data(json!({"v": 2}))),
        "{drawings:?}"
    );

    let done = rig.backend.get(&alice(), &task.id).await.unwrap().unwrap();
    let plans: Vec<_> = done
        .artifacts
        .expect("artifacts on the task")
        .into_iter()
        .filter(|a| a.name.as_deref() == Some("plan"))
        .collect();
    assert_eq!(plans.len(), 1, "one artifact on the task: {plans:?}");
    assert_eq!(plans[0].artifact_id, "plan-x");
    assert_eq!(
        plans[0].parts[0].content,
        PartContent::Data(json!({"v": 2}))
    );
}

/// A, then B, then A again under one id: the third is a change from what the client holds (B), so
/// it is sent, and the client ends with what `GetTask` says. A client that subscribes afterwards
/// is told the newest content once, in the snapshot.
#[tokio::test]
async fn a_change_back_to_an_earlier_content_under_one_id_is_sent() {
    use a2a::PartContent;

    let rig = Rig::new();
    let task = rig
        .backend
        .submit(alice(), user("[flip] A, B, A"), None, None)
        .await
        .expect("submit");
    let mut events = rig.backend.subscribe(&alice(), &task.id);
    let _snapshot = next(&mut events).await;
    let worker = rig.worker();
    let events = rest(&mut events).await;
    let contents: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            TaskEvent::Artifact(u) if u.artifact.name.as_deref() == Some("plan") => {
                Some(u.artifact.parts[0].content.clone())
            }
            _ => None,
        })
        .collect();
    let said = |v: &str| PartContent::Data(json!({ "v": v }));
    assert_eq!(contents, [said("A"), said("B"), said("A")], "{events:?}");

    let done = rig.backend.get(&alice(), &task.id).await.unwrap().unwrap();
    let plans: Vec<_> = done
        .artifacts
        .clone()
        .unwrap()
        .into_iter()
        .filter(|a| a.name.as_deref() == Some("plan"))
        .collect();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].parts[0].content, said("A"));
    // Subscribing now: the snapshot, with the newest content once, and no artifact event after it.
    let mut late = rig.backend.subscribe(&alice(), &task.id);
    let TaskEvent::Snapshot(snapshot) = next(&mut late).await else {
        panic!("the first event is the snapshot");
    };
    let in_snapshot: Vec<_> = snapshot
        .artifacts
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.name.as_deref() == Some("plan"))
        .collect();
    assert_eq!(in_snapshot.len(), 1);
    assert_eq!(in_snapshot[0].parts[0].content, said("A"));
    let after = rest(&mut late).await;
    assert!(
        after.iter().all(|e| !matches!(e, TaskEvent::Artifact(_))),
        "{after:?}"
    );
    worker.stop().await;
}

#[tokio::test]
async fn subscribing_to_a_finished_task_yields_just_the_snapshot() {
    let rig = Rig::new();
    let worker = rig.worker();
    let task = rig
        .backend
        .submit(alice(), user("go"), None, None)
        .await
        .unwrap();
    wait_state(&rig, &alice(), &task.id, TaskState::Completed).await;
    worker.stop().await;

    let mut events = rig.backend.subscribe(&alice(), &task.id);
    let all = rest(&mut events).await;
    assert_eq!(
        all.iter().map(label).collect::<Vec<_>>(),
        ["task:Completed"]
    );
    let TaskEvent::Snapshot(task) = &all[0] else {
        panic!("not a snapshot")
    };
    assert_eq!(task.artifacts.as_ref().map(Vec::len), Some(1));
}

#[tokio::test]
async fn input_required_carries_the_question_and_a_follow_up_resumes_in_working() {
    let rig = Rig::new();
    let worker = rig.worker();
    let task = rig
        .backend
        .submit(alice(), user("[input] paint it"), None, None)
        .await
        .unwrap();

    let waiting = wait_state(&rig, &alice(), &task.id, TaskState::InputRequired).await;
    assert_eq!(
        waiting.status.message.as_ref().and_then(|m| m.text()),
        Some("which colour?")
    );

    // A subscription to a waiting task is the snapshot and nothing else.
    let mut events = rig.backend.subscribe(&alice(), &task.id);
    let all = rest(&mut events).await;
    assert_eq!(
        all.iter().map(label).collect::<Vec<_>>(),
        ["task:InputRequired"]
    );
    assert_eq!(status_text(&all[0]).as_deref(), Some("which colour?"));

    // The follow-up returns the task already working, and a new subscription
    // does not see the stale interrupted state.
    let resumed = rig
        .backend
        .submit(alice(), user("blue"), Some(task.id.clone()), None)
        .await
        .unwrap();
    assert_eq!(resumed.status.state, TaskState::Working);
    assert_eq!(resumed.id, task.id);
    let mut events = rig.backend.subscribe(&alice(), &task.id);
    let labels: Vec<String> = {
        let mut all = vec![next(&mut events).await];
        all.extend(rest(&mut events).await);
        all.iter().map(label).collect()
    };
    worker.stop().await;
    assert_ne!(labels[0], "task:InputRequired", "{labels:?}");
    assert_eq!(labels.last().map(String::as_str), Some("status:Completed"));

    let done = rig.backend.get(&alice(), &task.id).await.unwrap().unwrap();
    assert_eq!(
        done.status.message.as_ref().and_then(|m| m.text()),
        Some("answered: blue")
    );
    assert_eq!(done.artifacts.unwrap()[0].parts[0].as_text(), Some("blue"));
}

#[tokio::test]
async fn subscriptions_are_rebuilt_from_the_store_after_a_restart() {
    restart_scenario(Arc::new(MemoryStore::new())).await;
}

/// The same restart over a real PostgreSQL (skipped unless
/// `ADAM_TEST_POSTGRES_URL` is set): what a second replica sees is what the
/// database holds.
#[tokio::test]
async fn subscriptions_are_rebuilt_from_postgres_after_a_restart() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let store = adam_store_postgres::PgStore::connect(&url)
        .await
        .expect("connect to postgres");
    adam_core::Store::migrate(&store).await.expect("migrate");
    restart_scenario(Arc::new(store)).await;
}

async fn restart_scenario(store: DynStore) {
    // Unique per run: a shared database keeps earlier runs' rows.
    let unique = uuid_like();
    let context = format!("ctx-restart-{unique}");
    let alice = Caller::new(format!("token-{unique}"));
    let rig = Rig::over(store);
    let worker = rig.worker();
    let task = rig
        .backend
        .submit(alice.clone(), user("[input]"), None, Some(context.clone()))
        .await
        .unwrap();
    wait_state(&rig, &alice, &task.id, TaskState::InputRequired).await;
    worker.stop().await;
    drop(rig.backend.clone());

    // "Restart": a brand-new runtime and backend over the same store, whose
    // backend hears no live events at all.
    let restarted = rig.deaf_replica();
    let seen = restarted
        .backend
        .get(&alice, &task.id)
        .await
        .unwrap()
        .expect("the task survives the restart");
    assert_eq!(seen.status.state, TaskState::InputRequired);
    assert_eq!(seen.context_id, context);
    assert_eq!(
        seen.status.message.as_ref().and_then(|m| m.text()),
        Some("which colour?")
    );

    let resumed = restarted
        .backend
        .submit(alice.clone(), user("green"), Some(task.id.clone()), None)
        .await
        .unwrap();
    assert_eq!(resumed.status.state, TaskState::Working);

    let mut events = restarted.backend.subscribe(&alice, &task.id);
    let first = next(&mut events).await;
    assert_eq!(label(&first), "task:Working");
    let worker = restarted.worker();
    let events = rest(&mut events).await;
    worker.stop().await;

    let labels: Vec<String> = events.iter().map(label).collect();
    assert_eq!(
        labels,
        ["artifact:answer", "status:Completed"],
        "polling alone delivers the artifact and the terminal state"
    );
}

fn uuid_like() -> String {
    adam_core::RunId::new().to_string()
}

#[tokio::test]
async fn a_subscription_started_mid_flight_ends_at_completion_from_polling_alone() {
    let rig = Rig::new();
    let task = rig
        .backend
        .submit(alice(), user("go"), None, None)
        .await
        .unwrap();
    let replica = rig.deaf_replica();
    let mut events = replica.backend.subscribe(&alice(), &task.id);
    let first = next(&mut events).await;
    assert_eq!(label(&first), "task:Submitted");
    let worker = replica.worker();
    let labels: Vec<String> = rest(&mut events).await.iter().map(label).collect();
    worker.stop().await;
    assert_eq!(
        labels.last().map(String::as_str),
        Some("status:Completed"),
        "{labels:?}"
    );
    assert!(labels.contains(&"artifact:report".to_owned()), "{labels:?}");
}

#[tokio::test]
async fn tasks_belong_to_their_caller() {
    let rig = Rig::new();
    let worker = rig.worker();
    let task = rig
        .backend
        .submit(alice(), user("[input]"), None, Some("shared".into()))
        .await
        .unwrap();
    wait_state(&rig, &alice(), &task.id, TaskState::InputRequired).await;

    assert!(rig.backend.get(&bob(), &task.id).await.unwrap().is_none());
    assert!(matches!(
        rig.backend.cancel(&bob(), &task.id).await,
        Err(BackendError::TaskNotFound(_))
    ));
    assert!(matches!(
        rig.backend
            .submit(bob(), user("hijack"), Some(task.id.clone()), None)
            .await,
        Err(BackendError::TaskNotFound(_))
    ));
    let mut events = rig.backend.subscribe(&bob(), &task.id);
    assert!(matches!(
        events.next().await,
        Some(Err(BackendError::TaskNotFound(_)))
    ));
    assert!(events.next().await.is_none());

    // The same context id under another caller is another conversation.
    let other = rig
        .backend
        .submit(bob(), user("go"), None, Some("shared".into()))
        .await
        .unwrap();
    assert_ne!(other.id, task.id);

    // Unknown and malformed ids are just "not found".
    assert!(
        rig.backend
            .get(&alice(), "no-such-task")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        rig.backend
            .get(&alice(), &adam_core::RunId::new().to_string())
            .await
            .unwrap()
            .is_none()
    );
    worker.stop().await;
}

#[tokio::test]
async fn follow_ups_are_only_for_tasks_waiting_for_input() {
    let rig = Rig::new();
    let worker = rig.worker();
    let running = rig
        .backend
        .submit(alice(), user("[hold]"), None, None)
        .await
        .unwrap();
    wait_state(&rig, &alice(), &running.id, TaskState::Working).await;
    let err = rig
        .backend
        .submit(alice(), user("more"), Some(running.id.clone()), None)
        .await
        .unwrap_err();
    assert!(matches!(err, BackendError::InvalidParams(_)), "{err:?}");

    let done = rig
        .backend
        .submit(alice(), user("go"), None, None)
        .await
        .unwrap();
    wait_state(&rig, &alice(), &done.id, TaskState::Completed).await;
    let err = rig
        .backend
        .submit(alice(), user("more"), Some(done.id.clone()), None)
        .await
        .unwrap_err();
    // A2A's error for a message to a task that has finished.
    assert!(
        matches!(err, BackendError::UnsupportedOperation(_)),
        "{err:?}"
    );

    let waiting = rig
        .backend
        .submit(alice(), user("[input]"), None, None)
        .await
        .unwrap();
    wait_state(&rig, &alice(), &waiting.id, TaskState::InputRequired).await;
    let err = rig
        .backend
        .submit(
            alice(),
            user("x"),
            Some(waiting.id.clone()),
            Some("other-context".into()),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, BackendError::InvalidParams(_)), "{err:?}");

    let err = rig
        .backend
        .submit(
            alice(),
            Message::new(Role::User, vec![Part::text("  ")]),
            None,
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, BackendError::InvalidParams(_)), "{err:?}");
    worker.stop().await;
}

#[tokio::test]
async fn a_message_in_a_context_with_an_open_task_goes_to_that_task() {
    let rig = Rig::new();
    let worker = rig.worker();
    let task = rig
        .backend
        .submit(alice(), user("[input]"), None, Some("c1".into()))
        .await
        .unwrap();
    wait_state(&rig, &alice(), &task.id, TaskState::InputRequired).await;

    let again = rig
        .backend
        .submit(alice(), user("red"), None, Some("c1".into()))
        .await
        .unwrap();
    assert_eq!(again.id, task.id, "one open run per conversation");
    let done = wait_state(&rig, &alice(), &task.id, TaskState::Completed).await;
    assert_eq!(
        done.status.message.as_ref().and_then(|m| m.text()),
        Some("answered: red")
    );

    // Once finished, the context starts a new task.
    let next_task = rig
        .backend
        .submit(alice(), user("go"), None, Some("c1".into()))
        .await
        .unwrap();
    assert_ne!(next_task.id, task.id);
    assert_eq!(next_task.context_id, "c1");
    worker.stop().await;
}

#[tokio::test]
async fn cancel_maps_to_the_runtime_cancel_and_is_idempotent() {
    let rig = Rig::new();
    let worker = rig.worker();
    let task = rig
        .backend
        .submit(alice(), user("[hold]"), None, None)
        .await
        .unwrap();
    wait_state(&rig, &alice(), &task.id, TaskState::Working).await;

    let mut events = rig.backend.subscribe(&alice(), &task.id);
    assert_eq!(label(&next(&mut events).await), "task:Working");

    let canceled = rig.backend.cancel(&alice(), &task.id).await.unwrap();
    assert_eq!(canceled.status.state, TaskState::Canceled);
    let labels: Vec<String> = rest(&mut events).await.iter().map(label).collect();
    assert_eq!(labels.last().map(String::as_str), Some("status:Canceled"));

    let again = rig.backend.cancel(&alice(), &task.id).await.unwrap();
    assert_eq!(again.status.state, TaskState::Canceled);
    let run = adam_core::RunId(task.id.parse().unwrap());
    let view = rig.runtime.view(run).await.unwrap().unwrap();
    assert!(view.error.unwrap().starts_with("cancelled: "));

    // Another terminal state cannot be canceled.
    let done = rig
        .backend
        .submit(alice(), user("go"), None, None)
        .await
        .unwrap();
    wait_state(&rig, &alice(), &done.id, TaskState::Completed).await;
    assert!(matches!(
        rig.backend.cancel(&alice(), &done.id).await,
        Err(BackendError::NotCancelable { .. })
    ));
    worker.stop().await;
}

#[tokio::test]
async fn a_failed_run_is_a_failed_task_with_the_error() {
    let rig = Rig::new();
    let worker = rig.worker();
    let task = rig
        .backend
        .submit(alice(), user("[fail]"), None, None)
        .await
        .unwrap();
    let failed = wait_state(&rig, &alice(), &task.id, TaskState::Failed).await;
    worker.stop().await;
    assert_eq!(
        failed.status.message.as_ref().and_then(|m| m.text()),
        Some("boom")
    );
    assert!(failed.artifacts.is_none());
}

// ------------------------------------------------------------------ over HTTP

#[tokio::test]
async fn round_trip_with_the_official_client_over_http() {
    use a2a::{SendMessageRequest, StreamResponse};
    use a2a_client::A2AClientFactory;
    use a2a_client::agent_card::AgentCardResolver;
    use a2a_client::auth::AuthInterceptor;
    use secrecy::SecretString;

    let rig = Rig::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let card = AgentCardConfig::new(
        "scripted",
        "Scripted test agent",
        format!("http://{addr}/").parse().unwrap(),
        "0.1.0",
    );
    let app = A2aServer::standard_router(
        card,
        Arc::new(rig.backend.clone()),
        AuthConfig::BearerTokens(vec![SecretString::from("t0")]),
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let worker = rig.worker();

    let base = format!("http://{addr}");
    let card = AgentCardResolver::new(None).resolve(&base).await.unwrap();
    let client = A2AClientFactory::builder()
        .with_interceptor(Arc::new(AuthInterceptor::bearer("t0")))
        .build()
        .create_from_card(&card)
        .await
        .unwrap();

    let request = SendMessageRequest {
        message: user("[input] over http"),
        configuration: None,
        metadata: None,
        tenant: None,
    };
    let mut stream = client.send_streaming_message(&request).await.unwrap();
    let mut states = Vec::new();
    let mut task_id = String::new();
    while let Some(item) = stream.next().await {
        match item.unwrap() {
            StreamResponse::Task(t) => {
                task_id = t.id.clone();
                states.push(format!("task:{:?}", t.status.state));
            }
            StreamResponse::StatusUpdate(u) => states.push(format!("status:{:?}", u.status.state)),
            other => states.push(format!("{other:?}")),
        }
    }
    assert!(!task_id.is_empty());
    assert_eq!(
        states.last().map(String::as_str),
        Some("status:InputRequired"),
        "the stream ends when the task waits for input: {states:?}"
    );

    // The follow-up over the wire resumes it; a blocking send returns the result.
    let mut follow = user("violet");
    follow.task_id = Some(task_id.clone());
    let response = client
        .send_message(&SendMessageRequest {
            message: follow,
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap();
    let a2a::SendMessageResponse::Task(done) = response else {
        panic!("expected a task")
    };
    assert_eq!(done.status.state, TaskState::Completed);
    assert_eq!(
        done.status.message.as_ref().and_then(|m| m.text()),
        Some("answered: violet")
    );
    worker.stop().await;
}

// -------------------------------------------------------------- error mapping

/// Regression for A3: an `init` rejection (`AgentError::Permanent`) reached the client as
/// `-32603 internal error` through the catch-all; it is the request that is wrong, so it is
/// invalid params, with the agent's own message.
#[tokio::test]
async fn an_init_rejection_is_invalid_params_not_internal() {
    let rig = Rig::new();
    let err = rig
        .backend
        .submit(alice(), user("[reject] please"), None, None)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, BackendError::InvalidParams(m) if m.contains("unusable start message")),
        "{err:?}"
    );
    assert_eq!(a2a::A2AError::from(err).code, -32602);
}

/// The same over the wire: the JSON-RPC error object carries `-32602` and the agent's message,
/// not `-32603 internal error`.
#[tokio::test]
async fn an_init_rejection_is_a_32602_over_http() {
    use a2a::SendMessageRequest;
    use a2a_client::A2AClientFactory;
    use a2a_client::agent_card::AgentCardResolver;
    use a2a_client::auth::AuthInterceptor;
    use secrecy::SecretString;

    let rig = Rig::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let card = AgentCardConfig::new(
        "scripted",
        "Scripted test agent",
        format!("http://{addr}/").parse().unwrap(),
        "0.1.0",
    );
    let app = A2aServer::standard_router(
        card,
        Arc::new(rig.backend.clone()),
        AuthConfig::BearerTokens(vec![SecretString::from("t0")]),
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base = format!("http://{addr}");
    let card = AgentCardResolver::new(None).resolve(&base).await.unwrap();
    let client = A2AClientFactory::builder()
        .with_interceptor(Arc::new(AuthInterceptor::bearer("t0")))
        .build()
        .create_from_card(&card)
        .await
        .unwrap();

    let err = client
        .send_message(&SendMessageRequest {
            message: user("[reject]"),
            configuration: None,
            metadata: None,
            tenant: None,
        })
        .await
        .unwrap_err();
    let text = format!("{err:?}");
    assert!(text.contains("-32602"), "{text}");
    assert!(text.contains("unusable start message"), "{text}");
    assert!(!text.contains("-32603"), "{text}");
}

#[tokio::test]
async fn a_starter_only_front_accepts_a_task_a_separate_worker_completes_it() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let front = Rig::front_only(store.clone());
    let task = front
        .backend
        .submit(alice(), user("do it"), None, Some("ctx-1".into()))
        .await
        .expect("submit");
    assert_eq!(task.status.state, TaskState::Submitted);

    // The front's own worker loop has nothing to step the run with.
    let idle = front.worker();
    tokio::time::sleep(Duration::from_millis(150)).await;
    let still = front
        .backend
        .get(&alice(), &task.id)
        .await
        .unwrap()
        .unwrap();
    idle.stop().await;
    assert_eq!(still.status.state, TaskState::Submitted);

    // A separate process with the full agent, over the same store, finishes it
    // and the front reads the result from the durable record.
    let back = Rig::over(store);
    let worker = back.worker();
    let done = wait_state(&front, &alice(), &task.id, TaskState::Completed).await;
    worker.stop().await;
    assert_eq!(done.id, task.id);
    assert!(
        front.backend.get(&bob(), &task.id).await.unwrap().is_none(),
        "the front still enforces ownership"
    );
}

/// Messages delivered to the task's run on top of its start input.
async fn pending(rig: &Rig, task: &Task) -> usize {
    let run = adam_core::RunId(task.id.parse().unwrap());
    rig.runtime.view(run).await.unwrap().unwrap().pending_inbox
}

fn user_with_id(text: &str, id: &str) -> Message {
    let mut m = user(text);
    m.message_id = id.into();
    m
}

#[tokio::test]
async fn repeating_a_message_returns_the_task_and_delivers_the_input_once() {
    let rig = Rig::new();
    let first = rig
        .backend
        .submit(alice(), user_with_id("go", "m-1"), None, Some("c1".into()))
        .await
        .unwrap();
    // The retry after a crash, while the task is still open (no worker runs).
    let retry = rig
        .backend
        .submit(alice(), user_with_id("go", "m-1"), None, Some("c1".into()))
        .await
        .unwrap();
    assert_eq!(retry.id, first.id);
    assert_eq!(retry.context_id, "c1");
    assert_eq!(
        adam_a2a_runtime::task_id_for("scripted", "token-0", Some("c1"), "m-1").to_string(),
        first.id
    );
    // The start message is the run's input; nothing was delivered on top.
    assert_eq!(pending(&rig, &first).await, 0);

    // ... and after the task finished the repeat still finds it, not a new one.
    let worker = rig.worker();
    wait_state(&rig, &alice(), &first.id, TaskState::Completed).await;
    let late = rig
        .backend
        .submit(alice(), user_with_id("go", "m-1"), None, Some("c1".into()))
        .await
        .unwrap();
    assert_eq!(late.id, first.id);
    assert_eq!(late.status.state, TaskState::Completed);
    worker.stop().await;
}

/// A repeated submission reads the run it already created once: the view that settles the repeat
/// (ownership and context) is the task's, not a second read.
#[tokio::test]
async fn a_repeated_submission_reads_the_run_once() {
    use adam_store_testkit::fault::{FaultyStore, Method};

    let counting = Arc::new(FaultyStore::new(Arc::new(MemoryStore::new())));
    let rig = Rig::over(counting.clone());
    let first = rig
        .backend
        .submit(alice(), user_with_id("go", "m-1"), None, Some("c1".into()))
        .await
        .unwrap();
    let before = (
        counting.calls(Method::LeaseUntil),
        counting.calls(Method::LoadHead),
    );
    let retry = rig
        .backend
        .submit(alice(), user_with_id("go", "m-1"), None, Some("c1".into()))
        .await
        .unwrap();
    assert_eq!(retry, first, "the repeated request answers the same task");
    assert_eq!(
        (
            counting.calls(Method::LeaseUntil) - before.0,
            counting.calls(Method::LoadHead) - before.1,
        ),
        (1, 1),
        "one view for the repeat, not two"
    );
}

#[tokio::test]
async fn a_get_reads_the_run_once() {
    use adam_store_testkit::fault::{FaultyStore, Method};

    let counting = Arc::new(FaultyStore::new(Arc::new(MemoryStore::new())));
    let rig = Rig::over(counting.clone());
    let task = rig
        .backend
        .submit(alice(), user_with_id("go", "m-1"), None, Some("c1".into()))
        .await
        .unwrap();
    let before = (
        counting.calls(Method::LeaseUntil),
        counting.calls(Method::LoadHead),
    );
    let read = rig.backend.get(&alice(), &task.id).await.unwrap().unwrap();
    // The submission carries the message it started with; a read does not (the handler adds it).
    let mut expected = task.clone();
    expected.history = None;
    assert_eq!(read, expected);
    assert_eq!(
        (
            counting.calls(Method::LeaseUntil) - before.0,
            counting.calls(Method::LoadHead) - before.1,
        ),
        (1, 1),
        "one view for the task"
    );
}

#[tokio::test]
async fn a_repeat_without_a_context_id_finds_the_context_the_first_attempt_made() {
    let rig = Rig::new();
    let first = rig
        .backend
        .submit(alice(), user_with_id("go", "m-1"), None, None)
        .await
        .unwrap();
    let retry = rig
        .backend
        .submit(alice(), user_with_id("go", "m-1"), None, None)
        .await
        .unwrap();
    assert_eq!(retry.id, first.id);
    assert_eq!(retry.context_id, first.context_id);
    assert_eq!(pending(&rig, &first).await, 0);
}

#[tokio::test]
async fn different_messages_contexts_and_callers_are_different_tasks() {
    let rig = Rig::new();
    let submit = |who: Caller, id: &'static str, ctx: Option<&'static str>| {
        let backend = rig.backend.clone();
        async move {
            backend
                .submit(who, user_with_id("go", id), None, ctx.map(str::to_owned))
                .await
                .unwrap()
                .id
        }
    };
    let base = submit(alice(), "m-1", Some("c1")).await;
    assert_ne!(base, submit(alice(), "m-2", None).await, "other message");
    assert_ne!(
        base,
        submit(alice(), "m-1", Some("c2")).await,
        "other context"
    );
    assert_ne!(base, submit(bob(), "m-1", Some("c1")).await, "other caller");
    assert_eq!(base, submit(alice(), "m-1", Some("c1")).await);
}

#[tokio::test]
async fn a_new_message_in_an_open_context_is_still_delivered_to_its_task() {
    let rig = Rig::new();
    let first = rig
        .backend
        .submit(alice(), user_with_id("go", "m-1"), None, Some("c1".into()))
        .await
        .unwrap();
    let second = rig
        .backend
        .submit(
            alice(),
            user_with_id("more", "m-2"),
            None,
            Some("c1".into()),
        )
        .await
        .unwrap();
    assert_eq!(second.id, first.id);
    assert_eq!(pending(&rig, &first).await, 1);
}

// ---------------------------------------------------------------------------
// A new task continues the task it references
// ---------------------------------------------------------------------------

/// A message that references the tasks it builds on.
fn user_refs(text: &str, references: &[&str]) -> Message {
    let mut m = user(text);
    m.reference_task_ids = Some(references.iter().map(|r| (*r).to_owned()).collect());
    m
}

/// The texts of the tasks that the run behind `task` continued, oldest first.
async fn earlier(rig: &Rig, task: &Task) -> Vec<String> {
    let run = RunId(task.id.parse().unwrap());
    let view = rig.runtime.view(run).await.unwrap().unwrap();
    view.state["earlier"]
        .as_array()
        .map(|texts| {
            texts
                .iter()
                .map(|t| t.as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// Submit `text` in `context`, referencing `references`, and return the task.
async fn send(
    rig: &Rig,
    who: &Caller,
    text: &str,
    context: Option<&str>,
    references: &[&str],
) -> Task {
    rig.backend
        .submit(
            who.clone(),
            user_refs(text, references),
            None,
            context.map(str::to_owned),
        )
        .await
        .expect("submit")
}

/// Submit `text` in `context` and wait until the task is `state`.
async fn run_to(
    rig: &Rig,
    who: &Caller,
    text: &str,
    context: &str,
    references: &[&str],
    state: TaskState,
) -> Task {
    let task = send(rig, who, text, Some(context), references).await;
    wait_state(rig, who, &task.id, state).await
}

#[tokio::test]
async fn a_new_task_that_references_a_finished_task_continues_it() {
    let rig = Rig::new();
    let worker = rig.worker();
    let first = run_to(&rig, &alice(), "one", "c1", &[], TaskState::Completed).await;
    assert_eq!(earlier(&rig, &first).await, Vec::<String>::new());

    let second = send(&rig, &alice(), "two", Some("c1"), &[first.id.as_str()]).await;
    assert_ne!(second.id, first.id, "a new task, not the old one reopened");
    assert_eq!(second.context_id, "c1");
    assert_eq!(second.history.as_ref().map(Vec::len), Some(1));
    assert_eq!(earlier(&rig, &second).await, ["one"]);
    let second = wait_state(&rig, &alice(), &second.id, TaskState::Completed).await;

    // The chain grows one task at a time, each referencing the one before.
    let third = send(&rig, &alice(), "three", Some("c1"), &[second.id.as_str()]).await;
    assert_eq!(earlier(&rig, &third).await, ["one", "two"]);
    wait_state(&rig, &alice(), &third.id, TaskState::Completed).await;
    worker.stop().await;
}

#[tokio::test]
async fn without_a_reference_a_new_task_starts_from_nothing() {
    let rig = Rig::new();
    let worker = rig.worker();
    run_to(&rig, &alice(), "one", "c1", &[], TaskState::Completed).await;

    // The context has a finished task, and that is not enough: nothing is guessed.
    let second = send(&rig, &alice(), "two", Some("c1"), &[]).await;
    assert_eq!(earlier(&rig, &second).await, Vec::<String>::new());
    wait_state(&rig, &alice(), &second.id, TaskState::Completed).await;
    // An empty list is no reference either.
    let mut message = user("three");
    message.reference_task_ids = Some(Vec::new());
    let third = rig
        .backend
        .submit(alice(), message, None, Some("c1".into()))
        .await
        .unwrap();
    assert_eq!(earlier(&rig, &third).await, Vec::<String>::new());
    worker.stop().await;
}

/// A reference that is someone else's, unknown or malformed is skipped, and the caller cannot tell
/// which: each gets the same fresh task an id that never existed gets.
#[tokio::test]
async fn a_reference_to_another_callers_task_is_ignored_like_an_unknown_one() {
    let rig = Rig::new();
    let worker = rig.worker();
    let alices = run_to(&rig, &alice(), "secret", "c1", &[], TaskState::Completed).await;

    // The same context id, but bob's: his conversation is his own.
    let foreign = send(&rig, &bob(), "hi", Some("c1"), &[alices.id.as_str()]).await;
    wait_state(&rig, &bob(), &foreign.id, TaskState::Completed).await;
    let unknown_id = RunId::new().to_string();
    let unknown = send(&rig, &bob(), "hi", Some("c1"), &[unknown_id.as_str()]).await;
    wait_state(&rig, &bob(), &unknown.id, TaskState::Completed).await;
    let malformed = send(&rig, &bob(), "hi", Some("c1"), &["not-a-task-id"]).await;
    wait_state(&rig, &bob(), &malformed.id, TaskState::Completed).await;
    assert_ne!(foreign.id, unknown.id, "each one is a task of its own");
    for task in [&foreign, &unknown, &malformed] {
        assert_eq!(earlier(&rig, task).await, Vec::<String>::new());
    }
    // Same answer in shape: a new task in his context, no error, nothing said about why.
    assert_eq!(foreign.context_id, unknown.context_id);
    assert_eq!(
        foreign.history.as_ref().map(Vec::len),
        unknown.history.as_ref().map(Vec::len)
    );
    // The owner's task is untouched by any of it.
    let still = rig
        .backend
        .get(&alice(), &alices.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still.status.state, TaskState::Completed);
    worker.stop().await;
}

#[tokio::test]
async fn a_reference_to_a_task_of_another_context_is_ignored() {
    let rig = Rig::new();
    let worker = rig.worker();
    let other = run_to(&rig, &alice(), "elsewhere", "c1", &[], TaskState::Completed).await;

    let in_c2 = send(&rig, &alice(), "here", Some("c2"), &[other.id.as_str()]).await;
    assert_eq!(in_c2.context_id, "c2");
    assert_eq!(earlier(&rig, &in_c2).await, Vec::<String>::new());
    // A message with no context id gets one of its own, so nothing is "the same context".
    let no_context = send(&rig, &alice(), "there", None, &[other.id.as_str()]).await;
    assert_ne!(no_context.context_id, "c1");
    assert_eq!(earlier(&rig, &no_context).await, Vec::<String>::new());
    worker.stop().await;
}

/// A task that is not finished is not continued: a message for the context goes to its open task
/// as it always did, reference or not.
#[tokio::test]
async fn a_reference_to_an_open_task_keeps_todays_semantics() {
    let rig = Rig::new();
    let worker = rig.worker();
    let open = run_to(
        &rig,
        &alice(),
        "[input]",
        "c1",
        &[],
        TaskState::InputRequired,
    )
    .await;

    let again = send(&rig, &alice(), "red", Some("c1"), &[open.id.as_str()]).await;
    assert_eq!(again.id, open.id, "delivered to the open task, no new run");
    let done = wait_state(&rig, &alice(), &open.id, TaskState::Completed).await;
    assert_eq!(
        done.status.message.as_ref().and_then(|m| m.text()),
        Some("answered: red")
    );
    assert_eq!(earlier(&rig, &open).await, Vec::<String>::new());

    // `working` is open too.
    let held = run_to(&rig, &alice(), "[hold]", "c2", &[], TaskState::Working).await;
    let more = send(&rig, &alice(), "more", Some("c2"), &[held.id.as_str()]).await;
    assert_eq!(more.id, held.id);
    worker.stop().await;
}

#[tokio::test]
async fn the_first_reference_that_qualifies_is_taken_and_the_list_is_bounded() {
    let rig = Rig::new();
    let worker = rig.worker();
    let a = run_to(&rig, &alice(), "a", "c1", &[], TaskState::Completed).await;
    let b = run_to(&rig, &alice(), "b", "c1", &[], TaskState::Completed).await;
    let elsewhere = run_to(&rig, &alice(), "z", "c9", &[], TaskState::Completed).await;
    let theirs = run_to(&rig, &bob(), "y", "c1", &[], TaskState::Completed).await;
    let unknown = RunId::new().to_string();

    // Skips what does not qualify, then takes the first that does, and stops there.
    let skipped = [unknown.as_str(), theirs.id.as_str(), elsewhere.id.as_str()];
    let refs = [
        skipped[0],
        skipped[1],
        skipped[2],
        a.id.as_str(),
        b.id.as_str(),
    ];
    let t = send(&rig, &alice(), "next", Some("c1"), &refs).await;
    assert_eq!(earlier(&rig, &t).await, ["a"]);
    wait_state(&rig, &alice(), &t.id, TaskState::Completed).await;

    // Order is the client's: the same two references the other way round.
    let t = send(
        &rig,
        &alice(),
        "next again",
        Some("c1"),
        &[b.id.as_str(), a.id.as_str()],
    )
    .await;
    assert_eq!(earlier(&rig, &t).await, ["b"]);
    wait_state(&rig, &alice(), &t.id, TaskState::Completed).await;

    // Only the first MAX_REFERENCES are looked at: a qualifying one after them is not found.
    let filler: Vec<String> = (0..adam_a2a_runtime::MAX_REFERENCES)
        .map(|_| RunId::new().to_string())
        .collect();
    let mut late: Vec<&str> = filler.iter().map(String::as_str).collect();
    late.push(a.id.as_str());
    let t = send(&rig, &alice(), "too late", Some("c1"), &late).await;
    assert_eq!(earlier(&rig, &t).await, Vec::<String>::new());
    worker.stop().await;
}

#[tokio::test]
async fn a_failed_or_canceled_task_can_be_continued_too() {
    let rig = Rig::new();
    let worker = rig.worker();
    let failed = run_to(&rig, &alice(), "[fail]", "c1", &[], TaskState::Failed).await;
    let after_failure = send(
        &rig,
        &alice(),
        "try again",
        Some("c1"),
        &[failed.id.as_str()],
    )
    .await;
    assert_eq!(earlier(&rig, &after_failure).await, ["[fail]"]);
    wait_state(&rig, &alice(), &after_failure.id, TaskState::Completed).await;

    let held = run_to(&rig, &alice(), "[hold]", "c2", &[], TaskState::Working).await;
    rig.backend.cancel(&alice(), &held.id).await.unwrap();
    let after_cancel = send(
        &rig,
        &alice(),
        "never mind",
        Some("c2"),
        &[held.id.as_str()],
    )
    .await;
    assert_eq!(earlier(&rig, &after_cancel).await, ["[hold]"]);
    worker.stop().await;
}

#[tokio::test]
async fn repeating_a_continuing_request_starts_one_task() {
    let rig = Rig::new();
    let worker = rig.worker();
    let first = run_to(&rig, &alice(), "one", "c1", &[], TaskState::Completed).await;
    let mut request = user_refs("two", &[first.id.as_str()]);
    request.message_id = "m-2".into();
    let second = rig
        .backend
        .submit(alice(), request.clone(), None, Some("c1".into()))
        .await
        .unwrap();
    let retry = rig
        .backend
        .submit(alice(), request, None, Some("c1".into()))
        .await
        .unwrap();
    assert_eq!(retry.id, second.id);
    assert_eq!(
        adam_a2a_runtime::task_id_for("scripted", "token-0", Some("c1"), "m-2").to_string(),
        second.id,
        "the id does not depend on the references"
    );
    assert_eq!(earlier(&rig, &retry).await, ["one"]);
    wait_state(&rig, &alice(), &second.id, TaskState::Completed).await;
    // And after it finished, too.
    let mut request = user_refs("two", &[first.id.as_str()]);
    request.message_id = "m-2".into();
    let late = rig
        .backend
        .submit(alice(), request, None, Some("c1".into()))
        .await
        .unwrap();
    assert_eq!(late.id, second.id);
    worker.stop().await;
}

/// The same, for a request without a message id (nothing to recognise a repeat by).
#[tokio::test]
async fn a_request_without_a_message_id_continues_too() {
    let rig = Rig::new();
    let worker = rig.worker();
    let first = run_to(&rig, &alice(), "one", "c1", &[], TaskState::Completed).await;
    let mut request = user_refs("two", &[first.id.as_str()]);
    request.message_id = String::new();
    let second = rig
        .backend
        .submit(alice(), request, None, Some("c1".into()))
        .await
        .unwrap();
    assert_ne!(second.id, first.id);
    assert_eq!(earlier(&rig, &second).await, ["one"]);
    worker.stop().await;
}

/// A front that holds only the starter continues a task a separate worker finished.
#[tokio::test]
async fn a_starter_only_front_continues_what_a_separate_worker_finished() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let front = Rig::front_only(store.clone());
    let back = Rig::over(store);
    let worker = back.worker();

    let first = front
        .backend
        .submit(alice(), user("one"), None, Some("c1".into()))
        .await
        .unwrap();
    wait_state(&front, &alice(), &first.id, TaskState::Completed).await;
    let second = front
        .backend
        .submit(
            alice(),
            user_refs("two", &[first.id.as_str()]),
            None,
            Some("c1".into()),
        )
        .await
        .unwrap();
    assert_eq!(earlier(&front, &second).await, ["one"]);
    wait_state(&front, &alice(), &second.id, TaskState::Completed).await;
    worker.stop().await;
}

/// A continuation after a restart: the first task was finished by one process, and a brand-new
/// runtime and backend over the same store continue it, then a process that holds only the
/// starter continues that. Another caller still cannot.
async fn continuation_restart_scenario(store: DynStore) {
    // Unique per run: a shared database keeps earlier runs' rows.
    let unique = uuid_like();
    let context = format!("ctx-cont-{unique}");
    let who = Caller::new(format!("token-{unique}"));
    let stranger = Caller::new(format!("token-other-{unique}"));

    // An agent name of its own: on a shared database, no other case's worker steps these runs.
    let agent = format!("scripted-{unique}");
    let before = Rig::over_as(store.clone(), &agent);
    let worker = before.worker();
    let first = run_to(&before, &who, "one", &context, &[], TaskState::Completed).await;
    worker.stop().await;
    drop(before);

    // "Restart": a brand-new runtime and backend over the same store.
    let restarted = Rig::over_as(store.clone(), &agent);
    let worker = restarted.worker();
    let second = send(
        &restarted,
        &who,
        "two",
        Some(&context),
        &[first.id.as_str()],
    )
    .await;
    assert_eq!(earlier(&restarted, &second).await, ["one"]);
    wait_state(&restarted, &who, &second.id, TaskState::Completed).await;

    let front = Rig::front_only_as(store, &agent);
    let third = send(&front, &who, "three", Some(&context), &[second.id.as_str()]).await;
    assert_eq!(earlier(&front, &third).await, ["one", "two"]);
    wait_state(&restarted, &who, &third.id, TaskState::Completed).await;

    let theirs = send(
        &restarted,
        &stranger,
        "x",
        Some(&context),
        &[first.id.as_str()],
    )
    .await;
    assert_eq!(earlier(&restarted, &theirs).await, Vec::<String>::new());
    worker.stop().await;
}

#[tokio::test]
async fn a_continuation_survives_a_restart_in_memory() {
    continuation_restart_scenario(Arc::new(MemoryStore::new())).await;
}

/// The same against a real PostgreSQL (skipped unless `ADAM_TEST_POSTGRES_URL` is set).
#[tokio::test]
async fn a_continuation_survives_a_restart_in_postgres() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let store = adam_store_postgres::PgStore::connect(&url)
        .await
        .expect("connect to postgres");
    adam_core::Store::migrate(&store).await.expect("migrate");
    continuation_restart_scenario(Arc::new(store)).await;
}

/// A real `LlmAgent` behind the backend, split as in a deployment: a front that holds only the
/// `LlmStarter` accepts the tasks and a worker with the agent steps them. The model of the second
/// task is shown the first task's conversation, and its state says which run it continued.
async fn llm_continuation_scenario(store: DynStore) {
    let unique = uuid_like();
    let agent = format!("llm-{unique}");
    let context = format!("ctx-llm-{unique}");
    let who = Caller::new(format!("token-{unique}"));

    let model = Arc::new(MockModel::new());
    model.push_text("answer one").push_text("answer two");
    let worker_runtime = Runtime::builder(store.clone())
        .agent(LlmAgent::builder(&agent, model.clone(), "m").build())
        .poll_interval(Duration::from_millis(10))
        .build();
    let events = BroadcastSink::default();
    let front_runtime = Runtime::builder(store)
        .starter(LlmStarter::new(&agent))
        .event_sink(events.clone())
        .build();
    let front = RuntimeTaskBackend::new(front_runtime.clone(), events, agent.clone())
        .with_poll_interval(Duration::from_millis(10));
    let worker = spawn_worker(worker_runtime);

    let first = front
        .submit(who.clone(), user("first task"), None, Some(context.clone()))
        .await
        .unwrap();
    wait_task(&front, &who, &first.id, TaskState::Completed).await;
    let second = front
        .submit(
            who.clone(),
            user_refs("second task", &[first.id.as_str()]),
            None,
            Some(context.clone()),
        )
        .await
        .unwrap();
    assert_ne!(second.id, first.id);
    let done = wait_task(&front, &who, &second.id, TaskState::Completed).await;
    worker.stop().await;
    assert_eq!(
        done.status.message.as_ref().and_then(|m| m.text()),
        Some("answer two")
    );

    // What the model was asked the second time: the whole conversation so far, then the new
    // message (and the first time, only the first message).
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].messages.as_slice(),
        [ModelMessage::user_text("first task")]
    );
    assert_eq!(
        requests[1].messages.as_slice(),
        [
            ModelMessage::user_text("first task"),
            ModelMessage::assistant_text("answer one"),
            ModelMessage::user_text("second task"),
        ]
    );
    let run = RunId(second.id.parse().unwrap());
    let view = front_runtime.view(run).await.unwrap().unwrap();
    let state: Conversation = serde_json::from_value(view.state).unwrap();
    assert_eq!(state.continued_from, Some(RunId(first.id.parse().unwrap())));
    assert_eq!(state.turns, 1, "limits and counters are per task");
}

#[tokio::test]
async fn the_model_of_a_continued_task_sees_the_earlier_messages() {
    llm_continuation_scenario(Arc::new(MemoryStore::new())).await;
}

#[tokio::test]
async fn the_model_of_a_continued_task_sees_the_earlier_messages_in_postgres() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let store = adam_store_postgres::PgStore::connect(&url)
        .await
        .expect("connect to postgres");
    adam_core::Store::migrate(&store).await.expect("migrate");
    llm_continuation_scenario(Arc::new(store)).await;
}

/// A tool of the model's that asks the person something: the run parks on it.
struct Ask;

#[async_trait]
impl adam_llm_agent::Tool for Ask {
    fn spec(&self) -> adam_model::ToolSpec {
        adam_model::ToolSpec {
            name: "ask".into(),
            description: "ask the person".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    async fn call(
        &self,
        _ctx: &adam_llm_agent::ToolCtx,
        _args: Value,
    ) -> Result<adam_llm_agent::ToolOutput, adam_llm_agent::ToolError> {
        Err(adam_llm_agent::ToolError::NeedsInput {
            question: "which environment?".into(),
            ui: None,
        })
    }
}

/// A tool that must never run in this test: the call that is owed is stopped, not made.
struct Look(Arc<std::sync::atomic::AtomicUsize>);

#[async_trait]
impl adam_llm_agent::Tool for Look {
    fn spec(&self) -> adam_model::ToolSpec {
        adam_model::ToolSpec {
            name: "look".into(),
            description: "look around".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    async fn call(
        &self,
        _ctx: &adam_llm_agent::ToolCtx,
        _args: Value,
    ) -> Result<adam_llm_agent::ToolOutput, adam_llm_agent::ToolError> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(adam_llm_agent::ToolOutput::text("looked"))
    }
}

/// What a model provider checks of a history: every call of an assistant message is answered by a
/// tool message before anything else follows, and no result answers a call nobody made.
fn assert_every_call_is_answered(history: &[ModelMessage]) {
    let mut owed: Vec<String> = Vec::new();
    for message in history {
        match message {
            ModelMessage::Tool { call_id, .. } => {
                let at = owed
                    .iter()
                    .position(|id| id == call_id)
                    .unwrap_or_else(|| panic!("a result for {call_id}, which nobody asked for"));
                owed.remove(at);
            }
            other => {
                assert!(owed.is_empty(), "calls without a result: {owed:?}");
                owed = other.tool_calls().iter().map(|c| c.id.clone()).collect();
            }
        }
    }
    assert!(owed.is_empty(), "calls without a result: {owed:?}");
}

/// A task canceled while it waits for the person's answer still owes the model the results of its
/// calls. The task that references it continues with a history the provider accepts: the calls
/// that were owed are answered as stopped by the person, and none of them is run.
async fn canceled_continuation_scenario(store: DynStore) {
    let unique = uuid_like();
    let agent = format!("llm-canceled-{unique}");
    let context = format!("ctx-canceled-{unique}");
    let who = Caller::new(format!("token-{unique}"));

    let looked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let model = Arc::new(MockModel::new());
    model
        .push_tool_calls(vec![
            adam_model::ToolCall {
                id: "c1".into(),
                name: "ask".into(),
                arguments: json!({}),
                ..Default::default()
            },
            adam_model::ToolCall {
                id: "c2".into(),
                name: "look".into(),
                arguments: json!({}),
                ..Default::default()
            },
        ])
        .push_text("starting over");
    let events = BroadcastSink::default();
    let runtime = Runtime::builder(store)
        .agent(
            LlmAgent::builder(&agent, model.clone(), "m")
                .tool(Ask)
                .tool(Look(looked.clone()))
                .build(),
        )
        .event_sink(events.clone())
        .poll_interval(Duration::from_millis(10))
        .build();
    let backend = RuntimeTaskBackend::new(runtime.clone(), events, agent.clone())
        .with_poll_interval(Duration::from_millis(10));
    let worker = spawn_worker(runtime.clone());

    let first = backend
        .submit(who.clone(), user("deploy"), None, Some(context.clone()))
        .await
        .unwrap();
    wait_task(&backend, &who, &first.id, TaskState::InputRequired).await;
    let canceled = backend.cancel(&who, &first.id).await.unwrap();
    assert_eq!(canceled.status.state, TaskState::Canceled);

    let second = backend
        .submit(
            who.clone(),
            user_refs("do it another way", &[first.id.as_str()]),
            None,
            Some(context.clone()),
        )
        .await
        .unwrap();
    assert_ne!(second.id, first.id);
    let done = wait_task(&backend, &who, &second.id, TaskState::Completed).await;
    worker.stop().await;
    assert_eq!(
        done.status.message.as_ref().and_then(|m| m.text()),
        Some("starting over")
    );

    // What the model was asked the second time: its own calls, each answered as stopped (the
    // history a provider accepts), then the new message.
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    let history = &requests[1].messages;
    assert_every_call_is_answered(history);
    let stopped = |id: &str| ModelMessage::tool_error(id, adam_llm_agent::STOPPED_BY_THE_PERSON);
    assert_eq!(history.len(), 5, "{history:#?}");
    assert_eq!(history[0], ModelMessage::user_text("deploy"));
    assert_eq!(history[1].tool_calls().len(), 2);
    assert_eq!(history[2], stopped("c1"));
    assert_eq!(history[3], stopped("c2"));
    assert_eq!(history[4], ModelMessage::user_text("do it another way"));
    assert_eq!(
        looked.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "a call that was stopped is not made"
    );
    let view = runtime
        .view(RunId(second.id.parse().unwrap()))
        .await
        .unwrap()
        .unwrap();
    let state: Conversation = serde_json::from_value(view.state).unwrap();
    assert_eq!(state.continued_from, Some(RunId(first.id.parse().unwrap())));
    assert!(state.pending_calls.is_empty() && state.pending_wait.is_none());
}

#[tokio::test]
async fn a_task_that_references_a_canceled_one_continues_with_a_valid_history() {
    canceled_continuation_scenario(Arc::new(MemoryStore::new())).await;
}

#[tokio::test]
async fn a_task_that_references_a_canceled_one_continues_with_a_valid_history_in_postgres() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let store = adam_store_postgres::PgStore::connect(&url)
        .await
        .expect("connect to postgres");
    adam_core::Store::migrate(&store).await.expect("migrate");
    canceled_continuation_scenario(Arc::new(store)).await;
}

// --------------------------------------------- what a reference can and cannot do to a request

/// A terminal record of `AGENT` in `subject`'s conversation `context` whose state is not a valid
/// envelope (a version this build does not know), written straight into the store.
async fn unreadable_record(rig: &Rig, subject: &str, context: &str) -> RunId {
    let id = RunId::new();
    rig.store
        .create_run(
            adam_core::NewRun::new(AGENT, json!({"v": 99, "agent": null}))
                .with_id(id)
                .conversation(format!("{subject}:{context}"))
                .status(adam_core::RunStatus::Done),
        )
        .await
        .expect("create");
    id
}

/// A record the caller does not own is not even decoded, so it cannot fail the request or tell the
/// caller it exists; one of the caller's own that cannot be read is skipped. Neither is an error,
/// and neither blocks a reference that can be continued.
#[tokio::test]
async fn an_unreadable_referenced_record_is_skipped_not_an_error() {
    let rig = Rig::new();
    let worker = rig.worker();
    let good = run_to(&rig, &alice(), "one", "c1", &[], TaskState::Completed).await;
    let foreign = unreadable_record(&rig, "token-1", "c1").await.to_string();
    let own = unreadable_record(&rig, "token-0", "c1").await.to_string();
    let unknown = RunId::new().to_string();

    // Bob's unreadable record looks exactly like an id that never existed.
    let t = send(&rig, &alice(), "two", Some("c1"), &[foreign.as_str()]).await;
    assert_eq!(earlier(&rig, &t).await, Vec::<String>::new());
    wait_state(&rig, &alice(), &t.id, TaskState::Completed).await;
    let t = send(&rig, &alice(), "three", Some("c1"), &[unknown.as_str()]).await;
    assert_eq!(earlier(&rig, &t).await, Vec::<String>::new());
    wait_state(&rig, &alice(), &t.id, TaskState::Completed).await;

    // Her own, alone: a fresh task, not a -32603.
    let t = send(&rig, &alice(), "four", Some("c1"), &[own.as_str()]).await;
    assert_eq!(earlier(&rig, &t).await, Vec::<String>::new());
    wait_state(&rig, &alice(), &t.id, TaskState::Completed).await;

    // In front of one that can be continued, it is skipped and the next one is taken.
    let t = send(
        &rig,
        &alice(),
        "five",
        Some("c1"),
        &[foreign.as_str(), own.as_str(), good.id.as_str()],
    )
    .await;
    assert_eq!(earlier(&rig, &t).await, ["one"]);
    wait_state(&rig, &alice(), &t.id, TaskState::Completed).await;

    // The same for a request without a message id.
    let mut message = user_refs("six", &[own.as_str(), good.id.as_str()]);
    message.message_id = String::new();
    let t = rig
        .backend
        .submit(alice(), message, None, Some("c1".into()))
        .await
        .unwrap();
    assert_eq!(earlier(&rig, &t).await, ["one"]);
    worker.stop().await;
}

/// The anonymous caller is every client of an unauthenticated server at once, so what one of them
/// said is not another's history: it continues nothing, and gets a fresh task.
#[tokio::test]
async fn the_anonymous_caller_continues_nothing() {
    let rig = Rig::new();
    let worker = rig.worker();
    let anonymous = Caller::anonymous();
    let first = run_to(&rig, &anonymous, "one", "c1", &[], TaskState::Completed).await;
    let second = send(&rig, &anonymous, "two", Some("c1"), &[first.id.as_str()]).await;
    assert_ne!(second.id, first.id);
    assert_eq!(earlier(&rig, &second).await, Vec::<String>::new());
    wait_state(&rig, &anonymous, &second.id, TaskState::Completed).await;

    // The same request from an authenticated subject is continued, so it is the caller, and not
    // the shape of the request, that decides.
    let first = run_to(&rig, &alice(), "one", "c2", &[], TaskState::Completed).await;
    let second = send(&rig, &alice(), "two", Some("c2"), &[first.id.as_str()]).await;
    assert_eq!(earlier(&rig, &second).await, ["one"]);
    worker.stop().await;
}

/// Two messages that both continue the same finished task at once: one run is created, and the
/// other message is delivered to it, as two messages to an open context always were.
async fn concurrent_continuations_scenario(store: DynStore) {
    let unique = uuid_like();
    let agent = format!("scripted-{unique}");
    let who = Caller::new(format!("token-{unique}"));
    for round in 0..8 {
        let context = format!("ctx-{unique}-{round}");
        let rig = Rig::over_as(store.clone(), &agent);
        let worker = rig.worker();
        let first = run_to(&rig, &who, "one", &context, &[], TaskState::Completed).await;
        // Nothing steps what starts from here on, so the created task stays open.
        worker.stop().await;

        let submit = |text: &'static str, id: &str| {
            let mut message = user_refs(text, &[first.id.as_str()]);
            message.message_id = id.to_owned();
            let backend = rig.backend.clone();
            let (who, context) = (who.clone(), context.clone());
            tokio::spawn(async move { backend.submit(who, message, None, Some(context)).await })
        };
        let (a, b) = (submit("two-a", "m-a"), submit("two-b", "m-b"));
        let (a, b) = (a.await.unwrap().unwrap(), b.await.unwrap().unwrap());

        assert_eq!(a.id, b.id, "round {round}: one task took both messages");
        let derived = |message_id: &str| {
            adam_a2a_runtime::task_id_for(&agent, &who.subject, Some(&context), message_id)
                .to_string()
        };
        let (from_a, from_b) = (derived("m-a"), derived("m-b"));
        assert!(a.id == from_a || a.id == from_b, "round {round}");
        let other = if a.id == from_a { &from_b } else { &from_a };
        assert!(
            rig.backend.get(&who, other).await.unwrap().is_none(),
            "round {round}: the losing message made no task of its own"
        );
        // The task that won continued the finished one, and the other message is in its inbox.
        assert_eq!(earlier(&rig, &a).await, ["one"], "round {round}");
        assert_eq!(pending(&rig, &a).await, 1, "round {round}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_concurrent_continuing_submissions_make_one_task_and_the_other_joins() {
    concurrent_continuations_scenario(Arc::new(MemoryStore::new())).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_concurrent_continuing_submissions_make_one_task_in_postgres() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let store = adam_store_postgres::PgStore::connect(&url)
        .await
        .expect("connect to postgres");
    adam_core::Store::migrate(&store).await.expect("migrate");
    concurrent_continuations_scenario(Arc::new(store)).await;
}

/// The wire: `referenceTaskIds` in a JSON-RPC `SendMessage` reaches the backend and continues the
/// task, through the official client and the server's own (de)serialisation.
#[tokio::test]
async fn reference_task_ids_travel_over_http_and_continue() {
    use a2a::{SendMessageRequest, SendMessageResponse};
    use a2a_client::A2AClientFactory;
    use a2a_client::agent_card::AgentCardResolver;
    use a2a_client::auth::AuthInterceptor;
    use secrecy::SecretString;

    let rig = Rig::new();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let card = AgentCardConfig::new(
        "scripted",
        "Scripted test agent",
        format!("http://{addr}/").parse().unwrap(),
        "0.1.0",
    );
    let app = A2aServer::standard_router(
        card,
        Arc::new(rig.backend.clone()),
        AuthConfig::BearerTokens(vec![SecretString::from("t0")]),
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let worker = rig.worker();
    let base = format!("http://{addr}");
    let card = AgentCardResolver::new(None).resolve(&base).await.unwrap();
    let client = A2AClientFactory::builder()
        .with_interceptor(Arc::new(AuthInterceptor::bearer("t0")))
        .build()
        .create_from_card(&card)
        .await
        .unwrap();
    let send = |message: Message| {
        let client = &client;
        async move {
            let response = client
                .send_message(&SendMessageRequest {
                    message,
                    configuration: None,
                    metadata: None,
                    tenant: None,
                })
                .await
                .unwrap();
            let SendMessageResponse::Task(task) = response else {
                panic!("expected a task")
            };
            task
        }
    };
    let in_context = |text: &str, references: &[&str]| {
        let mut message = user_refs(text, references);
        message.context_id = Some("c-http".into());
        message
    };

    let first = send(in_context("one", &[])).await;
    // The server subject of the bearer token is "token-0".
    wait_state(&rig, &alice(), &first.id, TaskState::Completed).await;
    assert_eq!(earlier(&rig, &first).await, Vec::<String>::new());

    let second = send(in_context("two", &[first.id.as_str()])).await;
    assert_ne!(second.id, first.id);
    assert_eq!(second.context_id, "c-http");
    assert_eq!(earlier(&rig, &second).await, ["one"]);
    wait_state(&rig, &alice(), &second.id, TaskState::Completed).await;

    // Over the same wire, no reference is a fresh task.
    let third = send(in_context("three", &[])).await;
    assert_eq!(earlier(&rig, &third).await, Vec::<String>::new());
    worker.stop().await;
}

// ------------------------------------------------------------------ what the operator sees

/// Log lines of the test's thread, as text.
#[derive(Clone, Default)]
struct Logs(Arc<Cell<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.with(|state| state.extend_from_slice(buf));
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Logs;
    fn make_writer(&'a self) -> Logs {
        self.clone()
    }
}

impl Logs {
    fn capture(level: tracing::Level) -> (Self, tracing::subscriber::DefaultGuard) {
        let logs = Self::default();
        let guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_max_level(level)
                .with_ansi(false)
                .with_writer(logs.clone())
                .finish(),
        );
        (logs, guard)
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.get()).into_owned()
    }
}

/// How many lines say that references continued nothing.
fn unmatched_lines(text: &str) -> usize {
    text.lines()
        .filter(|l| l.contains("none of the referenceTaskIds could be continued"))
        .count()
}

/// The line is for a request that started a fresh task though it named references, and it is said
/// once: not when the message is delivered to the open task of its context (where a reference
/// means nothing), not when a reference was continued, and not again for a repeat of the request.
#[tokio::test]
async fn the_line_about_references_that_continued_nothing_is_said_once_for_the_real_outcome() {
    let rig = Rig::new();
    let worker = rig.worker();
    let nowhere = RunId::new().to_string();

    // Delivered to the open task of the context: no line.
    let open = send(&rig, &alice(), "[input]", Some("c1"), &[]).await;
    wait_state(&rig, &alice(), &open.id, TaskState::InputRequired).await;
    let (logs, guard) = Logs::capture(tracing::Level::INFO);
    let delivered = send(&rig, &alice(), "red", Some("c1"), &[nowhere.as_str()]).await;
    drop(guard);
    assert_eq!(delivered.id, open.id, "it joined the open task");
    assert_eq!(unmatched_lines(&logs.text()), 0, "{}", logs.text());
    wait_state(&rig, &alice(), &open.id, TaskState::Completed).await;

    // A reference that was continued: no line.
    let (logs, guard) = Logs::capture(tracing::Level::INFO);
    let next = send(&rig, &alice(), "again", Some("c1"), &[open.id.as_str()]).await;
    drop(guard);
    assert_eq!(unmatched_lines(&logs.text()), 0, "{}", logs.text());
    wait_state(&rig, &alice(), &next.id, TaskState::Completed).await;

    // A fresh task though a reference was named: one line. The same request again (the same
    // message id) finds its task and says nothing more.
    let mut message = user_refs("fresh", &[nowhere.as_str()]);
    message.message_id = "m-fresh".into();
    let (logs, guard) = Logs::capture(tracing::Level::INFO);
    let first = rig
        .backend
        .submit(alice(), message.clone(), None, Some("c2".into()))
        .await
        .unwrap();
    assert_eq!(unmatched_lines(&logs.text()), 1, "{}", logs.text());
    let repeat = rig
        .backend
        .submit(alice(), message, None, Some("c2".into()))
        .await
        .unwrap();
    drop(guard);
    assert_eq!(repeat.id, first.id, "a repeat, not a second task");
    assert_eq!(
        unmatched_lines(&logs.text()),
        1,
        "the repeat said nothing: {}",
        logs.text()
    );
    wait_state(&rig, &alice(), &first.id, TaskState::Completed).await;
    worker.stop().await;
}

/// A request that named references and got no continuation from any leaves one line at the
/// default level with a count per reason, and not one id of another caller's task; at debug the
/// references are shown escaped and cut short.
#[tokio::test]
async fn references_that_all_miss_leave_one_line_with_counts_and_no_foreign_ids() {
    let rig = Rig::new();
    let worker = rig.worker();
    let bobs = run_to(&rig, &bob(), "secret", "c1", &[], TaskState::Completed).await;
    let elsewhere = run_to(&rig, &alice(), "there", "c9", &[], TaskState::Completed).await;
    let own_unreadable = unreadable_record(&rig, "token-0", "c1").await.to_string();
    let hostile = format!("line one\nline two {}", "z".repeat(200));
    let references = [
        RunId::new().to_string(),
        "not-a-task-id".to_owned(),
        bobs.id.clone(),
        elsewhere.id.clone(),
        own_unreadable,
        hostile.clone(),
    ];
    let refs: Vec<&str> = references.iter().map(String::as_str).collect();

    let (info, guard) = Logs::capture(tracing::Level::INFO);
    let t = send(&rig, &alice(), "next", Some("c1"), &refs).await;
    drop(guard);
    assert_eq!(earlier(&rig, &t).await, Vec::<String>::new());
    let text = info.text();
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("none of the referenceTaskIds could be continued"))
        .collect();
    assert_eq!(lines.len(), 1, "{text}");
    for count in [
        "given=6",
        "malformed=2",
        "unknown=1",
        "not_the_callers=1",
        "other_context=1",
        "unreadable=1",
    ] {
        assert!(lines[0].contains(count), "{count} in {}", lines[0]);
    }
    assert!(
        !text.contains(&bobs.id),
        "no id of another caller's task: {text}"
    );
    // The unreadable record of the caller's own is worth a warning of its own.
    assert!(text.contains("unreadable state"), "{text}");
    wait_state(&rig, &alice(), &t.id, TaskState::Completed).await;

    // At debug each one is shown, escaped and cut short (what a client sends is not trusted).
    let (debug, guard) = Logs::capture(tracing::Level::DEBUG);
    let t = send(&rig, &alice(), "again", Some("c1"), &[hostile.as_str()]).await;
    drop(guard);
    let text = debug.text();
    assert!(text.contains(r"line one\nline two"), "{text}");
    assert!(!text.contains(&hostile), "cut short: {text}");
    assert!(text.contains("..."), "{text}");
    wait_state(&rig, &alice(), &t.id, TaskState::Completed).await;
    worker.stop().await;
}

// ------------------------------------------------------------------ ListTasks

mod listing {
    use adam_a2a::{PageToken, TaskQuery};

    use super::*;

    async fn submit(rig: &Rig, who: &Caller, text: &str, context: &str) -> Task {
        let mut message = user(text);
        message.message_id = format!("m-{}", RunId::new());
        rig.backend
            .submit(who.clone(), message, None, Some(context.into()))
            .await
            .expect("submit")
    }

    async fn listed(rig: &Rig, who: &Caller, query: &TaskQuery) -> adam_a2a::TaskPage {
        rig.backend.list(who, query).await.expect("list")
    }

    fn ids(page: &adam_a2a::TaskPage) -> Vec<String> {
        page.tasks.iter().map(|t| t.id.clone()).collect()
    }

    fn with_status(state: TaskState) -> TaskQuery {
        let mut q = TaskQuery::new();
        q.status = Some(state);
        q
    }

    /// Every page of `query`, `size` at a time, until there is no token: the ids in order.
    async fn walk(rig: &Rig, who: &Caller, mut query: TaskQuery, size: usize) -> Vec<String> {
        query.page_size = size;
        let mut seen = Vec::new();
        for _ in 0..50 {
            let page = listed(rig, who, &query).await;
            assert!(page.tasks.len() <= size);
            seen.extend(ids(&page));
            match page.next_page_token {
                Some(token) => query.page_token = Some(token),
                None => return seen,
            }
        }
        panic!("the cursor never ended: {seen:?}");
    }

    #[tokio::test]
    async fn the_callers_tasks_come_newest_first_filtered_by_the_state_a_client_sees() {
        let rig = Rig::new();
        // Without a worker, tasks stay `submitted`.
        let s1 = submit(&rig, &alice(), "one", "ctx-a").await;
        let s2 = submit(&rig, &alice(), "two", "ctx-b").await;
        let submitted = listed(&rig, &alice(), &with_status(TaskState::Submitted)).await;
        assert_eq!(submitted.tasks.len(), 2);
        assert_eq!(submitted.total_size, 2);
        assert!(
            listed(&rig, &alice(), &with_status(TaskState::Working))
                .await
                .tasks
                .is_empty()
        );

        let worker = rig.worker();
        wait_state(&rig, &alice(), &s1.id, TaskState::Completed).await;
        wait_state(&rig, &alice(), &s2.id, TaskState::Completed).await;
        let done = submit(&rig, &alice(), "three", "ctx-a").await;
        wait_state(&rig, &alice(), &done.id, TaskState::Completed).await;
        let failed = submit(&rig, &alice(), "[fail] x", "ctx-a").await;
        wait_state(&rig, &alice(), &failed.id, TaskState::Failed).await;
        let canceled = submit(&rig, &alice(), "[hold] y", "ctx-b").await;
        wait_state(&rig, &alice(), &canceled.id, TaskState::Working).await;
        rig.backend.cancel(&alice(), &canceled.id).await.unwrap();
        let working = submit(&rig, &alice(), "[hold] z", "ctx-a").await;
        wait_state(&rig, &alice(), &working.id, TaskState::Working).await;
        let input = submit(&rig, &alice(), "[input] w", "ctx-b").await;
        wait_state(&rig, &alice(), &input.id, TaskState::InputRequired).await;

        let all = listed(&rig, &alice(), &TaskQuery::new()).await;
        assert_eq!(all.tasks.len(), 7);
        assert_eq!(all.total_size, 7);
        assert!(all.next_page_token.is_none());
        let stamps: Vec<_> = all
            .tasks
            .iter()
            .map(|t| t.status.timestamp.unwrap())
            .collect();
        assert!(
            stamps.windows(2).all(|w| w[0] >= w[1]),
            "newest update first: {stamps:?}"
        );

        // Each state is told from the others, including the two that are one run status.
        let only = |state, expected: &[&Task]| {
            let rig = &rig;
            let want: Vec<String> = expected.iter().map(|t| t.id.clone()).collect();
            async move {
                let page = listed(rig, &alice(), &with_status(state)).await;
                let mut got = ids(&page);
                let mut want = want;
                got.sort();
                want.sort();
                assert_eq!(got, want);
                page
            }
        };
        let completed = only(TaskState::Completed, &[&s1, &s2, &done]).await;
        assert_eq!(completed.total_size, 3, "exact for completed");
        let failed_page = only(TaskState::Failed, &[&failed]).await;
        assert!(
            failed_page.total_size >= 1,
            "an upper bound for the states that share a run status"
        );
        only(TaskState::Canceled, &[&canceled]).await;
        only(TaskState::Working, &[&working]).await;
        only(TaskState::InputRequired, &[&input]).await;
        only(TaskState::Submitted, &[]).await;
        only(TaskState::Rejected, &[]).await;

        // By context.
        let mut ctx = TaskQuery::new();
        ctx.context_id = Some("ctx-a".into());
        let page = listed(&rig, &alice(), &ctx).await;
        let mut got = ids(&page);
        got.sort();
        let mut want = vec![
            s1.id.clone(),
            done.id.clone(),
            failed.id.clone(),
            working.id.clone(),
        ];
        want.sort();
        assert_eq!(got, want);
        assert_eq!(page.total_size, 4);
        assert!(page.tasks.iter().all(|t| t.context_id == "ctx-a"));

        // By the time of the last change.
        let mut after = TaskQuery::new();
        after.status_timestamp_after = Some(input.status.timestamp.unwrap());
        let page = listed(&rig, &alice(), &after).await;
        assert!(page.tasks.iter().any(|t| t.id == input.id));
        assert!(
            page.tasks
                .iter()
                .all(|t| t.status.timestamp.unwrap() >= input.status.timestamp.unwrap())
        );
        worker.stop().await;
    }

    #[tokio::test]
    async fn pages_walk_the_whole_list_once_and_a_filter_that_needs_the_state_pages_too() {
        let rig = Rig::new();
        let worker = rig.worker();
        let mut made = Vec::new();
        for i in 0..5 {
            let t = submit(&rig, &alice(), &format!("job {i}"), "ctx").await;
            wait_state(&rig, &alice(), &t.id, TaskState::Completed).await;
            made.push(t.id);
        }
        // Failures and cancellations interleaved: both are `failed` runs, one is told apart by
        // reading it.
        let mut failed = Vec::new();
        let mut canceled = Vec::new();
        for i in 0..3 {
            let f = submit(&rig, &alice(), &format!("[fail] {i}"), "ctx").await;
            wait_state(&rig, &alice(), &f.id, TaskState::Failed).await;
            failed.push(f.id);
            let c = submit(&rig, &alice(), &format!("[hold] {i}"), "ctx").await;
            wait_state(&rig, &alice(), &c.id, TaskState::Working).await;
            rig.backend.cancel(&alice(), &c.id).await.unwrap();
            canceled.push(c.id);
        }
        let everything = walk(&rig, &alice(), TaskQuery::new(), 100).await;
        assert_eq!(everything.len(), 11);
        for size in [1, 2, 3, 4, 10] {
            assert_eq!(
                walk(&rig, &alice(), TaskQuery::new(), size).await,
                everything,
                "page size {size}"
            );
        }
        for (state, expected) in [
            (TaskState::Failed, &failed),
            (TaskState::Canceled, &canceled),
            (TaskState::Completed, &made),
        ] {
            let mut got = walk(&rig, &alice(), with_status(state.clone()), 1).await;
            got.sort();
            let mut want = expected.clone();
            want.sort();
            assert_eq!(got, want, "{state:?} one at a time");
        }
        worker.stop().await;
    }

    #[tokio::test]
    async fn a_caller_never_sees_another_callers_tasks_counts_or_cursors() {
        let rig = Rig::new();
        let worker = rig.worker();
        for i in 0..3 {
            let t = submit(&rig, &alice(), &format!("a{i}"), "shared-ctx").await;
            wait_state(&rig, &alice(), &t.id, TaskState::Completed).await;
        }
        let bobs = submit(&rig, &bob(), "b", "shared-ctx").await;
        wait_state(&rig, &bob(), &bobs.id, TaskState::Completed).await;

        let theirs = listed(&rig, &bob(), &TaskQuery::new()).await;
        assert_eq!(ids(&theirs), vec![bobs.id.clone()]);
        assert_eq!(theirs.total_size, 1);
        let mut ctx = TaskQuery::new();
        ctx.context_id = Some("shared-ctx".into());
        assert_eq!(listed(&rig, &bob(), &ctx).await.tasks.len(), 1);
        assert_eq!(listed(&rig, &alice(), &ctx).await.tasks.len(), 3);
        // The anonymous caller is a subject of its own.
        assert!(
            listed(&rig, &Caller::anonymous(), &TaskQuery::new())
                .await
                .tasks
                .is_empty()
        );

        // Alice's cursor is refused for Bob, and a forged position stays inside the forger's tasks.
        let mut q = TaskQuery::new();
        q.page_size = 1;
        let token = listed(&rig, &alice(), &q)
            .await
            .next_page_token
            .expect("more");
        q.page_token = Some(token);
        let err = rig.backend.list(&bob(), &q).await.unwrap_err();
        assert!(matches!(err, BackendError::InvalidParams(m) if m == "invalid page token"));
        let mut forged = TaskQuery::new();
        forged.page_token = Some(PageToken::encode(
            &bob(),
            &TaskQuery::new(),
            chrono::Utc::now() + chrono::Duration::hours(24),
            &RunId::new().to_string(),
        ));
        let page = listed(&rig, &bob(), &forged).await;
        assert!(
            page.tasks.iter().all(|t| t.id == bobs.id),
            "only Bob's own task can come back"
        );
        // A token with an id that is no run id is refused the same way.
        let mut bad = TaskQuery::new();
        bad.page_token = Some(PageToken::encode(
            &bob(),
            &TaskQuery::new(),
            chrono::Utc::now(),
            "not-a-uuid",
        ));
        assert!(matches!(
            rig.backend.list(&bob(), &bad).await.unwrap_err(),
            BackendError::InvalidParams(_)
        ));
        worker.stop().await;
    }

    #[tokio::test]
    async fn another_agents_runs_in_the_same_store_are_not_listed() {
        let store: DynStore = Arc::new(MemoryStore::new());
        let ours = Rig::over_as(store.clone(), "listing-ours");
        let theirs = Rig::over_as(store, "listing-theirs");
        let worker = theirs.worker();
        let t = submit(&theirs, &alice(), "x", "ctx").await;
        wait_state(&theirs, &alice(), &t.id, TaskState::Completed).await;
        assert!(
            listed(&ours, &alice(), &TaskQuery::new())
                .await
                .tasks
                .is_empty()
        );
        assert_eq!(
            listed(&theirs, &alice(), &TaskQuery::new())
                .await
                .tasks
                .len(),
            1
        );
        worker.stop().await;
    }
}

// ------------------------------------------------------------------ push notifications

mod push {
    use adam_cell::Cell;
    use std::sync::atomic::{AtomicU16, Ordering};

    use a2a::{
        AuthenticationInfo, SendMessageConfiguration, SendMessageRequest, SendMessageResponse,
        TaskPushNotificationConfig,
    };
    use a2a_client::A2AClientFactory;
    use a2a_client::agent_card::AgentCardResolver;
    use a2a_client::auth::AuthInterceptor;
    use adam_a2a::ServerOptions;
    use adam_a2a::push::{PushDeliveryOptions, PushPolicy, PushSupport};
    use secrecy::SecretString;

    use super::*;

    struct Webhook {
        port: u16,
        status: Arc<AtomicU16>,
        bodies: Arc<Cell<Vec<(u16, Value)>>>,
    }

    impl Webhook {
        async fn start() -> Self {
            let status = Arc::new(AtomicU16::new(200));
            let bodies = Arc::new(Cell::new(Vec::new()));
            let (s, b) = (status.clone(), bodies.clone());
            let app = axum::Router::new().route(
                "/hook",
                axum::routing::post(move |body: axum::body::Bytes| {
                    let (s, b) = (s.clone(), b.clone());
                    async move {
                        let code = s.load(Ordering::SeqCst);
                        let value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                        b.with(|state| state.push((code, value)));
                        axum::http::StatusCode::from_u16(code).unwrap()
                    }
                }),
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            });
            Self {
                port,
                status,
                bodies,
            }
        }

        fn url(&self) -> String {
            format!("http://127.0.0.1:{}/hook", self.port)
        }

        fn requests(&self) -> usize {
            self.bodies.read(|state| state.len())
        }

        fn accepted(&self) -> Vec<String> {
            self.bodies.read(|inner| {
                inner
                    .iter()
                    .filter(|(code, _)| (200..300).contains(code))
                    .map(|(_, v)| {
                        if let Some(s) = v.get("statusUpdate") {
                            format!("status:{}", s["status"]["state"].as_str().unwrap_or("?"))
                        } else if let Some(a) = v.get("artifactUpdate") {
                            format!(
                                "artifact:{}",
                                a["artifact"]["parts"][0]["text"].as_str().unwrap_or("?")
                            )
                        } else {
                            "other".to_owned()
                        }
                    })
                    .collect()
            })
        }
    }

    /// One replica: a server over its own runtime and backend, the push loop, and a worker.
    struct Replica {
        addr: std::net::SocketAddr,
        server: tokio::task::JoinHandle<()>,
        delivery: Option<(
            tokio::sync::oneshot::Sender<()>,
            tokio::task::JoinHandle<()>,
        )>,
        worker: Option<Worker>,
        rig: Rig,
    }

    impl Replica {
        async fn start(rig: Rig, hook: &Webhook) -> Self {
            let policy = PushPolicy::new([format!("127.0.0.1:{}", hook.port)])
                .unwrap()
                .allow_private_addresses(true);
            // The durable store: configs and delivery progress live beside the runs.
            let push = PushSupport::new(Arc::new(rig.backend.push_store()), policy);
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let card = AgentCardConfig::new(
                "scripted",
                "Scripted test agent",
                format!("http://{addr}/").parse().unwrap(),
                "0.1.0",
            );
            let app = A2aServer::router_with_options(
                card,
                Arc::new(rig.backend.clone()),
                AuthConfig::BearerTokens(vec![SecretString::from("t0")]),
                ServerOptions::default()
                    .with_standard(true)
                    .with_push(push.clone()),
            );
            let server = tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            });
            let options = PushDeliveryOptions::new()
                .with_poll_interval(Duration::from_millis(10))
                .with_backoff(Duration::from_millis(10), Duration::from_millis(40))
                .with_give_up_after(Duration::from_secs(60));
            let deliverer = push
                .deliverer(Arc::new(rig.backend.clone()), options)
                .unwrap();
            let (stop, rx) = tokio::sync::oneshot::channel::<()>();
            let handle = tokio::spawn(async move {
                deliverer
                    .run(async {
                        let _ = rx.await;
                    })
                    .await;
            });
            let worker = Some(rig.worker());
            Self {
                addr,
                server,
                delivery: Some((stop, handle)),
                worker,
                rig,
            }
        }

        /// What a crash or a deploy does: the loop, the worker and the server stop.
        async fn stop(mut self) -> Rig {
            if let Some((stop, handle)) = self.delivery.take() {
                let _ = stop.send(());
                let _ = handle.await;
            }
            if let Some(worker) = self.worker.take() {
                worker.stop().await;
            }
            self.server.abort();
            self.rig
        }

        async fn client(&self) -> a2a_client::A2AClient<Box<dyn a2a_client::Transport>> {
            let card = AgentCardResolver::new(None)
                .resolve(&format!("http://{}", self.addr))
                .await
                .unwrap();
            A2AClientFactory::builder()
                .with_interceptor(Arc::new(AuthInterceptor::bearer("t0")))
                .build()
                .create_from_card(&card)
                .await
                .unwrap()
        }
    }

    fn request(text: &str, task_id: Option<&str>, hook: Option<&Webhook>) -> SendMessageRequest {
        let mut message = user(text);
        message.message_id = format!("m-{}", RunId::new());
        message.task_id = task_id.map(str::to_owned);
        SendMessageRequest {
            message,
            configuration: Some(SendMessageConfiguration {
                accepted_output_modes: None,
                task_push_notification_config: hook.map(|h| TaskPushNotificationConfig {
                    url: h.url(),
                    id: None,
                    task_id: String::new(),
                    token: Some("tok-1".into()),
                    authentication: Some(AuthenticationInfo {
                        scheme: "Bearer".into(),
                        credentials: Some("cred-1".into()),
                    }),
                    tenant: None,
                }),
                history_length: None,
                return_immediately: Some(true),
            }),
            metadata: None,
            tenant: None,
        }
    }

    async fn until(what: &str, mut ok: impl FnMut() -> bool) {
        for _ in 0..1000 {
            if ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out waiting for {what}");
    }

    #[tokio::test]
    async fn notifications_survive_a_restart_because_the_store_keeps_the_configs_and_the_progress()
    {
        restart_scenario(Arc::new(MemoryStore::new()), "scripted").await;
    }

    /// The same, over PostgreSQL: the configs, the pending event and the version live in the database.
    #[tokio::test]
    async fn notifications_survive_a_restart_over_postgres_too() {
        let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
            return;
        };
        let store = adam_store_postgres::PgStore::connect(&url)
            .await
            .expect("connect to postgres");
        adam_core::Store::migrate(&store).await.expect("migrate");
        let agent = format!("push-restart-{}", RunId::new().0.simple());
        restart_scenario(Arc::new(store), &agent).await;
    }

    async fn restart_scenario(store: DynStore, agent: &str) {
        let hook = Webhook::start().await;
        hook.status.store(503, Ordering::SeqCst); // the webhook is down

        let first = Replica::start(Rig::over_as(store.clone(), agent), &hook).await;
        let client = first.client().await;
        let SendMessageResponse::Task(task) = client
            .send_message(&request("[input] pick [slow]", None, Some(&hook)))
            .await
            .unwrap()
        else {
            panic!("expected a task")
        };
        // The task reaches `input-required` while the webhook keeps failing.
        wait_state(&first.rig, &alice(), &task.id, TaskState::InputRequired).await;
        until("a failed attempt", || hook.requests() >= 2).await;
        assert!(hook.accepted().is_empty());
        // Replica 1 goes away (loop, worker, server); a new one starts over the same store.
        first.stop().await;
        let state = store
            .push_list(RunId(task.id.parse().unwrap()))
            .await
            .unwrap()
            .remove(0);
        assert_eq!(
            state.state,
            adam_core::PushState::Active,
            "the config outlived the process"
        );
        assert!(state.attempts >= 1, "and so did the record of the failures");
        assert!(
            state.cursor["pending"].is_object(),
            "and the event that was not delivered"
        );

        hook.status.store(200, Ordering::SeqCst); // the webhook is back
        let second = Replica::start(Rig::over_as(store.clone(), agent), &hook).await;
        until("the pending event", || {
            hook.accepted()
                .iter()
                .any(|l| l == "status:TASK_STATE_INPUT_REQUIRED")
                || hook
                    .accepted()
                    .iter()
                    .any(|l| l == "status:TASK_STATE_WORKING")
        })
        .await;
        until("input-required", || {
            hook.accepted()
                .last()
                .is_some_and(|l| l == "status:TASK_STATE_INPUT_REQUIRED")
        })
        .await;

        // The follow-up completes the task; the webhook hears the artifact, then the end.
        let client = second.client().await;
        client
            .send_message(&request("blue", Some(&task.id), None))
            .await
            .unwrap();
        wait_state(&second.rig, &alice(), &task.id, TaskState::Completed).await;
        until("completion", || {
            hook.accepted()
                .last()
                .is_some_and(|l| l == "status:TASK_STATE_COMPLETED")
        })
        .await;
        // The deliverer tells the webhook what the task is, not every step it took: the resumed
        // task is `working` for as long as it takes to answer, and a round may or may not land in
        // that window. So at most one `working` sits between input-required and the artifact.
        let heard = hook.accepted();
        let input = heard
            .iter()
            .rposition(|l| l == "status:TASK_STATE_INPUT_REQUIRED")
            .unwrap_or_else(|| panic!("input-required was never heard: {heard:?}"));
        let after: Vec<&str> = heard[input + 1..].iter().map(String::as_str).collect();
        assert!(
            after == ["artifact:blue", "status:TASK_STATE_COMPLETED"]
                || after
                    == [
                        "status:TASK_STATE_WORKING",
                        "artifact:blue",
                        "status:TASK_STATE_COMPLETED",
                    ],
            "{heard:?}"
        );
        // Before it, only the state the task had while the webhook was down.
        assert!(
            heard[..input]
                .iter()
                .all(|l| l == "status:TASK_STATE_WORKING"),
            "{heard:?}"
        );
        // Nothing was delivered twice: the same label next to itself would be a repeat (a label
        // alone cannot say so: `working` is heard before and after the pause, as two events).
        assert!(
            heard.windows(2).all(|w| w[0] != w[1]),
            "nothing was delivered twice: {heard:?}"
        );
        // The terminal state ended the config.
        let id = RunId(task.id.parse().unwrap());
        let mut done = false;
        for _ in 0..300 {
            if store.push_list(id).await.unwrap()[0].state == adam_core::PushState::Done {
                done = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(done, "the config is done once the task is terminal");
        second.stop().await;
    }

    #[tokio::test]
    async fn two_replicas_deliver_each_event_once_and_a_purged_task_takes_its_configs() {
        let hook = Webhook::start().await;
        let store: DynStore = Arc::new(MemoryStore::new());
        let a = Replica::start(Rig::over(store.clone()), &hook).await;
        let b = Replica::start(Rig::over(store.clone()), &hook).await;
        let client = a.client().await;
        let SendMessageResponse::Task(task) = client
            .send_message(&request("one shot [slow]", None, Some(&hook)))
            .await
            .unwrap()
        else {
            panic!("expected a task")
        };
        wait_state(&a.rig, &alice(), &task.id, TaskState::Completed).await;
        until("the end", || {
            hook.accepted()
                .last()
                .is_some_and(|l| l == "status:TASK_STATE_COMPLETED")
        })
        .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        let heard = hook.accepted();
        let completed = heard
            .iter()
            .filter(|l| *l == "status:TASK_STATE_COMPLETED")
            .count();
        let artifacts = heard.iter().filter(|l| l.starts_with("artifact:")).count();
        assert_eq!(
            (completed, artifacts),
            (1, 1),
            "leases keep replicas from repeating each other: {heard:?}"
        );
        let id = RunId(task.id.parse().unwrap());
        assert_eq!(store.push_list(id).await.unwrap().len(), 1);
        a.stop().await;
        b.stop().await;
        // Retention removes the run, and the config with it.
        let cutoff = adam_core::store::now() + jiff::SignedDuration::from_secs(5);
        assert!(store.purge_finished("scripted", cutoff).await.unwrap() >= 1);
        assert!(store.push_list(id).await.unwrap().is_empty());
    }
}
