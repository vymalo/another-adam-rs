//! The `session_send` tool (session messaging, card C11, ANR-1725): one session messages another
//! through `InProcessLink`, a replay of the journaled step does not duplicate, a failed send is
//! the coarse class with the id, and the person's switch refuses with words the model reads.
//!
//! `MemoryStore` only: nothing here needs a database.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use adam_cell::Cell;
use adam_core::{DynStore, MemoryStore, RunId};
use adam_llm_agent::{SESSION_SEND, SessionSend, Tool, ToolCtx, ToolOutput};
use adam_runtime::{
    Agent, AgentError, Ctx, Inbound, NoopSink, Runtime, SESSION_MESSAGE_KIND, SessionConfig,
    SessionHeader, SessionInbox, SessionMode, Transition,
};
use adam_session_link::{InProcessLink, MessageId, SessionId};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

/// An agent that parks after every turn and keeps what its inbox gave it.
#[derive(Clone)]
struct Recorder {
    name: String,
    taken: Arc<Cell<Vec<Inbound>>>,
    steps: Arc<AtomicUsize>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct State {
    turns: u32,
}

impl Recorder {
    fn new() -> Self {
        Self {
            name: format!("recorder-{}", Uuid::new_v4().simple()),
            taken: Arc::default(),
            steps: Arc::default(),
        }
    }

    fn taken(&self) -> Vec<Inbound> {
        self.taken.read(Clone::clone)
    }

    fn steps(&self) -> usize {
        self.steps.load(SeqCst)
    }
}

#[async_trait]
impl Agent for Recorder {
    type State = State;

    fn name(&self) -> &str {
        &self.name
    }

    fn init(&self, _input: Inbound) -> Result<State, AgentError> {
        Ok(State::default())
    }

    async fn step(&self, ctx: &mut Ctx, mut state: State) -> Result<Transition<State>, AgentError> {
        self.steps.fetch_add(1, SeqCst);
        let taken = ctx.take_inbox();
        self.taken.with(|seen| seen.extend(taken));
        state.turns += 1;
        Ok(Transition::Park {
            state,
            wake_at: None,
        })
    }
}

fn runtime(agent: &Recorder) -> Runtime {
    let store: DynStore = Arc::new(MemoryStore::new());
    Runtime::builder(store)
        .agent(agent.clone())
        .worker_id(format!("w-{}", Uuid::new_v4().simple()))
        .poll_interval(Duration::from_millis(10))
        .lease_ttl(Duration::from_secs(10))
        .build()
}

fn session(id: &str) -> SessionId {
    SessionId::new(id).expect("an id")
}

/// The header of a round of `id`, with the session's own config when it sets one.
fn header(id: RunId, config: Option<SessionConfig>) -> SessionHeader {
    SessionHeader {
        id,
        agent: "recorder".to_owned(),
        description: "a test session".to_owned(),
        mode: SessionMode::Open,
        closed: false,
        closing: false,
        editing: false,
        deleted: false,
        round: 1,
        root: None,
        workspace: None,
        visible: false,
        config,
        spent: 0,
        edits: Vec::new(),
    }
}

fn ctx(session: RunId, call: &str, config: Option<SessionConfig>) -> ToolCtx {
    ToolCtx::detached(SESSION_SEND, call, Arc::new(NoopSink))
        .with_session(Some(Arc::new(header(session, config))))
}

fn text(output: &ToolOutput) -> &str {
    output.content.as_str()
}

/// Wait for `done`, with a deadline.
async fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The receiver: a runtime, a run of `Recorder` that serves session `b`, and the pump.
async fn receiver(link: &InProcessLink) -> (Runtime, RunId, Recorder, Arc<SessionInbox>) {
    let agent = Recorder::new();
    let rt = runtime(&agent);
    let run = rt
        .start(
            agent.name(),
            Inbound::new("message", json!({"text": "hi"})),
            Some("b"),
        )
        .await
        .expect("a run");
    let inbox = Arc::new(SessionInbox::new(rt.clone(), Arc::new(link.clone())));
    (rt, run, agent, inbox)
}

#[tokio::test]
async fn a_send_between_two_sessions_is_delivered_once_and_a_replay_does_not_duplicate() {
    let link = InProcessLink::new();
    let (rt, run, agent, inbox) = receiver(&link).await;
    let pump = inbox.serve(session("b"), move || Some(run));
    let tool = SessionSend::new(Arc::clone(&inbox));
    let sender = ctx(RunId::new(), "call-1", None);

    let first = tool
        .call(&sender, json!({"to": "b", "message": "the build is green"}))
        .await
        .expect("a result");
    assert!(!first.is_error, "{first:?}");
    let id = text(&first)
        .strip_prefix("delivered ")
        .expect("the word and the id");
    let id = MessageId::parse_hex(id).expect("a message id");
    assert_eq!(
        rt.view(run)
            .await
            .expect("a view")
            .expect("the run")
            .pending_inbox,
        1
    );

    // The receiving run reads it: one message, of the session kind, from the sending session.
    let worker = {
        let rt = rt.clone();
        tokio::spawn(async move { rt.run_worker(std::future::pending::<()>()).await })
    };
    wait_for("the run to read its message", || agent.steps() > 0).await;
    worker.abort();
    let taken = agent.taken();
    assert_eq!(taken.len(), 1, "{taken:?}");
    assert_eq!(taken[0].kind, SESSION_MESSAGE_KIND);
    assert_eq!(taken[0].id, id.hex());
    assert_eq!(taken[0].payload["messageId"], id.hex());
    assert!(
        taken[0].payload["text"]
            .as_str()
            .is_some_and(|text| text.ends_with("the build is green")),
        "{:?}",
        taken[0].payload
    );
    let start = Instant::now();
    loop {
        let view = rt.view(run).await.expect("a view").expect("the run");
        if view.waiting {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the run never parked again"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    // The journaled step runs again (a crash before its record): the same run and call send the
    // same id, and the link's id table answers it as delivered — the run has already read the
    // first copy and is not woken again, so nothing reaches it a second time.
    let again = tool
        .call(&sender, json!({"to": "b", "message": "the build is green"}))
        .await
        .expect("a result");
    assert!(!again.is_error, "{again:?}");
    assert_eq!(text(&again), format!("delivered {id}"));
    assert_eq!(
        rt.view(run)
            .await
            .expect("a view")
            .expect("the run")
            .pending_inbox,
        0,
        "the link drops the repeat of the id"
    );
    pump.abort();
}

#[tokio::test]
async fn a_switch_that_is_off_refuses_the_send_with_a_reason_the_model_reads() {
    let link = InProcessLink::new();
    let (rt, run, _agent, inbox) = receiver(&link).await;
    let pump = inbox.serve(session("b"), move || Some(run));
    let tool = SessionSend::new(Arc::clone(&inbox));
    let config = SessionConfig::from_value(json!({"sessionSend": false})).expect("a config");
    let sender = ctx(RunId::new(), "call-1", Some(config));

    let refused = tool
        .call(&sender, json!({"to": "b", "message": "hello"}))
        .await
        .expect("a result");
    assert!(refused.is_error, "{refused:?}");
    assert!(text(&refused).contains("not_delivered"), "{refused:?}");
    assert!(text(&refused).contains("session_send"), "{refused:?}");
    assert_eq!(
        rt.view(run)
            .await
            .expect("a view")
            .expect("the run")
            .pending_inbox,
        0,
        "nothing was sent"
    );
    pump.abort();
}

#[tokio::test]
async fn a_failed_send_is_the_coarse_class_and_the_id() {
    let link = InProcessLink::new();
    let (rt, run, _agent, inbox) = receiver(&link).await;
    // `b` has a run; `c` has a subscriber but no run; `d` has nobody.
    let pump_b = inbox.serve(session("b"), move || Some(run));
    let pump_c = inbox.serve(session("c"), || None);
    let tool = SessionSend::new(Arc::clone(&inbox));

    let no_route = tool
        .call(
            &ctx(RunId::new(), "call-1", None),
            json!({"to": "d", "message": "hello"}),
        )
        .await
        .expect("a result");
    assert!(no_route.is_error, "{no_route:?}");
    let words: Vec<&str> = text(&no_route).split_whitespace().collect();
    assert_eq!(words[0], "unreachable", "{no_route:?}");
    MessageId::parse_hex(words[1]).expect("the id");

    let no_run = tool
        .call(
            &ctx(RunId::new(), "call-2", None),
            json!({"to": "c", "message": "hello"}),
        )
        .await
        .expect("a result");
    assert!(no_run.is_error, "{no_run:?}");
    let words: Vec<&str> = text(&no_run).split_whitespace().collect();
    assert_eq!(
        words[0], "not_delivered",
        "a message never starts a run: {no_run:?}"
    );
    MessageId::parse_hex(words[1]).expect("the id");
    // Neither failed send reached a run.
    assert_eq!(
        rt.view(run)
            .await
            .expect("a view")
            .expect("the run")
            .pending_inbox,
        0
    );
    pump_b.abort();
    pump_c.abort();
}

#[tokio::test]
async fn a_message_over_the_body_bound_is_refused_before_it_is_sent() {
    let link = InProcessLink::new();
    let (_rt, _run, _agent, inbox) = receiver(&link).await;
    let tool = SessionSend::new(Arc::clone(&inbox));
    let big: Value = json!({
        "to": "b",
        "message": "x".repeat(adam_llm_agent::MAX_SESSION_MESSAGE_BYTES + 1),
    });
    let refused = tool
        .call(&ctx(RunId::new(), "call-1", None), big)
        .await
        .expect("a result");
    assert!(refused.is_error, "{refused:?}");
    assert!(text(&refused).contains("at most"), "{refused:?}");
}
