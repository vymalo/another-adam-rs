//! The inbox hook of session messaging (card C11, ANR-1725): one session's message lands in the
//! inbox of the run that already serves the other session, a repeat leaves one item, a session
//! with no run is refused, and a failure that outlived its call lands in the sender's own inbox.
//!
//! `MemoryStore` only: nothing here needs a database.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use adam_cell::Cell;
use adam_core::{DynStore, MemoryStore, RunId, Timestamp};
use adam_runtime::{
    Agent, AgentError, Ctx, Inbound, Runtime, SESSION_DELIVERY_FAILED_KIND, SESSION_MESSAGE_KIND,
    SessionInbox, Transition,
};
use adam_session_link::{
    DeliveryFailed, FailClass, InProcessLink, MessageId, SessionId, SessionLink, SessionMessage,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// An agent that parks after every turn and keeps what its inbox gave it, so a test can say what
/// was delivered.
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

fn store() -> DynStore {
    Arc::new(MemoryStore::new())
}

fn runtime(store: &DynStore, agent: &Recorder) -> Runtime {
    Runtime::builder(store.clone())
        .agent(agent.clone())
        .worker_id(format!("w-{}", Uuid::new_v4().simple()))
        .poll_interval(Duration::from_millis(10))
        .lease_ttl(Duration::from_secs(10))
        .build()
}

fn session(id: &str) -> SessionId {
    SessionId::new(id).expect("an id")
}

fn message(from: &SessionId, to: &SessionId) -> SessionMessage {
    let now = Timestamp::now();
    let expires = Timestamp::from_millisecond(now.as_millisecond() + 60_000).expect("a time");
    SessionMessage::text(from.clone(), to.clone(), 1, "hello", now, expires)
}

/// Wait for `done`, with a deadline: nothing here sleeps for a fixed time to make something true.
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

#[tokio::test]
async fn a_message_lands_once_and_a_repeat_leaves_one_item() {
    let store = store();
    let agent = Recorder::new();
    let rt = runtime(&store, &agent);
    let run = rt
        .start(
            agent.name(),
            Inbound::new("message", json!({"text": "hi"})),
            Some("b"),
        )
        .await
        .expect("a run");
    let link = InProcessLink::new();
    let inbox = SessionInbox::new(rt.clone(), Arc::new(link.clone()));
    let served = inbox.serve(session("b"), move || Some(run));

    let sent = message(&session("a"), &session("b"));
    let id = sent.id;
    link.send(sent.clone()).await.expect("delivered");
    assert_eq!(
        rt.view(run)
            .await
            .expect("a view")
            .expect("the run")
            .pending_inbox,
        1
    );

    // The same id again (a second route, a replayed step): the link's id table answers the sender
    // and the run keeps one item.
    link.send(sent).await.expect("answered as delivered");
    assert_eq!(
        rt.view(run)
            .await
            .expect("a view")
            .expect("the run")
            .pending_inbox,
        1,
        "a repeat of the id leaves one item"
    );

    // The hook without the link's table (another adapter that does not deduplicate): the runtime's
    // own check leaves one item for one id.
    let direct = message(&session("a"), &session("b"));
    inbox.deliver(run, direct.clone()).await.expect("delivered");
    inbox.deliver(run, direct).await.expect("answered");
    assert_eq!(
        rt.view(run)
            .await
            .expect("a view")
            .expect("the run")
            .pending_inbox,
        2,
        "the runtime drops the repeat of the id too"
    );

    // The run reads the inbox: one item, of the session kind, with the message's id and sender.
    let worker = {
        let rt = rt.clone();
        tokio::spawn(async move { rt.run_worker(std::future::pending::<()>()).await })
    };
    wait_for("the run to read its inbox", || agent.steps() > 0).await;
    worker.abort();
    let taken = agent.taken();
    assert_eq!(taken.len(), 2, "{taken:?}");
    assert_eq!(taken[0].kind, SESSION_MESSAGE_KIND);
    assert_eq!(taken[0].id, id.hex());
    assert_eq!(taken[0].payload["from"], "a");
    assert!(
        taken[0].payload["text"]
            .as_str()
            .is_some_and(|text| text.contains("another session of the same person (a)")),
        "{:?}",
        taken[0].payload
    );
    served.abort();
}

#[tokio::test]
async fn a_session_with_no_run_is_not_delivered_and_one_with_no_route_is_unreachable() {
    let store = store();
    let agent = Recorder::new();
    let rt = runtime(&store, &agent);
    let link = InProcessLink::new();
    let inbox = SessionInbox::new(rt.clone(), Arc::new(link.clone()));
    // The session is subscribed, but it has no run: a message would have to start one.
    let served = inbox.serve(session("b"), || None);

    let error = link
        .send(message(&session("a"), &session("b")))
        .await
        .expect_err("no run");
    assert_eq!(error.class, FailClass::NotDelivered);

    // Nobody serves this session at all: no route.
    let error = link
        .send(message(&session("a"), &session("c")))
        .await
        .expect_err("no route");
    assert_eq!(error.class, FailClass::Unreachable);
    served.abort();
}

#[tokio::test]
async fn a_failure_that_outlived_its_call_lands_in_the_senders_inbox_once() {
    let store = store();
    let agent = Recorder::new();
    let rt = runtime(&store, &agent);
    let run = rt
        .start(
            agent.name(),
            Inbound::new("message", json!({"text": "hi"})),
            Some("a"),
        )
        .await
        .expect("a run");
    let inbox = SessionInbox::new(rt.clone(), Arc::new(InProcessLink::new()));
    let notice = DeliveryFailed {
        id: MessageId::from_bytes([7; 16]),
        class: FailClass::NotDelivered,
        to: session("b"),
    };

    assert!(
        inbox.notify_failed(run, &notice).await,
        "the first notice lands"
    );
    assert!(
        !inbox.notify_failed(run, &notice).await,
        "the same notice a second time is dropped"
    );
    assert_eq!(
        rt.view(run)
            .await
            .expect("a view")
            .expect("the run")
            .pending_inbox,
        1
    );

    let worker = {
        let rt = rt.clone();
        tokio::spawn(async move { rt.run_worker(std::future::pending::<()>()).await })
    };
    wait_for("the run to read the notice", || agent.steps() > 0).await;
    worker.abort();
    let taken = agent.taken();
    assert_eq!(taken.len(), 1, "{taken:?}");
    assert_eq!(taken[0].kind, SESSION_DELIVERY_FAILED_KIND);
    assert_eq!(taken[0].id, "07070707070707070707070707070707");
    assert_eq!(taken[0].payload["class"], "not_delivered");
    assert_eq!(taken[0].payload["to"], "b");
}

#[tokio::test]
async fn a_notice_for_a_finished_run_is_the_log_only() {
    let store = store();
    let agent = Recorder::new();
    let rt = runtime(&store, &agent);
    let run: RunId = rt
        .start(
            agent.name(),
            Inbound::new("message", json!({"text": "hi"})),
            Some("a"),
        )
        .await
        .expect("a run");
    rt.cancel(run, "test").await.expect("cancelled");
    let inbox = SessionInbox::new(rt.clone(), Arc::new(InProcessLink::new()));
    let notice = DeliveryFailed {
        id: MessageId::from_bytes([9; 16]),
        class: FailClass::Unreachable,
        to: session("b"),
    };
    assert!(
        !inbox.notify_failed(run, &notice).await,
        "a run that is gone takes no notice"
    );
}
