//! Several calls in one reply, some of which need the person's yes (ADR 0050 decision 12, ADR 0049):
//! the ones that ask are asked one after another in the model's order, each with its own answer;
//! a no ends only that call; the calls that need no yes run together as before; a restart in the
//! middle keeps every answer and runs no call twice; a stop ends the rest.
//!
//! The tool here, `write`, declares a write of its `path`, so writes to different paths could run
//! together: the case that used to be refused with "call the tool alone".
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{
    Conversation, Decision, HookResult, HookedCall, LlmAgent, LlmAgentBuilder, Plugin, Tool,
    ToolAccess, ToolCtx, ToolError, ToolOutput, approval_step, user_message,
};
use adam_model::{Message, MockModel, ToolCall, ToolSpec};
use adam_runtime::{RunView, Runtime, RuntimeBuilder};
use adam_store_testkit::fault::{FaultyStore, Method};
use async_trait::async_trait;
use serde_json::{Value, json};

fn call(id: &str, name: &str, args: Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: args,
        ..Default::default()
    }
}

fn spec(name: &str) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: format!("the {name} tool"),
        parameters: json!({"type": "object"}),
    }
}

/// Writes its `path`: what the call shares with the others is that path, so two writes of
/// different paths run together, and each is counted by path.
struct Write {
    ran: Arc<Cell<Vec<String>>>,
}

#[async_trait]
impl Tool for Write {
    fn spec(&self) -> ToolSpec {
        spec("write")
    }

    fn access(&self, args: &Value) -> ToolAccess {
        ToolAccess::writes(args.get("path").and_then(Value::as_str).unwrap_or("."))
    }

    async fn call(&self, _ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let path = args["path"].as_str().unwrap_or("?").to_owned();
        self.ran.with(|ran| ran.push(path.clone()));
        Ok(ToolOutput::text(format!("wrote {path}")))
    }
}

/// Reads its `path`: runs beside the writes of other paths and asks nobody.
struct Read {
    ran: Arc<AtomicUsize>,
}

#[async_trait]
impl Tool for Read {
    fn spec(&self) -> ToolSpec {
        spec("read")
    }

    fn access(&self, args: &Value) -> ToolAccess {
        ToolAccess::reads(args.get("path").and_then(Value::as_str).unwrap_or("."))
    }

    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.ran.fetch_add(1, SeqCst);
        Ok(ToolOutput::text("read-out"))
    }
}

/// Asks a person to approve every call of `write`, and counts how often it was asked.
struct AsksForWrite {
    asked: Arc<AtomicUsize>,
}

impl Plugin for AsksForWrite {
    fn name(&self) -> &str {
        "asks"
    }

    fn asks_about(&self, tool: &str) -> bool {
        tool == "write"
    }

    fn before_tool(&self, call: &mut HookedCall<'_>) -> HookResult {
        if call.tool != "write" {
            return Ok(Decision::Continue);
        }
        self.asked.fetch_add(1, SeqCst);
        Ok(Decision::Ask(format!(
            "may I write {}?",
            call.arguments["path"].as_str().unwrap_or("?")
        )))
    }
}

struct Rig {
    mock: Arc<MockModel>,
    asked: Arc<AtomicUsize>,
    ran: Arc<Cell<Vec<String>>>,
    reads: Arc<AtomicUsize>,
}

impl Rig {
    fn new() -> Self {
        Self {
            mock: Arc::new(MockModel::new()),
            asked: Arc::new(AtomicUsize::new(0)),
            ran: Arc::new(Cell::new(Vec::new())),
            reads: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn agent(&self) -> LlmAgent {
        self.builder().build()
    }

    fn builder(&self) -> LlmAgentBuilder {
        LlmAgent::builder("llm", self.mock.clone(), "test-model")
            .max_parallel(4)
            .tool(Write {
                ran: self.ran.clone(),
            })
            .tool(Read {
                ran: self.reads.clone(),
            })
            .plugin(AsksForWrite {
                asked: self.asked.clone(),
            })
    }

    fn written(&self) -> Vec<String> {
        self.ran.get().clone()
    }

    /// One reply of three writes to different paths: the calls of one segment.
    fn three_writes(&self) {
        self.mock
            .push_tool_calls(vec![
                call("w1", "write", json!({"path": "a.txt"})),
                call("w2", "write", json!({"path": "b.txt"})),
                call("w3", "write", json!({"path": "c.txt"})),
            ])
            .push_text("done");
    }
}

fn runtime(store: &DynStore, agent: &LlmAgent, worker: &str) -> Runtime {
    runtime_with(store, agent, worker, |b| b)
}

fn runtime_with(
    store: &DynStore,
    agent: &LlmAgent,
    worker: &str,
    f: impl FnOnce(RuntimeBuilder) -> RuntimeBuilder,
) -> Runtime {
    f(Runtime::builder(store.clone())
        .agent(agent.clone())
        .worker_id(worker)
        .poll_interval(Duration::from_millis(20))
        .lease_ttl(Duration::from_secs(10)))
    .build()
}

struct Worker {
    stop: tokio::sync::oneshot::Sender<()>,
    handle: tokio::task::JoinHandle<Result<(), adam_runtime::RuntimeError>>,
}

fn spawn_worker(rt: &Runtime) -> Worker {
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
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

async fn wait_for(
    rt: &Runtime,
    run: RunId,
    what: &str,
    pred: impl Fn(&RunView) -> bool,
) -> RunView {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let view = rt.view(run).await.expect("view").expect("run exists");
        if pred(&view) {
            return view;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}; last view: {view:#?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn wait_done(rt: &Runtime, run: RunId) -> RunView {
    wait_for(rt, run, "done", |v| v.status == RunStatus::Done).await
}

/// The run is parked on the approval of the call `id`.
async fn wait_asking(rt: &Runtime, run: RunId, id: &str) -> RunView {
    wait_for(rt, run, &format!("the approval of {id}"), |v| {
        v.status == RunStatus::Parked
            && v.waiting
            && v.state.pointer("/approval/call_id").and_then(Value::as_str) == Some(id)
    })
    .await
}

async fn conversation(rt: &Runtime, view: &RunView) -> Conversation {
    let state = rt.state(view.id).await.expect("state").expect("the run");
    serde_json::from_value(state).expect("state is a Conversation")
}

fn tool_of<'a>(messages: &'a [Message], id: &str) -> &'a Message {
    messages
        .iter()
        .find(|m| matches!(m, Message::Tool { call_id, .. } if call_id == id))
        .unwrap_or_else(|| panic!("no result for {id}"))
}

fn is_error(message: &Message) -> bool {
    matches!(message, Message::Tool { is_error: true, .. })
}

async fn steps(store: &DynStore, run: RunId) -> Vec<String> {
    store
        .journal_list(run)
        .await
        .expect("journal")
        .into_iter()
        .map(|entry| entry.name)
        .collect()
}

/// The ids of the results in the history, in order.
fn result_order(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter_map(|m| match m {
            Message::Tool { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 1. Three writes in one reply: yes, no, yes
// ---------------------------------------------------------------------------

/// The person is asked about each write in the order the model made them, with its own answer: a
/// yes runs that write, a no refuses only it and the rest go on. No hook is asked twice.
#[tokio::test]
async fn three_writes_in_one_reply_are_asked_in_order_yes_no_yes() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new();
    let agent = rig.agent();
    rig.three_writes();
    let rt = runtime(&store, &agent, "w");
    let run = rt
        .start("llm", user_message("write them"), None)
        .await
        .expect("start");
    let worker = spawn_worker(&rt);

    wait_asking(&rt, run, "w1").await;
    assert!(
        rig.written().is_empty(),
        "nothing runs before the first yes"
    );
    rt.deliver(run, user_message("yes")).await.expect("deliver");
    wait_asking(&rt, run, "w2").await;
    assert_eq!(
        rig.written(),
        ["a.txt"],
        "the first yes ran the first write"
    );
    rt.deliver(run, user_message("no, not that one"))
        .await
        .expect("deliver");
    wait_asking(&rt, run, "w3").await;
    assert_eq!(rig.written(), ["a.txt"], "the no ran nothing");
    rt.deliver(run, user_message("yes")).await.expect("deliver");
    let view = wait_done(&rt, run).await;
    worker.stop().await;

    assert_eq!(
        rig.written(),
        ["a.txt", "c.txt"],
        "only the yes ran, in order"
    );
    assert_eq!(rig.asked.load(SeqCst), 3, "each write asked once");
    let state = conversation(&rt, &view).await;
    assert_eq!(tool_of(&state.messages, "w1").text(), "wrote a.txt");
    let refused = tool_of(&state.messages, "w2");
    assert!(is_error(refused), "{refused:?}");
    assert!(
        refused
            .text()
            .contains("the person did not approve the call")
            && refused.text().contains("no, not that one"),
        "{}",
        refused.text()
    );
    assert_eq!(tool_of(&state.messages, "w3").text(), "wrote c.txt");
    assert_eq!(result_order(&state.messages), ["w1", "w2", "w3"]);
    assert!(state.approval.is_none());
    let journal = steps(&store, run).await;
    for name in [
        "tool:w1",
        "tool:w2",
        "tool:w3",
        &approval_step("w1"),
        &approval_step("w3"),
    ] {
        assert_eq!(
            journal.iter().filter(|s| s.as_str() == name).count(),
            1,
            "{name} once: {journal:?}"
        );
    }
    assert!(
        !journal.contains(&approval_step("w2")),
        "the refused write has no approved step: {journal:?}"
    );
}

// ---------------------------------------------------------------------------
// 2. A read beside a write
// ---------------------------------------------------------------------------

/// A call that needs no yes still runs with the others, and once: the read answers while the write
/// waits for the person.
#[tokio::test]
async fn a_read_runs_while_the_write_beside_it_waits_for_its_yes() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new();
    let agent = rig.agent();
    rig.mock
        .push_tool_calls(vec![
            call("r1", "read", json!({"path": "x.txt"})),
            call("w1", "write", json!({"path": "a.txt"})),
        ])
        .push_text("done");
    let rt = runtime(&store, &agent, "w");
    let run = rt
        .start("llm", user_message("read and write"), None)
        .await
        .expect("start");
    let worker = spawn_worker(&rt);
    let parked = wait_asking(&rt, run, "w1").await;
    assert_eq!(rig.reads.load(SeqCst), 1, "the read ran beside the write");
    assert!(rig.written().is_empty());
    let state = conversation(&rt, &parked).await;
    assert_eq!(tool_of(&state.messages, "r1").text(), "read-out");

    rt.deliver(run, user_message("yes")).await.expect("deliver");
    let view = wait_done(&rt, run).await;
    worker.stop().await;
    assert_eq!(rig.reads.load(SeqCst), 1, "the read ran once");
    assert_eq!(rig.written(), ["a.txt"]);
    let state = conversation(&rt, &view).await;
    assert_eq!(result_order(&state.messages), ["r1", "w1"]);
}

// ---------------------------------------------------------------------------
// 3. A restart between the first yes and the second
// ---------------------------------------------------------------------------

/// The worker dies parked on the second write, after the first yes: another worker over the same
/// store resumes, keeps the first answer, asks about the second (the question is the one the
/// journal holds, no hook is asked again) and runs each write once.
#[tokio::test]
async fn a_restart_between_the_first_yes_and_the_second_keeps_each_answer() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new();
    let agent = rig.agent();
    rig.mock
        .push_tool_calls(vec![
            call("w1", "write", json!({"path": "a.txt"})),
            call("w2", "write", json!({"path": "b.txt"})),
        ])
        .push_text("done");
    let (rt_a, rt_b) = (
        runtime(&store, &agent, "before"),
        runtime(&store, &agent, "after"),
    );
    let run = rt_a
        .start("llm", user_message("write them"), None)
        .await
        .expect("start");
    let first = spawn_worker(&rt_a);
    wait_asking(&rt_a, run, "w1").await;
    rt_a.deliver(run, user_message("yes"))
        .await
        .expect("deliver");
    wait_asking(&rt_a, run, "w2").await;
    assert_eq!(rig.written(), ["a.txt"]);
    first.stop().await;

    let second = spawn_worker(&rt_b);
    wait_asking(&rt_b, run, "w2").await;
    rt_b.deliver(run, user_message("yes"))
        .await
        .expect("deliver");
    let view = wait_done(&rt_b, run).await;
    second.stop().await;
    assert_eq!(rig.written(), ["a.txt", "b.txt"], "each write ran once");
    assert_eq!(
        rig.asked.load(SeqCst),
        2,
        "no hook was asked again after the restart"
    );
    let state = conversation(&rt_b, &view).await;
    assert_eq!(tool_of(&state.messages, "w1").text(), "wrote a.txt");
    assert_eq!(tool_of(&state.messages, "w2").text(), "wrote b.txt");
}

/// The commit of the transition that parked on the first write is lost: it runs again from the
/// journal. The segment's steps are recorded, so no hook is asked a second time, nothing runs, and
/// the run parks on the same first question.
#[tokio::test]
async fn a_replay_of_the_first_ask_asks_no_hook_and_runs_nothing() {
    let faulty = Arc::new(FaultyStore::new(Arc::new(MemoryStore::new())));
    let store: DynStore = faulty.clone();
    let rig = Rig::new();
    let agent = rig.agent();
    rig.three_writes();
    let rt = runtime_with(&store, &agent, "w", |b| {
        b.lease_ttl(Duration::from_millis(300))
    });
    let run = rt
        .start("llm", user_message("write them"), None)
        .await
        .expect("start");
    faulty.fail_run(Method::CommitRun, run, 1);
    let worker = spawn_worker(&rt);
    wait_asking(&rt, run, "w1").await;
    assert_eq!(
        faulty.injected(Method::CommitRun),
        1,
        "the park's commit was lost"
    );
    assert_eq!(
        rig.asked.load(SeqCst),
        1,
        "the replay read the first ask from `tool:w1` and asked no hook again"
    );
    assert!(rig.written().is_empty(), "the replay ran nothing");
    for id in ["w1", "w2", "w3"] {
        rt.deliver(run, user_message("yes")).await.expect("deliver");
        let next = match id {
            "w1" => "w2",
            "w2" => "w3",
            _ => "",
        };
        if next.is_empty() {
            break;
        }
        wait_asking(&rt, run, next).await;
    }
    wait_done(&rt, run).await;
    worker.stop().await;
    assert_eq!(
        rig.written(),
        ["a.txt", "b.txt", "c.txt"],
        "each write once"
    );
    assert_eq!(rig.asked.load(SeqCst), 3);
}

// ---------------------------------------------------------------------------
// 4. A host that answers for the person
// ---------------------------------------------------------------------------

/// A host that answers every approval as soon as it is asked (a mode that approves for the person)
/// gets the three writes with no pause between: each asked, each run, in order.
#[tokio::test]
async fn a_host_that_answers_at_once_gets_every_write_with_no_pause() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new();
    let agent = rig.agent();
    rig.three_writes();
    let rt = runtime(&store, &agent, "w");
    let run = rt
        .start("llm", user_message("write them"), None)
        .await
        .expect("start");
    let worker = spawn_worker(&rt);
    let answering = {
        let rt = rt.clone();
        tokio::spawn(async move {
            for id in ["w1", "w2", "w3"] {
                wait_asking(&rt, run, id).await;
                rt.deliver(run, user_message("yes")).await.expect("deliver");
            }
        })
    };
    let view = wait_done(&rt, run).await;
    answering.await.expect("the host answered all three");
    worker.stop().await;
    assert_eq!(rig.written(), ["a.txt", "b.txt", "c.txt"]);
    let state = conversation(&rt, &view).await;
    assert_eq!(result_order(&state.messages), ["w1", "w2", "w3"]);
}

// ---------------------------------------------------------------------------
// 5. Stop between
// ---------------------------------------------------------------------------

/// The person says yes to the first write and stops the run while it waits on the second: the
/// second and the third never run, and the next message of the conversation sends the model every
/// call answered (the two stopped ones with the error that says so), which a provider insists on.
#[tokio::test]
async fn a_stop_between_the_asks_ends_the_rest_and_the_next_message_answers_every_call() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new();
    let agent = rig.agent();
    rig.three_writes();
    let rt = runtime(&store, &agent, "w");
    let run = rt
        .start("llm", user_message("write them"), Some("ctx"))
        .await
        .expect("start");
    let worker = spawn_worker(&rt);
    wait_asking(&rt, run, "w1").await;
    rt.deliver(run, user_message("yes")).await.expect("deliver");
    wait_asking(&rt, run, "w2").await;
    rt.cancel(run, "stop").await.expect("cancel");
    wait_for(&rt, run, "the run to end", |v| v.status.is_terminal()).await;
    assert_eq!(rig.written(), ["a.txt"], "the rest never ran");

    let next = rt
        .start_continuing("llm", user_message("never mind"), Some("ctx"), run)
        .await
        .expect("continue");
    wait_done(&rt, next).await;
    worker.stop().await;
    assert_eq!(
        rig.written(),
        ["a.txt"],
        "a stopped call is never run later"
    );
    let sent = rig.mock.requests()[1].messages.clone();
    let results = |id: &str| tool_of(&sent, id).clone();
    assert_eq!(results("w1").text(), "wrote a.txt");
    for id in ["w2", "w3"] {
        let stopped = results(id);
        assert!(is_error(&stopped), "{stopped:?}");
        assert_eq!(stopped.text(), adam_llm_agent::STOPPED_BY_THE_PERSON);
    }
    assert_eq!(
        result_order(&sent),
        ["w1", "w2", "w3"],
        "every call has its answer"
    );
    assert!(matches!(sent.last(), Some(Message::User { .. })));
}

// ---------------------------------------------------------------------------
// 6. Nobody answers
// ---------------------------------------------------------------------------

/// With `approval_limit`, a call nobody answers in time is refused, each with its own limit, and the
/// run goes on: nothing is written, and the model reads why.
#[tokio::test]
async fn a_call_nobody_answers_in_time_is_refused_and_the_run_goes_on() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rig = Rig::new();
    let agent = rig
        .builder()
        .approval_limit(Duration::from_millis(300))
        .build();
    rig.three_writes();
    let rt = runtime(&store, &agent, "w");
    let run = rt
        .start("llm", user_message("write them"), None)
        .await
        .expect("start");
    let worker = spawn_worker(&rt);
    let asking = wait_asking(&rt, run, "w1").await;
    assert_eq!(
        asking.wake_at, None,
        "it waits for the person, not on a timer"
    );
    let view = wait_done(&rt, run).await;
    worker.stop().await;
    assert!(rig.written().is_empty());
    assert_eq!(rig.asked.load(SeqCst), 3);
    let state = conversation(&rt, &view).await;
    assert_eq!(result_order(&state.messages), ["w1", "w2", "w3"]);
    for id in ["w1", "w2", "w3"] {
        let result = tool_of(&state.messages, id);
        assert!(is_error(result), "{result:?}");
        assert!(
            format!("{result:?}").contains("nobody approved"),
            "{result:?}"
        );
    }
    assert!(state.approval.is_none() && state.pending_wait.is_none());
}

/// What counts is when the answer was sent. A yes that arrived in time runs the call though the
/// worker read it after the limit; words that arrived after it are a message to the model and never
/// a yes.
#[tokio::test]
async fn an_answer_counts_by_when_it_was_sent() {
    for in_time in [true, false] {
        let store: DynStore = Arc::new(MemoryStore::new());
        let rig = Rig::new();
        let limit = Duration::from_millis(1500);
        let agent = rig.builder().approval_limit(limit).build();
        rig.mock
            .push_tool_calls(vec![call("w1", "write", json!({"path": "a.txt"}))])
            .push_text("done");
        let rt = runtime(&store, &agent, "w");
        let run = rt
            .start("llm", user_message("write it"), None)
            .await
            .expect("start");
        let worker = spawn_worker(&rt);
        wait_asking(&rt, run, "w1").await;
        worker.stop().await;
        if in_time {
            rt.deliver(run, user_message("yes")).await.expect("deliver");
        }
        tokio::time::sleep(limit + Duration::from_millis(100)).await;
        if !in_time {
            rt.deliver(run, user_message("yes")).await.expect("deliver");
        }
        let rt = runtime(&store, &agent, "w2");
        let worker = spawn_worker(&rt);
        let view = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(rig.written().len(), usize::from(in_time), "{in_time}");
        let state = conversation(&rt, &view).await;
        let late = state
            .messages
            .iter()
            .any(|m| matches!(m, Message::User { .. }) && format!("{m:?}").contains("yes"));
        assert_eq!(late, !in_time, "late words are a message");
    }
}
