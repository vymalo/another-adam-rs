//! `approvals/v1` on the A2A backend: a call that waits for the person is shown as data to a request
//! that activated the extension, and only an answer that names that very call lets it run.
//!
//! A real `LlmAgent` with a hook that asks, on a real `Runtime`. Run against `MemoryStore` always and
//! against PostgreSQL when `ADAM_TEST_POSTGRES_URL` is set.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use a2a::{Message, Part, PartContent, Role, Task, TaskState, TaskStatus};
use adam_a2a::{
    APPROVAL_ANSWER_MEDIA_TYPE, APPROVAL_MEDIA_TYPE, APPROVALS_EXTENSION, BackendError, Caller,
    STEER_EXTENSION, THREAD_TOOLS_EXTENSION, TaskBackend, TaskEvent,
};
use adam_a2a_runtime::{
    APPROVAL_NOT_WAITING, APPROVAL_PENDING, RuntimeTaskBackend, vymalo_inbound,
};
use adam_core::{DynStore, MemoryStore, RunId};
use adam_llm_agent::{
    Decision, HookResult, HookedCall, LlmAgent, Plugin, StepIo, Tool, ToolCtx, ToolError,
    ToolOutput,
};
use adam_model::{MockModel, ToolCall, ToolSpec};
use adam_runtime::{BroadcastSink, Runtime};
use async_trait::async_trait;
use base64::Engine as _;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};

async fn stores() -> Vec<(&'static str, DynStore)> {
    let mut all: Vec<(&'static str, DynStore)> = vec![("memory", Arc::new(MemoryStore::new()))];
    if let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") {
        let store = adam_store_postgres::PgStore::connect(&url)
            .await
            .expect("connect to postgres");
        adam_core::Store::migrate(&store).await.expect("migrate");
        all.push(("postgres", Arc::new(store)));
    }
    all
}

fn uniq(prefix: &str) -> String {
    format!("{prefix}-{}", RunId::new())
}

/// Asks the person to approve every call of `effect`.
struct Asks;

impl Plugin for Asks {
    fn name(&self) -> &str {
        "asks"
    }

    fn before_tool(&self, call: &mut HookedCall<'_>) -> HookResult {
        Ok(if call.tool == "effect" {
            Decision::Ask("may I write the file?".into())
        } else {
            Decision::Continue
        })
    }
}

/// The side effect: counts its runs.
struct Effect(Arc<AtomicUsize>);

#[async_trait]
impl Tool for Effect {
    fn spec(&self) -> ToolSpec {
        spec("effect")
    }

    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.0.fetch_add(1, SeqCst);
        Ok(ToolOutput::text("written"))
    }
}

/// Waits to be let through.
#[derive(Default)]
struct Gate {
    reached: Notify,
    release: Notify,
}

struct Waits(Arc<Gate>);

#[async_trait]
impl Tool for Waits {
    fn spec(&self) -> ToolSpec {
        spec("waits")
    }

    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.0.reached.notify_one();
        self.0.release.notified().await;
        Ok(ToolOutput::text("released"))
    }
}

fn spec(name: &str) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: name.into(),
        parameters: json!({"type": "object"}),
    }
}

fn call(id: &str, name: &str, arguments: Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments,
        ..Default::default()
    }
}

struct Rig {
    mock: Arc<MockModel>,
    runs: Arc<AtomicUsize>,
    gate: Arc<Gate>,
    store: DynStore,
    agent: LlmAgent,
    name: String,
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
            .expect("worker stops in time")
            .expect("worker task");
    }
}

impl Rig {
    fn new(store: &DynStore, io: StepIo) -> Self {
        let name = uniq("approvals");
        let mock = Arc::new(MockModel::new());
        let runs = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Gate::default());
        let agent = LlmAgent::builder(&name, mock.clone(), "m")
            .tool(Effect(runs.clone()))
            .tool(Waits(gate.clone()))
            .plugin(Asks)
            .step_io(io)
            .build();
        Self {
            mock,
            runs,
            gate,
            store: store.clone(),
            agent,
            name,
        }
    }

    /// A process of the agent: its backend and its worker, with nothing in memory from another.
    fn process(&self) -> (RuntimeTaskBackend, Worker) {
        let events = BroadcastSink::default();
        let runtime = Runtime::builder(self.store.clone())
            .agent(self.agent.clone())
            .event_sink(events.clone())
            .poll_interval(Duration::from_millis(10))
            .build();
        let (stop, rx) = oneshot::channel::<()>();
        let worker = runtime.clone();
        let handle = tokio::spawn(async move {
            let _ = worker
                .run_worker(async {
                    let _ = rx.await;
                })
                .await;
        });
        let backend = RuntimeTaskBackend::new(runtime, events, self.name.clone())
            .with_poll_interval(Duration::from_millis(10))
            .with_inbound(vymalo_inbound);
        (backend, Worker { stop, handle })
    }

    fn ran(&self) -> usize {
        self.runs.load(SeqCst)
    }
}

fn plain(who: &str) -> Caller {
    Caller::new(format!("token-{who}"))
}

fn active(who: &str) -> Caller {
    plain(who).with_extensions([APPROVALS_EXTENSION, STEER_EXTENSION])
}

fn says(text: &str) -> Message {
    Message::new(Role::User, vec![Part::text(text)])
}

fn answers(call_id: &str, decision: Value) -> Message {
    let data = json!({"callId": call_id, "decision": decision});
    Message::new(
        Role::User,
        vec![Part::data(data).with_media_type(APPROVAL_ANSWER_MEDIA_TYPE)],
    )
}

fn allows(call_id: &str) -> Message {
    answers(call_id, json!({"type": "allow"}))
}

fn ask_of(status: &TaskStatus) -> Option<Value> {
    status.message.as_ref()?.parts.iter().find_map(|part| {
        match (&part.content, part.media_type.as_deref()) {
            (PartContent::Data(data), Some(APPROVAL_MEDIA_TYPE)) => Some(data.clone()),
            _ => None,
        }
    })
}

fn text_of(status: &TaskStatus) -> String {
    status
        .message
        .as_ref()
        .and_then(|m| m.text())
        .unwrap_or_default()
        .to_owned()
}

async fn wait_state(
    backend: &RuntimeTaskBackend,
    who: &Caller,
    id: &str,
    state: TaskState,
) -> Task {
    for _ in 0..2000 {
        let task = backend.get(who, id).await.expect("get").expect("the task");
        if task.status.state == state {
            return task;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("task {id} never reached {state:?}");
}

/// The task of `who`, parked on the call `c1` of `effect`.
async fn asked(backend: &RuntimeTaskBackend, who: &Caller) -> Task {
    let task = backend
        .submit(who.clone(), says("write it"), None, None)
        .await
        .unwrap();
    wait_state(backend, who, &task.id, TaskState::InputRequired).await
}

async fn send(
    backend: &RuntimeTaskBackend,
    who: &Caller,
    message: Message,
    task: &Task,
) -> Result<Task, BackendError> {
    backend
        .submit(
            who.clone(),
            message,
            Some(task.id.clone()),
            Some(task.context_id.clone()),
        )
        .await
}

fn refused_with(result: Result<Task, BackendError>, reason: &str) -> bool {
    matches!(result, Err(BackendError::InvalidParams(why)) if why == reason)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_active_client_sees_the_call_and_its_allow_runs_it_once() {
    for (backend_name, store) in stores().await {
        let rig = Rig::new(&store, StepIo::default());
        rig.mock
            .push_tool_calls(vec![call("c1", "effect", json!({"path": "a.txt"}))])
            .push_text("done");
        let who = uniq("alice");
        let (backend, worker) = rig.process();
        let task = asked(&backend, &active(&who)).await;
        assert_eq!(
            ask_of(&task.status),
            Some(json!({
                "callId": "c1",
                "tool": "effect",
                "question": "may I write the file?",
                "arguments": {"path": "a.txt"},
                "argumentsCut": false,
            })),
            "{backend_name}"
        );

        // A client that did not activate it reads the words alone, under another message id.
        let words = backend.get(&plain(&who), &task.id).await.unwrap().unwrap();
        assert_eq!(ask_of(&words.status), None);
        assert_eq!(text_of(&words.status), text_of(&task.status));
        assert_ne!(
            words.status.message.unwrap().message_id,
            task.status.message.clone().unwrap().message_id
        );

        let allow = allows("c1");
        let answered = send(&backend, &active(&who), allow.clone(), &task)
            .await
            .unwrap();
        assert_eq!(answered.status.state, TaskState::Working);
        wait_state(&backend, &active(&who), &task.id, TaskState::Completed).await;
        // The same message again is the same answer; another one is late.
        let again = send(&backend, &active(&who), allow, &task).await.unwrap();
        assert_eq!(again.status.state, TaskState::Completed);
        assert!(refused_with(
            send(&backend, &active(&who), allows("c1"), &task).await,
            APPROVAL_NOT_WAITING
        ));
        worker.stop().await;
        assert_eq!(rig.ran(), 1, "{backend_name}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_but_the_answer_to_that_call_runs_it() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new(&store, StepIo::default());
    rig.mock
        .push_tool_calls(vec![call("c1", "effect", json!({}))])
        .push_text("left alone");
    let who = uniq("alice");
    let (backend, worker) = rig.process();
    let task = asked(&backend, &active(&who)).await;

    for id in ["c2", "", "C1", "c1 "] {
        assert!(
            refused_with(
                send(&backend, &active(&who), allows(id), &task).await,
                APPROVAL_NOT_WAITING
            ),
            "{id:?}"
        );
    }
    for text in [
        "yes",
        "ok",
        r#"{"callId":"c1","decision":{"type":"allow"}}"#,
    ] {
        assert!(
            refused_with(
                send(&backend, &active(&who), says(text), &task).await,
                APPROVAL_PENDING
            ),
            "{text}"
        );
        // Without the task's id the message would join the open task of its context.
        let joined = backend
            .submit(
                active(&who),
                says(text),
                None,
                Some(task.context_id.clone()),
            )
            .await;
        assert!(refused_with(joined, APPROVAL_PENDING), "{text}");
    }
    // Another person, a request that did not activate it, and an agent that signs for the person.
    assert!(matches!(
        send(&backend, &active("mallory"), allows("c1"), &task).await,
        Err(BackendError::TaskNotFound(_))
    ));
    assert!(matches!(
        send(&backend, &plain(&who), allows("c1"), &task).await,
        Err(BackendError::InvalidParams(_))
    ));
    let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(json!({"caller": "ask:1", "depth": 1}).to_string());
    let mut agents = allows("c1");
    agents.metadata = Some(std::collections::HashMap::from([(
        THREAD_TOOLS_EXTENSION.to_owned(),
        json!({"url": "http://o/thread-tools/t/mcp", "token": format!("a.{claims}.c"),
               "expiresAt": "2999-01-01T00:00:00Z"}),
    )]));
    assert!(refused_with(
        send(&backend, &active(&who), agents, &task).await,
        APPROVAL_NOT_WAITING
    ));

    let still = backend.get(&active(&who), &task.id).await.unwrap().unwrap();
    assert!(ask_of(&still.status).is_some(), "it still waits");
    let refuse = answers("c1", json!({"type": "refuse", "reason": "not that file"}));
    send(&backend, &active(&who), refuse, &task).await.unwrap();
    wait_state(&backend, &active(&who), &task.id, TaskState::Completed).await;
    worker.stop().await;
    assert_eq!(rig.ran(), 0);
    let last = format!("{:?}", rig.mock.requests().last().unwrap().messages);
    assert!(last.contains("not that file"), "{last}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_client_without_it_still_answers_in_words() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new(&store, StepIo::default());
    rig.mock
        .push_tool_calls(vec![call("c1", "effect", json!({}))])
        .push_text("done");
    let who = uniq("alice");
    let (backend, worker) = rig.process();
    let task = asked(&backend, &plain(&who)).await;
    assert_eq!(ask_of(&task.status), None);
    send(&backend, &plain(&who), says("yes"), &task)
        .await
        .unwrap();
    wait_state(&backend, &plain(&who), &task.id, TaskState::Completed).await;
    worker.stop().await;
    assert_eq!(rig.ran(), 1);
}

/// The words were sent while the task worked, before the call was asked about: they are the
/// person's next message, never its answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn words_sent_before_the_ask_do_not_answer_it() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new(&store, StepIo::default());
    rig.mock
        .push_tool_calls(vec![
            call("w1", "waits", json!({})),
            call("c1", "effect", json!({})),
        ])
        .push_tool_calls(vec![call("c1b", "effect", json!({}))])
        .push_text("done");
    let who = uniq("alice");
    let (backend, worker) = rig.process();
    let task = backend
        .submit(active(&who), says("write it"), None, None)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(20), rig.gate.reached.notified())
        .await
        .expect("the tool runs");
    send(&backend, &active(&who), says("ok"), &task)
        .await
        .unwrap();
    rig.gate.release.notify_one();
    let mut id = String::new();
    // The two calls ran beside each other, so the first ask may be of the second turn.
    for _ in 0..500 {
        let now = backend.get(&active(&who), &task.id).await.unwrap().unwrap();
        if let Some(ask) = ask_of(&now.status) {
            id = ask["callId"].as_str().unwrap().to_owned();
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert!(!id.is_empty(), "the call is asked about");
    assert_eq!(rig.ran(), 0, "the words did not allow it");
    send(&backend, &active(&who), allows(&id), &task)
        .await
        .unwrap();
    for _ in 0..500 {
        if rig.ran() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    worker.stop().await;
    assert_eq!(rig.ran(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ask_survives_a_restart() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new(&store, StepIo::default());
    rig.mock
        .push_tool_calls(vec![call("c1", "effect", json!({"n": 1}))])
        .push_text("done");
    let who = uniq("alice");
    let (backend, worker) = rig.process();
    let task = asked(&backend, &active(&who)).await;
    worker.stop().await;
    drop(backend);

    let (backend, worker) = rig.process();
    let after = backend.get(&active(&who), &task.id).await.unwrap().unwrap();
    assert_eq!(ask_of(&after.status), ask_of(&task.status));
    send(&backend, &active(&who), allows("c1"), &task)
        .await
        .unwrap();
    wait_state(&backend, &active(&who), &task.id, TaskState::Completed).await;
    worker.stop().await;
    assert_eq!(rig.ran(), 1);
}

/// A model that names two calls alike: a late answer to the first must not decide the second, so
/// the second is asked about in words.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_id_asked_about_twice_is_not_answered_by_id_the_second_time() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new(&store, StepIo::default());
    rig.mock
        .push_tool_calls(vec![call("c1", "effect", json!({"n": 1}))])
        .push_tool_calls(vec![call("c1", "effect", json!({"n": 2}))])
        .push_text("done");
    let who = uniq("alice");
    let (backend, worker) = rig.process();
    let task = asked(&backend, &active(&who)).await;
    let refuse = answers("c1", json!({"type": "refuse"}));
    send(&backend, &active(&who), refuse, &task).await.unwrap();
    let second = wait_state(&backend, &active(&who), &task.id, TaskState::InputRequired).await;
    assert_eq!(ask_of(&second.status), None);
    assert!(refused_with(
        send(&backend, &active(&who), allows("c1"), &task).await,
        APPROVAL_NOT_WAITING
    ));
    assert_eq!(rig.ran(), 0);
    worker.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_is_masked_or_too_large_is_said_and_no_secret_is_shown() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let io = StepIo::default().redact(|t| t.replace("hunter2", "[masked]"));
    for (arguments, shown) in [
        (json!({"key": "hunter2"}), Some(json!({"key": "[masked]"}))),
        (json!({"body": "x".repeat(17 * 1024)}), None),
    ] {
        let rig = Rig::new(&store, io.clone());
        rig.mock
            .push_tool_calls(vec![call("c1", "effect", arguments)]);
        let who = uniq("alice");
        let (backend, worker) = rig.process();
        let task = asked(&backend, &active(&who)).await;
        worker.stop().await;
        let ask = ask_of(&task.status).unwrap();
        assert_eq!(ask.get("arguments"), shown.as_ref());
        assert_eq!(ask["argumentsCut"], json!(true));
    }
}

/// A subscriber that activated it is sent the part with the change of state, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_subscriber_is_sent_the_ask() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new(&store, StepIo::default());
    rig.mock
        .push_tool_calls(vec![call("w1", "waits", json!({}))])
        .push_tool_calls(vec![call("c1", "effect", json!({}))])
        .push_text("done");
    let who = uniq("alice");
    let (backend, worker) = rig.process();
    let task = backend
        .submit(active(&who), says("write it"), None, None)
        .await
        .unwrap();
    rig.gate.reached.notified().await;
    let mut asks = Vec::new();
    for caller in [active(&who), plain(&who)] {
        let mut events = backend.subscribe(&caller, &task.id);
        asks.push(tokio::spawn(async move {
            let mut seen = Vec::new();
            while let Some(Ok(event)) = events.next().await {
                if let TaskEvent::Status(update) = event
                    && update.status.state == TaskState::InputRequired
                {
                    seen.push(ask_of(&update.status));
                }
            }
            seen
        }));
    }
    // Both subscriptions are attached before the tool goes on.
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.gate.release.notify_one();
    let mut seen = Vec::new();
    for ask in asks {
        seen.push(
            tokio::time::timeout(Duration::from_secs(20), ask)
                .await
                .expect("the stream ends when the task waits")
                .unwrap(),
        );
    }
    worker.stop().await;
    assert_eq!(seen[0].len(), 1, "{seen:?}");
    assert_eq!(seen[0][0].as_ref().unwrap()["callId"], "c1");
    assert_eq!(seen[1], vec![None]);
}

/// An agent that limits the wait says when it ends, and past it the task goes on by itself: a
/// late answer runs nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_ask_says_when_it_expires_and_the_task_goes_on_after_it() {
    for (backend_name, store) in stores().await {
        let mut rig = Rig::new(&store, StepIo::default());
        rig.agent = LlmAgent::builder(&rig.name, rig.mock.clone(), "m")
            .tool(Effect(rig.runs.clone()))
            .plugin(Asks)
            .approval_limit(Duration::from_secs(2))
            .build();
        rig.mock
            .push_tool_calls(vec![call("c1", "effect", json!({"path": "a.txt"}))])
            .push_text("done");
        let who = uniq("alice");
        let (backend, worker) = rig.process();
        let task = asked(&backend, &active(&who)).await;
        let ask = ask_of(&task.status).expect("the ask");
        let expires: adam_core::time::Timestamp = ask["expiresAt"]
            .as_str()
            .expect("when it expires")
            .parse()
            .expect("a timestamp");
        assert!(expires > adam_core::store::now(), "{ask}");
        wait_state(&backend, &active(&who), &task.id, TaskState::Completed).await;
        assert!(adam_core::store::now() >= expires);
        assert!(refused_with(
            send(&backend, &active(&who), allows("c1"), &task).await,
            APPROVAL_NOT_WAITING
        ));
        worker.stop().await;
        assert_eq!(rig.ran(), 0, "{backend_name}");
    }
}
