//! `doom_loop`: the third call in a row with the same tool, the same arguments and the same result
//! as the two before it is not run, and a model that does it again is ended with the closing turn.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{
    CLOSING_TURN, Conversation, LlmAgent, LlmAgentBuilder, Tool, ToolCtx, ToolError, ToolOutput,
    user_message,
};
use adam_model::{DynModel, Message, MockModel, ToolCall, ToolChoice, ToolSpec};
use adam_runtime::{CollectingSink, RunView, Runtime};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tracing_subscriber::fmt::MakeWriter;

fn call(id: &str, name: &str, args: Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: args,
        ..Default::default()
    }
}

/// Counts its calls and answers with the next entry of `answers` (the last one again when they
/// are used up).
struct Scripted {
    name: &'static str,
    calls: Arc<AtomicUsize>,
    answers: Cell<Vec<&'static str>>,
}

impl Scripted {
    fn new(name: &'static str, answers: &[&'static str]) -> (Self, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        (
            Self {
                name,
                calls: calls.clone(),
                answers: Cell::new(answers.iter().rev().copied().collect()),
            },
            calls,
        )
    }
}

#[async_trait]
impl Tool for Scripted {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.name.into(),
            description: format!("the {} tool", self.name),
            parameters: json!({"type": "object"}),
        }
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.calls.fetch_add(1, SeqCst);
        self.answers.with(|answers| {
            let answer = if answers.len() > 1 {
                answers.pop().unwrap()
            } else {
                answers.last().copied().unwrap_or("done")
            };
            Ok(ToolOutput::text(answer))
        })
    }
}

struct Harness {
    mock: Arc<MockModel>,
    rt: Runtime,
}

impl Harness {
    fn new(configure: impl FnOnce(LlmAgentBuilder) -> LlmAgentBuilder) -> Self {
        let mock = Arc::new(MockModel::new());
        let model: DynModel = mock.clone();
        let agent: LlmAgent = configure(LlmAgent::builder("llm", model, "test-model")).build();
        let store: DynStore = Arc::new(MemoryStore::new());
        let rt = Runtime::builder(store)
            .agent(agent)
            .event_sink(CollectingSink::new())
            .worker_id("w")
            .poll_interval(Duration::from_millis(20))
            .lease_ttl(Duration::from_secs(10))
            .build();
        Self { mock, rt }
    }

    async fn run(&self, text: &str) -> RunView {
        let run = self
            .rt
            .start("llm", user_message(text), None)
            .await
            .expect("start");
        let (stop, rx) = oneshot::channel::<()>();
        let rt = self.rt.clone();
        let worker = tokio::spawn(async move {
            rt.run_worker(async {
                let _ = rx.await;
            })
            .await
        });
        let view = wait_terminal(&self.rt, run).await;
        let _ = stop.send(());
        worker.await.expect("worker task").expect("worker result");
        view
    }
}

async fn wait_terminal(rt: &Runtime, run: RunId) -> RunView {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let view = rt.view(run).await.expect("view").expect("run exists");
        if matches!(view.status, RunStatus::Done | RunStatus::Failed) {
            return view;
        }
        assert!(Instant::now() < deadline, "timed out; last view: {view:#?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn conversation(rt: &Runtime, view: &RunView) -> Conversation {
    let state = rt.state(view.id).await.expect("state").expect("the run");
    serde_json::from_value(state).expect("state is a Conversation")
}

fn tool_answers(state: &Conversation) -> Vec<(String, bool)> {
    state
        .messages
        .iter()
        .filter_map(|m| match m {
            Message::Tool {
                content, is_error, ..
            } => Some((content.clone(), *is_error)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_third_identical_call_with_the_same_result_is_not_run() {
    let (a, calls) = Scripted::new("a", &["same"]);
    let h = Harness::new(|b| b.tool(a));
    for i in 1..=3 {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), "a", json!({"q": 1}))]);
    }
    h.mock.push_text("I will answer with what I know");
    let view = h.run("go").await;

    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(calls.load(SeqCst), 2, "the third call is not run");
    let answers = tool_answers(&conversation(&h.rt, &view).await);
    assert_eq!(answers.len(), 3);
    assert_eq!(answers[0], ("same".to_owned(), false));
    assert_eq!(answers[1], ("same".to_owned(), false));
    assert!(answers[2].1, "the refusal is an error result");
    assert_eq!(
        answers[2].0,
        "Not run: this is the third call in a row of `a` with the same arguments, and the last two \
         gave the same result. Calling it again will not change it. Change your approach: other \
         arguments, another tool, or answer with what you know."
    );
    let output = view.output.expect("output");
    assert_eq!(output["text"], "I will answer with what I know");
    assert!(output.get("limit").is_none(), "one refusal is no limit");
}

#[tokio::test]
async fn a_changing_result_or_a_call_between_is_run() {
    // A poll whose answer changes runs every time.
    let (poll, poll_calls) = Scripted::new("poll", &["1", "2", "3", "4"]);
    let h = Harness::new(|b| b.tool(poll));
    for i in 1..=4 {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), "poll", json!({}))]);
    }
    h.mock.push_text("done");
    let view = h.run("poll").await;
    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(poll_calls.load(SeqCst), 4);

    // The same call with another call in between runs: a, a, b, a, a.
    let (a, a_calls) = Scripted::new("a", &["same"]);
    let (b_tool, b_calls) = Scripted::new("b", &["other"]);
    let h = Harness::new(|b| b.tool(a).tool(b_tool));
    for (i, name) in ["a", "a", "b", "a", "a"].into_iter().enumerate() {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), name, json!({}))]);
    }
    h.mock.push_text("done");
    let view = h.run("interleave").await;
    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(a_calls.load(SeqCst), 4);
    assert_eq!(b_calls.load(SeqCst), 1);
    assert!(
        tool_answers(&conversation(&h.rt, &view).await)
            .iter()
            .all(|(_, e)| !e),
        "no call was refused"
    );

    // The same arguments but another tool, or other arguments of the same tool, are other calls.
    let (a, a_calls) = Scripted::new("a", &["same"]);
    let h = Harness::new(|b| b.tool(a));
    for (i, args) in [json!({"q": 1}), json!({"q": 2}), json!({"q": 1})]
        .into_iter()
        .enumerate()
    {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), "a", args)]);
    }
    h.mock.push_text("done");
    let view = h.run("args").await;
    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(a_calls.load(SeqCst), 3);
}

#[tokio::test]
async fn key_order_does_not_matter() {
    let (a, calls) = Scripted::new("a", &["same"]);
    let h = Harness::new(|b| b.tool(a));
    let texts = [
        r#"{"x":1,"y":{"p":true,"q":[1,{"m":1,"n":2}]}}"#,
        r#"{"y":{"q":[1,{"n":2,"m":1}],"p":true},"x":1}"#,
        r#"{ "x": 1, "y": { "p": true, "q": [1, {"n": 2, "m": 1}] } }"#,
    ];
    for (i, text) in texts.into_iter().enumerate() {
        let args: Value = serde_json::from_str(text).unwrap();
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), "a", args)]);
    }
    h.mock.push_text("done");
    let view = h.run("order").await;
    assert_eq!(calls.load(SeqCst), 2, "the third spelling is the same call");
    assert!(tool_answers(&conversation(&h.rt, &view).await)[2].1);
}

#[tokio::test]
async fn two_refusals_lead_to_the_closing_turn_with_repeated_call() {
    let (a, calls) = Scripted::new("a", &["same"]);
    let h = Harness::new(|b| b.tool(a));
    for i in 1..=4 {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), "a", json!({}))]);
    }
    h.mock.push_text("I am stuck on a");
    let view = h.run("loop").await;

    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(calls.load(SeqCst), 2);
    let output = view.output.clone().expect("output");
    assert_eq!(output["limited"], true);
    assert_eq!(output["limit"], "repeated_call");
    assert_eq!(output["text"], "I am stuck on a");
    let requests = h.mock.requests();
    assert_eq!(requests.len(), 5, "four turns and the closing turn");
    let closing = requests.last().unwrap();
    assert_eq!(closing.tool_choice, ToolChoice::None);
    assert_eq!(
        closing.messages.last(),
        Some(&Message::user_text(CLOSING_TURN))
    );
    let answers = tool_answers(&conversation(&h.rt, &view).await);
    assert_eq!(answers.len(), 4);
    assert!(answers[2].1 && answers[3].1);
}

#[tokio::test]
async fn the_rest_of_a_turn_is_answered_when_the_run_ends_at_the_limit() {
    let (a, calls) = Scripted::new("a", &["same"]);
    let (b_tool, b_calls) = Scripted::new("b", &["other"]);
    let h = Harness::new(|b| b.tool(a).tool(b_tool));
    for i in 1..=3 {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), "a", json!({}))]);
    }
    // The fourth turn: the refused call and one more behind it.
    h.mock
        .push_tool_calls(vec![call("c4", "a", json!({})), call("c5", "b", json!({}))]);
    h.mock.push_text("stuck");
    let view = h.run("loop").await;

    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(calls.load(SeqCst), 2);
    assert_eq!(
        b_calls.load(SeqCst),
        0,
        "the call behind the refusal is not run"
    );
    assert_eq!(view.output.clone().unwrap()["limit"], "repeated_call");
    let answers = tool_answers(&conversation(&h.rt, &view).await);
    assert_eq!(answers.len(), 5, "every call has a result");
    assert!(answers[4].0.starts_with("not run"), "{answers:?}");
}

#[tokio::test]
async fn a_refusal_replays_the_same() {
    // Two independent runs of the same script decide the same, to the byte, and keep the same
    // counters: the decision reads the committed state and nothing else.
    let mut states = Vec::new();
    for _ in 0..2 {
        let (a, _) = Scripted::new("a", &["same"]);
        let h = Harness::new(|b| b.tool(a));
        for i in 1..=3 {
            h.mock
                .push_tool_calls(vec![call(&format!("c{i}"), "a", json!({"k": "v"}))]);
        }
        h.mock.push_text("done");
        let view = h.run("replay").await;
        states.push(conversation(&h.rt, &view).await);
    }
    assert_eq!(states[0].messages, states[1].messages);
    assert_eq!(states[0].repeats, states[1].repeats);
    let repeats = states[0].repeats.clone().expect("the last call is kept");
    assert_eq!((repeats.count, repeats.refused), (2, 1));
    // The hashes are kept in the durable state, so they must not change from one release to the
    // next (FNV-1a over the name and the canonical arguments).
    assert_eq!(repeats.key, "a945aedd85bb19ef");
}

/// A tool named `flaky` that always fails, with a message that is never the same twice (a duration,
/// a process id, a path in a temp directory).
struct Flaky(Arc<AtomicUsize>);

#[async_trait]
impl Tool for Flaky {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "flaky".into(),
            description: "always fails".into(),
            parameters: json!({"type": "object"}),
        }
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        let n = self.0.fetch_add(1, SeqCst);
        Ok(ToolOutput::error(format!(
            "exit 1 after {}.{n} s in /tmp/run-{n}",
            3 + n
        )))
    }
}

#[tokio::test]
async fn a_call_that_fails_three_times_in_a_row_is_refused_whatever_the_errors_say() {
    let calls = Arc::new(AtomicUsize::new(0));
    let h = Harness::new(|b| b.tool(Flaky(calls.clone())));
    for i in 1..=3 {
        h.mock.push_tool_calls(vec![call(
            &format!("c{i}"),
            "flaky",
            json!({"cmd": "make"}),
        )]);
    }
    h.mock.push_text("I give up on make");
    let view = h.run("go").await;
    assert_eq!(calls.load(SeqCst), 2, "the third failure is not run");
    let answers = tool_answers(&conversation(&h.rt, &view).await);
    assert!(answers[0].1 && answers[1].1);
    assert_ne!(answers[0].0, answers[1].0, "the errors differ");
    assert!(
        answers[2].0.starts_with("Not run: this is the third call"),
        "{answers:?}"
    );
}

#[tokio::test]
async fn refusals_of_different_loops_do_not_add_up() {
    let (a, _) = Scripted::new("a", &["same"]);
    let (b, _) = Scripted::new("b", &["other"]);
    let h = Harness::new(|builder| builder.tool(a).tool(b));
    for (i, name) in ["a", "a", "a", "b", "b", "b"].into_iter().enumerate() {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), name, json!({}))]);
    }
    h.mock.push_text("done");
    let view = h.run("go").await;
    let answers = tool_answers(&conversation(&h.rt, &view).await);
    assert!(
        answers[2].1 && answers[5].1,
        "each loop's third call is refused"
    );
    let output = view.output.expect("output");
    assert!(output.get("limit").is_none(), "{output}");
}

/// Starts the agent `child` and waits for it.
struct Delegate;

#[async_trait]
impl Tool for Delegate {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "delegate".into(),
            description: "delegates".into(),
            parameters: json!({"type": "object"}),
        }
    }
    async fn call(&self, ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        let run = ctx.start_child("child", "go").await?;
        Err(ToolError::AwaitRun { run })
    }
}

/// Asks the person.
struct Ask;

#[async_trait]
impl Tool for Ask {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "ask".into(),
            description: "asks".into(),
            parameters: json!({"type": "object"}),
        }
    }
    fn asks_user(&self) -> bool {
        true
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        Err(ToolError::needs_input("Which one?"))
    }
}

#[tokio::test]
async fn the_count_starts_over_when_the_run_waits_for_a_child() {
    let (a, calls) = Scripted::new("a", &["same"]);
    let mock = Arc::new(MockModel::new());
    let child_mock = Arc::new(MockModel::new());
    child_mock.push_text("child done");
    let (model, child_model): (DynModel, DynModel) = (mock.clone(), child_mock);
    let parent = LlmAgent::builder("llm", model, "m")
        .tool(a)
        .tool(Delegate)
        .build();
    let child = LlmAgent::builder("child", child_model, "m").build();
    let rt = Runtime::builder(Arc::new(MemoryStore::new()) as DynStore)
        .agent(parent)
        .agent(child)
        .event_sink(CollectingSink::new())
        .worker_id("w")
        .poll_interval(Duration::from_millis(20))
        .build();
    for (i, name) in ["a", "a", "delegate", "a"].into_iter().enumerate() {
        mock.push_tool_calls(vec![call(&format!("c{i}"), name, json!({}))]);
    }
    mock.push_text("done");
    let h = Harness { mock, rt };
    let view = h.run("go").await;
    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(calls.load(SeqCst), 3, "the call after the child runs");
}

#[tokio::test]
async fn the_count_starts_over_when_the_run_asks_the_person() {
    let (a, calls) = Scripted::new("a", &["same"]);
    let h = Harness::new(|b| b.tool(a).tool(Ask));
    for (i, name) in ["a", "a", "ask", "a"].into_iter().enumerate() {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), name, json!({}))]);
    }
    h.mock.push_text("done");
    let run =
        h.rt.start("llm", user_message("go"), None)
            .await
            .expect("start");
    let (stop, rx) = oneshot::channel::<()>();
    let rt = h.rt.clone();
    let worker = tokio::spawn(async move {
        rt.run_worker(async {
            let _ = rx.await;
        })
        .await
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let view = h.rt.view(run).await.unwrap().unwrap();
        if view.waiting {
            break;
        }
        assert!(Instant::now() < deadline, "never asked: {view:#?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    h.rt.deliver(run, user_message("the first one"))
        .await
        .unwrap();
    let view = wait_terminal(&h.rt, run).await;
    let _ = stop.send(());
    worker.await.unwrap().unwrap();
    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(calls.load(SeqCst), 3, "the call after the answer runs");
}

/// A command tool named `cmd`: it returns normal text, not an error result, with a duration in it
/// that is never the same twice. A failing one carries the repeat key `exit:2`; a passing one none.
struct Cmd {
    fails: bool,
    runs: Arc<AtomicUsize>,
}

#[async_trait]
impl Tool for Cmd {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "cmd".into(),
            description: "runs a command".into(),
            parameters: json!({"type": "object"}),
        }
    }
    async fn call(&self, _ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let n = self.runs.fetch_add(1, SeqCst);
        let which = args["which"].as_str().unwrap_or("");
        let text = if self.fails && which != "ok" {
            format!("$ make\nexit code 2: FAILED\nfinished in 0.{n}{n}s")
        } else {
            format!("$ make\nexit code 0: passed\nfinished in 0.{n}{n}s")
        };
        let out = ToolOutput::text(text);
        Ok(if self.fails && which != "ok" {
            out.with_repeat_key("exit:2")
        } else {
            out
        })
    }
}

#[tokio::test]
async fn a_command_that_fails_the_same_way_three_times_is_refused_whatever_its_text_says() {
    let runs = Arc::new(AtomicUsize::new(0));
    let h = Harness::new(|b| {
        b.tool(Cmd {
            fails: true,
            runs: runs.clone(),
        })
    });
    for i in 1..=3 {
        h.mock.push_tool_calls(vec![call(
            &format!("c{i}"),
            "cmd",
            json!({"which": "make"}),
        )]);
    }
    h.mock.push_text("make keeps failing");
    let view = h.run("go").await;
    assert_eq!(runs.load(SeqCst), 2, "the third failure is not run");
    let answers = tool_answers(&conversation(&h.rt, &view).await);
    assert!(
        !answers[0].1 && !answers[1].1,
        "normal text, not error results"
    );
    assert_ne!(answers[0].0, answers[1].0, "the texts differ");
    assert!(
        answers[2].0.starts_with("Not run: this is the third call"),
        "{answers:?}"
    );
}

#[tokio::test]
async fn the_same_command_succeeding_with_changing_output_runs_every_time() {
    let runs = Arc::new(AtomicUsize::new(0));
    let h = Harness::new(|b| {
        b.tool(Cmd {
            fails: true,
            runs: runs.clone(),
        })
    });
    for i in 1..=5 {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), "cmd", json!({"which": "ok"}))]);
    }
    h.mock.push_text("done");
    let view = h.run("go").await;
    assert_eq!(runs.load(SeqCst), 5);
    assert!(
        tool_answers(&conversation(&h.rt, &view).await)
            .iter()
            .all(|(_, e)| !e)
    );
}

#[tokio::test]
async fn a_failure_then_another_call_then_the_same_failure_twice_runs() {
    let runs = Arc::new(AtomicUsize::new(0));
    let (other, _) = Scripted::new("other", &["x"]);
    let h = Harness::new(|b| {
        b.tool(Cmd {
            fails: true,
            runs: runs.clone(),
        })
        .tool(other)
    });
    for (i, name) in ["cmd", "other", "cmd", "cmd"].into_iter().enumerate() {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), name, json!({"which": "make"}))]);
    }
    h.mock.push_text("done");
    let view = h.run("go").await;
    assert_eq!(runs.load(SeqCst), 3, "the interleaved call reset the count");
    assert_eq!(view.output.unwrap()["text"], "done");
}

/// Hangs the worker that emits the first failed step: the refusal's. Everything before it is
/// committed, the refusal is decided and not committed.
struct HoldAtRefusal {
    inner: CollectingSink,
    reached: Arc<tokio::sync::Notify>,
    armed: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl adam_runtime::EventSink for HoldAtRefusal {
    async fn emit(&self, run: RunId, agent: &str, event: adam_runtime::RunEvent) {
        let at = matches!(&event, adam_runtime::RunEvent::Step(s) if s.state == adam_runtime::StepState::Failed);
        self.inner.emit(run, agent, event).await;
        if at && self.armed.swap(false, SeqCst) {
            self.reached.notify_one();
            std::future::pending::<()>().await;
        }
    }
}

#[tokio::test]
async fn a_replay_of_a_journal_with_repeat_keys_refuses_the_same_call() {
    let runs = Arc::new(AtomicUsize::new(0));
    let mock = Arc::new(MockModel::new());
    let model: DynModel = mock.clone();
    let agent = LlmAgent::builder("llm", model, "m")
        .tool(Cmd {
            fails: true,
            runs: runs.clone(),
        })
        .build();
    for i in 1..=3 {
        mock.push_tool_calls(vec![call(
            &format!("c{i}"),
            "cmd",
            json!({"which": "make"}),
        )]);
    }
    mock.push_text("make keeps failing");
    let store: DynStore = Arc::new(MemoryStore::new());
    let reached = Arc::new(tokio::sync::Notify::new());
    let hold = Arc::new(HoldAtRefusal {
        inner: CollectingSink::new(),
        reached: reached.clone(),
        armed: std::sync::atomic::AtomicBool::new(true),
    });
    let build = |worker: &str, sink: Arc<dyn adam_runtime::EventSink>| {
        Runtime::builder(store.clone())
            .agent(agent.clone())
            .event_sink(sink)
            .worker_id(worker)
            .poll_interval(Duration::from_millis(20))
            .lease_ttl(Duration::from_millis(300))
            .build()
    };
    let rt_a = build("a", hold);
    let rt_b = build("b", Arc::new(CollectingSink::new()));
    let run = rt_a
        .start("llm", user_message("go"), None)
        .await
        .expect("start");
    let (_stop, doomed) = {
        let (stop, rx) = oneshot::channel::<()>();
        let rt = rt_a.clone();
        (
            stop,
            tokio::spawn(async move {
                rt.run_worker(async {
                    let _ = rx.await;
                })
                .await
            }),
        )
    };
    tokio::time::timeout(Duration::from_secs(20), reached.notified())
        .await
        .expect("the refusal was decided");
    doomed.abort();
    let _ = doomed.await;
    assert_eq!(runs.load(SeqCst), 2);

    let (stop, rx) = oneshot::channel::<()>();
    let rt = rt_b.clone();
    let worker = tokio::spawn(async move {
        rt.run_worker(async {
            let _ = rx.await;
        })
        .await
    });
    let view = wait_terminal(&rt_b, run).await;
    let _ = stop.send(());
    worker.await.unwrap().unwrap();

    assert_eq!(
        runs.load(SeqCst),
        2,
        "the replay decided the same: the call is not run"
    );
    let answers = tool_answers(&conversation(&rt_b, &view).await);
    assert!(
        answers[2].0.starts_with("Not run: this is the third call"),
        "{answers:?}"
    );
}

/// A command that fails with another exit code each time: the keys differ, so nothing repeats.
struct Codes(Arc<AtomicUsize>);

#[async_trait]
impl Tool for Codes {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "codes".into(),
            description: "fails differently".into(),
            parameters: json!({"type": "object"}),
        }
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        let n = self.0.fetch_add(1, SeqCst);
        Ok(ToolOutput::text(format!("exit code {}: FAILED", n + 1))
            .with_repeat_key(format!("exit:{}", n + 1)))
    }
}

#[tokio::test]
async fn failures_with_different_repeat_keys_are_not_the_same_result() {
    let runs = Arc::new(AtomicUsize::new(0));
    let h = Harness::new(|b| b.tool(Codes(runs.clone())));
    for i in 1..=4 {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), "codes", json!({}))]);
    }
    h.mock.push_text("done");
    let view = h.run("go").await;
    assert_eq!(runs.load(SeqCst), 4);
    assert_eq!(view.output.unwrap()["text"], "done");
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
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .finish(),
    );
    (sink, guard)
}

/// The captured lines that hold `message`.
fn lines(sink: &Captured, message: &str) -> Vec<String> {
    let text = String::from_utf8(sink.0.get()).expect("utf-8");
    text.lines()
        .filter(|line| line.contains(message))
        .map(str::to_owned)
        .collect()
}

const REFUSED: &str = "a repeated tool call was refused";
const AT_LIMIT: &str = "a run failed at a limit";

#[tokio::test]
async fn a_refusal_and_a_run_that_fails_at_a_limit_are_warned_without_content() {
    let (sink, _guard) = capture();
    let (a, _) = Scripted::new("a", &["SECRET-RESULT"]);
    let h = Harness::new(|b| b.tool(a));
    // Four identical calls: two run, two are refused. The closing turn then says nothing.
    for i in 1..=5 {
        h.mock.push_tool_calls(vec![call(
            &format!("c{i}"),
            "a",
            json!({"q": "SECRET-ARG"}),
        )]);
    }
    let view = h.run("SECRET-PROMPT").await;
    assert_eq!(view.status, RunStatus::Failed);

    let run = view.id.to_string();
    let refused = lines(&sink, REFUSED);
    assert_eq!(refused.len(), 2, "{refused:?}");
    for (line, count) in refused.iter().zip(["count=1", "count=2"]) {
        assert!(line.contains(&run), "{line}");
        assert!(line.contains("tool=\"a\""), "{line}");
        assert!(line.contains(count), "{line}");
    }
    let failed = lines(&sink, AT_LIMIT);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(failed[0].contains(&run), "{failed:?}");
    assert!(failed[0].contains("limit=\"repeated_call\""), "{failed:?}");
    for line in refused.iter().chain(&failed) {
        assert!(!line.contains("SECRET"), "{line}");
    }
}

#[tokio::test]
async fn a_name_the_model_made_up_is_logged_as_unknown() {
    let (sink, _guard) = capture();
    let (a, _) = Scripted::new("a", &["same"]);
    let h = Harness::new(|b| b.tool(a));
    for i in 1..=3 {
        h.mock
            .push_tool_calls(vec![call(&format!("c{i}"), "SECRET-NAME", json!({}))]);
    }
    h.mock.push_text("done");
    let view = h.run("go").await;
    assert_eq!(view.status, RunStatus::Done);

    let refused = lines(&sink, REFUSED);
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(refused[0].contains("tool=\"unknown\""), "{refused:?}");
    assert!(!refused[0].contains("SECRET"), "{refused:?}");
}
