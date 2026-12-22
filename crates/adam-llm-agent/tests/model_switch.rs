//! A run that goes on at another model, gateway or wire (ADR 0097, decision 5, amended 2026-11-29):
//! the switch is found against the last call, the person is told what it costs before the call,
//! the run waits for a yes by default (`MODEL_SWITCH_CONFIRM=on`), a refusal keeps the old binding
//! when it can, and every switch is a journal record. A scripted `MockModel`, a real `Runtime`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::switch::{SwitchDecision, SwitchKind, SwitchOrigin};
use adam_llm_agent::{
    AnswerCheck, Conversation, LlmAgent, LlmAgentBuilder, MODEL_CONTEXT_KEY, ModelBinding,
    PendingWait, Tool, ToolCtx, ToolError, ToolOutput, user_message,
};
use adam_model::{
    DynModel, MockModel, ModelClient, ModelDelta, ModelError, ModelRequest, ModelResponse,
    SwitchConfirm, ToolCall, ToolSpec, Wire,
};
use adam_runtime::{
    CollectingSink, Inbound, ManualClock, RetryPolicy, RunEvent, RunView, Runtime, StepState,
};
use async_trait::async_trait;
use futures::stream::BoxStream;
use serde_json::{Value, json};
use tokio::sync::{Mutex, oneshot};

const BASE: &str = "big-model";
const LITE: &str = "lite-model";

/// Asks "which?" and takes any answer.
struct Ask;

#[async_trait]
impl Tool for Ask {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "ask".into(),
            description: "Ask which.".into(),
            parameters: json!({"type": "object"}),
        }
    }

    fn asks_user(&self) -> bool {
        true
    }

    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        Err(ToolError::needs_input("which?"))
    }

    fn read_answer(&self, _: &str, _: &Value, _: Option<&Value>, _: &Value) -> AnswerCheck {
        AnswerCheck::Accept
    }
}

/// The mock, with a note, at each call, of how many switch notices the sink already held: the
/// proof that the warning precedes the call.
struct Watching {
    inner: Arc<MockModel>,
    sink: CollectingSink,
    notices_seen: Mutex<Vec<(String, bool)>>,
}

impl Watching {
    async fn note(&self, req: &ModelRequest) {
        let notices = self
            .sink
            .events()
            .iter()
            .filter(|e| matches!(&e.event, RunEvent::Step(s) if s.id.starts_with("switch:") && !s.id.ends_with(":decided")))
            .count();
        self.notices_seen
            .lock()
            .await
            .push((req.model.clone(), notices > 0));
    }
}

#[async_trait]
impl ModelClient for Watching {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        self.note(&req).await;
        self.inner.complete(req).await
    }

    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        self.note(&req).await;
        self.inner.stream(req).await
    }

    fn wire(&self) -> Wire {
        self.inner.wire()
    }

    fn endpoint(&self) -> Option<&str> {
        self.inner.endpoint()
    }
}

struct Rig {
    mock: Arc<MockModel>,
    watch: Arc<Watching>,
    sink: CollectingSink,
    store: DynStore,
    rt: Runtime,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<tokio::task::JoinHandle<()>>,
}

fn lite() -> ModelBinding {
    ModelBinding::new(LITE, 2048)
}

impl Rig {
    fn with(
        mock: MockModel,
        store: DynStore,
        sink: CollectingSink,
        configure: impl FnOnce(LlmAgentBuilder) -> LlmAgentBuilder,
    ) -> Self {
        let mock = Arc::new(mock);
        let watch = Arc::new(Watching {
            inner: mock.clone(),
            sink: sink.clone(),
            notices_seen: Mutex::new(Vec::new()),
        });
        let model: DynModel = watch.clone();
        let agent: LlmAgent = configure(LlmAgent::builder("llm", model, BASE).tool(Ask)).build();
        let rt = Runtime::builder(store.clone())
            .clock(ManualClock::new())
            .event_sink(sink.clone())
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
            mock,
            watch,
            sink,
            store,
            rt,
            stop: Some(stop),
            worker: Some(worker),
        }
    }

    fn new(configure: impl FnOnce(LlmAgentBuilder) -> LlmAgentBuilder) -> Self {
        Self::with(
            MockModel::new(),
            Arc::new(MemoryStore::new()),
            CollectingSink::new(),
            configure,
        )
    }

    async fn start(&self) -> RunId {
        self.rt
            .start("llm", user_message("go"), None)
            .await
            .expect("start")
    }

    async fn until(&self, run: RunId, what: &str, ok: impl Fn(&RunView) -> bool) -> RunView {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let view = self.rt.view(run).await.expect("view").expect("run exists");
            if ok(&view) {
                return view;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; last view: {view:#?}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn status(&self, run: RunId, status: RunStatus) -> RunView {
        self.until(run, &format!("{status:?}"), |v| v.status == status)
            .await
    }

    /// Parked on the question of the tool, or of a switch (`tool`).
    async fn parked_on(&self, run: RunId, tool: &'static str) -> Conversation {
        self.until(run, tool, |v| {
            let head: Conversation = serde_json::from_value(v.state.clone()).unwrap();
            v.waiting
                && matches!(&head.pending_wait, Some(PendingWait::Question(q)) if q.tool == tool)
        })
        .await;
        self.state(run).await
    }

    async fn state(&self, run: RunId) -> Conversation {
        let state = self.rt.state(run).await.expect("state").expect("the run");
        serde_json::from_value(state).expect("a Conversation")
    }

    async fn journal_names(&self, run: RunId) -> Vec<String> {
        self.store
            .journal_list(run)
            .await
            .expect("journal")
            .into_iter()
            .map(|e| e.name)
            .collect()
    }

    /// The answer to the tool's question, which may pick a model for the rest of the run.
    async fn answer_with_pick(&self, run: RunId, alias: &str) {
        let payload = json!({"text": "ok", "context": {MODEL_CONTEXT_KEY: {"model": alias}}});
        self.rt
            .deliver(run, Inbound::new("message", payload).with_id("pick"))
            .await
            .unwrap();
    }

    async fn say(&self, run: RunId, id: &str, text: &str) {
        self.rt
            .deliver(
                run,
                Inbound::new("message", json!({ "text": text })).with_id(id),
            )
            .await
            .unwrap();
    }

    fn switch_steps(&self, run: RunId) -> Vec<(String, StepState)> {
        self.sink
            .events_for(run)
            .into_iter()
            .filter_map(|e| match e {
                RunEvent::Step(s) if s.id.starts_with("switch:") => Some((s.id, s.state)),
                _ => None,
            })
            .collect()
    }

    /// Stop the worker, keeping the runtime and the store.
    async fn pause(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            worker.await.expect("worker task");
        }
    }

    /// A new worker over the same runtime.
    fn resume(&mut self) {
        let (stop, rx) = oneshot::channel::<()>();
        let worker_rt = self.rt.clone();
        self.stop = Some(stop);
        self.worker = Some(tokio::spawn(async move {
            worker_rt
                .run_worker(async {
                    let _ = rx.await;
                })
                .await
                .expect("worker result");
        }));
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
    }
}

fn ask_call() -> Vec<ToolCall> {
    vec![ToolCall {
        id: "c1".into(),
        name: "ask".into(),
        arguments: json!({}),
        ..Default::default()
    }]
}

fn models(requests: &[ModelRequest]) -> Vec<&str> {
    requests.iter().map(|r| r.model.as_str()).collect()
}

/// A run on `BASE` that has made one call and asks "which?", with `mock` ready for the rest.
async fn asking(rig: &Rig) -> RunId {
    rig.mock.push_tool_calls(ask_call());
    let run = rig.start().await;
    rig.parked_on(run, "ask").await;
    run
}

/// Another model on the same gateway: by default the run tells the person what it costs and waits;
/// no model is called until the person says yes, and the switch is in the journal and the state.
#[tokio::test]
async fn another_model_waits_for_a_yes_and_the_warning_precedes_the_call() {
    let rig = Rig::new(|b| b.model_choices(vec![lite()]));
    let run = asking(&rig).await;
    rig.mock.push_text("answered on the new model");
    rig.answer_with_pick(run, LITE).await;

    let state = rig.parked_on(run, "adam.model-switch").await;
    assert_eq!(rig.mock.requests().len(), 1, "no call before the decision");
    let Some(PendingWait::Question(q)) = &state.pending_wait else {
        panic!("{:?}", state.pending_wait);
    };
    for part in [BASE, LITE, "cache", "encrypted reasoning", "Answer yes"] {
        assert!(q.question.contains(part), "{part}: {}", q.question);
    }
    assert_eq!(
        rig.switch_steps(run),
        [("switch:1:0".to_owned(), StepState::Waiting)]
    );
    assert!(rig.sink.events_for(run).iter().any(|e| matches!(
        e,
        RunEvent::Custom { kind, payload }
            if kind == "input_required" && payload["call_id"] == "switch:1:0"
    )));
    let pending = state.pending_switch.expect("the pending switch");
    assert_eq!(pending.record.kind, SwitchKind::Model);
    assert_eq!(pending.record.origin, SwitchOrigin::Pick);
    assert_eq!(pending.record.decision, SwitchDecision::Asked);

    rig.say(run, "yes", "yes").await;
    rig.status(run, RunStatus::Done).await;
    assert_eq!(models(&rig.mock.requests()), [BASE, LITE]);
    let state = rig.state(run).await;
    assert_eq!(state.switches.len(), 1);
    assert_eq!(state.switches[0].decision, SwitchDecision::Confirmed);
    assert_eq!(state.last_call.unwrap().binding.model, LITE);
    let names = rig.journal_names(run).await;
    assert!(names.contains(&"switch:1:0".to_owned()), "{names:?}");
    assert!(
        names.contains(&"switch:1:0:decided".to_owned()),
        "{names:?}"
    );
    assert_eq!(
        rig.watch.notices_seen.lock().await.clone(),
        [(BASE.to_owned(), false), (LITE.to_owned(), true)],
        "the notice was out before the second call"
    );
    rig.stop().await;
}

/// Any answer but yes keeps the old model: the run goes on on it, and says so.
#[tokio::test]
async fn a_no_keeps_the_old_model() {
    let rig = Rig::new(|b| b.model_choices(vec![lite()]));
    let run = asking(&rig).await;
    rig.mock.push_text("still on the old model");
    rig.answer_with_pick(run, LITE).await;
    rig.parked_on(run, "adam.model-switch").await;
    rig.say(run, "no", "no thanks").await;
    rig.status(run, RunStatus::Done).await;
    assert_eq!(models(&rig.mock.requests()), [BASE, BASE]);
    let state = rig.state(run).await;
    assert_eq!(state.switches[0].decision, SwitchDecision::Declined);
    assert_eq!(state.last_call.unwrap().binding.model, BASE);
    assert_eq!(
        rig.switch_steps(run).last(),
        Some(&("switch:1:0".to_owned(), StepState::Failed))
    );
    rig.stop().await;
}

/// `off` tells and goes on: the notice is out before the call, and nothing waits.
#[tokio::test]
async fn off_warns_and_goes_on() {
    let rig = Rig::new(|b| {
        b.model_choices(vec![lite()])
            .model_switch_confirm(SwitchConfirm::Off)
    });
    let run = asking(&rig).await;
    rig.mock.push_text("done");
    rig.answer_with_pick(run, LITE).await;
    rig.status(run, RunStatus::Done).await;
    assert_eq!(models(&rig.mock.requests()), [BASE, LITE]);
    let state = rig.state(run).await;
    assert_eq!(state.switches[0].decision, SwitchDecision::Warned);
    assert_eq!(
        rig.switch_steps(run),
        [("switch:1:0".to_owned(), StepState::Completed)]
    );
    assert_eq!(
        rig.watch.notices_seen.lock().await.clone(),
        [(BASE.to_owned(), false), (LITE.to_owned(), true)]
    );
    rig.stop().await;
}

/// A run that goes on after a restart at another gateway, or on another wire: found against the
/// last call, each its own kind. The first process answers up to the question; the second is a new
/// runtime over the same store with another client.
async fn restarted(first: MockModel, second: MockModel, confirm: SwitchConfirm) -> (Rig, RunId) {
    let store: DynStore = Arc::new(MemoryStore::new());
    let sink = CollectingSink::new();
    let one = Rig::with(first, store.clone(), sink.clone(), |b| b);
    let run = asking(&one).await;
    one.stop().await;
    let two = Rig::with(second, store, sink, move |b| {
        b.model_switch_confirm(confirm)
    });
    (two, run)
}

#[tokio::test]
async fn another_gateway_is_its_own_kind() {
    let (rig, run) = restarted(
        MockModel::new().with_endpoint("openai:aaaa"),
        MockModel::new().with_endpoint("openai:bbbb"),
        SwitchConfirm::Off,
    )
    .await;
    rig.mock.push_text("answered");
    rig.say(run, "ok", "ok").await;
    rig.status(run, RunStatus::Done).await;
    let state = rig.state(run).await;
    assert_eq!(state.switches.len(), 1);
    assert_eq!(state.switches[0].kind, SwitchKind::Gateway);
    assert_eq!(state.switches[0].origin, SwitchOrigin::Config);
    assert_eq!(state.switches[0].decision, SwitchDecision::Warned);
    assert_eq!(models(&rig.mock.requests()), [BASE]);
    rig.stop().await;
}

#[tokio::test]
async fn another_wire_asks_and_a_no_ends_a_run_that_cannot_stay() {
    let (rig, run) = restarted(
        MockModel::new().with_wire(Wire::Chat),
        MockModel::new().with_wire(Wire::Responses),
        SwitchConfirm::On,
    )
    .await;
    rig.say(run, "ok", "ok").await;
    let state = rig.parked_on(run, "adam.model-switch").await;
    assert_eq!(rig.mock.requests().len(), 0, "the new client is not called");
    let pending = state.pending_switch.unwrap();
    assert_eq!(pending.record.kind, SwitchKind::Wire);
    assert!(matches!(&state.pending_wait, Some(PendingWait::Question(q))
            if q.question.contains("written again") && q.question.contains("ends this run")));
    rig.say(run, "no", "no").await;
    let view = rig.status(run, RunStatus::Failed).await;
    assert!(
        view.error
            .as_deref()
            .unwrap_or_default()
            .contains("declined the switch"),
        "{:?}",
        view.error
    );
    assert_eq!(rig.mock.requests().len(), 0);
    rig.stop().await;
}

/// A client that does not say its endpoint is never reported as a gateway switch, and a run with
/// no earlier call is not a switch at all.
#[tokio::test]
async fn nothing_to_compare_is_no_switch() {
    let rig = Rig::new(|b| b);
    rig.mock.push_text("hello");
    let run = rig.start().await;
    rig.status(run, RunStatus::Done).await;
    assert!(rig.state(run).await.switches.is_empty());
    assert!(rig.switch_steps(run).is_empty());
    rig.stop().await;
}

/// The fallback of a locked model is a switch nobody chose: it says so and never waits.
#[tokio::test]
async fn the_locked_model_fallback_never_asks() {
    let rig = Rig::new(|b| b.model_fallback(lite()));
    rig.mock.push_tool_calls(ask_call());
    let run = rig.start().await;
    rig.parked_on(run, "ask").await;
    rig.mock
        .push_error(ModelError::ModelLocked { model: BASE.into() })
        .push_text("on the fallback");
    rig.say(run, "ok", "ok").await;
    rig.status(run, RunStatus::Done).await;
    let state = rig.state(run).await;
    assert_eq!(state.switches.len(), 1);
    assert_eq!(state.switches[0].origin, SwitchOrigin::Fallback);
    assert_eq!(state.switches[0].decision, SwitchDecision::Warned);
    rig.stop().await;
}

/// A crash between the notice and the commit that parks the run: the replay finds the notice in the
/// journal, so the person is told and asked once, and the model is called once per turn.
#[tokio::test]
async fn a_lost_commit_neither_asks_twice_nor_calls_early() {
    use adam_store_testkit::fault::{FaultyStore, Method};

    let faulty = Arc::new(FaultyStore::new(Arc::new(MemoryStore::new())));
    let store: DynStore = faulty.clone();
    let mut rig = Rig::with(MockModel::new(), store, CollectingSink::new(), |b| {
        b.model_choices(vec![lite()])
    });
    let run = asking(&rig).await;
    rig.mock.push_text("answered");
    // The worker rests while the message is delivered and the fault is armed, so that the commit
    // that is lost is the one of the transition that tells and asks.
    rig.pause().await;
    rig.answer_with_pick(run, LITE).await;
    faulty.fail_run(Method::CommitRun, run, 1);
    rig.resume();
    rig.parked_on(run, "adam.model-switch").await;
    assert_eq!(
        faulty.injected(Method::CommitRun),
        1,
        "the commit was lost once"
    );
    assert_eq!(rig.mock.requests().len(), 1);
    assert_eq!(
        rig.switch_steps(run),
        [("switch:1:0".to_owned(), StepState::Waiting)],
        "told once"
    );
    let asked = rig
        .sink
        .events_for(run)
        .into_iter()
        .filter(|e| matches!(e, RunEvent::Custom { kind, payload } if kind == "input_required" && payload["call_id"] == "switch:1:0"))
        .count();
    assert_eq!(asked, 1, "asked once");
    rig.say(run, "yes", "yes").await;
    rig.status(run, RunStatus::Done).await;
    assert_eq!(models(&rig.mock.requests()), [BASE, LITE]);
    rig.stop().await;
}

/// A run that continues another carries its last call, so that a pick in the next run is a switch
/// against the conversation (the engine's test of the fallback covers the told-not-asked return).
#[tokio::test]
async fn a_continued_run_carries_the_last_call() {
    let rig = Rig::new(|b| b.model_choices(vec![lite()]));
    let run = asking(&rig).await;
    rig.mock.push_text("on the picked model");
    rig.answer_with_pick(run, LITE).await;
    rig.parked_on(run, "adam.model-switch").await;
    rig.say(run, "yes", "yes").await;
    rig.status(run, RunStatus::Done).await;
    // The conversation goes on in a new run whose context names no model.
    let state = rig.state(run).await;
    let next = state.continued("and again", run);
    assert_eq!(next.last_call.as_ref().unwrap().binding.model, LITE);
    rig.stop().await;
}

/// A pick that names a person's own model (`own.` and a well-formed name) is called as named, with no
/// binding for it in the agent: the gateway is the authority on whether it is the person's.
/// Later turns keep it. Anything else with no binding runs on the agent's own model.
#[tokio::test]
async fn an_own_model_pick_is_called_as_named_and_kept() {
    let rig = Rig::new(|b| b.model_switch_confirm(SwitchConfirm::Off));
    let run = asking(&rig).await;
    rig.mock.push_tool_calls(ask_call());
    rig.answer_with_pick(run, "own.openai.gpt-4.1").await;
    rig.parked_on(run, "ask").await;
    rig.mock.push_text("done");
    rig.say(run, "again", "go on").await;
    rig.status(run, RunStatus::Done).await;
    assert_eq!(
        models(&rig.mock.requests()),
        [BASE, "own.openai.gpt-4.1", "own.openai.gpt-4.1"]
    );
    rig.stop().await;
}

#[tokio::test]
async fn a_pick_that_is_not_a_well_formed_own_name_keeps_the_agents_model() {
    for alias in [
        "own.",
        "own.a b",
        "own.a/b",
        "own.a:b",
        "Own.openai.x",
        "own.openai.GPT-4",
        "other.openai.x",
        "unbound-model",
    ] {
        let rig = Rig::new(|b| b.model_switch_confirm(SwitchConfirm::Off));
        let run = asking(&rig).await;
        rig.mock.push_text("done");
        rig.answer_with_pick(run, alias).await;
        rig.status(run, RunStatus::Done).await;
        assert_eq!(models(&rig.mock.requests()), [BASE, BASE], "{alias:?}");
        rig.stop().await;
    }
}
