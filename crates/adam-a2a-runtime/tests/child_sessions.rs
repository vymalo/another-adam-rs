//! `child-sessions/v1` on the A2A backend, by a real `LlmAgent` helper on a real `Runtime`: a
//! person starts a session, follows its rounds as tasks, talks to it, edits its config, stops a
//! round and closes it; the parent task says its sessions; and every request that is not the
//! caller's, not activated or malformed is refused before anything is written.
//!
//! Run against `MemoryStore` always and against PostgreSQL when `ADAM_TEST_POSTGRES_URL` is set.
//! Nothing sleeps for a fixed time: the helper's model call is held at a gate, and the few polls
//! wait for a state with a deadline.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use a2a::{Message, Part, Role, Task, TaskState};
use adam_a2a::{
    A2aServer, ACCESS_TIER_EXTENSION, AccessTier, AccessTiers, AgentCardConfig, AuthConfig,
    BackendError, CHILD_SESSIONS_EXTENSION, Caller, ExtensionConfig, STEER_EXTENSION, TaskBackend,
    TaskEvent, TaskQuery,
};
use adam_a2a_runtime::{ChildSessionAgent, ChildSessions, RuntimeTaskBackend};
use adam_core::{DynStore, MemoryStore, NewRun, RunId, RunStatus, RunUpdate, Timestamp};
use adam_llm_agent::{
    LlmAgent, SessionAgent, SessionTools, Tool, ToolAccess, ToolCtx, ToolError, ToolOutput,
};
use adam_model::{
    DynModel, MockModel, ModelClient, ModelDelta, ModelError, ModelRequest, ModelResponse,
    ToolCall, Usage,
};
use adam_runtime::{
    BroadcastSink, ManualClock, Runtime, SessionBounds, SessionEditor, SessionHeader,
    SessionLimits, child_run_id, parse_session_conversation_id,
};
use adam_store_testkit::counting::CountingStore;
use adam_store_testkit::fault::{FaultyStore, Method};
use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};
use uuid::Uuid;

async fn stores() -> Vec<DynStore> {
    let mut all: Vec<DynStore> = vec![Arc::new(MemoryStore::new())];
    if let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") {
        let store = adam_store_postgres::PgStore::connect(&url)
            .await
            .expect("connect to postgres");
        adam_core::Store::migrate(&store).await.expect("migrate");
        all.push(Arc::new(store));
    }
    all
}

fn uniq(prefix: &str) -> String {
    format!("{prefix}-{}", RunId::new())
}

#[derive(Default)]
struct Gate {
    reached: Notify,
    release: Notify,
}

/// Wraps a model: the first call waits at the gate when `armed`.
struct GateModel {
    inner: Arc<MockModel>,
    calls: AtomicUsize,
    hold_on: Option<usize>,
    /// How many calls from `hold_on` on wait at the gate (one unless a test holds several).
    hold_count: usize,
    gate: Arc<Gate>,
}

impl GateModel {
    async fn hold(&self) {
        let n = self.calls.fetch_add(1, SeqCst);
        if self
            .hold_on
            .is_some_and(|h| (h..h + self.hold_count).contains(&n))
        {
            self.gate.reached.notify_one();
            self.gate.release.notified().await;
        }
    }
}

#[async_trait]
impl ModelClient for GateModel {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        self.hold().await;
        self.inner.complete(req).await
    }

    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        self.hold().await;
        self.inner.stream(req).await
    }
}

/// A tool of the helper's that asks the person: the round parks on it (ADR 0045 decision 9).
struct Ask;

#[async_trait]
impl Tool for Ask {
    fn spec(&self) -> adam_model::ToolSpec {
        adam_model::ToolSpec {
            name: "ask".into(),
            description: "asks the person".into(),
            parameters: json!({
                "type": "object",
                "properties": {"question": {"type": "string"}},
                "required": ["question"],
            }),
        }
    }

    fn asks_user(&self) -> bool {
        true
    }

    async fn call(&self, _ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        Err(ToolError::needs_input(
            args["question"].as_str().unwrap_or("which one?"),
        ))
    }
}

/// A subagent's own tool on the helper: a call runs it as a one-shot session of the parent and
/// waits for its answer (`adam_assembly::SubagentTool`, ADR 0089 slice C1).
struct OneShot {
    helper: String,
}

#[async_trait]
impl Tool for OneShot {
    fn spec(&self) -> adam_model::ToolSpec {
        adam_model::ToolSpec {
            name: "helper_once".into(),
            description: "asks the helper once".into(),
            parameters: json!({
                "type": "object",
                "properties": {"message": {"type": "string"}},
                "required": ["message"],
            }),
        }
    }

    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let message = args["message"].as_str().unwrap_or_default();
        let run = ctx
            .start_one_shot_session(&self.helper, message, None)
            .await?;
        Err(ToolError::AwaitRun { run })
    }
}

/// A tool of the parent's that waits at a gate, and may run beside a start.
struct Slow(Arc<Gate>);

#[async_trait]
impl Tool for Slow {
    fn spec(&self) -> adam_model::ToolSpec {
        adam_model::ToolSpec {
            name: "slow".into(),
            description: "takes a while".into(),
            parameters: json!({"type": "object"}),
        }
    }

    fn access(&self, _args: &Value) -> ToolAccess {
        ToolAccess::Independent
    }

    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.0.reached.notify_one();
        self.0.release.notified().await;
        Ok(ToolOutput::text("ok"))
    }
}

struct Rig {
    store: DynStore,
    runtime: Runtime,
    backend: RuntimeTaskBackend,
    parent_mock: Arc<MockModel>,
    helper_mock: Arc<MockModel>,
    hidden_mock: Arc<MockModel>,
    hidden: String,
    /// The agent name the backend serves (`RuntimeTaskBackend::new`'s third argument), as the
    /// runner registers it.
    parent: String,
    gate: Arc<Gate>,
    /// Holds the parent's model, when `hold_parent_on` says.
    parent_gate: Arc<Gate>,
    /// Holds the hidden agent's model, when `nested`.
    hidden_gate: Arc<Gate>,
    helper: String,
    worker: Option<(oneshot::Sender<()>, tokio::task::JoinHandle<()>)>,
}

struct Options {
    hold_helper_on: Option<usize>,
    hold_helper_count: usize,
    hold_parent_on: Option<usize>,
    max_open: u32,
    tiers: bool,
    listing_page: usize,
    max_rounds: u32,
    /// `ChildSessions::with_limits`, applied last.
    limits: Option<SessionLimits>,
    /// The runtime's idle TTL and clock, when a test moves time.
    idle: Option<(Duration, ManualClock)>,
    /// How often a subscription re-reads the durable run: the pump's fallback poll, and therefore
    /// the interval on which a session change is noticed. 10 ms unless a test pins the real bound.
    view_poll: Duration,
    /// The helper has a tool that asks the person.
    asks: bool,
    /// The parent has a subagent's own tool on the helper ([`OneShot`]).
    one_shot: bool,
    /// The helper has [`OneShot`] on the hidden agent, whose second call waits at `hidden_gate`.
    nested: bool,
    /// The parent has [`Slow`], which waits at `parent_gate` and may run beside a start.
    slow: bool,
    /// The bounds the card's helper is held to for a `start.config` (ADR 0054).
    bounds: Option<SessionBounds>,
}

impl Options {
    fn new() -> Self {
        Self {
            hold_helper_on: None,
            hold_helper_count: 1,
            hold_parent_on: None,
            max_open: 16,
            tiers: false,
            listing_page: 100,
            max_rounds: 20,
            limits: None,
            idle: None,
            view_poll: Duration::from_millis(10),
            asks: false,
            one_shot: false,
            nested: false,
            slow: false,
            bounds: None,
        }
    }
}

impl Rig {
    fn new(store: &DynStore) -> Self {
        Self::with(store, Options::new())
    }

    fn with(store: &DynStore, options: Options) -> Self {
        let parent = uniq("parent");
        let helper = uniq("helper");
        let parent_mock = Arc::new(MockModel::new());
        let helper_mock = Arc::new(MockModel::new());
        let hidden = uniq("hidden");
        let hidden_mock = Arc::new(MockModel::new());
        let gate = Arc::new(Gate::default());
        let parent_gate = Arc::new(Gate::default());
        let parent_model: DynModel = Arc::new(GateModel {
            inner: parent_mock.clone(),
            calls: AtomicUsize::new(0),
            hold_on: options.hold_parent_on,
            hold_count: 1,
            gate: parent_gate.clone(),
        });
        let helper_model: DynModel = Arc::new(GateModel {
            inner: helper_mock.clone(),
            calls: AtomicUsize::new(0),
            hold_on: options.hold_helper_on,
            hold_count: options.hold_helper_count,
            gate: gate.clone(),
        });
        let tools = SessionTools::new([
            SessionAgent {
                name: "helper".into(),
                agent: helper.clone(),
                description: "Does a piece of work.".into(),
                within: None,
                remote: false,
                bounds: SessionBounds::default(),
                session: adam_llm_agent::SessionDefaults::default(),
            },
            // A helper the model may start but the card does not list.
            SessionAgent {
                name: "hidden".into(),
                agent: hidden.clone(),
                description: "Not on the card.".into(),
                within: None,
                remote: false,
                bounds: SessionBounds::default(),
                session: adam_llm_agent::SessionDefaults::default(),
            },
        ]);
        let mut parent_agent = LlmAgent::builder(&parent, parent_model, "m")
            .session_agents([helper.clone(), hidden.clone()]);
        for tool in tools.tools() {
            parent_agent = parent_agent.dyn_tool(tool);
        }
        if options.one_shot {
            parent_agent = parent_agent.tool(OneShot {
                helper: helper.clone(),
            });
        }
        if options.slow {
            parent_agent = parent_agent.tool(Slow(parent_gate.clone()));
        }
        let events = BroadcastSink::default();
        let mut builder = Runtime::builder(store.clone());
        if let Some((ttl, clock)) = &options.idle {
            builder = builder.session_idle_ttl(*ttl).clock(clock.clone());
        }
        let hidden_gate = Arc::new(Gate::default());
        let hidden_model: DynModel = Arc::new(GateModel {
            inner: hidden_mock.clone(),
            calls: AtomicUsize::new(0),
            hold_on: options.nested.then_some(1),
            hold_count: 1,
            gate: hidden_gate.clone(),
        });
        let mut helper_agent = LlmAgent::builder(&helper, helper_model, "m");
        if options.nested {
            helper_agent = helper_agent.tool(OneShot {
                helper: hidden.clone(),
            });
        }
        if options.asks {
            helper_agent = helper_agent.tool(Ask);
        }
        let runtime = builder
            .agent(parent_agent.build())
            .agent(helper_agent.build())
            .agent(LlmAgent::builder(&hidden, hidden_model, "m").build())
            .event_sink(events.clone())
            .poll_interval(Duration::from_millis(10))
            .build();
        let planner = ChildSessionAgent::new("planner", helper.clone(), "Plans.");
        let planner = match &options.bounds {
            Some(bounds) => planner.with_bounds(bounds.clone()),
            None => planner,
        };
        let sessions = ChildSessions::new([planner], options.max_open)
            .unwrap()
            .with_listing_page(options.listing_page)
            .with_max_rounds(options.max_rounds);
        let sessions = match options.limits {
            Some(limits) => sessions.with_limits(limits),
            None => sessions,
        };
        let mut backend = RuntimeTaskBackend::new(runtime.clone(), events, parent.clone())
            .with_poll_interval(options.view_poll)
            .with_child_sessions(sessions);
        if options.tiers {
            backend = backend.with_access_tiers(
                AccessTiers::new([AccessTier::Plan, AccessTier::Auto], AccessTier::Auto).unwrap(),
            );
        }
        let (stop, rx) = oneshot::channel::<()>();
        let rt = runtime.clone();
        let handle = tokio::spawn(async move {
            let _ = rt
                .run_worker(async {
                    let _ = rx.await;
                })
                .await;
        });
        Self {
            store: store.clone(),
            runtime,
            backend,
            parent_mock,
            helper_mock,
            hidden_mock,
            hidden,
            parent,
            gate,
            parent_gate,
            hidden_gate,
            helper,
            worker: Some((stop, handle)),
        }
    }

    async fn stop(mut self) {
        if let Some((stop, handle)) = self.worker.take() {
            let _ = stop.send(());
            let _ = tokio::time::timeout(Duration::from_secs(10), handle).await;
        }
    }

    async fn submit(
        &self,
        caller: &Caller,
        mut message: Message,
        task_id: Option<&str>,
    ) -> Result<Task, BackendError> {
        if let Some(metadata) = &mut message.metadata {
            metadata.values_mut().for_each(as_doubles);
        }
        let context = message.context_id.clone();
        self.backend
            .submit(caller.clone(), message, task_id.map(str::to_owned), context)
            .await
    }

    /// Start a session as `caller` in `context` (a new one when `None`), keep-open as asked.
    async fn start(
        &self,
        caller: &Caller,
        context: Option<&str>,
        text: &str,
        keep_open: bool,
    ) -> Task {
        let mut message = said(text, context);
        message.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "Plan it", "keepOpen": keep_open}}),
        )]));
        self.submit(caller, message, None).await.expect("start")
    }

    async fn task(&self, caller: &Caller, id: &str) -> Task {
        self.backend
            .get(caller, id)
            .await
            .expect("get")
            .expect("task")
    }

    async fn until(&self, caller: &Caller, id: &str, state: TaskState) -> Task {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let task = self.task(caller, id).await;
            if task.status.state == state {
                return task;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {state:?}; last {:?}",
                task.status.state
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

/// Every number of `value` as a double, which is how A2A hands a message's metadata over whatever
/// the client wrote: `2` arrives as `2.0`.
fn as_doubles(value: &mut Value) {
    match value {
        Value::Number(number) => *value = json!(number.as_f64().expect("a double")),
        Value::Array(items) => items.iter_mut().for_each(as_doubles),
        Value::Object(members) => members.values_mut().for_each(as_doubles),
        Value::Null | Value::Bool(_) | Value::String(_) => {}
    }
}

fn said(text: &str, context: Option<&str>) -> Message {
    let mut message = Message::new(Role::User, vec![Part::text(text)]);
    message.context_id = context.map(str::to_owned);
    message
}

/// The instant the store wrote as `created_at` of `run`.
async fn created_at(store: &DynStore, run: RunId) -> Timestamp {
    store
        .load_run(run)
        .await
        .expect("store")
        .expect("the run")
        .created_at
}

/// The instant the store wrote as `updated_at` of `run`.
async fn updated_at(store: &DynStore, run: RunId) -> Timestamp {
    store
        .load_run(run)
        .await
        .expect("store")
        .expect("the run")
        .updated_at
}

/// Wait until the store's clock is strictly past `at`, so a run created next is strictly later
/// than `at` by both stamps. The stores keep milliseconds, so two runs made back to back can share
/// one; a test that means "created later" says so by waiting for the clock rather than by timing.
/// The clock waited on is the stores' own, truncated to the millisecond: `at` is a stored stamp, so
/// the nanosecond clock is already "past" it for the rest of the millisecond it was written in,
/// and a run made then would share it and win the `(updated_at, id)` order by its random id.
async fn clock_past(at: Timestamp) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while adam_core::store::now() <= at {
        assert!(
            Instant::now() < deadline,
            "the clock did not move past {at:?}"
        );
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

/// A child run of `root`, in the same conversation and registered under the **same agent name** as
/// the root: the case ADR 0045 slice 7 names, an agent registered under its root's name, whose run
/// a listing of the context's tasks must skip. `done` so no worker claims it.
async fn child_run(store: &DynStore, agent: &str, conversation: &str, root: RunId) -> RunId {
    let run = NewRun::new(agent, json!({ "kind": "child" }))
        .conversation(conversation)
        .parent(root)
        .status(RunStatus::Done);
    store
        .create_run(run)
        .await
        .expect("create the child run")
        .id
}

fn alice() -> Caller {
    activated("alice")
}

fn activated(subject: &str) -> Caller {
    let mut caller = Caller::new(subject);
    caller.extensions = vec![CHILD_SESSIONS_EXTENSION.to_owned()];
    caller
}

fn plain(subject: &str) -> Caller {
    Caller::new(subject)
}

fn object(task: &Task) -> Value {
    task.metadata
        .as_ref()
        .and_then(|m| m.get(CHILD_SESSIONS_EXTENSION))
        .cloned()
        .unwrap_or(Value::Null)
}

fn invalid(result: Result<Task, BackendError>) -> bool {
    matches!(result, Err(BackendError::InvalidParams(_)))
}

fn unsupported(result: Result<Task, BackendError>) -> bool {
    matches!(result, Err(BackendError::UnsupportedOperation(_)))
}

fn close_message(context: &str, cancel: bool) -> Message {
    let mut message = said("close", Some(context));
    message.metadata = Some(HashMap::from([(
        CHILD_SESSIONS_EXTENSION.to_owned(),
        json!({"close": {"cancel": cancel}}),
    )]));
    message
}

fn edit_message(context: &str, config: Value) -> Message {
    let mut message = said("edit", Some(context));
    message.metadata = Some(HashMap::from([(
        CHILD_SESSIONS_EXTENSION.to_owned(),
        json!({"edit": {"config": config}}),
    )]));
    message
}

/// The session id of a round's child context.
fn session_of(context_id: &str) -> RunId {
    parse_session_conversation_id(context_id)
        .expect("a child context")
        .1
}

/// A person's `edit` (ADR 0054, decision 11) of an idle session: a round that calls no model, in
/// the same child context, which writes the config into the header and records the edit as the
/// person's; the next message runs with it.
#[tokio::test]
async fn an_edit_of_an_idle_session_is_a_round_that_calls_no_model() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                bounds: Some(SessionBounds::default()),
                ..Options::new()
            },
        );
        rig.helper_mock
            .push_text("a plan")
            .push_text("a second plan");
        let one = rig.start(&alice(), None, "plan it", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        let session = session_of(&one.context_id);

        let edited = rig
            .submit(
                &alice(),
                edit_message(
                    &one.context_id,
                    json!({"maxTurns": 10, "tokenBudget": 5_000}),
                ),
                None,
            )
            .await
            .expect("an edit within the bounds");
        assert_ne!(edited.id, one.id, "a round of its own");
        assert_eq!(edited.context_id, one.context_id);
        assert_eq!(object(&edited)["round"], 2);
        assert_eq!(object(&edited)["by"], "person");
        assert_eq!(
            object(&edited)["config"],
            json!({"maxTurns": 10, "tokenBudget": 5_000}),
            "the session object says what it now runs with"
        );
        rig.until(&alice(), &edited.id, TaskState::Completed).await;
        assert_eq!(
            rig.helper_mock.requests().len(),
            1,
            "the edit called no model"
        );
        let header = rig.round_header(session).await;
        assert_eq!(header.round, 2);
        assert!(header.editing, "the round only edited the session");
        let config = header.config.expect("the header holds the edit");
        assert_eq!(config.max_turns, Some(10));
        assert_eq!(config.token_budget, Some(5_000));
        assert_eq!(header.edits.len(), 1);
        assert_eq!(header.edits[0].by, SessionEditor::Person);
        assert_eq!(header.edits[0].round, 2, "the round it was delivered to");
        assert_eq!(
            header.edits[0].members,
            vec!["maxTurns".to_owned(), "tokenBudget".to_owned()]
        );

        // The session is idle again, and the next round runs with the edit.
        let two = rig
            .submit(&alice(), said("go on", Some(&one.context_id)), None)
            .await
            .expect("a message after an edit");
        assert_eq!(object(&two)["round"], 3);
        rig.until(&alice(), &two.id, TaskState::Completed).await;
        assert_eq!(rig.helper_mock.requests().len(), 2);
        assert_eq!(
            object(&rig.task(&alice(), &two.id).await)["config"],
            json!({"maxTurns": 10, "tokenBudget": 5_000})
        );
        rig.stop().await;
    }
}

/// A person's `edit` of a working session is delivered into the open round: no new task, no second
/// model call, and the round's header (read by the next reader) carries the edit.
#[tokio::test]
async fn an_edit_of_a_working_session_is_delivered_into_its_round() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                bounds: Some(SessionBounds::default()),
                hold_helper_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("one");
        let one = rig.start(&alice(), None, "work", true).await;
        rig.gate.reached.notified().await;

        let edited = rig
            .submit(
                &alice(),
                edit_message(&one.context_id, json!({"maxTurns": 10})),
                None,
            )
            .await
            .expect("an edit of a working session");
        assert_eq!(edited.id, one.id, "delivered into the open round");

        rig.gate.release.notify_one();
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        assert_eq!(
            rig.helper_mock.requests().len(),
            1,
            "the edit started no round"
        );
        let session = session_of(&one.context_id);
        let header = rig.round_header(session).await;
        assert_eq!(header.round, 1);
        assert_eq!(
            header.config.and_then(|config| config.max_turns),
            Some(10),
            "the edit a round ended before reading is applied by its reader"
        );
        assert_eq!(header.edits.len(), 1);
        assert_eq!(header.edits[0].by, SessionEditor::Person);
        assert_eq!(header.edits[0].round, 1);
        rig.stop().await;
    }
}

/// A person's `edit` past a bound is `InvalidParams` naming `edit.config.<member>`, and the session
/// is left as it was: no round, no edit in the history.
#[tokio::test]
async fn an_edit_past_a_bound_is_refused_and_changes_nothing() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                bounds: Some(SessionBounds::default()),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a plan");
        let one = rig.start(&alice(), None, "plan it", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;

        match rig
            .submit(
                &alice(),
                edit_message(&one.context_id, json!({"maxTurns": 51})),
                None,
            )
            .await
        {
            Err(BackendError::InvalidParams(why)) => assert!(
                why.contains("edit.config.maxTurns is 51; at most 50"),
                "{why}"
            ),
            other => panic!("expected InvalidParams, got {other:?}"),
        }
        let header = rig.round_header(session_of(&one.context_id)).await;
        assert_eq!(header.round, 1, "a refused edit starts no round");
        assert!(header.config.is_none(), "nothing of it is kept");
        assert!(header.edits.is_empty());
        assert_eq!(rig.helper_mock.requests().len(), 1);
        rig.stop().await;
    }
}

/// A message asks one of `start`, `close` and `edit`, and an empty `edit.config` names no option:
/// both are `InvalidParams` before anything is written.
#[tokio::test]
async fn an_edit_that_asks_two_things_or_names_no_option_is_refused() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                bounds: Some(SessionBounds::default()),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a plan");
        let one = rig.start(&alice(), None, "plan it", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;

        // An edit and a close on one message.
        let mut both = edit_message(&one.context_id, json!({"maxTurns": 3}));
        both.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"edit": {"config": {"maxTurns": 3}}, "close": {"cancel": false}}),
        )]));
        match rig.submit(&alice(), both, None).await {
            Err(BackendError::InvalidParams(why)) => {
                assert!(why.contains("starts, closes or edits a session"), "{why}")
            }
            other => panic!("expected InvalidParams, got {other:?}"),
        }

        // An edit and a start on one message.
        let mut started = edit_message(&one.context_id, json!({"maxTurns": 3}));
        started.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"edit": {"config": {"maxTurns": 3}},
                   "start": {"agent": "planner", "description": "Plan it"}}),
        )]));
        assert!(invalid(rig.submit(&alice(), started, None).await));

        // An edit of nothing.
        match rig
            .submit(&alice(), edit_message(&one.context_id, json!({})), None)
            .await
        {
            Err(BackendError::InvalidParams(why)) => {
                assert!(why.contains("names no option"), "{why}")
            }
            other => panic!("expected InvalidParams, got {other:?}"),
        }

        let header = rig.round_header(session_of(&one.context_id)).await;
        assert_eq!(header.round, 1);
        assert!(header.config.is_none());
        assert!(header.edits.is_empty());
        assert_eq!(rig.helper_mock.requests().len(), 1);
        rig.stop().await;
    }
}

/// An edit may raise the budget of a session that spent it (ADR 0054, decision 6): the front's
/// spent check refuses a message, not an edit, as it refuses neither a close.
#[tokio::test]
async fn an_edit_raises_the_budget_of_a_session_that_spent_it() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                bounds: Some(SessionBounds::default()),
                ..Options::new()
            },
        );
        // 1,100 tokens of a 1,000 budget: the round answered once, and the budget is spent.
        let mut answer = ModelResponse::text("a plan");
        answer.usage = Usage::new(600, 500);
        rig.helper_mock
            .push_response(answer)
            .push_text("a second plan");
        let mut start = said("plan it", None);
        start.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "Plan it", "keepOpen": true,
                             "config": {"tokenBudget": 1_000}}}),
        )]));
        let one = rig.submit(&alice(), start, None).await.expect("a start");
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        assert!(
            unsupported(
                rig.submit(&alice(), said("more", Some(&one.context_id)), None)
                    .await
            ),
            "a session that spent its budget takes no message"
        );

        let edited = rig
            .submit(
                &alice(),
                edit_message(&one.context_id, json!({"tokenBudget": 5_000})),
                None,
            )
            .await
            .expect("an edit may raise the budget of a spent session");
        rig.until(&alice(), &edited.id, TaskState::Completed).await;
        let header = rig.round_header(session_of(&one.context_id)).await;
        assert_eq!(
            header.token_budget(),
            Some(5_000),
            "the header carries the raised budget"
        );
        assert!(!header.is_spent(), "1,100 of 5,000");

        let two = rig
            .submit(&alice(), said("more", Some(&one.context_id)), None)
            .await
            .expect("the session goes on");
        rig.until(&alice(), &two.id, TaskState::Completed).await;
        assert_eq!(rig.helper_mock.requests().len(), 2);
        rig.stop().await;
    }
}

/// A person starts a session: round 1 comes back in a new child context, no parent task runs, the
/// round says it is the person's and is its own parent in the store, and a repeat of the request
/// finds the same round.
#[tokio::test]
async fn a_person_starts_a_session_and_it_is_the_round_of_a_new_child_context() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("a plan");
        let start = rig.start(&alice(), Some("ctx-1"), "plan it", true).await;
        let (parent, session) = parse_session_conversation_id(&start.context_id).unwrap();
        assert_eq!(parent, "ctx-1");
        assert_eq!(start.id, session.to_string());
        let o = object(&start);
        assert_eq!(o["session"], session.to_string());
        assert_eq!(o["parentContextId"], "ctx-1");
        assert_eq!(o["agent"], "planner");
        assert_eq!(o["description"], "Plan it");
        assert_eq!(o["keepOpen"], true);
        assert_eq!(o["round"], 1);
        assert_eq!(o["by"], "person");
        let rec = store.load_run(session).await.unwrap().unwrap();
        assert_eq!(rec.parent_id, Some(session), "the round is its own parent");

        let done = rig.until(&alice(), &start.id, TaskState::Completed).await;
        assert_eq!(
            object(&done)["state"],
            "idle",
            "kept open: idle after a round"
        );

        // No task of the parent context was made.
        let roots = rig.backend.list(&alice(), &TaskQuery::new()).await.unwrap();
        assert!(roots.tasks.is_empty(), "{:?}", roots.tasks);

        // The same request again is the same round.
        let mut again = said("plan it", Some("ctx-1"));
        again.message_id = "m-repeat".into();
        again.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "Plan it", "keepOpen": true}}),
        )]));
        let first = rig.submit(&alice(), again.clone(), None).await.unwrap();
        let second = rig.submit(&alice(), again, None).await.unwrap();
        assert_eq!(first.id, second.id);
        rig.stop().await;
    }
}

/// ADR 0045 slice 7: a session a person starts reads the workspace of the **most recently created
/// task of the context it was opened in** — the repository the person is looking at — and every
/// later round of it reads the same one, though the round itself has no task of its own. A context
/// nobody has sent a task to has none: the session answers in words, and that is not an error.
///
/// Created, not written: the store lists a context's runs by `updated_at` descending
/// ([`RunQuery`](adam_core::RunQuery)), and `updated_at` moves whenever a run progresses. The older
/// task of a context is written after the newer one was created here, on purpose, so the task the
/// person is *in* is the second by `created_at` and the first by `updated_at`.
#[tokio::test]
async fn a_persons_session_reads_the_workspace_of_the_most_recently_created_task_of_its_context() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock
            .push_text("lonely")
            .push_text("one")
            .push_text("two");

        // A context nobody has sent a task to: no workspace, and the round answers in words.
        let lonely = rig.start(&alice(), Some("ctx-empty"), "look", true).await;
        let (_, session) = parse_session_conversation_id(&lonely.context_id).unwrap();
        assert_eq!(
            rig.round_header(session).await.workspace,
            None,
            "no task in the context, so no workspace"
        );
        let answered = rig.until(&alice(), &lonely.id, TaskState::Completed).await;
        assert_eq!(
            answered
                .status
                .message
                .as_ref()
                .and_then(|m| m.parts.first())
                .and_then(a2a::Part::as_text)
                .unwrap_or_default(),
            "lonely",
            "a context with no task is answered in words, not refused"
        );

        // Two tasks in one context: the second by `created_at` is the task the person is in.
        rig.parent_mock.push_text("first").push_text("second");
        let first = rig
            .submit(&alice(), said("start", Some("ctx-ws")), None)
            .await
            .unwrap();
        rig.until(&alice(), &first.id, TaskState::Completed).await;
        let first_run = RunId::from(Uuid::parse_str(&first.id).expect("a task id is a run id"));
        // Strictly later by the store's clock, so the two tasks cannot share a `created_at` millisecond.
        clock_past(created_at(&store, first_run).await).await;
        let newer = rig
            .submit(&alice(), said("again", Some("ctx-ws")), None)
            .await
            .unwrap();
        assert_ne!(first.id, newer.id);
        let newer_run = RunId::from(Uuid::parse_str(&newer.id).expect("a task id is a run id"));
        rig.until(&alice(), &newer.id, TaskState::Completed).await;

        // The older task is written again **after** the newer one was created. A run is committed on
        // every progress and does not stop being committed when it finishes (a subagent's report, a
        // session event, the usage of a round), so the store can hold a context whose most recently
        // *updated* run is not the task the person is in — which is exactly the order a listing by
        // `updated_at` answers, and exactly what must not decide this.
        // A bounded loop rather than one shot: the runtime commits a run on its own progress — a
        // session event, the usage of a round, the repository slot a task adopts — so the newer
        // task can be written again between reading its `updated_at` and writing the older one.
        // The ordering this test needs is the one it establishes, not one it assumes.
        let mut ordered = false;
        for _ in 0..8 {
            clock_past(updated_at(&store, newer_run).await).await;
            let older = store
                .load_run(first_run)
                .await
                .expect("store")
                .expect("the older task");
            store
                .commit_run(
                    first_run,
                    older.version,
                    RunUpdate::new(older.status, older.state),
                )
                .await
                .expect("write the older task again");
            if updated_at(&store, first_run).await > updated_at(&store, newer_run).await {
                ordered = true;
                break;
            }
        }
        assert!(
            ordered,
            "the older task is the most recently updated run of the context"
        );

        // A person starts a session there: its round names the most recently created task.
        let start = rig
            .start(&alice(), Some("ctx-ws"), "where is it?", true)
            .await;
        let (_, session) = parse_session_conversation_id(&start.context_id).unwrap();
        let header = rig.round_header(session).await;
        assert_eq!(
            header.workspace,
            Some(newer_run),
            "the workspace of the most recently created task of the context, \
             though the older task was written more recently"
        );
        assert_eq!(
            header.root, None,
            "a person's round names its own task, not the parent's"
        );
        rig.until(&alice(), &start.id, TaskState::Completed).await;

        // Round 2 keeps it: the same repository, though the round is another run.
        let mut more = said("and there?", Some(&start.context_id));
        more.message_id = "m-second".into();
        let round = rig.submit(&alice(), more, None).await.unwrap();
        assert_ne!(round.id, start.id, "a new round");
        let header = rig.round_header(session).await;
        assert_eq!(
            header.workspace,
            Some(newer_run),
            "round 2 reads the workspace round 1 read"
        );
        assert_eq!(header.round, 2);
        rig.stop().await;
    }
}

/// The same slice, for the window the front used to trust: a context's **newest runs are not
/// always its tasks**. A subagent's child run registered under the root agent's own name lands in
/// the same conversation (ADR 0045 slice 7), and a context can hold more of them than any one
/// window: the root task must still be found behind them.
///
/// This is what a fixed `limit: 4` hid: four child runs newer than the only task filled the page,
/// no root was in it, and a person's `explorer` silently answered in words with the repository
/// right there. `CHILDREN` is past one scan page too, so the answer cannot come from one query.
#[tokio::test]
async fn a_context_whose_newest_runs_are_children_still_names_its_root_task() {
    /// More than the old window (4) and more than one scan page (64).
    const CHILDREN: usize = 96;
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("here");
        rig.parent_mock.push_text("root");
        let root = rig
            .submit(&alice(), said("work", Some("ctx-children")), None)
            .await
            .unwrap();
        rig.until(&alice(), &root.id, TaskState::Completed).await;
        let root_run = RunId::from(Uuid::parse_str(&root.id).expect("a task id is a run id"));
        let rec = store
            .load_run(root_run)
            .await
            .expect("store")
            .expect("the root task");
        let conversation = rec.conversation_id.expect("a task has a conversation");
        // The children are the newest runs of the context, strictly after the root's last write.
        clock_past(rec.updated_at).await;
        for _ in 0..CHILDREN {
            child_run(&store, &rig.parent, &conversation, root_run).await;
        }
        assert_eq!(
            store
                .list_runs(&adam_core::RunQuery::new(
                    rig.parent.clone(),
                    adam_core::ConversationScope::Exact(conversation.clone()),
                    1,
                ))
                .await
                .expect("store")
                .first()
                .map(|run| run.parent_id.is_some()),
            Some(true),
            "the newest run of the context is a child, not the task"
        );

        // A person starts a session there: the root task is still the workspace.
        let start = rig
            .start(&alice(), Some("ctx-children"), "where is it?", true)
            .await;
        let (_, session) = parse_session_conversation_id(&start.context_id).unwrap();
        assert_eq!(
            rig.round_header(session).await.workspace,
            Some(root_run),
            "the only task of the context, {CHILDREN} child runs behind it"
        );
        rig.stop().await;
    }
}

/// A person's `start.config` (ADR 0054): admitted by the helper's bounds, written into the header
/// of round 1 as the front admitted it, and said on the session object. A refused one starts
/// nothing, and a start with none has no `config` anywhere.
#[tokio::test]
async fn a_start_config_is_admitted_recorded_in_the_header_and_reported() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                bounds: Some(SessionBounds::default()),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a plan");
        let start_with = |config: Value| {
            let mut message = said("plan it", Some("ctx-cfg"));
            message.metadata = Some(HashMap::from([(
                CHILD_SESSIONS_EXTENSION.to_owned(),
                json!({"start": {"agent": "planner", "description": "Plan it",
                                 "keepOpen": true, "config": config}}),
            )]));
            message
        };
        // Refused: above a bound, zero output tokens, an unknown member. Nothing is started.
        for (config, words) in [
            (
                json!({"maxTurns": 51}),
                "start.config.maxTurns is 51; at most 50",
            ),
            (
                json!({"maxOutputTokens": 0}),
                "start.config.maxOutputTokens",
            ),
            (
                json!({"tokenBudget": 999}),
                "start.config.tokenBudget is 999; at least 1000",
            ),
            (json!({"turbo": true}), "start.config.turbo"),
        ] {
            match rig.submit(&alice(), start_with(config.clone()), None).await {
                Err(BackendError::InvalidParams(why)) => {
                    assert!(why.contains(words), "{config}: {why}")
                }
                other => panic!("{config}: expected InvalidParams, got {other:?}"),
            }
        }
        assert_eq!(
            rig.helper_mock.requests().len(),
            0,
            "a refused start ran no round"
        );

        let task = rig
            .submit(
                &alice(),
                start_with(json!({"maxTurns": 3, "timeLimit": 5, "tokenBudget": 5_000})),
                None,
            )
            .await
            .expect("a config within the bounds starts a session");
        let (_, session) = parse_session_conversation_id(&task.context_id).unwrap();
        let config = rig
            .round_header(session)
            .await
            .config
            .expect("the header holds the config");
        assert_eq!(config.max_turns, Some(3));
        assert_eq!(config.time_limit, Some(5));
        assert_eq!(config.max_tool_calls, None, "nothing is filled in");
        assert_eq!(config.token_budget, Some(5_000));
        assert_eq!(
            object(&task)["config"],
            json!({"maxTurns": 3, "timeLimit": 5, "tokenBudget": 5_000}),
            "the session object says what it runs with"
        );
        let done = rig.until(&alice(), &task.id, TaskState::Completed).await;
        assert_eq!(
            object(&done)["config"],
            json!({"maxTurns": 3, "timeLimit": 5, "tokenBudget": 5_000})
        );
        // The parent object lists it on the session's row, too.
        rig.parent_mock.push_text("parent says");
        let parent = rig
            .submit(&alice(), said("hello", Some("ctx-cfg")), None)
            .await
            .unwrap();
        assert_eq!(
            object(&parent)["sessions"][0]["config"],
            json!({"maxTurns": 3, "timeLimit": 5, "tokenBudget": 5_000})
        );
        rig.stop().await;
    }
}

/// A session that spent its `token_budget` takes no more messages: the front refuses from the
/// header the view already carries, and no round 2 is written (ADR 0054, decision 6).
#[tokio::test]
async fn a_message_to_a_session_that_spent_its_token_budget_is_refused() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                bounds: Some(SessionBounds::default()),
                ..Options::new()
            },
        );
        // One answer spends 1,100 of the 1,000 the person allowed.
        let mut answer = ModelResponse::text("a plan");
        answer.usage = Usage::new(600, 500);
        rig.helper_mock.push_response(answer);
        let mut start = said("plan it", Some("ctx-spent"));
        start.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "Plan it", "keepOpen": true,
                             "config": {"tokenBudget": 1000}}}),
        )]));
        let task = rig.submit(&alice(), start, None).await.expect("start");
        let (_, session) = parse_session_conversation_id(&task.context_id).unwrap();
        rig.until(&alice(), &task.id, TaskState::Completed).await;
        let header = rig.round_header(session).await;
        assert_eq!(header.spent, 1_100);
        assert!(header.is_spent(), "1,100 of 1,000");

        let refused = rig
            .submit(&alice(), said("more", Some(&task.context_id)), None)
            .await;
        match refused {
            Err(BackendError::UnsupportedOperation(why)) => {
                assert!(why.contains("has spent its token budget"), "{why}");
                assert!(why.contains("1100 of 1000 tokens"), "{why}");
            }
            other => panic!("expected UnsupportedOperation, got {other:?}"),
        }
        let listed = rig
            .runtime
            .list_sessions("alice:ctx-spent", &[rig.helper.as_str()], 0, 10)
            .await
            .expect("list");
        assert_eq!(
            listed.sessions[0].round, 1,
            "nothing was started by the refused message"
        );
        assert_eq!(listed.sessions[0].spent, 1_100);
        assert_eq!(rig.helper_mock.requests().len(), 1);
        rig.stop().await;
    }
}

/// Without bounds a helper takes no `start.config` (it fails closed), and a start with no config
/// has no `config` on its object.
#[tokio::test]
async fn a_helper_with_no_bounds_refuses_a_config_and_a_start_without_one_reports_none() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("a plan");
        let mut message = said("plan it", Some("ctx-nb"));
        message.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "d", "config": {"maxTurns": 3}}}),
        )]));
        assert!(invalid(rig.submit(&alice(), message, None).await));
        let start = rig.start(&alice(), Some("ctx-nb"), "plan it", true).await;
        assert!(
            object(&start).get("config").is_none(),
            "{:?}",
            object(&start)
        );
        let session = parse_session_conversation_id(&start.context_id).unwrap().1;
        assert_eq!(rig.round_header(session).await.config, None);
        rig.stop().await;
    }
}

/// The header the session `session` reads now, as the front does: from its latest round's state.
impl Rig {
    async fn round_header(&self, session: RunId) -> SessionHeader {
        let rec = self
            .store
            .load_run(session)
            .await
            .expect("store")
            .expect("the round");
        let (parent, _) = parse_session_conversation_id(
            rec.conversation_id
                .as_deref()
                .expect("a session conversation"),
        )
        .expect("a child context");
        self.runtime
            .session_view(&parent, session)
            .await
            .expect("session view")
            .expect("the session exists")
            .header
            .expect("the round carries the session")
    }
}

/// ADR 0045 decision 9, slice 8: a round of a kept-open session a person started **asks** them.
/// Its task is `input-required` with the question, the session's round says `blocked`, and the
/// person's answer sent to the child context resumes the round, which ends with it. A caller that
/// did not activate the extension cannot reach the round at all.
#[tokio::test]
async fn a_shown_round_asks_the_person_who_answers_it_in_the_child_context() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                asks: true,
                ..Options::new()
            },
        );
        rig.helper_mock
            .push_tool_calls(vec![ToolCall::new(
                "q1",
                "ask",
                json!({"question": "which branch?"}),
            )])
            .push_text("pushed to main");
        let start = rig
            .start(&alice(), Some("ctx-ask"), "do the work", true)
            .await;

        // It parks `input-required`, with the question as the status message.
        let waiting = rig
            .until(&alice(), &start.id, TaskState::InputRequired)
            .await;
        let asked = waiting
            .status
            .message
            .as_ref()
            .and_then(|m| m.parts.first())
            .and_then(a2a::Part::as_text)
            .unwrap_or_default();
        assert_eq!(asked, "which branch?");

        // The session says it waits for the person, and its header says the person sees it.
        let (session, rec) = {
            let (_, session) = parse_session_conversation_id(&start.context_id).unwrap();
            let rec = store.load_run(session).await.unwrap().unwrap();
            (session, rec)
        };
        let (parent, _) =
            parse_session_conversation_id(rec.conversation_id.as_deref().unwrap()).unwrap();
        let view = rig
            .runtime
            .session_view(&parent, session)
            .await
            .unwrap()
            .unwrap();
        assert!(view.waiting, "the round waits, it is not done");
        assert_eq!(view.waiting_reason.as_deref(), Some("which branch?"));
        assert!(view.header.as_ref().is_some_and(|h| h.visible));
        assert_eq!(object(&waiting)["state"], "working");

        // A caller that did not activate the extension cannot even reach the round.
        assert!(invalid(
            rig.submit(&plain("alice"), said("main", Some(&start.context_id)), None)
                .await
        ));

        // The person answers in the child context: the same round resumes and ends with it.
        let answered = rig
            .submit(&alice(), said("main", Some(&start.context_id)), None)
            .await
            .unwrap();
        assert_eq!(answered.id, start.id);
        let done = rig.until(&alice(), &start.id, TaskState::Completed).await;
        let said = done
            .status
            .message
            .as_ref()
            .and_then(|m| m.parts.first())
            .and_then(a2a::Part::as_text)
            .unwrap_or_default();
        assert_eq!(said, "pushed to main");
        rig.stop().await;
    }
}

/// A helper its parent waits for asks through the parent's task: that task is `input-required` with
/// the question, for a client that activated `child-sessions/v1` and one that did not, and a message
/// to it is the answer.
#[tokio::test]
async fn a_waited_helper_asks_the_person_on_the_parents_task() {
    for store in stores().await {
        for who in [alice(), plain("alice")] {
            let rig = Rig::with(
                &store,
                Options {
                    asks: true,
                    ..Options::new()
                },
            );
            rig.helper_mock
                .push_tool_calls(vec![ToolCall::new(
                    "q1",
                    "ask",
                    json!({"question": "which branch?"}),
                )])
                .push_text("pushed to main");
            rig.parent_mock
                .push_tool_calls(vec![ToolCall::new(
                    "c1",
                    "subagent_start",
                    json!({"agent": "helper", "description": "work", "prompt": "work", "wait": true}),
                )])
                .push_text("parent done");
            let context = uniq("ctx-through");
            let parent = rig
                .submit(&who, said("use the helper", Some(&context)), None)
                .await
                .unwrap();
            let waiting = rig.until(&who, &parent.id, TaskState::InputRequired).await;
            let asked = waiting
                .status
                .message
                .as_ref()
                .and_then(|m| m.parts.first())
                .and_then(a2a::Part::as_text)
                .unwrap_or_default();
            assert_eq!(asked, "which branch?");

            rig.submit(&who, said("main", Some(&context)), Some(&parent.id))
                .await
                .unwrap();
            rig.until(&who, &parent.id, TaskState::Completed).await;
            let read = format!("{:?}", rig.helper_mock.requests().last().unwrap());
            assert!(read.contains("main"), "{read}");
            rig.stop().await;
        }
    }
}

/// A message to an idle session starts round 2, which continues round 1's conversation; one to a
/// session that closes when its round ends is refused after it.
#[tokio::test]
async fn a_message_to_an_idle_session_starts_the_next_round_and_a_closed_one_refuses() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock
            .push_text("first answer")
            .push_text("second answer");
        let one = rig.start(&alice(), None, "first question", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;

        let two = rig
            .submit(
                &alice(),
                said("second question", Some(&one.context_id)),
                None,
            )
            .await
            .unwrap();
        assert_ne!(two.id, one.id);
        assert_eq!(two.context_id, one.context_id);
        assert_eq!(object(&two)["round"], 2);
        assert_eq!(object(&two)["by"], "person");
        rig.until(&alice(), &two.id, TaskState::Completed).await;
        let seen = format!("{:?}", rig.helper_mock.requests().last().unwrap());
        assert!(
            seen.contains("first question") && seen.contains("first answer"),
            "{seen}"
        );

        // Not kept open: the session closes when its round ends.
        let rig2 = Rig::new(&store);
        rig2.helper_mock.push_text("only answer");
        let once = rig2.start(&alice(), None, "once", false).await;
        let done = rig2.until(&alice(), &once.id, TaskState::Completed).await;
        assert_eq!(object(&done)["state"], "closed");
        assert!(unsupported(
            rig2.submit(&alice(), said("more", Some(&once.context_id)), None)
                .await
        ));
        rig.stop().await;
        rig2.stop().await;
    }
}

/// Over HTTP, as a client sends it: a `delete` answers with the closed task it made, waited for or
/// streamed, of an idle session and of a working one. The round is gone by the time the server
/// follows it, and that is no reason to answer a delete that worked with "task not found".
#[tokio::test]
async fn a_delete_over_http_answers_with_the_closed_session() {
    let who = Caller::new("token-0").with_extensions([CHILD_SESSIONS_EXTENSION]);
    for (working, method) in [
        (false, "SendMessage"),
        (false, "SendStreamingMessage"),
        (true, "SendMessage"),
        (true, "SendStreamingMessage"),
    ] {
        let store: DynStore = Arc::new(MemoryStore::new());
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: working.then_some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("answer");
        let one = rig.start(&who, None, "work", true).await;
        if working {
            rig.gate.reached.notified().await;
        } else {
            rig.until(&who, &one.id, TaskState::Completed).await;
        }

        let (addr, server) = serve(&rig).await;
        let message = json!({
            "messageId": "delete-it",
            "role": "ROLE_USER",
            "parts": [{"text": "close"}],
            "contextId": one.context_id,
            "extensions": [CHILD_SESSIONS_EXTENSION],
            "metadata": {CHILD_SESSIONS_EXTENSION: {"close": {"delete": true}}},
        });
        let body = raw_send(addr, method, message).await;
        assert!(
            body.get("error").is_none(),
            "{method}, working {working}: {body}"
        );
        let task = &body["result"]["task"];
        assert_eq!(task["contextId"], one.context_id, "{body}");
        let session = &task["metadata"][CHILD_SESSIONS_EXTENSION];
        assert_eq!(session["state"], "closed", "{body}");
        assert_eq!(session["deleted"], true, "{body}");
        assert!(
            rig.backend
                .get(&who, task["id"].as_str().expect("an id"))
                .await
                .expect("get")
                .is_none(),
            "a deleted session's rounds are gone"
        );
        server.abort();
        rig.gate.release.notify_one();
        rig.stop().await;
    }
}

/// The rig's backend behind the standard bindings, with one bearer token (`t0`).
async fn serve(
    rig: &Rig,
) -> (
    std::net::SocketAddr,
    tokio::task::JoinHandle<std::io::Result<()>>,
) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let card = AgentCardConfig::new(
        "parent",
        "Starts sessions",
        format!("http://{addr}/").parse().unwrap(),
        "0.1.0",
    )
    .with_extension(ExtensionConfig::new(CHILD_SESSIONS_EXTENSION));
    let app = A2aServer::standard_router(
        card,
        Arc::new(rig.backend.clone()),
        AuthConfig::BearerTokens(vec![secrecy::SecretString::from("t0")]),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    (addr, server)
}

/// `method` over a socket with the bearer token: the JSON-RPC response, or the first one of a
/// stream.
async fn raw_send(addr: std::net::SocketAddr, method: &str, message: Value) -> Value {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let body = json!({
        "jsonrpc": "2.0", "id": "1", "method": method, "params": {"message": message},
    })
    .to_string();
    let request = format!(
        "POST / HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: Bearer t0\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut bytes))
        .await
        .expect("timed out reading the response")
        .unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    text.lines()
        .map(|line| line.strip_prefix("data:").unwrap_or(line))
        .find_map(|line| {
            serde_json::from_str(line.trim())
                .ok()
                .filter(Value::is_object)
        })
        .unwrap_or_else(|| panic!("no JSON-RPC response in {text}"))
}

/// A message to a working session is delivered into its round (the answer is that round's task); a
/// message naming the round is a steer only with `steer/v1`; one naming an ended round is refused.
#[tokio::test]
async fn a_message_to_a_working_session_goes_into_its_round() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("one").push_text("two");
        let one = rig.start(&alice(), None, "work", true).await;
        rig.gate.reached.notified().await;

        let into = rig
            .submit(&alice(), said("also this", Some(&one.context_id)), None)
            .await
            .unwrap();
        assert_eq!(into.id, one.id, "delivered into the open round");

        // Naming the round without steer/v1 is refused, as for any task.
        let named = rig
            .submit(
                &alice(),
                said("steer", Some(&one.context_id)),
                Some(&one.id),
            )
            .await;
        assert!(invalid(named));
        let mut steering = alice();
        steering.extensions.push(STEER_EXTENSION.to_owned());
        let steered = rig
            .submit(
                &steering,
                said("steer", Some(&one.context_id)),
                Some(&one.id),
            )
            .await
            .unwrap();
        assert_eq!(steered.id, one.id);

        rig.gate.release.notify_one();
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        // The round is over: naming it is refused as for a terminal task.
        assert!(unsupported(
            rig.submit(&alice(), said("late", Some(&one.context_id)), Some(&one.id))
                .await
        ));
        rig.stop().await;
    }
}

/// A subagent's own tool runs it as a one-shot session (ADR 0089 slice C1): the person sees it in
/// the parent's sessions, working and then closed, and cannot write to it, neither to its context
/// nor by naming its round, even with `steer/v1`; the parent gets its answer as the call's result.
#[tokio::test]
async fn a_one_shot_session_is_listed_and_takes_no_message_from_the_person() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(0),
                one_shot: true,
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("the helper's answer");
        rig.parent_mock
            .push_tool_calls(vec![ToolCall::new(
                "c1",
                "helper_once",
                json!({"message": "work"}),
            )])
            .push_text("parent done");
        let parent = rig
            .submit(&alice(), said("use the helper", Some("ctx-once")), None)
            .await
            .unwrap();
        rig.gate.reached.notified().await;

        let task = rig.task(&alice(), &parent.id).await;
        let sessions = object(&task)["sessions"].clone();
        assert_eq!(sessions.as_array().unwrap().len(), 1, "{sessions}");
        assert_eq!(sessions[0]["state"], "working", "{sessions}");
        assert_eq!(sessions[0]["keepOpen"], false, "{sessions}");
        let (child, round) = (
            sessions[0]["contextId"].as_str().unwrap().to_owned(),
            sessions[0]["round"]["taskId"].as_str().unwrap().to_owned(),
        );
        assert!(unsupported(
            rig.submit(&alice(), said("also this", Some(&child)), None)
                .await
        ));
        let mut steering = alice();
        steering.extensions.push(STEER_EXTENSION.to_owned());
        assert!(unsupported(
            rig.submit(&steering, said("steer", Some(&child)), Some(&round))
                .await
        ));

        rig.gate.release.notify_one();
        let done = rig.until(&alice(), &parent.id, TaskState::Completed).await;
        let sessions = object(&done)["sessions"].clone();
        assert_eq!(sessions[0]["state"], "closed", "{sessions}");
        assert!(unsupported(
            rig.submit(&alice(), said("late", Some(&child)), None).await
        ));
        let requests = rig.parent_mock.requests();
        assert_eq!(requests.len(), 2, "no report is told after the answer");
        match requests[1].messages.last().unwrap() {
            adam_model::Message::Tool {
                call_id, content, ..
            } => assert_eq!(
                (call_id.as_str(), content.as_str()),
                ("c1", "the helper's answer")
            ),
            other => panic!("the last message is not the call's result: {other:?}"),
        }
        rig.stop().await;
    }
}

/// `CancelTask` of a working round stops it and a kept-open session goes idle.
#[tokio::test]
async fn cancel_of_a_working_round_makes_a_kept_open_session_idle() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("never read");
        let one = rig.start(&alice(), None, "work", true).await;
        rig.gate.reached.notified().await;
        let canceled = rig.backend.cancel(&alice(), &one.id).await.unwrap();
        assert_eq!(canceled.status.state, TaskState::Canceled);
        assert_eq!(object(&canceled)["state"], "idle");
        rig.gate.release.notify_one();
        rig.stop().await;
    }
}

/// What ends a remote task is for remote helpers only: a cancelled round, or an idle expiry, of a
/// session on a local helper starts no round of its own, however often the session is read.
#[tokio::test]
async fn a_local_helper_session_is_never_followed_by_a_cleanup_round() {
    for store in stores().await {
        let clock = ManualClock::new();
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(0),
                idle: Some((Duration::from_secs(3600), clock.clone())),
                ..Options::new()
            },
        );
        let rounds = |task: &Task| {
            let session = RunId(task.id.parse().expect("the first round is the session"));
            let (runtime, store) = (rig.runtime.clone(), store.clone());
            async move {
                let record = store.load_run(session).await.unwrap().expect("round 1");
                let (parent, _) =
                    parse_session_conversation_id(record.conversation_id.as_deref().unwrap())
                        .expect("a session conversation");
                let view = runtime
                    .session_view(&parent, session)
                    .await
                    .unwrap()
                    .expect("the session");
                (view.round, view.cleanup_rounds)
            }
        };
        rig.helper_mock.push_text("never read").push_text("second");
        let one = rig.start(&alice(), None, "work", true).await;
        rig.gate.reached.notified().await;
        rig.backend.cancel(&alice(), &one.id).await.unwrap();
        rig.task(&alice(), &one.id).await;
        assert_eq!(rounds(&one).await, (1, 0), "a cancel starts no cleanup");
        rig.gate.release.notify_one();

        let two = rig.start(&alice(), None, "again", true).await;
        rig.until(&alice(), &two.id, TaskState::Completed).await;
        clock.advance(Duration::from_secs(2 * 3600));
        rig.task(&alice(), &two.id).await;
        let mut roots = TaskQuery::new();
        roots.context_id = Some(two.context_id.clone());
        rig.backend.list(&alice(), &roots).await.unwrap();
        assert_eq!(rounds(&two).await, (1, 0), "an expiry starts no cleanup");
        rig.stop().await;
    }
}

/// A close: an idle session closes at once by a round of its own (and a later message is refused,
/// and a repeated close changes nothing); a working one closes when its round ends, saying
/// `closing`; with `cancel` the round is stopped first.
#[tokio::test]
async fn a_close_ends_the_session_when_idle_or_after_its_round() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("answer");
        let one = rig.start(&alice(), None, "work", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        let closed = rig
            .submit(&alice(), close_message(&one.context_id, false), None)
            .await
            .unwrap();
        let o = object(&closed);
        assert_eq!(o["state"], "closed");
        assert_eq!(o["by"], "person");
        assert_ne!(closed.id, one.id, "the close is a round of its own");
        assert!(unsupported(
            rig.submit(&alice(), said("more", Some(&one.context_id)), None)
                .await
        ));
        let again = rig
            .submit(&alice(), close_message(&one.context_id, false), None)
            .await
            .unwrap();
        assert_eq!(again.id, closed.id);
        rig.stop().await;

        // A working round: closing, and closed when it ends.
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("late answer");
        let one = rig.start(&alice(), None, "work", true).await;
        rig.gate.reached.notified().await;
        let asked = rig
            .submit(&alice(), close_message(&one.context_id, false), None)
            .await
            .unwrap();
        assert_eq!(asked.id, one.id);
        assert_eq!(object(&asked)["closing"], true);
        rig.gate.release.notify_one();
        let ended = rig.until(&alice(), &one.id, TaskState::Completed).await;
        assert_eq!(object(&ended)["state"], "closed");
        rig.stop().await;

        // With cancel the round is stopped first.
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("never");
        let one = rig.start(&alice(), None, "work", true).await;
        rig.gate.reached.notified().await;
        let closed = rig
            .submit(&alice(), close_message(&one.context_id, true), None)
            .await
            .unwrap();
        assert_eq!(object(&closed)["state"], "closed");
        let old = rig.task(&alice(), &one.id).await;
        assert_eq!(old.status.state, TaskState::Canceled);
        rig.gate.release.notify_one();
        rig.stop().await;
    }
}

/// Without activation, a child context and a round are `InvalidParams` before anything is written,
/// a `start` is just a message, and a plain `ListTasks` lists root tasks only.
#[tokio::test]
async fn without_activation_a_child_context_is_refused_and_nothing_is_said() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("answer");
        let one = rig.start(&alice(), Some("ctx-a"), "work", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        let before = rig
            .store
            .count_runs(&adam_core::RunQuery::new(
                &rig.helper,
                adam_core::ConversationScope::Prefix(String::new()),
                0,
            ))
            .await
            .unwrap();

        let plain_alice = plain("alice");
        assert!(invalid(
            rig.submit(&plain_alice, said("hi", Some(&one.context_id)), None)
                .await
        ));
        assert!(invalid(
            rig.submit(&plain_alice, said("hi", None), Some(&one.id))
                .await
        ));
        assert!(matches!(
            rig.backend.get(&plain_alice, &one.id).await,
            Err(BackendError::InvalidParams(_))
        ));
        assert!(matches!(
            rig.backend.cancel(&plain_alice, &one.id).await,
            Err(BackendError::InvalidParams(_))
        ));
        let mut query = TaskQuery::new();
        query.context_id = Some(one.context_id.clone());
        assert!(matches!(
            rig.backend.list(&plain_alice, &query).await,
            Err(BackendError::InvalidParams(_))
        ));
        let after = rig
            .store
            .count_runs(&adam_core::RunQuery::new(
                &rig.helper,
                adam_core::ConversationScope::Prefix(String::new()),
                0,
            ))
            .await
            .unwrap();
        assert_eq!(before, after, "nothing was written");

        // A root message naming a child-shaped context is refused whether or not activated.
        assert!(invalid(
            rig.submit(&plain_alice, said("hi", Some(&one.context_id)), None)
                .await
        ));

        // A `start` that was not activated is a plain message: a turn of the parent.
        rig.parent_mock.push_text("a parent turn");
        let mut message = said("hello", Some("ctx-b"));
        message.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "d"}}),
        )]));
        let task = rig.submit(&plain_alice, message, None).await.unwrap();
        assert_eq!(task.context_id, "ctx-b");
        assert!(object(&task).is_null());
        rig.stop().await;
    }
}

/// A session of another caller is never visible: a message is `InvalidParams`, a task is not
/// found, `ListTasks` is empty, and a start in another caller's context never touches it.
#[tokio::test]
async fn another_caller_sees_nothing_of_a_session() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("answer");
        let one = rig.start(&alice(), None, "work", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        let bob = activated("bob");
        assert!(invalid(
            rig.submit(&bob, said("hi", Some(&one.context_id)), None)
                .await
        ));
        assert!(invalid(
            rig.submit(&bob, close_message(&one.context_id, false), None)
                .await
        ));
        assert!(matches!(
            rig.submit(&bob, said("hi", Some(&one.context_id)), Some(&one.id))
                .await,
            Err(BackendError::TaskNotFound(_))
        ));
        assert!(rig.backend.get(&bob, &one.id).await.unwrap().is_none());
        assert!(matches!(
            rig.backend.cancel(&bob, &one.id).await,
            Err(BackendError::TaskNotFound(_))
        ));
        let mut query = TaskQuery::new();
        query.context_id = Some(one.context_id.clone());
        assert!(
            rig.backend
                .list(&bob, &query)
                .await
                .unwrap()
                .tasks
                .is_empty()
        );
        let mine = rig.backend.list(&alice(), &query).await.unwrap();
        assert_eq!(mine.tasks.len(), 1);
        assert_eq!(object(&mine.tasks[0])["round"], 1);
        rig.stop().await;
    }
}

/// A malformed or over-limit `start` is refused with nothing started, and a session cannot hold a
/// session.
#[tokio::test]
async fn a_start_is_refused_before_anything_is_written() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                max_open: 1,
                ..Options::new()
            },
        );
        let with = |start: Value| {
            let mut message = said("go", Some("ctx-r"));
            message.metadata = Some(HashMap::from([(
                CHILD_SESSIONS_EXTENSION.to_owned(),
                json!({ "start": start }),
            )]));
            message
        };
        let long = "x".repeat(81);
        for start in [
            json!({"agent": "nobody", "description": "d"}),
            json!({"agent": "planner", "description": long}),
            json!({"agent": "planner"}),
            json!({"agent": "planner", "description": "d", "keepOpen": 1}),
            json!("start"),
        ] {
            assert!(
                invalid(rig.submit(&alice(), with(start.clone()), None).await),
                "{start}"
            );
        }
        // taskId with a start is refused.
        assert!(invalid(
            rig.submit(
                &alice(),
                with(json!({"agent": "planner", "description": "d"})),
                Some("00000000-0000-0000-0000-000000000000")
            )
            .await
        ));
        // maxOpen: the second open session is refused.
        rig.helper_mock.push_text("one");
        let one = rig.start(&alice(), Some("ctx-r"), "first", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        assert!(unsupported(
            rig.submit(
                &alice(),
                with(json!({"agent": "planner", "description": "d", "keepOpen": true})),
                None
            )
            .await
        ));
        // A session cannot hold a session.
        let deeper = adam_runtime::session_conversation_id(&one.context_id, RunId::new());
        assert!(invalid(
            rig.submit(&alice(), said("hi", Some(&deeper)), None).await
        ));
        let none = rig
            .runtime
            .list_sessions("alice:ctx-r", &[rig.helper.as_str()], 0, 10)
            .await
            .unwrap();
        assert_eq!(none.sessions.len(), 1, "only the first session exists");
        rig.stop().await;
    }
}

/// `ListTasks {contextId: K}` pages the rounds, newest first, each saying its session; and a task
/// of the parent context says its sessions, open first.
#[tokio::test]
async fn rounds_are_listed_and_the_parent_task_says_its_sessions() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("a").push_text("b");
        let one = rig.start(&alice(), Some("ctx-l"), "one", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        let two = rig
            .submit(&alice(), said("two", Some(&one.context_id)), None)
            .await
            .unwrap();
        rig.until(&alice(), &two.id, TaskState::Completed).await;

        let mut query = TaskQuery::new();
        query.context_id = Some(one.context_id.clone());
        let page = rig.backend.list(&alice(), &query).await.unwrap();
        let ids: Vec<&str> = page.tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, [two.id.as_str(), one.id.as_str()]);
        assert!(page.tasks.iter().all(|t| object(t)["session"] == one.id));

        // A parent task: the sessions object.
        rig.parent_mock.push_text("parent says");
        let parent = rig
            .submit(&alice(), said("hello", Some("ctx-l")), None)
            .await
            .unwrap();
        let sessions = object(&parent)["sessions"].clone();
        assert_eq!(sessions.as_array().unwrap().len(), 1);
        assert_eq!(sessions[0]["session"], one.id);
        assert_eq!(sessions[0]["contextId"], one.context_id);
        assert_eq!(sessions[0]["agent"], "planner");
        assert_eq!(sessions[0]["state"], "idle");
        assert_eq!(sessions[0]["round"]["number"], 2);
        assert_eq!(sessions[0]["round"]["taskId"], two.id);
        let got = rig.task(&alice(), &parent.id).await;
        assert_eq!(object(&got)["sessions"], sessions);
        let mut roots = TaskQuery::new();
        roots.context_id = Some("ctx-l".into());
        let listed = rig.backend.list(&alice(), &roots).await.unwrap();
        assert_eq!(
            listed.tasks.len(),
            1,
            "the rounds are not tasks of the parent context"
        );
        assert_eq!(object(&listed.tasks[0])["sessions"], sessions);
        // Not activated: nothing.
        let quiet = rig
            .backend
            .get(&plain("alice"), &parent.id)
            .await
            .unwrap()
            .unwrap();
        assert!(object(&quiet).is_null());
        rig.stop().await;
    }
}

/// A session the parent's model starts is the same kind of session: it is in the parent task's
/// object, its round says `by: agent` and is a child of the parent run, and a person can talk to it.
#[tokio::test]
async fn a_session_the_model_starts_is_listed_and_a_person_can_talk_to_it() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("helped").push_text("more help");
        rig.parent_mock
            .push_tool_calls(vec![ToolCall::new(
                "c1",
                "subagent_start",
                json!({"agent": "helper", "description": "look", "prompt": "go", "keep_open": true}),
            )])
            .push_text("started")
            .push_text("digested");
        let parent = rig
            .submit(&alice(), said("start a helper", Some("ctx-m")), None)
            .await
            .unwrap();
        rig.until(&alice(), &parent.id, TaskState::Completed).await;
        let parent = rig.task(&alice(), &parent.id).await;
        let sessions = object(&parent)["sessions"].clone();
        assert_eq!(sessions.as_array().unwrap().len(), 1, "{sessions}");
        let (child, round) = (
            sessions[0]["contextId"].as_str().unwrap().to_owned(),
            sessions[0]["round"]["taskId"].as_str().unwrap().to_owned(),
        );
        assert_eq!(sessions[0]["agent"], "planner");
        assert_eq!(sessions[0]["description"], "look");
        assert_eq!(sessions[0]["keepOpen"], true);
        assert_eq!(sessions[0]["mode"], "open", "what keep_open true means");

        let first = rig.task(&alice(), &round).await;
        assert_eq!(object(&first)["by"], "agent");
        let rec = store
            .load_run(RunId(round.parse().unwrap()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rec.parent_id, Some(RunId(parent.id.parse().unwrap())));

        let two = rig
            .submit(&alice(), said("one more thing", Some(&child)), None)
            .await
            .unwrap();
        assert_eq!(object(&two)["by"], "person");
        assert_eq!(object(&two)["round"], 2);
        let rec = store
            .load_run(RunId(two.id.parse().unwrap()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            rec.parent_id,
            Some(rec.id),
            "the person's round is its own parent"
        );
        rig.stop().await;
    }
}

/// ADR 0089 slice C2: a session the model starts `sealed` or `one_shot` is the agent's to write
/// to. The session object says its mode; the person's message to its child context and their steer
/// of its working round are refused, naming the mode; once its round has ended a sealed session is
/// idle and still refuses the person, who may close it, and a one-shot one is closed.
#[tokio::test]
async fn a_sealed_or_one_shot_session_of_the_agent_refuses_the_persons_message_and_steer() {
    for store in stores().await {
        for mode in ["sealed", "one_shot"] {
            let rig = Rig::with(
                &store,
                Options {
                    hold_helper_on: Some(0),
                    ..Options::new()
                },
            );
            rig.helper_mock.push_text("helped");
            rig.parent_mock
                .push_tool_calls(vec![ToolCall::new(
                    "c1",
                    "subagent_start",
                    json!({"agent": "helper", "description": "look", "prompt": "go", "mode": mode}),
                )])
                .push_text("started")
                .push_text("digested");
            let parent = rig
                .submit(&alice(), said("start a helper", Some(&uniq("ctx"))), None)
                .await
                .unwrap();
            rig.gate.reached.notified().await;
            let task = rig.task(&alice(), &parent.id).await;
            let sessions = object(&task)["sessions"].clone();
            assert_eq!(sessions[0]["mode"], mode, "{sessions}");
            assert_eq!(sessions[0]["keepOpen"], mode == "sealed", "{sessions}");
            let (child, round) = (
                sessions[0]["contextId"].as_str().unwrap().to_owned(),
                sessions[0]["round"]["taskId"].as_str().unwrap().to_owned(),
            );
            assert_eq!(object(&rig.task(&alice(), &round).await)["mode"], mode);
            let words = refusal(
                rig.submit(&alice(), said("also this", Some(&child)), None)
                    .await,
            );
            assert!(words.contains(&format!("is {mode}")), "{words}");
            let mut steering = alice();
            steering.extensions.push(STEER_EXTENSION.to_owned());
            let words = refusal(
                rig.submit(&steering, said("steer", Some(&child)), Some(&round))
                    .await,
            );
            assert!(words.contains(&format!("is {mode}")), "{words}");
            // An edit is writing too (ADR 0089, amended 2026-11-28): refused in the same words.
            let words = refusal(
                rig.submit(&alice(), edit_message(&child, json!({"maxTurns": 2})), None)
                    .await,
            );
            assert!(words.contains(&format!("is {mode}")), "{words}");

            rig.gate.release.notify_one();
            let done = rig.until(&alice(), &parent.id, TaskState::Completed).await;
            let sessions = object(&done)["sessions"].clone();
            let after = if mode == "sealed" { "idle" } else { "closed" };
            assert_eq!(sessions[0]["state"], after, "{sessions}");
            assert!(unsupported(
                rig.submit(&alice(), said("late", Some(&child)), None).await
            ));
            if mode == "sealed" {
                let words = refusal(
                    rig.submit(&alice(), edit_message(&child, json!({"maxTurns": 2})), None)
                        .await,
                );
                assert!(
                    words.contains("is sealed"),
                    "an idle sealed session: {words}"
                );
                let closing = rig
                    .submit(&alice(), close_message(&child, false), None)
                    .await
                    .expect("a person may close a session they cannot write to");
                assert_eq!(object(&closing)["state"], "closed", "{closing:?}");
            }
            rig.stop().await;
        }
    }
}

/// The access tier: a round a person starts runs under the tier the message names, or the agent's
/// default when it does not name one, and says so.
#[tokio::test]
async fn a_round_a_person_starts_runs_under_a_tier() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                tiers: true,
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a").push_text("b");
        let mut with_tiers = alice();
        with_tiers.extensions.push(ACCESS_TIER_EXTENSION.to_owned());

        // Not activated: the default is written.
        let one = rig.start(&alice(), None, "one", true).await;
        let said_tier = |task: &Task| {
            task.metadata
                .as_ref()
                .and_then(|m| m.get(ACCESS_TIER_EXTENSION))
                .map(|t| t["tier"].clone())
        };
        let read = rig.task(&with_tiers, &one.id).await;
        assert_eq!(said_tier(&read), Some(json!("auto")));
        rig.until(&alice(), &one.id, TaskState::Completed).await;

        // Activated: the message names a tier, or nothing is written.
        let none = rig
            .submit(&with_tiers, said("two", Some(&one.context_id)), None)
            .await;
        assert!(invalid(none));
        let mut named = said("two", Some(&one.context_id));
        named.metadata = Some(HashMap::from([(
            ACCESS_TIER_EXTENSION.to_owned(),
            json!({"tier": "plan"}),
        )]));
        let two = rig.submit(&with_tiers, named, None).await.unwrap();
        assert_eq!(said_tier(&two), Some(json!("plan")));
        rig.stop().await;
    }
}

/// `maxOpen` counts every open session, not the first page of the listing: with a page of two, a
/// closed session and three open ones, a fourth start is refused. (The closed one does not count.)
#[tokio::test]
async fn max_open_counts_across_pages() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                max_open: 3,
                listing_page: 2,
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("closed one");
        let closed = rig.start(&alice(), Some("ctx-p"), "c", false).await;
        rig.until(&alice(), &closed.id, TaskState::Completed).await;
        for n in 0..3 {
            rig.helper_mock.push_text(format!("open {n}"));
            let open = rig
                .start(&alice(), Some("ctx-p"), &format!("o{n}"), true)
                .await;
            rig.until(&alice(), &open.id, TaskState::Completed).await;
        }
        let mut message = said("one too many", Some("ctx-p"));
        message.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "d", "keepOpen": true}}),
        )]));
        assert!(unsupported(rig.submit(&alice(), message, None).await));
        rig.stop().await;
    }
}

/// The refusals of a close, a start in a child context and the rounds limit; and a close is
/// allowed at the limit.
#[tokio::test]
async fn the_other_refusals_and_a_close_at_the_round_limit() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                max_rounds: 2,
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a").push_text("b");
        let one = rig.start(&alice(), Some("ctx-q"), "one", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;

        // A start together with a close.
        let mut both = said("x", Some("ctx-q"));
        both.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "d"}, "close": {}}),
        )]));
        assert!(invalid(rig.submit(&alice(), both, None).await));
        // A close that names a taskId, and a close to the parent context.
        assert!(invalid(
            rig.submit(
                &alice(),
                close_message(&one.context_id, false),
                Some(&one.id)
            )
            .await
        ));
        assert!(invalid(
            rig.submit(&alice(), close_message("ctx-q", false), None)
                .await
        ));
        // A start in a child context.
        let mut start = said("x", Some(&one.context_id));
        start.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "d"}}),
        )]));
        assert!(invalid(rig.submit(&alice(), start, None).await));
        // ListTasks on a context nested too deep is an empty page.
        let deeper = adam_runtime::session_conversation_id(&one.context_id, RunId::new());
        let mut query = TaskQuery::new();
        query.context_id = Some(deeper);
        assert!(
            rig.backend
                .list(&alice(), &query)
                .await
                .unwrap()
                .tasks
                .is_empty()
        );

        // Round 2 is the last: a third message is refused, a close is not.
        let two = rig
            .submit(&alice(), said("two", Some(&one.context_id)), None)
            .await
            .unwrap();
        rig.until(&alice(), &two.id, TaskState::Completed).await;
        assert!(unsupported(
            rig.submit(&alice(), said("three", Some(&one.context_id)), None)
                .await
        ));
        let closed = rig
            .submit(&alice(), close_message(&one.context_id, false), None)
            .await
            .unwrap();
        assert_eq!(object(&closed)["state"], "closed");
        rig.stop().await;
    }
}

/// A session an embedder made with no header is continued with the contract's default, which is
/// not to keep it open: the next round closes it when it ends.
#[tokio::test]
async fn a_session_with_no_header_is_continued_as_not_kept_open() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("a").push_text("b");
        let session = RunId::new();
        let conversation = adam_runtime::session_conversation_id("alice:ctx-h", session);
        rig.runtime
            .start_child_continuing(
                session,
                session,
                &rig.helper,
                adam_runtime::Inbound::new("message", json!({"text": "one"})),
                &conversation,
                None,
            )
            .await
            .unwrap();
        let child = adam_runtime::session_conversation_id("ctx-h", session);
        rig.until(&alice(), &session.to_string(), TaskState::Completed)
            .await;
        let two = rig
            .submit(&alice(), said("two", Some(&child)), None)
            .await
            .unwrap();
        assert_eq!(object(&two)["keepOpen"], false);
        let done = rig.until(&alice(), &two.id, TaskState::Completed).await;
        assert_eq!(object(&done)["state"], "closed");
        rig.stop().await;
    }
}

/// Once the closing round has ended its session is closed and not `closing`: that word is for a
/// session that is closed while a round still works.
#[tokio::test]
async fn a_closed_idle_session_does_not_say_closing() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("answer");
        let one = rig.start(&alice(), None, "work", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        let closed = rig
            .submit(&alice(), close_message(&one.context_id, false), None)
            .await
            .unwrap();
        let ended = rig.until(&alice(), &closed.id, TaskState::Completed).await;
        assert_eq!(object(&ended)["state"], "closed");
        assert_eq!(object(&ended)["closing"], false);
        rig.stop().await;
    }
}

/// A session asked to close while its round works still counts against `maxOpen` until the round
/// ends; a second close with `cancel` then stops the round.
#[tokio::test]
async fn a_closing_session_counts_open_and_a_later_cancel_close_stops_its_round() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(0),
                max_open: 1,
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("never").push_text("other");
        let one = rig.start(&alice(), Some("ctx-c"), "work", true).await;
        rig.gate.reached.notified().await;
        let asked = rig
            .submit(&alice(), close_message(&one.context_id, false), None)
            .await
            .unwrap();
        assert_eq!(object(&asked)["closing"], true);

        let mut second = said("another", Some("ctx-c"));
        second.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "d", "keepOpen": true}}),
        )]));
        assert!(
            unsupported(rig.submit(&alice(), second, None).await),
            "a session that is closing but still working is open"
        );

        // A repeated plain close changes nothing; a close with cancel stops the round.
        let again = rig
            .submit(&alice(), close_message(&one.context_id, false), None)
            .await
            .unwrap();
        assert_eq!(again.id, one.id);
        let canceled = rig
            .submit(&alice(), close_message(&one.context_id, true), None)
            .await
            .unwrap();
        assert_eq!(canceled.id, one.id);
        let old = rig.task(&alice(), &one.id).await;
        assert_eq!(old.status.state, TaskState::Canceled);
        rig.gate.release.notify_one();
        rig.stop().await;
    }
}

/// A session the model starts with a helper the card does not list is not reachable as a task or
/// a session through this extension.
#[tokio::test]
async fn a_round_of_a_helper_the_card_does_not_list_is_not_found() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.hidden_mock.push_text("hidden answer");
        rig.parent_mock
            .push_tool_calls(vec![ToolCall::new(
                "c1",
                "subagent_start",
                json!({"agent": "hidden", "description": "look", "prompt": "go", "keep_open": true}),
            )])
            .push_text("started")
            .push_text("digested");
        let parent = rig
            .submit(&alice(), said("start one", Some("ctx-h")), None)
            .await
            .unwrap();
        rig.until(&alice(), &parent.id, TaskState::Completed).await;
        let query = adam_core::RunQuery::new(
            rig.hidden.clone(),
            adam_core::ConversationScope::Prefix(String::new()),
            10,
        );
        let runs = store.list_runs(&query).await.unwrap();
        assert_eq!(runs.len(), 1, "the model started the hidden helper");
        let id = runs[0].id.to_string();
        assert!(rig.backend.get(&alice(), &id).await.unwrap().is_none());
        assert!(matches!(
            rig.backend.cancel(&alice(), &id).await,
            Err(BackendError::TaskNotFound(_))
        ));
        rig.stop().await;
    }
}

/// The first event of a subscription says the sessions of a parent task and the session of a round.
#[tokio::test]
async fn a_subscription_snapshot_says_the_sessions() {
    for store in stores().await {
        let rig = Rig::new(&store);
        rig.helper_mock.push_text("a");
        let one = rig.start(&alice(), Some("ctx-s"), "one", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        rig.parent_mock.push_text("parent says");
        let parent = rig
            .submit(&alice(), said("hello", Some("ctx-s")), None)
            .await
            .unwrap();
        rig.until(&alice(), &parent.id, TaskState::Completed).await;

        let snapshot = |event: Option<Result<adam_a2a::TaskEvent, BackendError>>| match event {
            Some(Ok(adam_a2a::TaskEvent::Snapshot(task))) => task,
            other => panic!("expected a snapshot, got {other:?}"),
        };
        let mut events = rig.backend.subscribe(&alice(), &parent.id);
        let task = snapshot(events.next().await);
        assert_eq!(object(&task)["sessions"].as_array().map(Vec::len), Some(1));
        let mut events = rig.backend.subscribe(&alice(), &one.id);
        let task = snapshot(events.next().await);
        assert_eq!(object(&task)["session"], one.id);
        rig.stop().await;
    }
}

// ---------------------------------------------------------------------------
// Events (slice 6, part b)
// ---------------------------------------------------------------------------

/// The stream of `id`, read up to its snapshot: what the subscription knows is then fixed.
async fn subscribed(
    rig: &Rig,
    caller: &Caller,
    id: &str,
) -> BoxStream<'static, Result<adam_a2a::TaskEvent, BackendError>> {
    let mut events = rig.backend.subscribe(caller, id);
    match events.next().await {
        Some(Ok(adam_a2a::TaskEvent::Snapshot(_))) => events,
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

/// What a stream said under the extension's URI, in order: for each status update that carries
/// it, the object. Reads until the stream ends, or `until` says it has enough, or 20 s pass.
async fn said_on(
    events: &mut BoxStream<'static, Result<adam_a2a::TaskEvent, BackendError>>,
    until: impl Fn(&[Value]) -> bool,
) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut out = Vec::new();
    while Instant::now() < deadline && !until(&out) {
        let Ok(next) = tokio::time::timeout(Duration::from_millis(200), events.next()).await else {
            continue;
        };
        match next {
            None => break,
            Some(Err(e)) => panic!("the stream failed: {e}"),
            Some(Ok(adam_a2a::TaskEvent::Status(update))) => {
                if let Some(o) = update
                    .metadata
                    .as_ref()
                    .and_then(|m| m.get(CHILD_SESSIONS_EXTENSION))
                {
                    if o.get("event").is_some() {
                        assert!(
                            update.status.message.is_none(),
                            "an event of a session carries no message: {update:?}"
                        );
                    }
                    out.push(o.clone());
                }
            }
            Some(Ok(_)) => {}
        }
    }
    out
}

/// [`said_on`] in a task of its own, for a test that acts while the stream is read.
fn spawn_said(
    mut events: BoxStream<'static, Result<adam_a2a::TaskEvent, BackendError>>,
    until: impl Fn(&[Value]) -> bool + Send + 'static,
) -> tokio::task::JoinHandle<Vec<Value>> {
    tokio::spawn(async move { said_on(&mut events, until).await })
}

fn names(said: &[Value]) -> Vec<String> {
    said.iter()
        .map(|o| match o["report"].as_str() {
            Some(report) => format!("{}:{report}", o["event"].as_str().unwrap_or("?")),
            None => o["event"].as_str().unwrap_or("?").to_owned(),
        })
        .collect()
}

fn event_count(n: usize) -> impl Fn(&[Value]) -> bool {
    move |said| said.len() >= n
}

/// A parent task that has a session its model starts says `opened`, `reported` and `closed` of it, in
/// that order, each as a status update of the parent with the members the contract lists.
#[tokio::test]
async fn an_activated_parent_stream_reports_opened_reported_and_closed_for_a_session_its_model_starts()
 {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(0),
                hold_helper_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("planned");
        rig.parent_mock
            .push_tool_calls(vec![ToolCall::new(
                "c1",
                "subagent_start",
                json!({"agent": "helper", "description": "look", "prompt": "go", "keep_open": false}),
            )])
            .push_text("started")
            .push_text("digested");
        let parent = rig
            .submit(&alice(), said("start a helper", Some("ctx-e")), None)
            .await
            .unwrap();
        rig.parent_gate.reached.notified().await;
        let mut events = subscribed(&rig, &alice(), &parent.id).await;
        rig.parent_gate.release.notify_one();
        rig.gate.reached.notified().await;
        // The round is held at the gate until `opened` is read: it says the round works.
        let mut said = said_on(&mut events, event_count(1)).await;
        rig.gate.release.notify_one();
        said.extend(
            said_on(&mut events, |more| {
                more.iter().any(|o| o["event"] == "closed")
            })
            .await,
        );
        assert_eq!(
            names(&said),
            ["opened", "reported:done", "closed"],
            "{said:?}"
        );

        let opened = &said[0];
        assert_eq!(opened["agent"], "planner");
        assert_eq!(opened["description"], "look");
        assert_eq!(opened["keepOpen"], false);
        assert_eq!(opened["by"], "agent");
        assert_eq!(opened["round"]["number"], 1);
        assert_eq!(opened["round"]["state"], "TASK_STATE_WORKING");
        assert_eq!(opened["session"], opened["round"]["taskId"]);
        assert_eq!(
            opened["contextId"],
            adam_runtime::session_conversation_id(
                "ctx-e",
                RunId(opened["session"].as_str().unwrap().parse().unwrap())
            )
        );
        assert_eq!(said[1]["round"]["state"], "TASK_STATE_COMPLETED");
        assert_eq!(said[1]["session"], opened["session"]);
        assert!(
            said[2].get("round").is_none() && said[2].get("report").is_none(),
            "{:?}",
            said[2]
        );
        for o in &said {
            for member in [
                "session",
                "contextId",
                "agent",
                "description",
                "keepOpen",
                "by",
            ] {
                assert!(o.get(member).is_some(), "{member} missing in {o}");
            }
        }
        rig.until(&alice(), &parent.id, TaskState::Completed).await;
        rig.stop().await;
    }
}

/// A person who starts a session while the parent task runs is told to the parent's stream as
/// `opened` with `by: person`, and its round's end is `reported`.
#[tokio::test]
async fn a_persons_start_is_reported_opened_by_person_on_a_running_parent() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a plan");
        rig.parent_mock.push_text("parent done");
        let parent = rig
            .submit(&alice(), said("work", Some("ctx-p")), None)
            .await
            .unwrap();
        rig.parent_gate.reached.notified().await;
        let events = subscribed(&rig, &alice(), &parent.id).await;
        let reader = spawn_said(events, event_count(2));
        let start = rig.start(&alice(), Some("ctx-p"), "plan it", true).await;
        let said = reader.await.unwrap();
        assert_eq!(names(&said), ["opened", "reported:done"], "{said:?}");
        assert_eq!(said[0]["by"], "person");
        assert_eq!(said[0]["session"], start.id);
        assert_eq!(said[0]["contextId"], start.context_id);
        assert_eq!(said[0]["keepOpen"], true);
        rig.parent_gate.release.notify_one();
        rig.until(&alice(), &parent.id, TaskState::Completed).await;
        rig.stop().await;
    }
}

/// The sessions are listed when the subscription polls, not on a timer of their own: an idle
/// parent whose session changes is told within `max(SESSIONS_POLL, poll)`. With the 2 s fallback
/// (and the 1 s `SESSIONS_POLL`) that is 2 s, so the `opened` of a session a person starts while
/// the parent's record does not move cannot arrive in under ~1.5 s.
#[tokio::test]
async fn a_session_change_is_seen_within_the_subscriptions_fallback_poll() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(0),
                // The session's round stays working, so its first listing has exactly one thing to
                // say (`opened`) and a second event would have to wait for the next poll.
                hold_helper_on: Some(0),
                view_poll: Duration::from_secs(2),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a plan");
        rig.parent_mock.push_text("parent done");
        let parent = rig
            .submit(&alice(), said("work", Some("ctx-l")), None)
            .await
            .unwrap();
        rig.parent_gate.reached.notified().await;
        let mut events = subscribed(&rig, &alice(), &parent.id).await;
        let started = Instant::now();
        let start = rig.start(&alice(), Some("ctx-l"), "plan it", true).await;
        let said = said_on(&mut events, event_count(1)).await;
        let seen = started.elapsed();
        assert_eq!(said[0]["event"], "opened", "{said:?}");
        assert_eq!(said[0]["session"], start.id);
        assert_eq!(
            said[0]["round"]["state"], "TASK_STATE_WORKING",
            "the round is held, so the listing has nothing else to say"
        );
        assert!(
            seen >= Duration::from_millis(1500),
            "the session was listed after {seen:?}: the 1 s SESSIONS_POLL is not the bound, the \
             2 s subscription poll is"
        );
        assert!(seen <= Duration::from_secs(10), "the listing took {seen:?}");
        // The held round gives the listing nothing more to say, and the next listing is a poll
        // away: nothing arrives in the next half second.
        let extra = tokio::time::timeout(Duration::from_millis(500), events.next()).await;
        assert!(
            extra.is_err(),
            "a second session event arrived before the next poll: {extra:?}"
        );
        rig.gate.release.notify_one();
        rig.parent_gate.release.notify_one();
        rig.until(&alice(), &parent.id, TaskState::Completed).await;
        rig.stop().await;
    }
}

/// A message to an idle session starts a round that is not the first: `round`, then its `reported`.
#[tokio::test]
async fn a_round_two_by_the_person_is_reported_as_round() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("one").push_text("two");
        rig.parent_mock.push_text("parent done");
        let parent = rig
            .submit(&alice(), said("work", Some("ctx-r")), None)
            .await
            .unwrap();
        rig.parent_gate.reached.notified().await;
        let mut events = subscribed(&rig, &alice(), &parent.id).await;
        let one = rig.start(&alice(), Some("ctx-r"), "plan it", true).await;
        // Round 1 is told before round 2 starts: a session first seen at round 2 is `opened`.
        let mut told = said_on(&mut events, event_count(2)).await;
        let two = rig
            .submit(&alice(), said("again", Some(&one.context_id)), None)
            .await
            .unwrap();
        told.extend(said_on(&mut events, |more| more.len() >= 2).await);
        let round_events: Vec<_> = told.iter().filter(|o| o["event"] == "round").collect();
        assert_eq!(
            names(&told),
            ["opened", "reported:done", "round", "reported:done"],
            "{told:?}"
        );
        assert_eq!(round_events[0]["round"]["number"], 2);
        assert_eq!(round_events[0]["round"]["taskId"], two.id);
        assert_eq!(round_events[0]["by"], "person");
        rig.parent_gate.release.notify_one();
        rig.stop().await;
    }
}

/// Without the extension the stream says nothing of sessions, though they happen.
#[tokio::test]
async fn an_unactivated_parent_stream_carries_no_event() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a plan");
        rig.parent_mock.push_text("parent done");
        let parent = rig
            .submit(&plain("alice"), said("work", Some("ctx-q")), None)
            .await
            .unwrap();
        rig.parent_gate.reached.notified().await;
        let events = subscribed(&rig, &plain("alice"), &parent.id).await;
        let reader = spawn_said(events, |_| false);
        let start = rig.start(&alice(), Some("ctx-q"), "plan it", true).await;
        rig.until(&alice(), &start.id, TaskState::Completed).await;
        // The stream is read to its end, the parent's, and says nothing of the session.
        rig.parent_gate.release.notify_one();
        let said = reader.await.unwrap();
        assert!(said.is_empty(), "{said:?}");
        rig.stop().await;
    }
}

/// The stream of a round says the session on the update that ends it: `idle` for a kept-open
/// session, `closed` for another.
#[tokio::test]
async fn a_round_stream_ends_with_the_session_idle_or_closed() {
    for (keep_open, state) in [(true, "idle"), (false, "closed")] {
        for store in stores().await {
            let rig = Rig::with(
                &store,
                Options {
                    hold_helper_on: Some(0),
                    ..Options::new()
                },
            );
            rig.helper_mock.push_text("a plan");
            let start = rig.start(&alice(), None, "plan it", keep_open).await;
            rig.gate.reached.notified().await;
            let events = subscribed(&rig, &alice(), &start.id).await;
            let reader = spawn_said(events, |_| false);
            rig.gate.release.notify_one();
            let said = reader.await.unwrap();
            let last = said.last().unwrap_or_else(|| panic!("nothing said"));
            assert_eq!(last["state"], state, "{said:?}");
            assert_eq!(last["closing"], false);
            assert_eq!(last["round"], 1);
            assert_eq!(last["session"], start.id);
            rig.stop().await;
        }
    }
}

/// A close asked of a working session turns `closing` on, and the stream of its round says so
/// before the round ends.
#[tokio::test]
async fn a_close_request_marks_the_round_stream_closing() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a plan");
        let start = rig.start(&alice(), None, "plan it", true).await;
        rig.gate.reached.notified().await;
        let events = subscribed(&rig, &alice(), &start.id).await;
        let reader = spawn_said(events, |said| said.iter().any(|o| o["closing"] == true));
        let asked = rig
            .submit(&alice(), close_message(&start.context_id, false), None)
            .await
            .unwrap();
        assert_eq!(object(&asked)["closing"], true);
        let said = reader.await.unwrap();
        let closing = said.last().unwrap_or_else(|| panic!("nothing said"));
        assert_eq!(closing["closing"], true, "{said:?}");
        assert_eq!(closing["state"], "working");
        rig.gate.release.notify_one();
        let done = rig.until(&alice(), &start.id, TaskState::Completed).await;
        assert_eq!(object(&done)["state"], "closed");
        rig.stop().await;
    }
}

/// A round that is cancelled is reported `canceled`, not `done`.
#[tokio::test]
async fn a_cancelled_round_is_reported_canceled() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(0),
                hold_helper_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("never read");
        rig.parent_mock.push_text("parent done");
        let parent = rig
            .submit(&alice(), said("work", Some("ctx-c")), None)
            .await
            .unwrap();
        rig.parent_gate.reached.notified().await;
        let events = subscribed(&rig, &alice(), &parent.id).await;
        let reader = spawn_said(events, event_count(2));
        let start = rig.start(&alice(), Some("ctx-c"), "plan it", true).await;
        rig.gate.reached.notified().await;
        rig.backend.cancel(&alice(), &start.id).await.unwrap();
        let said = reader.await.unwrap();
        assert_eq!(names(&said), ["opened", "reported:canceled"], "{said:?}");
        assert_eq!(said[1]["round"]["state"], "TASK_STATE_CANCELED");
        rig.gate.release.notify_one();
        rig.parent_gate.release.notify_one();
        rig.stop().await;
    }
}

/// What a session's change says reaches the parent's stream before the update that ends it, even
/// when the change was not listed yet when the parent ended.
#[tokio::test]
async fn the_sessions_are_told_before_the_parent_stream_ends() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a plan");
        rig.parent_mock.push_text("parent done");
        let parent = rig
            .submit(&alice(), said("work", Some("ctx-o")), None)
            .await
            .unwrap();
        rig.parent_gate.reached.notified().await;
        let mut events = subscribed(&rig, &alice(), &parent.id).await;
        let start = rig.start(&alice(), Some("ctx-o"), "plan it", true).await;
        rig.until(&alice(), &start.id, TaskState::Completed).await;
        rig.parent_gate.release.notify_one();
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            let Ok(next) = tokio::time::timeout(Duration::from_millis(200), events.next()).await
            else {
                continue;
            };
            match next {
                None => break,
                Some(Ok(event)) => seen.push(event),
                Some(Err(e)) => panic!("the stream failed: {e}"),
            }
        }
        let carries = |e: &adam_a2a::TaskEvent| {
            matches!(e, adam_a2a::TaskEvent::Status(u)
                if u.metadata.as_ref().is_some_and(|m| m.contains_key(CHILD_SESSIONS_EXTENSION)))
        };
        let end = seen
            .iter()
            .position(adam_a2a::TaskEvent::ends_stream)
            .expect("the stream ends");
        let told: Vec<usize> = (0..seen.len()).filter(|i| carries(&seen[*i])).collect();
        assert_eq!(told.len(), 2, "{seen:?}");
        assert!(told.iter().all(|i| *i < end), "{told:?} after {end}");
        rig.stop().await;
    }
}

/// A round stream opened on a session that is already closing does not say `closing` again.
#[tokio::test]
async fn a_round_stream_opened_on_a_closing_session_does_not_tell_it_again() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a plan");
        let start = rig.start(&alice(), None, "plan it", true).await;
        rig.gate.reached.notified().await;
        let asked = rig
            .submit(&alice(), close_message(&start.context_id, false), None)
            .await
            .unwrap();
        assert_eq!(object(&asked)["closing"], true);
        let events = subscribed(&rig, &alice(), &start.id).await;
        let reader = spawn_said(events, |_| false);
        tokio::time::sleep(Duration::from_millis(1300)).await;
        rig.gate.release.notify_one();
        let said = reader.await.unwrap();
        assert!(
            said.iter().all(|o| o["closing"] == false),
            "closing said again: {said:?}"
        );
        assert_eq!(
            said.last().map(|o| o["state"].clone()),
            Some(json!("closed"))
        );
        rig.stop().await;
    }
}

/// Another caller's parent task is not found, activated or not: its stream says nothing.
#[tokio::test]
async fn another_callers_parent_stream_gets_no_event() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(0),
                ..Options::new()
            },
        );
        rig.parent_mock.push_text("parent done");
        let parent = rig
            .submit(&alice(), said("work", Some("ctx-o")), None)
            .await
            .unwrap();
        rig.parent_gate.reached.notified().await;
        let mut events = rig.backend.subscribe(&activated("bob"), &parent.id);
        assert!(matches!(
            events.next().await,
            Some(Err(BackendError::TaskNotFound(_)))
        ));
        rig.start(&alice(), Some("ctx-o"), "plan it", true).await;
        assert!(events.next().await.is_none());
        rig.parent_gate.release.notify_one();
        rig.stop().await;
    }
}

/// A close of an idle session is a round that reports nothing: the parent's stream says `closed`
/// and nothing else of it.
#[tokio::test]
async fn a_closing_only_round_is_told_as_closed_and_nothing_else() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("a plan");
        rig.parent_mock.push_text("parent done");
        let parent = rig
            .submit(&alice(), said("work", Some("ctx-k")), None)
            .await
            .unwrap();
        rig.parent_gate.reached.notified().await;
        let mut events = subscribed(&rig, &alice(), &parent.id).await;
        let one = rig.start(&alice(), Some("ctx-k"), "plan it", true).await;
        let mut told = said_on(&mut events, event_count(2)).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        rig.submit(&alice(), close_message(&one.context_id, false), None)
            .await
            .unwrap();
        told.extend(said_on(&mut events, event_count(1)).await);
        assert_eq!(
            names(&told),
            ["opened", "reported:done", "closed"],
            "{told:?}"
        );
        rig.parent_gate.release.notify_one();
        rig.stop().await;
    }
}

/// A round that fails is `reported` as `failed`, and its session closes when it is not kept open.
#[tokio::test]
async fn a_failed_round_is_reported_failed() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(0),
                ..Options::new()
            },
        );
        rig.helper_mock
            .push_error(adam_model::ModelError::Auth("revoked".into()));
        rig.parent_mock.push_text("parent done");
        let parent = rig
            .submit(&alice(), said("work", Some("ctx-f")), None)
            .await
            .unwrap();
        rig.parent_gate.reached.notified().await;
        let mut events = subscribed(&rig, &alice(), &parent.id).await;
        rig.start(&alice(), Some("ctx-f"), "plan it", false).await;
        let told = said_on(&mut events, |said| {
            said.iter().any(|o| o["event"] == "closed")
        })
        .await;
        assert_eq!(
            names(&told),
            ["opened", "reported:failed", "closed"],
            "{told:?}"
        );
        assert_eq!(told[1]["round"]["state"], "TASK_STATE_FAILED");
        rig.parent_gate.release.notify_one();
        rig.stop().await;
    }
}

/// `with_limits` sets what the card says as `maxOpen`, so the card follows the deployment's setting.
#[test]
fn the_card_max_open_follows_the_limits() {
    let sessions = ChildSessions::new(
        [ChildSessionAgent::new("planner", "x/planner", "Plans.")],
        16,
    )
    .unwrap()
    .with_limits(SessionLimits::new(5, 2, 7).unwrap());
    let card = sessions.card_extension().unwrap();
    assert_eq!(card.params["maxOpen"], 5);
}

fn refusal(result: Result<Task, BackendError>) -> String {
    match result {
        Err(BackendError::UnsupportedOperation(words)) => words,
        other => panic!("expected UnsupportedOperation, got {other:?}"),
    }
}

/// A person's start, and a message that would start a round, past `max_working` are refused in
/// words; a message steered into a working round is not; the slot frees when the round ends.
#[tokio::test]
async fn a_persons_round_past_max_working_is_refused_in_words() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(1),
                limits: Some(SessionLimits::new(4, 1, 20).unwrap()),
                ..Options::new()
            },
        );
        rig.helper_mock
            .push_text("one")
            .push_text("two")
            .push_text("three");
        let one = rig.start(&alice(), Some("ctx-w"), "first", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        // The second session's round is held in its model call: it works.
        let two = rig.start(&alice(), Some("ctx-w"), "second", true).await;

        let mut start = said("third", Some("ctx-w"));
        start.metadata = Some(HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            json!({"start": {"agent": "planner", "description": "d"}}),
        )]));
        let words = refusal(rig.submit(&alice(), start.clone(), None).await);
        assert!(
            words.contains("1 round") && words.contains("working"),
            "{words}"
        );
        // A message that would start round 2 of the idle first session.
        let words = refusal(
            rig.submit(&alice(), said("again", Some(&one.context_id)), None)
                .await,
        );
        assert!(
            words.contains("1 round") && words.contains("working"),
            "{words}"
        );
        // A message steered into the working round is not a new round.
        assert!(
            rig.submit(&alice(), said("steer", Some(&two.context_id)), None)
                .await
                .is_ok()
        );
        rig.gate.release.notify_one();
        rig.until(&alice(), &two.id, TaskState::Completed).await;
        assert!(
            rig.submit(&alice(), said("again", Some(&one.context_id)), None)
                .await
                .is_ok(),
            "the slot is free once the round ended"
        );
        rig.stop().await;
    }
}

/// A kept-open session idle for the runtime's TTL refuses a message as closed, and says why.
#[tokio::test]
async fn an_expired_session_refuses_a_message() {
    for store in stores().await {
        let clock = ManualClock::new();
        let rig = Rig::with(
            &store,
            Options {
                idle: Some((Duration::from_secs(3600), clock.clone())),
                ..Options::new()
            },
        );
        rig.helper_mock.push_text("done");
        let one = rig.start(&alice(), None, "first", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        clock.advance(Duration::from_secs(2 * 3600));
        let words = refusal(
            rig.submit(&alice(), said("later", Some(&one.context_id)), None)
                .await,
        );
        assert!(
            words.contains("closed") && words.contains("idle"),
            "{words}"
        );
        rig.stop().await;
    }
}

/// The working count reads every page of the listing: with a page of one, two rounds working and an
/// idle session, a message that would start a round is refused at `max_working` of two.
#[tokio::test]
async fn max_working_counts_across_pages() {
    for store in stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_helper_on: Some(1),
                hold_helper_count: 2,
                listing_page: 1,
                limits: Some(SessionLimits::new(4, 2, 20).unwrap()),
                ..Options::new()
            },
        );
        rig.helper_mock
            .push_text("one")
            .push_text("two")
            .push_text("three")
            .push_text("again");
        let one = rig.start(&alice(), Some("ctx-m"), "first", true).await;
        rig.until(&alice(), &one.id, TaskState::Completed).await;
        let _two = rig.start(&alice(), Some("ctx-m"), "second", true).await;
        let _three = rig.start(&alice(), Some("ctx-m"), "third", true).await;
        let words = refusal(
            rig.submit(&alice(), said("again", Some(&one.context_id)), None)
                .await,
        );
        assert!(
            words.contains("2 rounds") && words.contains("working"),
            "{words}"
        );
        rig.gate.release.notify_one();
        rig.gate.release.notify_one();
        rig.stop().await;
    }
}

/// The backend says the sessions it serves, so a composition root can check that the front took
/// them (a helper nobody registered is refused, and then there are none).
#[tokio::test]
async fn the_backend_says_which_sessions_it_serves() {
    for store in stores().await {
        let rig = Rig::new(&store);
        let sessions = rig.backend.child_sessions().expect("served");
        assert_eq!(sessions.agents().len(), 1);
        assert_eq!(sessions.agents()[0].name, "planner");
        assert_eq!(sessions.agents()[0].agent, rig.helper);

        let bare =
            RuntimeTaskBackend::new(rig.runtime.clone(), BroadcastSink::default(), uniq("bare"));
        assert!(bare.child_sessions().is_none());
        let unregistered = bare.with_child_sessions(
            ChildSessions::new([ChildSessionAgent::new("x", uniq("nobody"), "No one.")], 4)
                .unwrap(),
        );
        assert!(unregistered.child_sessions().is_none());
        rig.stop().await;
    }
}

/// The stores the totals are tested on: [`stores`], and SQLite.
async fn totals_stores() -> Vec<DynStore> {
    let mut all = stores().await;
    let path = std::env::temp_dir().join(uniq("totals.sqlite"));
    let store = adam_store_sqlite::SqliteStore::open(path).expect("open SQLite");
    adam_core::Store::migrate(&store).await.expect("migrate");
    all.push(Arc::new(store));
    all
}

/// A model reply that took `input` tokens: words, or a call of a tool nobody has, so that the
/// model is called again.
fn took(input: u64, again: bool) -> ModelResponse {
    let mut reply = if again {
        ModelResponse::tool_calls(vec![ToolCall::new("x", "look", json!({}))])
    } else {
        ModelResponse::text("helped")
    };
    reply.usage = Usage::new(input, 1);
    reply
}

fn start_helper(id: &str) -> ToolCall {
    ToolCall::new(
        id,
        "subagent_start",
        json!({"agent": "helper", "description": "look", "prompt": "go"}),
    )
}

fn counted_caller() -> Caller {
    Caller::new("alice").with_extensions([CHILD_SESSIONS_EXTENSION, adam_a2a::USAGE_EXTENSION])
}

fn input_tokens(task: &Task) -> u64 {
    let usage = task
        .metadata
        .as_ref()
        .and_then(|m| m.get(adam_a2a::USAGE_EXTENSION))
        .cloned()
        .unwrap_or(Value::Null);
    usage["totals"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["inputTokens"].as_u64())
        .sum()
}

async fn reached(gate: &Gate) {
    tokio::time::timeout(Duration::from_secs(20), gate.reached.notified())
        .await
        .expect("the gate was not reached");
}

/// The id of the parent's first session's round, once there is one: a start that runs beside a
/// slow call may not have run when the slow call does.
async fn first_round(rig: &Rig, caller: &Caller, parent: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let task = rig.task(caller, parent).await;
        if let Some(round) = object(&task)["sessions"][0]["round"]["taskId"].as_str() {
            return round.to_owned();
        }
        assert!(Instant::now() < deadline, "no round was listed");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// A parent whose helper answered, unread: its second model call waits at `parent_gate`.
async fn with_an_unread_answer(store: &DynStore) -> (Rig, Task, String) {
    let rig = Rig::with(
        store,
        Options {
            hold_parent_on: Some(1),
            ..Options::new()
        },
    );
    rig.helper_mock.push_response(took(600, false));
    rig.parent_mock
        .push_tool_calls(vec![ToolCall::new(
            "c1",
            "subagent_start",
            json!({"agent": "helper", "description": "look", "prompt": "go", "keep_open": true}),
        )])
        .push_text("done")
        .push_text("digested");
    let caller = counted_caller();
    let parent = rig
        .submit(&caller, said("start a helper", None), None)
        .await
        .unwrap();
    reached(&rig.parent_gate).await;
    let round = first_round(&rig, &caller, &parent.id).await;
    rig.until(&caller, &round, TaskState::Completed).await;
    (rig, parent, round)
}

/// The task's `usage/v1` totals hold every call the task made, a helper's included, also when the task is
/// cancelled before the model read the helper's report (`docs/api/usage-v1/totals.md` of the orchestration
/// layer). The orchestrator takes these totals in place of the calls it counted live.
#[tokio::test]
async fn a_completed_tasks_totals_hold_its_helpers_tokens() {
    for store in totals_stores().await {
        let (rig, parent, _) = with_an_unread_answer(&store).await;
        rig.parent_gate.release.notify_one();
        let caller = counted_caller();
        let task = rig.until(&caller, &parent.id, TaskState::Completed).await;
        assert_eq!(input_tokens(&task), 600);
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_cancelled_tasks_totals_hold_its_helpers_tokens_and_a_list_does_not() {
    for store in totals_stores().await {
        let (rig, parent, _) = with_an_unread_answer(&store).await;
        let caller = counted_caller();
        let cancelled = rig.backend.cancel(&caller, &parent.id).await.unwrap();
        assert_eq!(input_tokens(&cancelled), 600, "the answer to a cancel");
        let first = rig.until(&caller, &parent.id, TaskState::Canceled).await;
        assert_eq!(input_tokens(&first), 600);
        let second = rig.task(&caller, &parent.id).await;
        assert_eq!(
            second.metadata, first.metadata,
            "a second read says the same"
        );
        let frame = rig
            .backend
            .subscribe(&caller, &parent.id)
            .next()
            .await
            .expect("a frame")
            .expect("a snapshot");
        let TaskEvent::Snapshot(frame) = frame else {
            panic!("the first frame is the task");
        };
        assert_eq!(input_tokens(&frame), 600);
        // stated behaviour: a list reads no run but the ones it lists
        let page = rig.backend.list(&caller, &TaskQuery::new()).await.unwrap();
        let listed = page.tasks.iter().find(|t| t.id == parent.id).unwrap();
        assert_eq!(input_tokens(listed), 0);
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_failed_tasks_totals_hold_its_helpers_tokens() {
    for store in totals_stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(1),
                ..Options::new()
            },
        );
        rig.helper_mock.push_response(took(600, false));
        rig.parent_mock
            .push_tool_calls(vec![start_helper("c1")])
            .push_error(ModelError::Auth("bad key".into()));
        let caller = counted_caller();
        let parent = rig
            .submit(&caller, said("start a helper", None), None)
            .await
            .unwrap();
        reached(&rig.parent_gate).await;
        let round = first_round(&rig, &caller, &parent.id).await;
        rig.until(&caller, &round, TaskState::Completed).await;
        rig.parent_gate.release.notify_one();
        let task = rig.until(&caller, &parent.id, TaskState::Failed).await;
        assert_eq!(input_tokens(&task), 600);
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_blocking_sub_agent_that_has_not_answered_is_in_a_cancelled_tasks_totals() {
    for store in totals_stores().await {
        let rig = Rig::with(
            &store,
            Options {
                one_shot: true,
                hold_helper_on: Some(1),
                ..Options::new()
            },
        );
        rig.helper_mock
            .push_response(took(600, true))
            .push_text("late");
        rig.parent_mock.push_tool_calls(vec![ToolCall::new(
            "c1",
            "helper_once",
            json!({"message": "go"}),
        )]);
        let caller = counted_caller();
        let parent = rig
            .submit(&caller, said("ask a helper", None), None)
            .await
            .unwrap();
        reached(&rig.gate).await;
        rig.backend.cancel(&caller, &parent.id).await.unwrap();
        let task = rig.until(&caller, &parent.id, TaskState::Canceled).await;
        assert_eq!(input_tokens(&task), 600);
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_start_whose_step_had_not_committed_is_in_a_cancelled_tasks_totals() {
    for store in totals_stores().await {
        let rig = Rig::with(
            &store,
            Options {
                slow: true,
                ..Options::new()
            },
        );
        rig.helper_mock.push_response(took(600, false));
        rig.parent_mock.push_tool_calls(vec![
            start_helper("c1"),
            ToolCall::new("c2", "slow", json!({})),
        ]);
        let caller = counted_caller();
        let parent = rig
            .submit(&caller, said("start a helper", None), None)
            .await
            .unwrap();
        reached(&rig.parent_gate).await;
        let round = first_round(&rig, &caller, &parent.id).await;
        rig.until(&caller, &round, TaskState::Completed).await;
        rig.backend.cancel(&caller, &parent.id).await.unwrap();
        let task = rig.until(&caller, &parent.id, TaskState::Canceled).await;
        assert_eq!(input_tokens(&task), 600);
        rig.parent_gate.release.notify_one();
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_cancelled_helpers_own_helpers_are_in_the_totals() {
    for store in totals_stores().await {
        let rig = Rig::with(
            &store,
            Options {
                nested: true,
                hold_parent_on: Some(1),
                ..Options::new()
            },
        );
        let mut delegate = ModelResponse::tool_calls(vec![ToolCall::new(
            "n1",
            "helper_once",
            json!({"message": "go"}),
        )]);
        delegate.usage = Usage::new(70, 1);
        rig.helper_mock.push_response(delegate);
        rig.hidden_mock
            .push_response(took(600, true))
            .push_text("late");
        rig.parent_mock
            .push_tool_calls(vec![start_helper("c1")])
            .push_text("done");
        let caller = counted_caller();
        let parent = rig
            .submit(&caller, said("start a helper", None), None)
            .await
            .unwrap();
        reached(&rig.parent_gate).await;
        // the helper's helper is in its second call
        reached(&rig.hidden_gate).await;
        rig.backend.cancel(&caller, &parent.id).await.unwrap();
        let task = rig.until(&caller, &parent.id, TaskState::Canceled).await;
        assert_eq!(input_tokens(&task), 670, "both helpers, each once");
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_round_the_run_had_counted_is_not_added_again() {
    for store in totals_stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(1),
                ..Options::new()
            },
        );
        rig.helper_mock.push_response(took(600, false));
        rig.parent_mock
            .push_tool_calls(vec![ToolCall::new(
                "c1",
                "subagent_start",
                json!({"agent": "helper", "description": "look", "prompt": "go", "wait": true}),
            )])
            .push_text("done");
        let caller = counted_caller();
        let parent = rig
            .submit(&caller, said("start a helper", None), None)
            .await
            .unwrap();
        // the second call comes after the answer was taken, and the round counted
        reached(&rig.parent_gate).await;
        rig.backend.cancel(&caller, &parent.id).await.unwrap();
        let task = rig.until(&caller, &parent.id, TaskState::Canceled).await;
        assert_eq!(input_tokens(&task), 600);
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_round_a_person_started_is_not_added() {
    for store in totals_stores().await {
        let (rig, parent, round) = with_an_unread_answer(&store).await;
        let caller = counted_caller();
        rig.helper_mock.push_response(took(70, false));
        let child = rig.task(&caller, &round).await.context_id;
        let persons = rig
            .submit(&caller, said("and you?", Some(&child)), None)
            .await
            .unwrap();
        rig.until(&caller, &persons.id, TaskState::Completed).await;
        rig.backend.cancel(&caller, &parent.id).await.unwrap();
        let task = rig.until(&caller, &parent.id, TaskState::Canceled).await;
        assert_eq!(input_tokens(&task), 600);
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_helper_that_cannot_be_read_leaves_the_task_served() {
    for store in totals_stores().await {
        let faulty = Arc::new(FaultyStore::new(store));
        let (rig, parent, round) = with_an_unread_answer(&(faulty.clone() as DynStore)).await;
        let caller = counted_caller();
        rig.backend.cancel(&caller, &parent.id).await.unwrap();
        rig.until(&caller, &parent.id, TaskState::Canceled).await;
        let helper = RunId(Uuid::parse_str(&round).unwrap());
        faulty.fail_run(Method::LoadHead, helper, 1);
        let short = rig.task(&caller, &parent.id).await;
        assert_eq!(short.status.state, TaskState::Canceled);
        assert_eq!(input_tokens(&short), 0);
        assert_eq!(input_tokens(&rig.task(&caller, &parent.id).await), 600);
        rig.stop().await;
    }
}

#[tokio::test]
async fn only_a_task_that_did_not_complete_reads_its_helpers() {
    for store in totals_stores().await {
        for (cancel, more) in [(false, 0), (true, 1)] {
            let counting = Arc::new(CountingStore::new(store.clone()));
            let (rig, parent, _) = with_an_unread_answer(&(counting.clone() as DynStore)).await;
            let caller = Caller::new("alice").with_extensions([adam_a2a::USAGE_EXTENSION]);
            if cancel {
                rig.backend.cancel(&caller, &parent.id).await.unwrap();
            } else {
                rig.parent_gate.release.notify_one();
            }
            let end = if cancel {
                TaskState::Canceled
            } else {
                TaskState::Completed
            };
            rig.until(&caller, &parent.id, end).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            counting.reset();
            rig.task(&caller, &parent.id).await;
            assert_eq!(
                counting.calls(Method::LoadHead),
                1 + more,
                "cancel: {cancel}"
            );
            rig.stop().await;
        }
    }
}

/// A round asked to close while it works is still waited for when the parent ends, so it is
/// counted; the closing round itself calls no model.
#[tokio::test]
async fn a_round_closed_while_it_works_is_in_a_completed_tasks_totals() {
    for store in totals_stores().await {
        let rig = Rig::with(
            &store,
            Options {
                hold_parent_on: Some(1),
                hold_helper_on: Some(1),
                ..Options::new()
            },
        );
        rig.helper_mock
            .push_response(took(600, true))
            .push_response(took(70, false));
        rig.parent_mock.push_tool_calls(vec![start_helper("c1")]);
        let caller = counted_caller();
        let parent = rig
            .submit(&caller, said("start a helper", None), None)
            .await
            .unwrap();
        reached(&rig.parent_gate).await;
        reached(&rig.gate).await;
        let session = child_run_id(RunId(Uuid::parse_str(&parent.id).unwrap()), "c1");
        rig.parent_mock
            .push_tool_calls(vec![ToolCall::new(
                "c2",
                "subagent_close",
                json!({"session": session}),
            )])
            .push_text("done")
            .push_text("digested");
        rig.parent_gate.release.notify_one();
        let deadline = Instant::now() + Duration::from_secs(20);
        while rig.parent_mock.requests().len() < 3 {
            assert!(Instant::now() < deadline, "the close was not answered");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        rig.gate.release.notify_one();
        let task = rig.until(&caller, &parent.id, TaskState::Completed).await;
        assert_eq!(input_tokens(&task), 670);
        rig.stop().await;
    }
}

/// A parent that completes after its helper was stopped while the helper's own helper (600) was
/// still unanswered. The helper made one call (70). `blocking`: the helper is a sub-agent the
/// parent waits for, else a round it started.
async fn totals_after_a_helper_is_stopped(blocking: bool) {
    for store in totals_stores().await {
        let rig = Rig::with(
            &store,
            Options {
                nested: true,
                one_shot: blocking,
                hold_parent_on: (!blocking).then_some(1),
                ..Options::new()
            },
        );
        let mut delegate = ModelResponse::tool_calls(vec![ToolCall::new(
            "n1",
            "helper_once",
            json!({"message": "go"}),
        )]);
        delegate.usage = Usage::new(70, 1);
        rig.helper_mock.push_response(delegate);
        rig.hidden_mock
            .push_response(took(600, true))
            .push_text("late");
        let first = if blocking {
            ToolCall::new("c1", "helper_once", json!({"message": "go"}))
        } else {
            start_helper("c1")
        };
        rig.parent_mock
            .push_tool_calls(vec![first])
            .push_text("done")
            .push_text("digested");
        let caller = counted_caller();
        let parent = rig
            .submit(&caller, said("start a helper", None), None)
            .await
            .unwrap();
        reached(&rig.hidden_gate).await;
        if !blocking {
            reached(&rig.parent_gate).await;
        }
        let helper = child_run_id(RunId(Uuid::parse_str(&parent.id).unwrap()), "c1");
        rig.runtime.cancel(helper, "stopped").await.unwrap();
        rig.parent_gate.release.notify_one();
        let task = rig.until(&caller, &parent.id, TaskState::Completed).await;
        assert_eq!(input_tokens(&task), 670, "both helpers, each once");
        rig.stop().await;
    }
}

#[tokio::test]
async fn a_stopped_rounds_own_helpers_are_in_a_completed_tasks_totals() {
    totals_after_a_helper_is_stopped(false).await;
}

#[tokio::test]
async fn a_stopped_sub_agents_own_helpers_are_in_a_completed_tasks_totals() {
    totals_after_a_helper_is_stopped(true).await;
}
