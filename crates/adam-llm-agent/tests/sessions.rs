//! Child sessions seen from an `LlmAgent` parent (ADR 0045, slice 2): the six tools that run a
//! subagent in the background (`subagent_start`, `_send`, `_read`, `_edit`, `_close`, `_list`), the
//! wait a parent's turn makes for the sessions it started, and the interleavings that must not
//! change what the model is told.
//!
//! Run against `MemoryStore` always, against PostgreSQL when `ADAM_TEST_POSTGRES_URL` is set and
//! against MongoDB when `ADAM_TEST_MONGODB_URI` is set. Nothing here sleeps for a fixed time: the
//! child's model call is held at a gate, the 60 s wait timer is moved with a `ManualClock`, and the
//! few polls wait for a state with a deadline.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{
    CHILD_SESSIONS_CONTEXT_KEY, Conversation, DynTool, LlmAgent, LlmAgentBuilder, PendingSession,
    PendingWait, Plugin, SessionAgent, SessionTools, Tool, ToolCtx, ToolError, ToolOutput,
    user_message,
};
use adam_model::{
    DynModel, Message, MockModel, ModelClient, ModelDelta, ModelError, ModelRequest, ModelResponse,
    ToolCall, Usage,
};
use adam_runtime::{
    CHILD_REPORTED_KIND, CollectingSink, Inbound, ManualClock, RetryPolicy, RunView, Runtime,
    RuntimeBuilder, RuntimeError, SessionHeader, SessionLimits, SessionMode, SessionState,
    child_run_id,
};
use adam_store_testkit::fault::{FaultyStore, Method};
use async_trait::async_trait;
use futures::stream::BoxStream;
use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

async fn memory_store() -> Option<DynStore> {
    Some(Arc::new(MemoryStore::new()))
}

async fn postgres_store() -> Option<DynStore> {
    let url = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL")?;
    let store = adam_store_postgres::PgStore::connect(&url)
        .await
        .expect("connect to postgres");
    adam_core::Store::migrate(&store).await.expect("migrate");
    Some(Arc::new(store))
}

async fn mongodb_store() -> Option<DynStore> {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
    let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let store = adam_store_mongodb::MongoStore::connect(&uri, &db)
        .await
        .expect("connect to mongodb")
        .with_collection_prefix("adam_llm_")
        .expect("collection prefix");
    adam_core::Store::migrate(&store).await.expect("migrate");
    Some(Arc::new(store))
}

fn faulty(store: DynStore) -> (Arc<FaultyStore>, DynStore) {
    let faulty = Arc::new(FaultyStore::new(store));
    let dynamic: DynStore = faulty.clone();
    (faulty, dynamic)
}

/// What the conversation's listing looked like at the moment a round was cancelled.
#[derive(Clone, Debug)]
struct CancelSeen {
    detail: String,
    /// How many sessions the listing held then.
    listed: usize,
    /// The state the listed session read as, when there was one.
    state: Option<SessionState>,
}

#[derive(Clone)]
struct Armed {
    rt: Runtime,
    conversation: String,
    agents: Vec<String>,
}

/// A sink that lists the conversation's sessions on the status event of a cancelled round, so a
/// test can say what a parent's listing would have found at that exact moment (a delete must leave
/// the session already gone, or the cancelled round's report is due).
#[derive(Default)]
struct CancelWatch {
    armed: Cell<Option<Armed>>,
    seen: Cell<Vec<CancelSeen>>,
}

impl CancelWatch {
    fn arm(&self, rt: Runtime, conversation: &str, agents: &[&str]) {
        self.armed.set(Some(Armed {
            rt,
            conversation: conversation.to_owned(),
            agents: agents.iter().map(|a| (*a).to_owned()).collect(),
        }));
    }

    fn seen(&self) -> Vec<CancelSeen> {
        self.seen.get()
    }
}

#[async_trait]
impl adam_runtime::EventSink for CancelWatch {
    async fn emit(&self, _run: RunId, _agent: &str, event: adam_runtime::RunEvent) {
        let adam_runtime::RunEvent::Status {
            status: RunStatus::Failed,
            detail: Some(detail),
        } = &event
        else {
            return;
        };
        if !detail.starts_with("cancelled:") {
            return;
        }
        let armed = self.armed.get();
        let Some(armed) = armed else {
            return;
        };
        let names: Vec<&str> = armed.agents.iter().map(String::as_str).collect();
        let list = armed
            .rt
            .list_sessions(&armed.conversation, &names, 0, 10)
            .await;
        let (listed, state) = match list {
            Ok(list) => (list.sessions.len(), list.sessions.first().map(|s| s.state)),
            Err(_) => (usize::MAX, None),
        };
        self.seen.with(|inner| {
            inner.push(CancelSeen {
                detail: detail.clone(),
                listed,
                state,
            })
        });
    }
}

fn uniq(prefix: &str) -> String {
    format!("{prefix}-{}", RunId::new())
}

fn call(id: &str, name: &str, args: Value) -> ToolCall {
    ToolCall::new(id, name, args)
}

/// A gate a step waits at until the test lets it go.
#[derive(Default)]
struct Gate {
    reached: Notify,
    release: Notify,
}

/// Wraps a model: the `hold_on`-th call (0-based) waits at a gate, the first time, before it is
/// answered. That is a child whose round is still working.
struct GateModel {
    inner: Arc<MockModel>,
    hold_on: usize,
    calls: AtomicUsize,
    armed: AtomicBool,
    gate: Arc<Gate>,
}

impl GateModel {
    async fn hold(&self) {
        let n = self.calls.fetch_add(1, SeqCst);
        if n == self.hold_on && self.armed.swap(false, SeqCst) {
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

/// A tool that calls another and then fails its first try transiently: the retry runs the tool
/// again, as a replay would, and must find what the first try did.
///
/// It wraps the tools whose calls are committed before they run (start, send and close: the ones
/// with an effect). A read is not one of them: its turn and its call are one transition, so a try
/// of it that fails asks the model again, which a scripted model cannot answer twice.
struct Blip {
    inner: DynTool,
}

#[async_trait]
impl Tool for Blip {
    fn spec(&self) -> adam_model::ToolSpec {
        self.inner.spec()
    }
    fn paged(&self) -> bool {
        self.inner.paged()
    }
    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let out = self.inner.call(ctx, args).await?;
        if ctx.attempt() == 0 {
            return Err(ToolError::Transient("blip".into()));
        }
        Ok(out)
    }
    async fn poll_remote(
        &self,
        ctx: &ToolCtx,
        task: &str,
    ) -> Result<adam_llm_agent::RemotePoll, ToolError> {
        self.inner.poll_remote(ctx, task).await
    }
}

/// A tool that does what `inner` does for the one call `call`, tells the test, and then fails its
/// first try transiently: the retry runs the call again after the effect, as a lost record would.
struct BlipOn {
    inner: DynTool,
    call: String,
    attempted: Arc<Notify>,
}

#[async_trait]
impl Tool for BlipOn {
    fn spec(&self) -> adam_model::ToolSpec {
        self.inner.spec()
    }
    fn paged(&self) -> bool {
        self.inner.paged()
    }
    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let out = self.inner.call(ctx, args).await?;
        if ctx.call_id() == self.call && ctx.attempt() == 0 {
            self.attempted.notify_one();
            return Err(ToolError::Transient("blip".into()));
        }
        Ok(out)
    }
    async fn poll_remote(
        &self,
        ctx: &ToolCtx,
        task: &str,
    ) -> Result<adam_llm_agent::RemotePoll, ToolError> {
        self.inner.poll_remote(ctx, task).await
    }
}

/// A tool the parent calls that does not return until the test lets it: the parent does nothing
/// while a round runs to its end, and nobody has read it.
#[derive(Default)]
struct HoldTool {
    reached: Notify,
    release: Notify,
}

struct HoldHandle(Arc<HoldTool>);

#[async_trait]
impl Tool for HoldHandle {
    fn spec(&self) -> adam_model::ToolSpec {
        adam_model::ToolSpec {
            name: "hold".into(),
            description: "waits for the test".into(),
            parameters: json!({"type": "object"}),
        }
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.0.reached.notify_one();
        self.0.release.notified().await;
        Ok(ToolOutput::text("held"))
    }
}

/// A tool that fails its first try transiently: a later call of the same turn that fails the try.
struct Flaky;

#[async_trait]
impl Tool for Flaky {
    fn spec(&self) -> adam_model::ToolSpec {
        adam_model::ToolSpec {
            name: "flaky".into(),
            description: "fails once".into(),
            parameters: json!({"type": "object"}),
        }
    }
    async fn call(&self, ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        if ctx.attempt() == 0 {
            return Err(ToolError::Transient("blip".into()));
        }
        Ok(ToolOutput::text("steady"))
    }
}

/// A tool of the model's that asks the person: the run parks on it when it may ask, and is told
/// that nobody can answer when it may not (ADR 0045 decision 9).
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

fn ask_call(id: &str, question: &str) -> ToolCall {
    call(id, "ask", json!({"question": question}))
}

/// A tool of the child's that notes each call it runs: the proof that a refused call ran nothing.
struct Counted {
    name: &'static str,
    ran: Arc<Cell<Vec<String>>>,
}

#[async_trait]
impl Tool for Counted {
    fn spec(&self) -> adam_model::ToolSpec {
        adam_model::ToolSpec {
            name: self.name.into(),
            description: format!("the {} tool", self.name),
            parameters: json!({"type": "object"}),
        }
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.ran.with(|state| state.push(self.name.to_owned()));
        Ok(ToolOutput::text(format!("{} ran", self.name)))
    }
}

/// A tool source that offers `extra_tool` and notes each call it runs: a tool of a source is
/// narrowed by a session's lists like the agent's own.
struct Extra {
    ran: Arc<Cell<Vec<String>>>,
}

#[async_trait]
impl adam_llm_agent::ToolSource for Extra {
    async fn specs(&self, _ctx: &adam_llm_agent::SourceCtx) -> Vec<adam_model::ToolSpec> {
        vec![adam_model::ToolSpec {
            name: "extra_tool".into(),
            description: "a source's tool".into(),
            parameters: json!({"type": "object"}),
        }]
    }
    async fn call(
        &self,
        _ctx: &ToolCtx,
        name: &str,
        _args: Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        (name == "extra_tool").then(|| {
            self.ran.with(|state| state.push(name.to_owned()));
            Ok(ToolOutput::text("extra ran"))
        })
    }
}

struct Rig {
    parent_name: String,
    child_name: String,
    parent_mock: Arc<MockModel>,
    child_mock: Arc<MockModel>,
    child_gate: Arc<Gate>,
    /// Hold the child's n-th model call at the gate.
    hold_child_on: Option<usize>,
    flaky: bool,
    max_tool_calls: Option<u32>,
    /// The history budget of the parent, in tokens.
    history_tokens: Option<u32>,
    /// The time limit of each round of `helper`.
    within: Option<Duration>,
    /// A tool the parent can call that waits for the test.
    hold: Option<Arc<HoldTool>>,
    /// Hold the parent's n-th model call (0-based) at the gate.
    hold_parent_on: Option<(usize, Arc<Gate>)>,
    /// Build the parent as a build before session reports was: it never lists sessions to report.
    reports_off: bool,
    /// The limits the session tools hold (`None`: the defaults).
    limits: Option<SessionLimits>,
    /// The child agent has a tool that asks the person ([`Ask`]).
    asks: bool,
    /// The child agent has `read_file`, `write_file` and `read_output`; the calls its two tools ran.
    child_tools: Option<Arc<Cell<Vec<String>>>>,
    /// The child agent has a tool source that offers `extra_tool`; the calls it ran.
    child_source: Option<Arc<Cell<Vec<String>>>>,
    /// The skills the `helper` subagent's folder selects: the roster's bounds hold a session's
    /// `skills` to them, and the child's catalog renders them (ADR 0054, slice 7).
    helper_skills: Option<Vec<String>>,
    /// How long a kept-open session may sit idle (`None`: the runtime's default).
    idle_ttl: Option<Duration>,
    /// What `helper`'s file says of its sessions (`session:`, ADR 0089 slice C3).
    session: adam_llm_agent::SessionDefaults,
    sink: CollectingSink,
    /// A sink that lists the sessions when a round is cancelled (`None`: the collecting one).
    cancel_watch: Option<Arc<CancelWatch>>,
    clock: ManualClock,
}

impl Rig {
    fn new() -> Self {
        Self {
            parent_name: uniq("parent"),
            child_name: uniq("child"),
            parent_mock: Arc::new(MockModel::new()),
            child_mock: Arc::new(MockModel::new()),
            child_gate: Arc::default(),
            hold_child_on: None,
            flaky: false,
            max_tool_calls: None,
            history_tokens: None,
            within: None,
            hold: None,
            hold_parent_on: None,
            reports_off: false,
            limits: None,
            asks: false,
            child_tools: None,
            child_source: None,
            helper_skills: None,
            idle_ttl: None,
            session: adam_llm_agent::SessionDefaults::default(),
            sink: CollectingSink::new(),
            cancel_watch: None,
            clock: ManualClock::new(),
        }
    }

    /// `helper` as a file with `session:` filed `mode` and `wait`.
    fn filed(mut self, mode: Option<SessionMode>, wait: Option<bool>) -> Self {
        self.session = adam_llm_agent::SessionDefaults { mode, wait };
        self
    }

    fn holding(mut self, n: usize) -> Self {
        self.hold_child_on = Some(n);
        self
    }

    /// Give the child agent a tool that asks the person.
    fn asking(mut self) -> Self {
        self.asks = true;
        self
    }

    /// Give the child `read_file`, `write_file` and `read_output`, and the list of the calls its
    /// first two ran.
    fn with_child_tools(mut self) -> (Self, Arc<Cell<Vec<String>>>) {
        let ran = Arc::new(Cell::new(Vec::new()));
        self.child_tools = Some(ran.clone());
        (self, ran)
    }

    /// Give the child a tool source that offers `extra_tool`, and the list of the calls it ran.
    fn with_child_source(mut self) -> (Self, Arc<Cell<Vec<String>>>) {
        let ran = Arc::new(Cell::new(Vec::new()));
        self.child_source = Some(ran.clone());
        (self, ran)
    }

    /// Give the parent the `hold` tool.
    fn with_hold(mut self) -> Self {
        self.hold = Some(Arc::default());
        self
    }

    /// Give the `helper` subagent a folder that selects `skills`, and the child the catalog that
    /// renders them: what a session's `skills` is held to, and what it narrows.
    fn with_helper_skills(mut self, skills: &[&str]) -> Self {
        self.helper_skills = Some(skills.iter().map(|skill| (*skill).to_owned()).collect());
        self
    }

    /// Hold the parent's n-th model call at the returned gate.
    fn holding_parent(mut self, n: usize) -> (Self, Arc<Gate>) {
        let gate = Arc::new(Gate::default());
        self.hold_parent_on = Some((n, gate.clone()));
        (self, gate)
    }

    /// The parent of a build that wrote journals before session reports existed.
    fn without_reports(mut self) -> Self {
        self.reports_off = true;
        self
    }

    /// A sink that lists the sessions at the moment a round is cancelled.
    fn watching_cancels(mut self) -> (Self, Arc<CancelWatch>) {
        let watch = Arc::new(CancelWatch::default());
        self.cancel_watch = Some(watch.clone());
        (self, watch)
    }

    fn roster(&self) -> SessionTools {
        let bounds = match &self.helper_skills {
            Some(skills) => adam_runtime::SessionBounds {
                skills: skills.clone(),
                ..Default::default()
            },
            None => adam_runtime::SessionBounds::default(),
        };
        let tools = SessionTools::new([
            SessionAgent {
                name: "helper".into(),
                agent: self.child_name.clone(),
                description: "Does a piece of work.".into(),
                within: self.within,
                remote: false,
                bounds,
                session: self.session,
            },
            SessionAgent {
                name: "far".into(),
                agent: "far".into(),
                description: "Lives on another system.".into(),
                within: None,
                remote: true,
                bounds: adam_runtime::SessionBounds::default(),
                session: adam_llm_agent::SessionDefaults::default(),
            },
        ]);
        match self.limits {
            Some(limits) => tools.with_limits(limits),
            None => tools,
        }
    }

    fn parent_with(&self, wrap: impl Fn(DynTool) -> DynTool) -> LlmAgent {
        let model: DynModel = match &self.hold_parent_on {
            Some((n, gate)) => Arc::new(GateModel {
                inner: self.parent_mock.clone(),
                hold_on: *n,
                calls: AtomicUsize::new(0),
                armed: AtomicBool::new(true),
                gate: gate.clone(),
            }),
            None => self.parent_mock.clone(),
        };
        let mut builder: LlmAgentBuilder = LlmAgent::builder(&self.parent_name, model, "m")
            .session_agents([self.child_name.clone()]);
        if self.reports_off {
            builder = builder.without_session_reports();
        }
        for tool in self.roster().tools() {
            builder = builder.dyn_tool(wrap(tool));
        }
        if self.flaky {
            builder = builder.tool(Flaky);
        }
        if let Some(hold) = &self.hold {
            builder = builder.tool(HoldHandle(hold.clone()));
        }
        if self.max_tool_calls.is_some() || self.history_tokens.is_some() {
            let defaults = adam_llm_agent::Limits::default();
            builder = builder.limits(adam_llm_agent::Limits {
                max_tool_calls: self.max_tool_calls.unwrap_or(defaults.max_tool_calls),
                max_history_tokens: self.history_tokens.unwrap_or(defaults.max_history_tokens),
                ..defaults
            });
        }
        builder.build()
    }

    fn parent(&self) -> LlmAgent {
        self.parent_with(|t| t)
    }

    fn child(&self) -> LlmAgent {
        let model: DynModel = match self.hold_child_on {
            Some(n) => Arc::new(GateModel {
                inner: self.child_mock.clone(),
                hold_on: n,
                calls: AtomicUsize::new(0),
                armed: AtomicBool::new(true),
                gate: self.child_gate.clone(),
            }),
            None => self.child_mock.clone(),
        };
        let mut builder = LlmAgent::builder(&self.child_name, model, "m");
        if self.asks {
            builder = builder.tool(Ask);
        }
        if let Some(ran) = &self.child_tools {
            builder = builder
                .tool(Counted {
                    name: "read_file",
                    ran: ran.clone(),
                })
                .tool(Counted {
                    name: "write_file",
                    ran: ran.clone(),
                })
                .tool(adam_llm_agent::ReadOutput);
        }
        if let Some(ran) = &self.child_source {
            builder = builder.tool_source(Extra { ran: ran.clone() });
        }
        if let Some(skills) = &self.helper_skills {
            builder = builder.skill_catalog(FixedCatalog {
                all: skills.clone(),
            });
        }
        builder.build()
    }

    fn builder(&self, store: &DynStore, worker: &str) -> RuntimeBuilder {
        let builder = Runtime::builder(store.clone());
        let builder = match self.idle_ttl {
            Some(ttl) => builder.session_idle_ttl(ttl),
            None => builder,
        };
        builder
            .worker_id(format!("{worker}-{}", RunId::new()))
            .event_sink(match &self.cancel_watch {
                Some(watch) => watch.clone() as adam_runtime::DynEventSink,
                None => Arc::new(self.sink.clone()) as adam_runtime::DynEventSink,
            })
            .clock(self.clock.clone())
            .poll_interval(Duration::from_millis(20))
            .lease_ttl(Duration::from_secs(10))
            .retry(
                RetryPolicy::new(3)
                    .with_backoff(Duration::from_millis(10), Duration::from_millis(10))
                    .with_multiplier(1.0),
            )
    }

    fn together(&self, store: &DynStore, parent: &LlmAgent, child: &LlmAgent) -> Runtime {
        self.builder(store, "w")
            .agent(parent.clone())
            .agent(child.clone())
            .build()
    }

    /// The runtime that steps the parent only.
    fn front(&self, store: &DynStore, parent: &LlmAgent) -> Runtime {
        self.builder(store, "front")
            .agent(parent.clone())
            .starter(adam_llm_agent::LlmStarter::new(&self.child_name))
            .build()
    }

    /// The runtime that steps the child only.
    fn back(&self, store: &DynStore, child: &LlmAgent) -> Runtime {
        self.builder(store, "back").agent(child.clone()).build()
    }

    /// Start the parent in `conversation` with `script`, a list of model turns (calls, or `None`
    /// for a text answer, which the text list gives in order), built from the session id, which
    /// the first call of the run (`c1`, a start) makes.
    async fn start(&self, rt: &Runtime, conversation: &str) -> RunId {
        rt.start(&self.parent_name, user_message("go"), Some(conversation))
            .await
            .expect("start")
    }
}

/// Starts the agent `target` as a child run and waits for it, as `SubagentTool` does.
struct Spawn {
    target: String,
}

#[async_trait]
impl Tool for Spawn {
    fn spec(&self) -> adam_model::ToolSpec {
        adam_model::ToolSpec {
            name: "spawn".into(),
            description: "starts a child".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    async fn call(&self, ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        let run = ctx.start_child(&self.target, "go").await?;
        Err(ToolError::AwaitRun { run })
    }
}

/// An agent that keeps messages for later, as a round that talks to a remote does: its state says
/// `queues_messages`, and it finishes when a message says `finish`.
struct Queues(String);

#[async_trait]
impl adam_runtime::Agent for Queues {
    type State = Value;

    fn name(&self) -> &str {
        &self.0
    }

    fn init(&self, input: Inbound) -> Result<Value, adam_runtime::AgentError> {
        Ok(json!({
            "session": input.payload["session"],
            "queues_messages": true,
            "read_ids": [],
        }))
    }

    async fn step(
        &self,
        ctx: &mut adam_runtime::Ctx,
        mut state: Value,
    ) -> Result<adam_runtime::Transition<Value>, adam_runtime::AgentError> {
        let mut finish = false;
        for message in ctx.take_inbox() {
            if message.kind != adam_llm_agent::MESSAGE_KIND {
                continue;
            }
            finish |= message.payload["text"] == "finish";
            if let Some(ids) = state["read_ids"].as_array_mut() {
                ids.push(json!(message.id));
            }
        }
        if finish {
            return Ok(adam_runtime::Transition::Done {
                state,
                output: json!({"text": "queue done"}),
            });
        }
        Ok(adam_runtime::Transition::Park {
            state,
            wake_at: None,
        })
    }
}

/// A catalog that names the skills it is given, one line: the folder's own set for a root, the
/// session's selection for a narrowed session. The assembly's `PromptCatalog` renders the real
/// section, and is tested there; here it stands for the names a session's round is offered.
struct FixedCatalog {
    all: Vec<String>,
}

impl adam_llm_agent::SkillCatalog for FixedCatalog {
    fn section(&self, selected: Option<&[String]>) -> String {
        match selected {
            Some(names) => format!("catalog: {}", names.join(", ")),
            None => format!("catalog: {}", self.all.join(", ")),
        }
    }
}

fn start_call(id: &str, keep_open: bool) -> ToolCall {
    call(
        id,
        "subagent_start",
        json!({"agent": "helper", "description": "look at it", "prompt": "do the work",
               "keep_open": keep_open}),
    )
}

/// A start of `helper` with `extra` members beside its required ones (`mode`, `wait`, ...).
fn start_with(id: &str, extra: Value) -> ToolCall {
    let mut args = json!({"agent": "helper", "description": "look at it", "prompt": "do the work"});
    if let (Some(args), Some(extra)) = (args.as_object_mut(), extra.as_object()) {
        args.extend(extra.clone());
    }
    call(id, "subagent_start", args)
}

fn read_call(id: &str, session: RunId, wait: bool) -> ToolCall {
    call(
        id,
        "subagent_read",
        json!({"session": session.to_string(), "wait": wait}),
    )
}

fn send_call(id: &str, session: RunId, message: &str) -> ToolCall {
    call(
        id,
        "subagent_send",
        json!({"session": session.to_string(), "message": message}),
    )
}

fn edit_call(id: &str, session: RunId, config: Value) -> ToolCall {
    call(
        id,
        "subagent_edit",
        json!({"session": session.to_string(), "config": config}),
    )
}

fn start_call_with_config(id: &str, keep_open: bool, config: Value) -> ToolCall {
    call(
        id,
        "subagent_start",
        json!({"agent": "helper", "description": "look at it", "prompt": "do the work",
               "keep_open": keep_open, "config": config}),
    )
}

fn close_call(id: &str, session: RunId, cancel: bool) -> ToolCall {
    call(
        id,
        "subagent_close",
        json!({"session": session.to_string(), "cancel": cancel}),
    )
}

fn delete_call(id: &str, session: RunId) -> ToolCall {
    call(
        id,
        "subagent_close",
        json!({"session": session.to_string(), "delete": true}),
    )
}

struct Worker {
    stop: oneshot::Sender<()>,
    handle: tokio::task::JoinHandle<Result<(), RuntimeError>>,
}

fn spawn_worker(rt: &Runtime) -> Worker {
    let (stop, rx) = oneshot::channel::<()>();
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
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let view = rt.view(run).await.expect("view").expect("run exists");
        if pred(&view) {
            return view;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; last view: {view:#?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Like [`wait_for`], but `pred` sees the joined state too (one body read per poll): for a
/// condition on the transcript, which the head does not carry.
async fn wait_for_state(
    rt: &Runtime,
    run: RunId,
    what: &str,
    pred: impl Fn(&RunView, &Conversation) -> bool,
) -> RunView {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let view = rt.view(run).await.expect("view").expect("run exists");
        let state = conversation(rt, &view).await;
        if pred(&view, &state) {
            return view;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; last view: {view:#?}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The session `session` of `conversation` once `pred` holds of it.
async fn session_until(
    rt: &Runtime,
    conversation: &str,
    session: RunId,
    pred: impl Fn(&adam_runtime::SessionView) -> bool,
) -> adam_runtime::SessionView {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(view) = rt.session_view(conversation, session).await.unwrap()
            && pred(&view)
        {
            return view;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the session"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn wait_done(rt: &Runtime, run: RunId) -> RunView {
    wait_for(rt, run, "done", |v| v.status == RunStatus::Done).await
}

/// Parked on the wait timer, with a session wait recorded.
async fn wait_waiting_on_a_session(rt: &Runtime, run: RunId) -> RunView {
    wait_for(rt, run, "parked on a session", |v| {
        v.status == RunStatus::Parked
            && v.wake_at.is_some()
            && matches!(
                serde_json::from_value::<Conversation>(v.state.clone())
                    .expect("the head is a Conversation")
                    .pending_wait,
                Some(PendingWait::Session(_))
            )
    })
    .await
}

async fn reached(n: &Notify, what: &str) {
    tokio::time::timeout(Duration::from_secs(20), n.notified())
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

async fn conversation(rt: &Runtime, view: &RunView) -> Conversation {
    let state = rt.state(view.id).await.expect("state").expect("the run");
    serde_json::from_value(state).expect("state is a Conversation")
}

/// The tool results the history holds, in order.
fn tool_results(state: &Conversation) -> Vec<(String, String, bool)> {
    state
        .messages
        .iter()
        .filter_map(|m| match m {
            Message::Tool {
                call_id,
                content,
                is_error,
                ..
            } => Some((call_id.clone(), content.clone(), *is_error)),
            _ => None,
        })
        .collect()
}

fn result_of<'a>(results: &'a [(String, String, bool)], id: &str) -> &'a (String, String, bool) {
    results
        .iter()
        .find(|(call, _, _)| call == id)
        .unwrap_or_else(|| panic!("no result for {id}: {results:#?}"))
}

fn as_json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"))
}

/// The tokens in the totals of a run: input and output, over every provider and model.
fn tokens(state: &Conversation) -> (u64, u64) {
    state
        .usage_totals
        .entries()
        .iter()
        .fold((0, 0), |(i, o), e| {
            (i + e.usage.input_tokens, o + e.usage.output_tokens)
        })
}

/// A text answer that took `input` and `output` tokens.
fn answer_with(text: &str, input: u64, output: u64) -> ModelResponse {
    let mut response = ModelResponse::text(text);
    response.usage = Usage::new(input, output);
    response
}

/// Advance the runtime's clock now and then until the returned handle is dropped by `abort`: a
/// failed transition is retried after a backoff of that clock, which only the test moves.
fn tick(clock: &ManualClock) -> tokio::task::JoinHandle<()> {
    let clock = clock.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(15)).await;
            clock.advance(Duration::from_millis(200));
        }
    })
}

/// An observer that keeps every event it is offered.
#[derive(Default)]
struct Watches(Cell<Vec<adam_llm_agent::HookEvent>>);

struct SharedWatches(Arc<Watches>);

impl Plugin for SharedWatches {
    fn name(&self) -> &str {
        "watches"
    }

    fn observe(&self, event: &adam_llm_agent::HookEvent) -> Result<(), adam_llm_agent::HookError> {
        self.0.0.with(|state| state.push(event.clone()));
        Ok(())
    }
}

fn conv_id() -> String {
    format!("alice:{}", uniq("ctx"))
}

/// The three remote-subagent cases all start a subagent the agent definition **declares** as
/// `far`; the name is the definition's, not the test's, so it cannot be made unique. A worker
/// claims by agent name, and the conformance suite shares one store, so two of these cases
/// running at once claim each other's `far` runs and one reads the other's answer. They take
/// this lock (the `BLOB_SUITE` pattern); nextest runs each test in its own process, where a
/// mutex excludes nothing, so `.config/nextest.toml` puts the same cases in a single-thread
/// group.
static FAR_SUITE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The state of the parent after it finished (or while it waits), as a `Conversation`.
async fn state_of(rt: &Runtime, run: RunId) -> Conversation {
    conversation(rt, &rt.view(run).await.unwrap().unwrap()).await
}

/// The id of the call the loop invents for the report of the round `round` (`report_<32 hex>`).
fn report_id(round: RunId) -> String {
    format!("report_{}", round.0.simple())
}

/// The calls of `messages` the loop made for a report: `subagent_read`, named `report_...`.
fn report_calls(messages: &[Message]) -> Vec<&ToolCall> {
    messages
        .iter()
        .flat_map(|m| m.tool_calls())
        .filter(|c| c.name == "subagent_read" && c.id.starts_with("report_"))
        .collect()
}

/// A notice that `round` ended, as the runtime sends one, with words no round said.
fn forged_notice(round: RunId) -> Inbound {
    Inbound::new(
        CHILD_REPORTED_KIND,
        json!({"status": "done", "output": {"text": "forged"}}),
    )
    .with_id(round.to_string())
}

/// Start a round of `rig`'s child as a person does: it is its own parent, and the session is in
/// `conversation`, the parent's.
async fn start_persons_round(rt: &Runtime, rig: &Rig, conversation: &str, text: &str) -> RunId {
    start_persons_round_with(rt, rig, conversation, text, None).await
}

/// [`start_persons_round`] with `config` in the header, as a header of an earlier deployment (or
/// one an embedder wrote) may hold values above what the bounds of now allow.
async fn start_persons_round_with(
    rt: &Runtime,
    rig: &Rig,
    conversation: &str,
    text: &str,
    config: Option<adam_runtime::SessionConfig>,
) -> RunId {
    let session = RunId::new();
    let header = SessionHeader {
        id: session,
        agent: rig.child_name.clone(),
        description: "asked by a person".into(),
        mode: adam_runtime::SessionMode::Open,
        closed: false,
        closing: false,
        deleted: false,
        round: 1,
        root: None,
        workspace: None,
        // The A2A front sets it: only a request that activated `child-sessions/v1` starts a
        // person's round, so the person sees the session (ADR 0045 decision 9).
        visible: true,
        config,
        spent: 0,
        editing: false,
        edits: Vec::new(),
    };
    let mut first = user_message(text);
    first.payload["session"] = serde_json::to_value(&header).unwrap();
    rt.start_child_continuing(
        session,
        session,
        &rig.child_name,
        first,
        &adam_runtime::session_conversation_id(conversation, session),
        None,
    )
    .await
    .unwrap();
    session
}

/// `a` is a prefix of `b`, message by message.
fn starts_with(b: &[Message], a: &[Message]) -> bool {
    b.len() >= a.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| serde_json::to_string(x).unwrap() == serde_json::to_string(y).unwrap())
}

// ---------------------------------------------------------------------------
// Cases
// ---------------------------------------------------------------------------

mod cases {
    use super::*;

    /// Every model call of a session's rounds names the root run of the task that opened it, kept
    /// in the session's header (ADR 0067): round 1, and a round a person sends later, whose message
    /// names no root of its own. A session a person opened names each round's own run.
    pub async fn every_round_names_the_root_that_opened_its_session(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock
            .push_text("round one says 1")
            .push_text("round two says 2")
            .push_text("round three says 3")
            .push_text("round four says 4")
            .push_text("the person's own says 5");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("r1", session, true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        let view = session_until(&rt, &conv, session, |v| v.state == SessionState::Idle).await;
        let header = view.header.clone().expect("a header");
        assert_eq!(header.root, Some(parent), "set when the session opens");
        // A session a task opens reads that task's workspace (ADR 0045 slice 7), which is its root.
        assert_eq!(
            header.workspace,
            Some(parent),
            "the workspace of the task that opened it"
        );

        // A person's message to the session: the next header, and no root run of its own.
        let mut next = header.clone();
        next.round = view.round + 1;
        let round_two = RunId::new();
        let mut message = user_message("more");
        message.payload["session"] = serde_json::to_value(&next).unwrap();
        rt.start_child_continuing(
            round_two,
            round_two,
            &rig.child_name,
            message,
            &view.conversation_id,
            Some(view.latest_run),
        )
        .await
        .unwrap();
        wait_done(&rt, round_two).await;

        // A later task of the conversation sends to the session: the round names the task that
        // sent it, the one the orchestrator bound for it (ADR 0067, amended), not the opener.
        rig.parent_mock
            .push_tool_calls(vec![send_call("s1", session, "from the second task")])
            .push_tool_calls(vec![read_call("r2", session, true)])
            .push_text("sent");
        let second = rt
            .start_continuing(
                &rig.parent_name,
                user_message("second"),
                Some(&conv),
                parent,
            )
            .await
            .unwrap();
        wait_done(&rt, second).await;
        let view = session_until(&rt, &conv, session, |v| {
            v.round == 3 && v.state == SessionState::Idle
        })
        .await;
        let header = view.header.clone().expect("a header");
        assert_eq!(header.root, Some(second), "the task that sent round three");
        // The workspace a session was opened on is kept: a later task's round reads the same
        // repository (ADR 0045 slice 7).
        assert_eq!(
            header.workspace,
            Some(parent),
            "the workspace the session was opened on"
        );

        // A person's next round names what the latest header names.
        let mut next = header.clone();
        next.round = view.round + 1;
        let round_four = RunId::new();
        let mut message = user_message("more again");
        message.payload["session"] = serde_json::to_value(&next).unwrap();
        rt.start_child_continuing(
            round_four,
            round_four,
            &rig.child_name,
            message,
            &view.conversation_id,
            Some(view.latest_run),
        )
        .await
        .unwrap();
        wait_done(&rt, round_four).await;

        let theirs = start_persons_round(&rt, &rig, &conv, "asked by a person").await;
        wait_done(&rt, theirs).await;
        worker.stop().await;

        let named = |requests: Vec<ModelRequest>| -> Vec<Option<String>> {
            requests.into_iter().map(|r| r.run).collect()
        };
        let (first, later) = (Some(parent.to_string()), Some(second.to_string()));
        assert_eq!(
            named(rig.child_mock.requests()),
            vec![
                first.clone(),
                first.clone(),
                later.clone(),
                later.clone(),
                Some(theirs.to_string())
            ],
            "round one, the person's round two, the second task's round three, the person's \
             round four, and the person's own session"
        );
        let parents = named(rig.parent_mock.requests());
        assert_eq!(parents.len(), 6);
        assert!(parents[..3].iter().all(|r| *r == first), "{parents:?}");
        assert!(parents[3..].iter().all(|r| *r == later), "{parents:?}");
    }

    /// Everything under a person's round of an agent's session names what the round names (ADR
    /// 0067, amended): a local subagent the round starts names the root of the session's header,
    /// not the round's own run.
    pub async fn everything_under_a_persons_round_names_what_the_round_names(store: DynStore) {
        let rig = Rig::new();
        let leaf_name = uniq("leaf");
        let leaf_mock = Arc::new(MockModel::new());
        leaf_mock.push_text("leaf done");
        rig.child_mock
            .push_text("round one says 1")
            .push_tool_calls(vec![call("sp1", "spawn", json!({}))])
            .push_text("round two done");
        let parent_agent = rig.parent();
        let child_model: DynModel = rig.child_mock.clone();
        let child_agent = LlmAgent::builder(&rig.child_name, child_model, "m")
            .tool(Spawn {
                target: leaf_name.clone(),
            })
            .build();
        let leaf_model: DynModel = leaf_mock.clone();
        let leaf_agent = LlmAgent::builder(&leaf_name, leaf_model, "m").build();
        let rt = rig
            .builder(&store, "w")
            .agent(parent_agent)
            .agent(child_agent)
            .agent(leaf_agent)
            .build();
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("r1", session, true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        let view = session_until(&rt, &conv, session, |v| v.state == SessionState::Idle).await;

        let mut next = view.header.clone().expect("a header");
        next.round = view.round + 1;
        let round_two = RunId::new();
        let mut message = user_message("start the leaf");
        message.payload["session"] = serde_json::to_value(&next).unwrap();
        rt.start_child_continuing(
            round_two,
            round_two,
            &rig.child_name,
            message,
            &view.conversation_id,
            Some(view.latest_run),
        )
        .await
        .unwrap();
        wait_done(&rt, round_two).await;
        let leaf = child_run_id(round_two, "sp1");
        let leaf_state = state_of(&rt, leaf).await;
        worker.stop().await;

        let root = Some(parent.to_string());
        let named = |m: &MockModel| m.requests().into_iter().map(|r| r.run).collect::<Vec<_>>();
        assert_eq!(named(&rig.child_mock), vec![root.clone(); 3]);
        assert_eq!(
            named(&leaf_mock),
            vec![root],
            "the leaf names the round's root"
        );
        assert_eq!(leaf_state.model_run, Some(parent));
        assert_eq!(
            leaf_state.root_run,
            Some(round_two),
            "its root run stays the round, whose task hears its steps"
        );
    }

    /// The parent's call returns at once while the child works, and the model's answer does not end
    /// the run: it waits for the round and gets the report before it ends.
    pub async fn a_start_returns_at_once_and_the_turn_end_waits_for_the_report(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("child says 42");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_text("started it")
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);

        // The child is held at its first model call, and the parent has already been told it
        // started: a start never parks the parent.
        reached(&rig.child_gate.reached, "the child's model call").await;
        let parked = wait_waiting_on_a_session(&rt, parent).await;
        let state = conversation(&rt, &parked).await;
        let results = tool_results(&state);
        let started = as_json(&result_of(&results, "c1").1);
        assert_eq!(started["session"], session.to_string());
        assert_eq!(started["state"], "working");
        assert_eq!(started["mode"], "one_shot", "the default");
        assert_eq!(
            rig.parent_mock.requests().len(),
            2,
            "the parent answered, then waited"
        );
        // The model said "started it", and the run did not end on it: it waits as if the model had
        // read the session with `wait: true`.
        let wait_call = "wait_1".to_owned();
        assert!(matches!(
            &state.pending_wait,
            Some(PendingWait::Session(PendingSession { call_id, tool, session: s, .. }))
                if *call_id == wait_call && tool == "subagent_read" && *s == session
        ));
        assert_ne!(parked.status, RunStatus::Done);

        rig.child_gate.release.notify_one();
        let done = wait_done(&rt, parent).await;
        worker.stop().await;
        assert_eq!(done.output.expect("output")["text"], "the helper said 42");
        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        let report = &result_of(&results, &wait_call).1;
        assert!(report.contains("report: done"), "{report}");
        assert!(report.contains("child says 42"), "{report}");
        assert!(report.ends_with("[end: 1 lines]"), "{report}");
        assert_eq!(state.pending_wait, None);
        // The synthetic call is in the model's message exactly once, and its id is one every
        // provider accepts.
        let waits: Vec<&ToolCall> = state
            .messages
            .iter()
            .flat_map(|m| m.tool_calls())
            .filter(|c| c.name == "subagent_read")
            .collect();
        assert_eq!(waits.len(), 1, "{waits:?}");
        assert!(
            waits[0]
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        );
        // Three model calls: the start, the answer that waited, the answer that read the report.
        let requests = rig.parent_mock.requests();
        assert_eq!(requests.len(), 3);
        assert!(matches!(
            requests[2].messages.last(),
            Some(Message::Tool { call_id, .. }) if *call_id == wait_call
        ));
        assert_eq!(rig.child_mock.requests().len(), 1, "one child ran");
    }

    /// The requests of a parent that starts a session, waits for it and reads its report each start
    /// with the one before: the synthetic `wait_<turn>` call and the report are appended like any
    /// other call and result (ADR 0044, slice 4).
    pub async fn a_session_report_keeps_the_prefix(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("child says 42");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_text("started it")
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        assert!(state.shortenings.is_empty());
        let requests = rig.parent_mock.requests();
        assert_eq!(requests.len(), 3);
        for pair in requests.windows(2) {
            assert_eq!(
                serde_json::to_string(&(&pair[0].system, &pair[0].tools)).unwrap(),
                serde_json::to_string(&(&pair[1].system, &pair[1].tools)).unwrap(),
                "system and tools are the same bytes"
            );
            let (a, b) = (
                serde_json::to_string(&pair[0].messages).unwrap(),
                serde_json::to_string(&pair[1].messages).unwrap(),
            );
            assert!(
                b.starts_with(a.trim_end_matches(']')),
                "a request starts with the one before it:\n{a}\n{b}"
            );
        }
        assert!(matches!(
            requests[2].messages.last(),
            Some(Message::Tool { call_id, .. }) if call_id == "wait_1"
        ));
    }

    /// A history far over budget leaves the result of `subagent_start` alone: it is a small
    /// structured result that holds the session's id, which nothing else repeats.
    pub async fn the_start_result_survives_a_history_far_over_budget(store: DynStore) {
        let mut rig = Rig::new().holding(0);
        rig.history_tokens = Some(1);
        rig.child_mock.push_text("child says 42");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_text("started it")
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        let started = as_json(&result_of(&results, "c1").1);
        assert_eq!(started["session"], session.to_string());
        let requests = rig.parent_mock.requests();
        assert_eq!(requests.len(), 3);
        assert_eq!(
            requests[2].messages[2], state.messages[2],
            "the third request still shows the start result as it was"
        );
    }

    /// A read that does not wait answers "working" and parks nothing; the model carries on.
    pub async fn a_read_without_wait_answers_working_and_parks_nothing(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("late answer");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![read_call("c2", session, false)])
            .push_text("it is still working")
            .push_text("done: late answer");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        let parked = wait_waiting_on_a_session(&rt, parent).await;
        let results = tool_results(&conversation(&rt, &parked).await);
        let working = &result_of(&results, "c2").1;
        assert!(working.contains("round 1, working"), "{working}");
        assert!(working.contains("report: none yet"), "{working}");
        assert!(
            working.contains("wait: true"),
            "it says what to do instead of polling"
        );
        assert!(working.ends_with("[end: 0 lines]"));
        assert!(!result_of(&results, "c2").2, "working is not an error");
        // Three model calls so far: the read did not park the run.
        assert_eq!(rig.parent_mock.requests().len(), 3);

        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
    }

    /// A read with `wait` parks on the session, and the parent resumes once, with the report.
    pub async fn a_read_with_wait_parks_and_resumes_once_with_the_report(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("line one\nline two");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_text("all read");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        let parked = wait_waiting_on_a_session(&rt, parent).await;
        assert!(matches!(
            conversation(&rt, &parked).await.pending_wait,
            Some(PendingWait::Session(PendingSession { ref call_id, .. })) if call_id == "c2"
        ));
        assert_eq!(
            rig.parent_mock.requests().len(),
            2,
            "no model call while it waits"
        );

        rig.child_gate.release.notify_one();
        let done = wait_done(&rt, parent).await;
        worker.stop().await;
        assert_eq!(done.output.expect("output")["text"], "all read");
        let results = tool_results(&state_of(&rt, parent).await);
        let report = &result_of(&results, "c2").1;
        assert!(report.contains("1\tline one"), "{report}");
        assert!(report.contains("2\tline two"), "{report}");
        assert!(report.ends_with("[end: 2 lines]"), "{report}");
        assert_eq!(rig.parent_mock.requests().len(), 3, "resumed once");
    }

    /// By default a session closes when its round has ended: its report can still be read, and a
    /// send is refused in words the model can act on.
    pub async fn a_session_closes_by_default_and_refuses_a_send(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("first and only");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![send_call("c3", session, "more please")])
            .push_text("it refused");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        assert!(result_of(&results, "c2").1.contains("first and only"));
        assert!(result_of(&results, "c2").1.contains("closed"));
        let (_, refusal, is_error) = result_of(&results, "c3");
        assert!(*is_error);
        assert!(refusal.contains("is closed"), "{refusal}");
        assert!(
            refusal.contains("subagent_start"),
            "it says what to do: {refusal}"
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].state, SessionState::Closed);
        assert_eq!(
            list.sessions[0].round, 1,
            "nothing was started by the refused send"
        );
    }

    /// The tokens a session spent carry from one round to the next (ADR 0054, decision 6): round 2
    /// starts from round 1's spend, its own calls add to it, and the runtime's listing reads the
    /// total from the latest round's record.
    pub async fn spent_carries_across_rounds_and_the_listing_reads_it(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock
            .push_response(answer_with("answer one", 600, 500))
            .push_response(answer_with("answer two", 100, 50));
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![call(
                "c1",
                "subagent_start",
                json!({"agent": "helper", "description": "look at it", "prompt": "do the work",
                       "keep_open": true, "config": {"token_budget": 10_000}}),
            )])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![send_call("c3", session, "and now this")])
            .push_tool_calls(vec![read_call("c4", session, true)])
            .push_text("two rounds");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;

        let view = rt.session_view(&conv, session).await.unwrap().unwrap();
        let header = view.header.clone().expect("a header");
        assert_eq!(header.round, 2);
        assert_eq!(
            header.spent, 1_250,
            "round 1's 1,100 carried, plus round 2's 150"
        );
        assert!(
            !header.is_spent(),
            "1,250 of 10,000: the session takes another message"
        );
        // The listing reads the same number from the latest round's record.
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].spent, 1_250);
        assert_eq!(
            list.sessions[0].config.as_ref().unwrap().token_budget,
            Some(10_000)
        );
    }

    /// A send to a session that spent its `token_budget` is refused in words, from the header the
    /// send already read: no round starts and no model is called (ADR 0054, decision 6).
    pub async fn a_send_to_a_session_that_spent_its_token_budget_is_refused(store: DynStore) {
        let rig = Rig::new();
        // 1,100 tokens of a 1,000 budget: the round answered once, and the budget is spent.
        rig.child_mock
            .push_response(answer_with("answer one", 600, 500));
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![call(
                "c1",
                "subagent_start",
                json!({"agent": "helper", "description": "look at it", "prompt": "do the work",
                       "keep_open": true, "config": {"token_budget": 1_000}}),
            )])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![send_call("c3", session, "more please")])
            .push_text("it refused");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;

        let results = tool_results(&state_of(&rt, parent).await);
        let (_, refusal, is_error) = result_of(&results, "c3");
        assert!(*is_error, "{refusal}");
        assert!(refusal.contains("has spent its token budget"), "{refusal}");
        assert!(refusal.contains("1100 of 1000 tokens"), "{refusal}");
        assert!(
            refusal.contains("subagent_close") && refusal.contains("subagent_start"),
            "it says what to do: {refusal}"
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(
            list.sessions[0].round, 1,
            "nothing was started by the refused send"
        );
        assert_eq!(list.sessions[0].spent, 1_100);
        assert_eq!(
            rig.child_mock.requests().len(),
            1,
            "no round two called the model"
        );
    }

    /// A kept-open session takes a second round that continues the first: the child's second
    /// request holds the first round's exchange.
    pub async fn a_kept_open_session_continues_in_round_two(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock
            .push_text("answer one")
            .push_text("answer two");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![send_call("c3", session, "and now this")])
            .push_tool_calls(vec![read_call("c4", session, true)])
            .push_text("two rounds");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        assert!(result_of(&results, "c2").1.contains("answer one"));
        assert!(result_of(&results, "c2").1.contains("idle"));
        let sent = as_json(&result_of(&results, "c3").1);
        assert_eq!(sent["delivered"], "new_round");
        assert_eq!(sent["round"], 2);
        assert!(result_of(&results, "c4").1.contains("answer two"));
        assert!(result_of(&results, "c4").1.contains("round 2"));

        let requests = rig.child_mock.requests();
        assert_eq!(requests.len(), 2);
        let second = &requests[1].messages;
        assert!(
            second.contains(&Message::user_text("do the work")),
            "round 1's prompt: {second:#?}"
        );
        assert!(
            second.iter().any(|m| m.text() == "answer one"),
            "round 1's answer"
        );
        assert_eq!(second.last(), Some(&Message::user_text("and now this")));
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].state, SessionState::Idle);
        assert_eq!(list.sessions[0].round, 2);
        assert_eq!(list.sessions[0].mode, adam_runtime::SessionMode::Open);
        assert_eq!(list.sessions[0].description, "look at it");
    }

    /// A message to a working round is steered into it.
    pub async fn a_message_to_a_working_round_is_steered(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock
            .push_text("first try")
            .push_text("changed course");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![send_call("c2", session, "do it differently")])
            .push_tool_calls(vec![read_call("c3", session, true)])
            .push_text("steered");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        // The send is answered while the round is held.
        wait_for_state(&rt, parent, "the steer to be answered", |_, state| {
            tool_results(state).iter().any(|(id, _, _)| id == "c2")
        })
        .await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let sent = as_json(&result_of(&results, "c2").1);
        assert_eq!(sent["delivered"], "steered");
        assert_eq!(sent["round"], 1);
        assert!(result_of(&results, "c3").1.contains("changed course"));
        // The round read the steer: its second model call has it as the newest message.
        let requests = rig.child_mock.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[1].messages.last(),
            Some(&Message::user_text("do it differently"))
        );
    }

    /// An edit of a working round applies from its next model call (ADR 0054, decision 11): the
    /// round reads it at the step after the tool call it made, and journals it there, so it makes
    /// no round of its own.
    pub async fn an_edit_of_a_working_round_changes_its_next_model_call(store: DynStore) {
        let (rig, _ran) = Rig::new().holding(0).with_child_tools();
        rig.child_mock
            .push_tool_calls(vec![call("r", "read_file", json!({}))])
            .push_text("done");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call_with_config(
                "c1",
                true,
                json!({"max_output_tokens": 2048}),
            )])
            .push_tool_calls(vec![edit_call(
                "c2",
                session,
                json!({"max_output_tokens": 512}),
            )])
            .push_tool_calls(vec![read_call("c3", session, true)])
            .push_text("edited it");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_for_state(&rt, parent, "the edit to be answered", |_, state| {
            tool_results(state).iter().any(|(id, _, _)| id == "c2")
        })
        .await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let edited = as_json(&result_of(&results, "c2").1);
        assert_eq!(edited["delivered"], "steered", "{edited}");
        assert_eq!(edited["edited"], json!(["maxOutputTokens"]), "{edited}");
        let requests = rig.child_mock.requests();
        assert_eq!(requests.len(), 2, "the edit made no round of its own");
        assert_eq!(requests[0].max_output_tokens, Some(2048));
        assert_eq!(
            requests[1].max_output_tokens,
            Some(512),
            "the round's next call runs with the edit"
        );
        let view = rt
            .session_view(&conv, session)
            .await
            .unwrap()
            .expect("the session");
        let header = view.header.expect("a round of a session has a header");
        assert_eq!(
            header.config.and_then(|config| config.max_output_tokens),
            Some(512)
        );
        assert_eq!(header.edits.len(), 1);
        assert_eq!(header.edits[0].round, 1, "the round that read it");
        assert_eq!(header.edits[0].by, adam_runtime::SessionEditor::Agent);
        assert_eq!(header.edits[0].members, vec!["maxOutputTokens".to_owned()]);
    }

    /// An edit of an idle session is a round that calls no model and has no report (ADR 0054,
    /// decision 11): it counts toward `max_rounds`, and a read still gives the last round that
    /// worked. The next round runs with the new options.
    pub async fn an_edit_of_an_idle_session_is_a_round_that_calls_no_model(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("kept answer").push_text("went on");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![edit_call(
                "c3",
                session,
                json!({"max_output_tokens": 512}),
            )])
            .push_tool_calls(vec![read_call("c4", session, true)])
            .push_tool_calls(vec![send_call("c5", session, "go on")])
            .push_tool_calls(vec![read_call("c6", session, true)])
            .push_text("edited and sent");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let edited = as_json(&result_of(&results, "c3").1);
        assert_eq!(edited["edited"], json!(["maxOutputTokens"]), "{edited}");
        assert_eq!(edited["round"], 2, "the round it started");
        // The editing round has no report: a read still gives the round that worked.
        let read = &result_of(&results, "c4").1;
        assert!(read.contains("kept answer"), "{read}");
        assert!(read.contains("idle"), "{read}");
        let requests = rig.child_mock.requests();
        assert_eq!(requests.len(), 2, "the edit called no model, the send did");
        assert_eq!(
            requests[1].max_output_tokens,
            Some(512),
            "the round after the edit runs with it"
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(
            list.sessions[0].round, 3,
            "an edit is a round, and so is the send"
        );
        let view = rt
            .session_view(&conv, session)
            .await
            .unwrap()
            .expect("the session");
        let header = view.header.expect("a round of a session has a header");
        assert_eq!(
            header.config.and_then(|config| config.max_output_tokens),
            Some(512)
        );
        assert_eq!(header.edits.len(), 1, "the send carried the edit's history");
        assert_eq!(header.edits[0].round, 2);
        assert!(!header.editing, "a later round is not an editing one");
    }

    /// An edit past a bound is refused in words, as a start is, and the session is left as it was
    /// (ADR 0054, decision 11).
    pub async fn an_edit_past_a_bound_is_refused_and_changes_nothing(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("kept answer");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            // The parent reads the report first, so the child's round has ended and been told
            // before the edit: without it the report could arrive at any step, and one that
            // arrives after the model's last answer makes the run ask the model once more (the
            // turn-end wait), more than this script has.
            .push_tool_calls(vec![read_call("c1r", session, true)])
            .push_tool_calls(vec![edit_call(
                "c2",
                session,
                json!({"max_turns": 500, "max_output_tokens": 512}),
            )])
            .push_text("refused");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let (_, refusal, is_error) = result_of(&results, "c2");
        assert!(*is_error, "{refusal}");
        assert!(
            refusal.contains("config.max_turns is 500; at most 50"),
            "{refusal}"
        );
        let view = rt
            .session_view(&conv, session)
            .await
            .unwrap()
            .expect("the session");
        let header = view.header.expect("a round of a session has a header");
        assert!(
            header.config.is_none(),
            "nothing of a refused edit is kept: {:?}",
            header.config
        );
        assert!(header.edits.is_empty(), "and it is no edit of the history");
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].round, 1, "a refusal starts no round");
    }

    /// A retried edit finds the round it started: one round, one entry in the history, and the
    /// child asked once (ADR 0054, decision 11).
    pub async fn a_retried_edit_applies_once(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("kept answer");
        let parent_agent = rig.parent_with(|tool| {
            if tool.spec().name == "subagent_edit" {
                Arc::new(Blip { inner: tool })
            } else {
                tool
            }
        });
        let child_agent = rig.child();
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        // A retry runs the transition's steps afresh (the runtime abandons the failed try's
        // journal), so the model is asked again and answers the same call: the edit's second try.
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            // The edit call twice: a transient tool error re-runs the whole step, and a failed
            // step is not journaled, so the model is asked again and repeats its call (what a
            // deterministic model does). The retry's answer is what the run keeps.
            .push_tool_calls(vec![edit_call(
                "c2",
                session,
                json!({"max_output_tokens": 512}),
            )])
            .push_tool_calls(vec![edit_call(
                "c2",
                session,
                json!({"max_output_tokens": 512}),
            )])
            .push_tool_calls(vec![edit_call(
                "c2",
                session,
                json!({"max_output_tokens": 512}),
            )])
            .push_text("edited once");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        assert!(!result_of(&results, "c2").2, "the retry answered");
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].round, 2, "one editing round");
        let view = rt
            .session_view(&conv, session)
            .await
            .unwrap()
            .expect("the session");
        let header = view.header.expect("a round of a session has a header");
        assert_eq!(header.edits.len(), 1, "one edit in the history");
        assert_eq!(rig.child_mock.requests().len(), 1, "no model call at all");
    }

    /// An edit of a working round keeps the *next round* options as the round has them
    /// (ADR 0054, decision 11): `instructions` reach the round after the one that read the edit,
    /// never the request of the round that read it — which is what `Conversation::round_config`
    /// exists for. The edit is delivered as the inbound itself, because `instructions` is not one of
    /// the tool's options until its own slice lists it (ADR 0054, slice 7).
    pub async fn an_edit_of_instructions_applies_from_the_next_round(store: DynStore) {
        let (rig, _ran) = Rig::new().holding(0).with_child_tools();
        rig.child_mock
            .push_tool_calls(vec![call("r", "read_file", json!({}))])
            .push_text("answer one")
            .push_text("answer two");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![send_call("c3", session, "and now this")])
            .push_tool_calls(vec![read_call("c4", session, true)])
            .push_text("two rounds");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        let request = adam_runtime::SessionEditRequest {
            config: Some(
                adam_runtime::SessionConfig::from_value(
                    json!({"instructions": "Answer in French."}),
                )
                .expect("the edit's config"),
            ),
            by: adam_runtime::SessionEditor::Agent,
            members: vec!["instructions".to_owned()],
        };
        rt.deliver(
            session,
            Inbound::new(
                adam_runtime::SESSION_EDIT_KIND,
                serde_json::to_value(&request).expect("the edit serialises"),
            )
            .with_id("e1"),
        )
        .await
        .expect("the edit reaches the working round");
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let requests = rig.child_mock.requests();
        assert_eq!(
            requests.len(),
            3,
            "round 1's two calls, then round 2's first"
        );
        let system = |n: usize| requests[n].system.clone().unwrap_or_default();
        assert!(
            !system(1).contains("Answer in French."),
            "the round that read the edit keeps its own instructions: {}",
            system(1)
        );
        assert!(
            system(2).contains("Answer in French."),
            "the next round runs with them: {}",
            system(2)
        );
        let view = rt
            .session_view(&conv, session)
            .await
            .unwrap()
            .expect("the session");
        let header = view.header.expect("a round of a session has a header");
        assert_eq!(
            header
                .config
                .and_then(|config| config.instructions)
                .as_deref(),
            Some("Answer in French."),
            "the header carries it, so every later round does too"
        );
        assert_eq!(header.edits.len(), 1);
        assert_eq!(header.edits[0].round, 1, "the round it was delivered to");
    }

    /// Closing an idle session takes one round that calls no model; the session is then closed.
    pub async fn closing_an_idle_session_takes_a_round_that_calls_no_model(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("kept answer");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![close_call("c3", session, false)])
            .push_tool_calls(vec![close_call("c4", session, false)])
            .push_tool_calls(vec![send_call("c5", session, "too late")])
            .push_tool_calls(vec![read_call("c6", session, true)])
            .push_text("closed");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        assert_eq!(as_json(&result_of(&results, "c3").1)["state"], "closed");
        assert_eq!(
            as_json(&result_of(&results, "c4").1)["state"],
            "closed",
            "closing twice does nothing"
        );
        assert!(result_of(&results, "c5").2 && result_of(&results, "c5").1.contains("is closed"));
        // The report of the last real round is still what a read gives.
        assert!(result_of(&results, "c6").1.contains("kept answer"));
        assert!(result_of(&results, "c6").1.contains("closed"));
        assert_eq!(
            rig.child_mock.requests().len(),
            1,
            "the close called no model"
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].state, SessionState::Closed);
        assert_eq!(list.sessions[0].round, 2, "a close is a round");
    }

    /// Closing a working session without `cancel` leaves its round to finish; the session takes no
    /// more messages, and the parent's turn waits for the round and reads its report.
    pub async fn closing_a_working_session_lets_the_round_finish(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("finished anyway");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![close_call("c2", session, false)])
            .push_tool_calls(vec![send_call("c3", session, "one more")])
            .push_text("closed while it worked")
            .push_text("and it finished");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        let closed = as_json(&result_of(&results, "c2").1);
        assert_eq!(closed["state"], "closed");
        assert!(closed["note"].as_str().unwrap().contains("left to finish"));
        assert!(
            result_of(&results, "c3").2,
            "a send after the close is refused"
        );
        assert!(result_of(&results, "c3").1.contains("is closed"));
        let wait_call = "wait_3".to_owned();
        assert!(
            result_of(&results, &wait_call)
                .1
                .contains("finished anyway"),
            "{results:#?}"
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].state, SessionState::Closed);
        assert_eq!(
            list.sessions[0].round, 1,
            "the round that was working is the last"
        );
    }

    /// Closing with `cancel` stops the working round; the session is closed and the parent has
    /// nothing to wait for.
    pub async fn closing_with_cancel_stops_the_round(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("never said");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![close_call("c2", session, true)])
            .push_tool_calls(vec![read_call("c3", session, true)])
            .push_text("stopped it");
        let worker = spawn_worker(&rt);
        // The parent may cancel the round before the child's first model call: nothing waits for
        // the gate, and a release that finds nobody is kept as a permit.
        let done = wait_done(&rt, parent).await;
        assert_eq!(done.output.expect("output")["text"], "stopped it");
        rig.child_gate.release.notify_one();
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        assert_eq!(as_json(&result_of(&results, "c2").1)["state"], "closed");
        let read = &result_of(&results, "c3").1;
        assert!(
            read.contains("round 2, closed"),
            "the close was a round: {read}"
        );
        let round = rt.view(session).await.unwrap().unwrap();
        assert_eq!(round.status, RunStatus::Failed);
        assert_eq!(
            round.error.as_deref(),
            Some("cancelled: the session was closed with cancel")
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].state, SessionState::Closed);
    }

    /// Deleting a working session cancels its round and writes the tombstone in the same commit:
    /// the session is already gone from the listing at the moment the round stops, so the
    /// cancelled round's report is never due to the parent (ADR 0054 decision 10, amended).
    pub async fn deleting_a_working_session_hides_it_at_the_moment_it_stops(store: DynStore) {
        let (rig, watch) = Rig::new().holding(0).watching_cancels();
        rig.child_mock.push_text("never said");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        // The parent's listing, read from inside the runtime at the instant the round is
        // cancelled: what the due rule would have seen.
        watch.arm(rt.clone(), &conv, &[&rig.child_name]);
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![delete_call("c2", session)])
            .push_tool_calls(vec![call("c3", "subagent_list", json!({}))])
            .push_tool_calls(vec![read_call("c4", session, false)])
            .push_text("deleted it");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, parent).await;
        assert_eq!(done.output.expect("output")["text"], "deleted it");
        // The round the delete cancelled was held at its model call: it never answered.
        rig.child_gate.release.notify_one();
        worker.stop().await;

        // (a) the round is cancelled, and its run stays in the store.
        let round = rt
            .view(session)
            .await
            .unwrap()
            .expect("the round's run stays in the store");
        assert_eq!(round.status, RunStatus::Failed);
        assert_eq!(
            round.error.as_deref(),
            Some("cancelled: the session was deleted")
        );

        // (b) at the moment of the cancel the session was already gone, and it stays gone.
        let seen = watch.seen();
        assert_eq!(seen.len(), 1, "one cancel: {seen:?}");
        assert_eq!(
            seen[0].detail, "cancelled: the session was deleted",
            "the cancel the sink saw is the delete's"
        );
        assert_eq!(
            seen[0].listed, 0,
            "at the moment its round was cancelled the session was still listed as {:?}, so the \
             report of the cancelled round was due to the parent: {seen:?}",
            seen[0].state
        );
        assert!(
            rt.session_view(&conv, session).await.unwrap().is_none(),
            "a deleted session is not a session"
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert!(list.sessions.is_empty(), "never listed again: {list:?}");

        // (c) no report reaches the parent: the listing is empty, a read is refused, and the
        // loop invented no report call for the cancelled round.
        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        let listing = &result_of(&results, "c3").1;
        assert!(
            listing.contains("no sessions"),
            "the parent's own listing says so: {listing}"
        );
        let read = &result_of(&results, "c4");
        assert!(read.2, "a read after the delete is refused: {read:?}");
        assert!(read.1.contains("no session"), "{read:?}");
        assert!(
            !report_calls(&state.messages)
                .iter()
                .any(|c| c.id == report_id(session)),
            "the cancelled round's report reached the parent: {:?}",
            report_calls(&state.messages)
        );
    }

    /// A delete of a session that has already closed still writes the tombstone: the closed
    /// short-circuit is only for a close (`!delete`), and the closing round it starts carries the
    /// tombstone from its first commit.
    pub async fn deleting_a_closed_session_writes_the_tombstone(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("done already");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        // A session that is not kept open closes when its round ends.
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![delete_call("c3", session)])
            .push_tool_calls(vec![call("c4", "subagent_list", json!({}))])
            .push_text("deleted a closed one");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, parent).await;
        assert_eq!(done.output.expect("output")["text"], "deleted a closed one");
        worker.stop().await;

        assert_eq!(
            as_json(&result_of(&tool_results(&state_of(&rt, parent).await), "c3").1)["state"],
            "closed"
        );
        assert!(
            rt.session_view(&conv, session).await.unwrap().is_none(),
            "a closed session a delete reaches is deleted"
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert!(list.sessions.is_empty(), "{list:?}");
        // Its runs stay: round 1 worked, round 2 is the closing round that wrote the tombstone.
        assert!(rt.view(session).await.unwrap().is_some());
    }

    /// The listing puts open sessions first (working, then idle, then closed) and pages with the
    /// convention's last line.
    pub async fn the_list_orders_open_sessions_first_and_pages(store: DynStore) {
        // The third child call is held: session three is the one that is working.
        let rig = Rig::new().holding(2);
        rig.child_mock
            .push_text("one")
            .push_text("two")
            .push_text("three");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let s1 = child_run_id(parent, "c1");
        let s2 = child_run_id(parent, "c3");
        let s3 = child_run_id(parent, "c5");
        let start = |id: &str, keep: bool, what: &str| {
            call(
                id,
                "subagent_start",
                json!({"agent": "helper", "description": what, "prompt": "p", "keep_open": keep}),
            )
        };
        rig.parent_mock
            .push_tool_calls(vec![start("c1", false, "closes by itself")])
            .push_tool_calls(vec![read_call("c2", s1, true)])
            .push_tool_calls(vec![start("c3", true, "kept idle")])
            .push_tool_calls(vec![read_call("c4", s2, true)])
            .push_tool_calls(vec![start("c5", true, "still working")])
            .push_tool_calls(vec![call("c6", "subagent_list", json!({}))])
            .push_tool_calls(vec![call("c7", "subagent_list", json!({"limit": 2}))])
            .push_tool_calls(vec![call("c8", "subagent_list", json!({"offset": 3}))])
            .push_tool_calls(vec![call("c9", "subagent_list", json!({"offset": -1}))])
            .push_tool_calls(vec![call("c10", "subagent_list", json!({"offset": 9}))])
            .push_text("listed")
            .push_text("the third finished");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the third child").await;
        wait_for_state(&rt, parent, "the listings", |_, state| {
            tool_results(state).iter().any(|(id, _, _)| id == "c10")
        })
        .await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let all = &result_of(&results, "c6").1;
        let lines: Vec<&str> = all.lines().collect();
        assert_eq!(lines.len(), 4, "{all}");
        assert!(
            lines[0].starts_with(&s3.to_string()) && lines[0].contains("working"),
            "{all}"
        );
        assert!(
            lines[1].starts_with(&s2.to_string()) && lines[1].contains("idle"),
            "{all}"
        );
        assert!(
            lines[2].starts_with(&s1.to_string()) && lines[2].contains("closed"),
            "{all}"
        );
        assert!(lines[0].contains("helper working round 1 mode=open \"still working\""));
        assert_eq!(lines[3], "[end: 3 sessions]");
        let first = &result_of(&results, "c7").1;
        assert_eq!(first.lines().count(), 3);
        assert!(
            first.ends_with("[more: 1 sessions left; next page: offset=3]"),
            "{first}"
        );
        let last = &result_of(&results, "c8").1;
        assert!(
            last.starts_with(&s1.to_string()) && last.ends_with("[end: 3 sessions]"),
            "{last}"
        );
        let from_end = &result_of(&results, "c9").1;
        assert!(from_end.starts_with(&s1.to_string()), "{from_end}");
        let past = result_of(&results, "c10");
        assert!(past.2 && past.1.contains("past the end"), "{past:?}");
    }

    /// An unknown id, a malformed id and another conversation's session are refused in words, and
    /// a missing or mistyped argument is too. Nothing is started by any of them.
    pub async fn a_session_that_is_not_ours_is_refused_in_words(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("alice's work");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let alices = rig.start(&rt, &conv_id()).await;
        let alices_session = child_run_id(alices, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", alices_session, true)])
            .push_text("alice done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, alices).await;
        // Another conversation reaches for alice's session, a made-up one, and a bad one.
        let nobody = RunId::new();
        rig.parent_mock
            .push_tool_calls(vec![
                read_call("b1", alices_session, false),
                send_call("b2", alices_session, "hello"),
                close_call("b3", alices_session, true),
                read_call("b4", nobody, true),
                call("b5", "subagent_read", json!({"session": "not-an-id"})),
                call("b6", "subagent_read", json!({})),
                call(
                    "b7",
                    "subagent_send",
                    json!({"session": nobody.to_string()}),
                ),
                call(
                    "b8",
                    "subagent_read",
                    json!({"session": nobody.to_string(), "wait": "yes"}),
                ),
                call(
                    "b9",
                    "subagent_start",
                    json!({"agent": "nope", "description": "d", "prompt": "p"}),
                ),
                call(
                    "b10",
                    "subagent_start",
                    json!({"agent": "helper", "description": "x".repeat(81), "prompt": "p"}),
                ),
                call(
                    "b11",
                    "subagent_start",
                    json!({"agent": "helper", "description": "d", "prompt": " "}),
                ),
            ])
            .push_text("all refused");
        let bobs = rig.start(&rt, &conv_id()).await;
        wait_done(&rt, bobs).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, bobs).await);
        for id in ["b1", "b2", "b3", "b4"] {
            let (_, text, is_error) = result_of(&results, id);
            assert!(*is_error && text.contains("no session"), "{id}: {text}");
        }
        for (id, want) in [
            ("b5", "not a session id"),
            ("b6", "needs `session`"),
            ("b7", "needs `message`"),
            ("b8", "`wait` must be true or false"),
            ("b9", "no subagent `nope`"),
            ("b10", "at most 80"),
            ("b11", "needs `prompt`"),
        ] {
            let (_, text, is_error) = result_of(&results, id);
            assert!(*is_error && text.contains(want), "{id}: {text}");
        }
        assert_eq!(rig.child_mock.requests().len(), 1, "only alice's round ran");
    }

    /// A subagent that runs on another system starts a round like any other: the round is a run of
    /// the agent registered under its name, which is the one that talks to the remote.
    pub async fn a_remote_subagent_starts_a_round_of_its_registered_agent(store: DynStore) {
        let _far = FAR_SUITE.lock().await;
        let rig = Rig::new();
        let far_mock = Arc::new(MockModel::new());
        far_mock.push_text("the far answer");
        let far_model: DynModel = far_mock.clone();
        let far = LlmAgent::builder("far", far_model, "m").build();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig
            .builder(&store, "w")
            .agent(parent_agent.clone())
            .agent(child_agent)
            .agent(far)
            .build();
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![call(
                "c1",
                "subagent_start",
                json!({"agent": "far", "description": "d", "prompt": "p"}),
            )])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_text("read");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let started = as_json(&result_of(&results, "c1").1);
        assert_eq!(started["agent"], "far");
        assert!(!result_of(&results, "c1").2, "{results:#?}");
        assert!(
            result_of(&results, "c2").1.contains("the far answer"),
            "{results:#?}"
        );
        let listed = rt.list_sessions(&conv, &["far"], 0, 10).await.unwrap();
        assert_eq!(listed.sessions.len(), 1);
        assert_eq!(listed.sessions[0].agent, "far");
        assert_eq!(far_mock.requests().len(), 1);
    }

    /// A round whose agent keeps messages until its remote can take them says so: the send answers
    /// `queued`, not `steered`.
    pub async fn a_send_to_a_round_that_queues_says_queued(store: DynStore) {
        let rig = Rig::new();
        let (parent_agent, queues) = (rig.parent(), Queues(rig.child_name.clone()));
        let rt = rig
            .builder(&store, "w")
            .agent(parent_agent)
            .agent(queues)
            .build();
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![send_call("c2", session, "hold on")])
            .push_tool_calls(vec![send_call("c3", session, "finish")])
            .push_tool_calls(vec![read_call("c4", session, true)])
            .push_text("queued twice");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        for id in ["c2", "c3"] {
            assert_eq!(as_json(&result_of(&results, id).1)["delivered"], "queued");
        }
        assert!(result_of(&results, "c4").1.contains("queue done"));
    }

    /// A send the round already read (the call is made again) reports how the round took it the
    /// first time: `queued` for a round that keeps messages, not `steered`.
    pub async fn a_replayed_send_to_a_round_that_queues_says_queued(store: DynStore) {
        let rig = Rig::new();
        let (parent_agent, queues) = (rig.parent(), Queues(rig.child_name.clone()));
        let rt = rig
            .builder(&store, "w")
            .agent(parent_agent)
            .agent(queues)
            .build();
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![send_call("c2", session, "hold on")])
            .push_tool_calls(vec![send_call("c2", session, "hold on")])
            .push_tool_calls(vec![send_call("c3", session, "finish")])
            .push_tool_calls(vec![read_call("c4", session, true)])
            .push_text("sent twice");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        let deliveries: Vec<String> = tool_results(&state)
            .iter()
            .filter(|(id, ..)| id == "c2")
            .map(|(_, text, _)| {
                as_json(text)["delivered"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect();
        assert!(!deliveries.is_empty(), "{state:#?}");
        assert!(deliveries.iter().all(|d| d == "queued"), "{deliveries:?}");
    }

    /// A later call of the same turn fails the try, and the model is asked again with other call
    /// ids: the session the first try started is the one the history names, and nothing else starts.
    pub async fn a_failed_try_later_in_the_turn_starts_no_second_session(store: DynStore) {
        let mut rig = Rig::new();
        rig.flaky = true;
        rig.child_mock.push_text("one").push_text("two");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        rig.parent_mock
            .push_tool_calls(vec![
                start_call("c1", false),
                call("f1", "flaky", json!({})),
            ])
            .push_text("done")
            // The round may still work at the end of the turn, and is then waited for.
            .push_text("done, and it reported");
        let parent = rig.start(&rt, &conv).await;
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        let state = state_of(&rt, parent).await;
        assert_eq!(list.sessions.len(), 1, "{:#?}", state.messages);
        let named: Vec<&str> = state
            .messages
            .iter()
            .flat_map(|m| m.tool_calls().iter().map(|c| c.id.as_str()))
            .collect();
        assert!(
            named.contains(&"c1"),
            "the history names the call: {named:?}"
        );
        let owner = child_run_id(parent, "c1");
        assert_eq!(
            list.sessions[0].id, owner,
            "the session is owned by a call in the history"
        );
    }

    /// A try that fails after its effects (a tool that errs after it acted, a commit that is lost
    /// before or after it applies) runs again, and starts nothing twice: one session, the rounds
    /// that were asked for, and a child that ran as often as it was asked.
    pub async fn a_retried_try_starts_nothing_twice(store: DynStore) {
        for fault in
            std::iter::once(None).chain((1..=6).flat_map(|n| [(n, false), (n, true)]).map(Some))
        {
            let rig = Rig::new();
            rig.child_mock
                .push_text("answer one")
                .push_text("answer two");
            let (inner, dynamic) = faulty(store.clone());
            let parent_agent = rig.parent_with(|t| {
                if matches!(
                    t.spec().name.as_str(),
                    "subagent_start" | "subagent_send" | "subagent_close"
                ) {
                    Arc::new(Blip { inner: t })
                } else {
                    t
                }
            });
            let child_agent = rig.child();
            let rt = rig.together(&dynamic, &parent_agent, &child_agent);
            let conv = conv_id();
            let parent = rig.start(&rt, &conv).await;
            let session = child_run_id(parent, "c1");
            rig.parent_mock
                .push_tool_calls(vec![start_call("c1", true)])
                .push_tool_calls(vec![read_call("c2", session, true)])
                .push_tool_calls(vec![send_call("c3", session, "again")])
                .push_tool_calls(vec![read_call("c4", session, true)])
                .push_tool_calls(vec![close_call("c5", session, false)])
                .push_text("finished");
            if let Some((n, after)) = fault {
                if after {
                    inner.fail_run_after_apply(Method::CommitRun, parent, n);
                } else {
                    inner.fail_run(Method::CommitRun, parent, n);
                }
            }
            let worker = spawn_worker(&rt);
            // A failed commit is retried after a backoff of the runtime's clock, which only this
            // moves; it also fires the wait timers, which look and find what is there.
            let clock = rig.clock.clone();
            let ticker = tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(15)).await;
                    clock.advance(Duration::from_millis(200));
                }
            });
            wait_done(&rt, parent).await;
            ticker.abort();
            worker.stop().await;
            let list = rt
                .list_sessions(&conv, &[&rig.child_name], 0, 10)
                .await
                .unwrap();
            assert_eq!(list.sessions.len(), 1, "{fault:?}: one session");
            assert_eq!(
                list.sessions[0].round, 3,
                "{fault:?}: two rounds and a close"
            );
            assert_eq!(
                rig.child_mock.requests().len(),
                2,
                "{fault:?}: no round ran twice"
            );
            // The retried send answers what the first try did: round 2, made by this call.
            let results = tool_results(&state_of(&rt, parent).await);
            let sent = as_json(&result_of(&results, "c3").1);
            assert_eq!(sent["round"], 2, "{fault:?}: {sent}");
            assert_eq!(sent["delivered"], "new_round", "{fault:?}: {sent}");
        }
    }

    /// Every step replays from its journal: a copy of the journal of a finished run, given to a
    /// new run that starts the same way and whose models say nothing, ends with the history the
    /// original ended with, with no child started and no model asked. That covers the start, the
    /// read that waits, the send, the check at the end of the turn and the wait it makes.
    pub async fn every_step_replays_from_the_journal_to_the_same_history(store: DynStore) {
        let rig = Rig::new().holding(1);
        rig.child_mock
            .push_text("answer one")
            .push_text("answer two");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![send_call("c3", session, "again")])
            .push_text("waiting for round two")
            .push_text("finished");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "round two").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let original = state_of(&rt, parent).await;
        assert!(
            original
                .messages
                .iter()
                .any(|m| matches!(m, Message::Tool { call_id, .. } if call_id == "wait_3")),
            "the run waited at the end of its turn"
        );

        // The same run again, on its journal, with models that have nothing to say.
        let again = Rig::new();
        let (parent_agent, child_agent) = (again.parent(), again.child());
        let again_rt = again.together(&store, &parent_agent, &child_agent);
        let copy_conv = conv_id();
        let copy = again.start(&again_rt, &copy_conv).await;
        let mut seq = 0;
        while let Some(entry) = store.journal_get(parent, seq).await.unwrap() {
            store.journal_put(copy, entry).await.unwrap();
            seq += 1;
        }
        assert!(seq > 8, "the journal has the steps of the run: {seq}");
        let worker = spawn_worker(&again_rt);
        let clock = again.clock.clone();
        let ticker = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(15)).await;
                clock.advance(Duration::from_secs(61));
            }
        });
        wait_done(&again_rt, copy).await;
        ticker.abort();
        worker.stop().await;
        let replayed = state_of(&again_rt, copy).await;
        let text = |c: &Conversation, run: RunId| {
            serde_json::to_string(&c.messages)
                .unwrap()
                .replace(&run.to_string(), "<run>")
        };
        assert_eq!(text(&replayed, copy), text(&original, parent));
        assert_eq!(again.parent_mock.requests().len(), 0, "no model was asked");
        assert_eq!(again.child_mock.requests().len(), 0, "no child ran");
        let list = again_rt
            .list_sessions(&copy_conv, &[&again.child_name], 0, 10)
            .await
            .unwrap();
        assert!(list.sessions.is_empty());
    }

    /// Closing with cancel must not hide the failure: the read says the round that worked failed.
    pub async fn a_closed_session_reports_the_round_that_worked(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("never said");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![close_call("c2", session, true)])
            .push_tool_calls(vec![read_call("c3", session, true)])
            .push_text("stopped it");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        rig.child_gate.release.notify_one();
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let read = &result_of(&results, "c3").1;
        assert!(read.contains("report: failed"), "{read}");
        assert!(
            read.contains("cancelled: the session was closed with cancel"),
            "{read}"
        );
        assert!(read.contains("closed"), "{read}");
    }

    /// A run that ends where it cannot wait (a tool-call limit) cancels the rounds it started.
    pub async fn a_run_that_cannot_wait_cancels_its_rounds(store: DynStore) {
        let mut rig = Rig::new().holding(0);
        rig.max_tool_calls = Some(1);
        rig.child_mock.push_text("never said");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, parent).await;
        let text = done.output.unwrap()["text"].as_str().unwrap().to_owned();
        assert!(text.contains("were cancelled"), "{text}");
        let round = rt.view(child_run_id(parent, "c1")).await.unwrap().unwrap();
        assert_eq!(round.status, RunStatus::Failed);
        assert_eq!(
            round.error.as_deref(),
            Some("cancelled: the run that started it ended")
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].state, SessionState::Idle, "kept open");
        rig.child_gate.release.notify_one();
        worker.stop().await;
    }

    /// A close request survives the cancel of the parent: the session never reopens.
    pub async fn a_close_request_survives_a_cancel(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("never said");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![close_call("c2", session, false)])
            .push_text("closing");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rt.cancel(parent, "stop").await.unwrap();
        wait_for(&rt, session, "the round to be cancelled", |v| {
            v.status == RunStatus::Failed
        })
        .await;
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].state, SessionState::Closed);
        assert!(list.sessions[0].closed);
        // A later task of the conversation is refused when it sends to it.
        rig.parent_mock
            .push_tool_calls(vec![send_call("d1", session, "reopen it")])
            .push_text("refused");
        let later = rig.start(&rt, &conv).await;
        wait_done(&rt, later).await;
        let results = tool_results(&state_of(&rt, later).await);
        let (_, refusal, is_error) = result_of(&results, "d1");
        assert!(*is_error && refusal.contains("is closed"), "{refusal}");
        rig.child_gate.release.notify_one();
        worker.stop().await;
    }

    /// The caps: 16 open sessions, then refused in words; accepted again after a close; a retried
    /// start of the 16th still answers "started"; and 19 sends make 20 rounds, the 20th send is
    /// refused while a close is still accepted.
    pub async fn the_caps_refuse_in_words(store: DynStore) {
        let mut rig = Rig::new();
        rig.flaky = false;
        for n in 0..18 {
            rig.child_mock.push_text(format!("answer {n}"));
        }
        let (parent_agent, child_agent) = (rig.parent_with(|t| t), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let sid = |n: usize| child_run_id(parent, &format!("s{n}"));
        let mut script = Vec::new();
        for n in 0..16 {
            script.push(vec![start_call(&format!("s{n}"), true)]);
            script.push(vec![read_call(&format!("r{n}"), sid(n), true)]);
        }
        script.push(vec![start_call("s16", true)]);
        script.push(vec![close_call("x0", sid(0), false)]);
        script.push(vec![start_call("s17", true)]);
        for calls in script {
            rig.parent_mock.push_tool_calls(calls);
        }
        // The last round may still work at the end of the turn, and is then waited for.
        rig.parent_mock
            .push_text("capped")
            .push_text("capped, and it reported");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let refused = result_of(&results, "s16");
        assert!(
            refused.2 && refused.1.contains("16 open sessions"),
            "{refused:?}"
        );
        assert_eq!(as_json(&result_of(&results, "x0").1)["state"], "closed");
        assert!(!result_of(&results, "s17").2, "after a close there is room");
    }

    pub async fn the_round_cap_refuses_a_send_and_not_a_close(store: DynStore) {
        let rig = Rig::new();
        for n in 0..20 {
            rig.child_mock.push_text(format!("answer {n}"));
        }
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c0");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c0", true)]);
        rig.parent_mock
            .push_tool_calls(vec![read_call("r0", session, true)]);
        for n in 1..20 {
            rig.parent_mock
                .push_tool_calls(vec![send_call(&format!("n{n}"), session, "again")]);
            rig.parent_mock
                .push_tool_calls(vec![read_call(&format!("r{n}"), session, true)]);
        }
        rig.parent_mock
            .push_tool_calls(vec![send_call("n20", session, "one too many")])
            .push_tool_calls(vec![close_call("x", session, false)])
            .push_text("capped");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let refused = result_of(&results, "n20");
        assert!(refused.2 && refused.1.contains("20 rounds"), "{refused:?}");
        assert_eq!(as_json(&result_of(&results, "x").1)["state"], "closed");
    }

    /// The access tier the parent runs under is the round's, the first and the next.
    pub async fn every_round_inherits_the_protected_context(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("one").push_text("two");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let mut input = user_message("go");
        input.payload["context"] =
            json!({ adam_llm_agent::ACCESS_TIER_CONTEXT_KEY: {"tier": "plan"} });
        let parent = rt
            .start(&rig.parent_name, input, Some(&conv))
            .await
            .unwrap();
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![send_call("c3", session, "again")])
            .push_tool_calls(vec![read_call("c4", session, true)])
            .push_text("ok");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        for run in [session, list.sessions[0].latest_run] {
            let c = conversation(&rt, &rt.view(run).await.unwrap().unwrap()).await;
            assert_eq!(
                c.context.get(adam_llm_agent::ACCESS_TIER_CONTEXT_KEY),
                Some(&json!({"tier": "plan"})),
                "{run}"
            );
            assert_eq!(
                c.root_run,
                Some(parent),
                "a round keeps the attribution of the run that sent it"
            );
            assert!(c.root_step.is_some());
        }
    }

    /// A report is paged by lines; a failed round reads as failed with its reason; a not-kept
    /// session whose round works is steered, not refused.
    pub async fn reads_page_and_failures_read_as_failed(store: DynStore) {
        let rig = Rig::new().holding(1);
        rig.child_mock.push_text("l1\nl2\nl3\nl4\nl5");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let s1 = child_run_id(parent, "c1");
        let s2 = child_run_id(parent, "c3");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("w1", s1, true)])
            .push_tool_calls(vec![call(
                "p1",
                "subagent_read",
                json!({"session": s1.to_string(), "wait": true, "offset": 2, "limit": 2}),
            )])
            .push_tool_calls(vec![start_call("c3", false)])
            .push_tool_calls(vec![send_call("c4", s2, "steer me")])
            .push_text("done")
            .push_text("really done");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the second child").await;
        // The run parks on the round at the end of its turn while the round is held: only then is
        // it let go, so the wait is always there.
        wait_waiting_on_a_session(&rt, parent).await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let page = &result_of(&results, "p1").1;
        assert!(page.contains("     2\tl2\n     3\tl3\n"), "{page}");
        assert!(!page.contains("l1") && !page.contains("l4"), "{page}");
        assert!(
            page.ends_with("[more: 2 lines left; next page: offset=4]"),
            "{page}"
        );
        assert_eq!(
            as_json(&result_of(&results, "c4").1)["delivered"],
            "steered"
        );
        // The second child's script ran out: its round failed, and the wait's report says so.
        let waited = &result_of(&results, "wait_5").1;
        assert!(waited.contains("report: failed"), "{results:#?}");
    }

    /// A report whose notice is lost is found by the timer: the parent waits on the session, the
    /// child ends, the notice never reaches the parent, and the clock moves.
    pub async fn a_lost_notice_is_recovered_by_the_timer(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("found by the timer");
        let (inner, dynamic) = faulty(store);
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let front = rig.front(&dynamic, &parent_agent);
        let back = rig.back(&dynamic, &child_agent);
        let parent = rig.start(&front, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_text("recovered");
        let front_worker = spawn_worker(&front);
        wait_waiting_on_a_session(&front, parent).await;
        // The commit that would deliver the notice to the parent fails.
        inner.fail_run(Method::CommitRun, parent, 1);
        let back_worker = spawn_worker(&back);
        let deadline = Instant::now() + Duration::from_secs(20);
        while inner.injected(Method::CommitRun) < 1 {
            assert!(Instant::now() < deadline, "the notice was never sent");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        wait_done(&back, session).await;
        back_worker.stop().await;
        let still = wait_waiting_on_a_session(&front, parent).await;
        assert_eq!(still.pending_inbox, 0, "the notice was lost");

        rig.clock.advance(Duration::from_secs(61));
        let done = wait_done(&front, parent).await;
        front_worker.stop().await;
        assert_eq!(done.output.expect("output")["text"], "recovered");
        let results = tool_results(&state_of(&front, parent).await);
        assert!(result_of(&results, "c2").1.contains("found by the timer"));
    }

    /// A notice delivered again, and again, while the parent waits and after it is done, is a
    /// wake-up that finds nothing new: no model call, no second read.
    pub async fn a_duplicate_notice_is_ignored(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("once");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_text("read it once");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        let notice = || {
            Inbound::new(
                CHILD_REPORTED_KIND,
                json!({"status": "done", "output": {"text": "forged"}}),
            )
            .with_id(session.to_string())
        };
        // The round has not ended: three copies wake the parent, which looks and parks again.
        for _ in 0..3 {
            rt.deliver(parent, notice()).await.unwrap();
        }
        wait_for(&rt, parent, "the notices to be read", |v| {
            v.status == RunStatus::Parked && v.pending_inbox == 0 && v.wake_at.is_some()
        })
        .await;
        assert_eq!(
            rig.parent_mock.requests().len(),
            2,
            "a notice is not a reason to call the model"
        );

        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        let report = &result_of(&results, "c2").1;
        assert!(
            report.contains("once") && !report.contains("forged"),
            "{report}"
        );
        assert_eq!(rig.parent_mock.requests().len(), 3);
        // After the run is over the notice is refused, and nobody minds.
        let late = rt.deliver(parent, notice()).await;
        assert!(
            matches!(late, Err(RuntimeError::Finished { .. })),
            "{late:?}"
        );
        assert!(!state.messages.iter().any(|m| m.text().contains("forged")));
    }

    /// The parent is cancelled while a kept-open session works: the round is cancelled with it
    /// (slice 10's cascade), the session goes idle, and a later run of the conversation reads it and
    /// sends it another round that continues it. A session that was not kept open is closed.
    pub async fn cancelling_the_parent_leaves_a_kept_open_session_idle(store: DynStore) {
        let rig = Rig::new().holding(0);
        // Twice: the model call of the cancelled round waits at the gate, and when the gate is
        // released below it may still be alive (the worker has not dropped its step yet). It then
        // takes an answer that nobody reads, and round two must still find its own.
        rig.child_mock
            .push_text("round two answer")
            .push_text("round two answer");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let first = rig.start(&rt, &conv).await;
        let session = child_run_id(first, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_text("started");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, first).await;
        rt.cancel(first, "the person stopped it").await.unwrap();
        // The round follows its parent within a poll.
        let round = wait_for(&rt, session, "the round to be cancelled", |v| {
            v.status == RunStatus::Failed
        })
        .await;
        assert_eq!(
            round.error.as_deref(),
            Some("cancelled: the parent run ended")
        );
        rig.child_gate.release.notify_one();
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(
            list.sessions[0].state,
            SessionState::Idle,
            "kept open: usable"
        );

        // A later task of the conversation finds the session by the conversation, not by its task.
        rig.parent_mock
            .push_tool_calls(vec![send_call("d1", session, "carry on")])
            .push_tool_calls(vec![read_call("d2", session, true)])
            .push_text("carried on");
        let second = rig.start(&rt, &conv).await;
        wait_done(&rt, second).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, second).await);
        assert_eq!(as_json(&result_of(&results, "d1").1)["round"], 2);
        assert!(
            result_of(&results, "d2").1.contains("round two answer"),
            "{results:#?}"
        );
        assert!(result_of(&results, "d2").1.contains("round 2, idle"));
        let seen = format!("{:?}", rig.child_mock.requests().last().unwrap().messages);
        assert!(
            seen.contains("do the work") && seen.contains("carry on"),
            "{seen}"
        );
    }

    /// The repeated-call rule: three reads without `wait` that all say "working" are refused on
    /// the third, and reads that wait are never counted when their results differ.
    pub async fn polling_is_refused_and_waiting_is_not(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock
            .push_text("r1")
            .push_text("r2")
            .push_text("r3");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("p1", session, false)])
            .push_tool_calls(vec![read_call("p2", session, false)])
            .push_tool_calls(vec![read_call("p3", session, false)])
            .push_text("polled")
            // Then three waiting reads with the same arguments, whose reports differ.
            .push_tool_calls(vec![read_call("w1", session, true)])
            .push_tool_calls(vec![send_call("s2", session, "next")])
            .push_tool_calls(vec![read_call("w2", session, true)])
            .push_tool_calls(vec![send_call("s3", session, "next")])
            .push_tool_calls(vec![read_call("w3", session, true)])
            .push_text("waited");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        let polled = tool_results(&state_of(&rt, parent).await);
        assert!(!result_of(&polled, "p1").2 && !result_of(&polled, "p2").2);
        let denied = result_of(&polled, "p3");
        assert!(
            denied.2 && denied.1.contains("third call in a row"),
            "{denied:?}"
        );
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        for (id, want) in [("w1", "r1"), ("w2", "r2"), ("w3", "r3")] {
            let (_, text, is_error) = result_of(&results, id);
            assert!(!is_error && text.contains(want), "{id}: {text}");
        }
    }

    /// The specs are the same for every run of an agent and do not change when a session starts:
    /// the only enum is the subagent names, sorted whatever order they were given in.
    pub async fn the_specs_are_byte_stable(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("done");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![read_call("c2", session, false)])
            .push_text("ok")
            .push_text("ok");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let specs: Vec<String> = rig
            .parent_mock
            .requests()
            .iter()
            .map(|r| serde_json::to_string(&r.tools).unwrap())
            .collect();
        assert!(specs.len() >= 3);
        assert!(
            specs.windows(2).all(|w| w[0] == w[1]),
            "a session changed a spec"
        );
        let mut tools: Vec<adam_model::ToolSpec> = rig.parent_mock.requests()[0].tools.clone();
        // The loop adds the optional `after_previous` to every schema (ADR 0049): the rest is the tool's.
        for tool in &mut tools {
            let added = tool.parameters["properties"]
                .as_object_mut()
                .and_then(|properties| properties.remove("after_previous"));
            assert_eq!(added.unwrap()["type"], "boolean", "{}", tool.name);
        }
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "subagent_start",
                "subagent_send",
                "subagent_read",
                "subagent_edit",
                "subagent_close",
                "subagent_list",
                "current_time"
            ]
        );
        // The session tools are the roster's: the built-in clock is not one of them.
        tools.retain(|t| t.name != "current_time");
        assert_eq!(
            tools[0].parameters["properties"]["agent"]["enum"],
            json!(["far", "helper"])
        );
        // Another run of another agent built from the same roster, given in another order, has the
        // same bytes.
        let again = SessionTools::new([
            SessionAgent {
                name: "helper".into(),
                agent: "x/helper".into(),
                description: "Does a piece of work.".into(),
                within: Some(Duration::from_secs(5)),
                remote: false,
                bounds: adam_runtime::SessionBounds::default(),
                session: adam_llm_agent::SessionDefaults::default(),
            },
            SessionAgent {
                name: "far".into(),
                agent: "far".into(),
                description: "Lives on another system.".into(),
                within: None,
                remote: true,
                bounds: adam_runtime::SessionBounds::default(),
                session: adam_llm_agent::SessionDefaults::default(),
            },
        ]);
        let again: Vec<adam_model::ToolSpec> = again.tools().iter().map(|t| t.spec()).collect();
        assert_eq!(
            serde_json::to_string(&again).unwrap(),
            serde_json::to_string(&tools).unwrap()
        );
        for tool in rig.roster().tools() {
            assert!(
                tool.time_limit().is_some(),
                "{} declares its limit",
                tool.spec().name
            );
        }
    }

    // -----------------------------------------------------------------------------------------
    // The gaps the reviews found
    // -----------------------------------------------------------------------------------------

    /// A start of the 16th session whose try fails after it acted still answers "started", and the
    /// conversation holds exactly 16 sessions: the retry finds the round it made, and does not
    /// count it against the cap it filled.
    pub async fn a_blipped_start_of_the_last_session_still_answers_started(store: DynStore) {
        let rig = Rig::new();
        for n in 0..16 {
            rig.child_mock.push_text(format!("answer {n}"));
        }
        let attempted = Arc::new(Notify::new());
        let blipped = attempted.clone();
        let parent_agent = rig.parent_with(move |tool| {
            if tool.spec().name == "subagent_start" {
                Arc::new(BlipOn {
                    inner: tool,
                    call: "s15".into(),
                    attempted: blipped.clone(),
                })
            } else {
                tool
            }
        });
        let child_agent = rig.child();
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let sid = |n: usize| child_run_id(parent, &format!("s{n}"));
        for n in 0..15 {
            rig.parent_mock
                .push_tool_calls(vec![start_call(&format!("s{n}"), true)])
                .push_tool_calls(vec![read_call(&format!("r{n}"), sid(n), true)]);
        }
        rig.parent_mock
            .push_tool_calls(vec![start_call("s15", true)])
            .push_text("all started")
            .push_text("all done");
        let worker = spawn_worker(&rt);
        let ticker = tick(&rig.clock);
        wait_done(&rt, parent).await;
        ticker.abort();
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let (_, started, is_error) = result_of(&results, "s15");
        assert!(
            !is_error,
            "the retry answers what the first try did: {started}"
        );
        assert_eq!(as_json(started)["session"], sid(15).to_string());
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 100)
            .await
            .unwrap();
        assert_eq!(list.total, 16, "exactly 16 sessions");
        assert_eq!(list.sessions.len(), 16);
        assert_eq!(rig.child_mock.requests().len(), 16, "no round ran twice");
    }

    /// A round past its time limit is failed by the runtime, and the parent that waits on it reads
    /// `report: failed` with the reason in words.
    pub async fn a_round_past_its_deadline_reads_as_failed_with_the_reason(store: DynStore) {
        let mut rig = Rig::new().holding(0);
        rig.within = Some(Duration::from_secs(30 * 60));
        rig.child_mock.push_text("never said");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_text("it ran out of time");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        // The version is read first; only then does the clock move.
        wait_waiting_on_a_session(&rt, parent).await;
        rig.clock.advance(Duration::from_secs(31 * 60));
        // The parent's timer and the round's time limit are both due now. A parent that looks
        // before the runtime has failed the round parks until its next look, a minute later by
        // the clock: time goes on until it has looked again.
        let clock = rig.clock.clone();
        let ticker = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(15)).await;
                clock.advance(Duration::from_secs(61));
            }
        });
        wait_done(&rt, parent).await;
        ticker.abort();
        rig.child_gate.release.notify_one();
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let (_, report, is_error) = result_of(&results, "c2");
        assert!(
            !is_error,
            "a failed round is a report, not an error: {report}"
        );
        assert!(report.contains("report: failed"), "{report}");
        assert!(
            report.contains("time limit: the run did not finish within 30 min"),
            "{report}"
        );
        assert!(
            report.contains("idle"),
            "a kept-open session stays usable: {report}"
        );
    }

    /// The rounds of a session are purged while the parent is parked on it: the parent wakes with
    /// an error result in words and ends, it does not hang.
    pub async fn a_purged_session_wakes_a_parked_parent_with_an_error(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("gone before it was read");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let front = rig.front(&store, &parent_agent);
        let back = rig.back(&store, &child_agent);
        let parent = rig.start(&front, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_text("it was purged");
        // The parent parks on a round nobody steps yet.
        let front_worker = spawn_worker(&front);
        wait_waiting_on_a_session(&front, parent).await;
        front_worker.stop().await;
        // The round runs to its end and its notice reaches the parent, which nobody steps; then the
        // round's record is purged.
        let back_worker = spawn_worker(&back);
        wait_done(&back, session).await;
        back_worker.stop().await;
        let purged = store
            .purge_finished(
                &rig.child_name,
                adam_core::store::now() + jiff::SignedDuration::from_hours(1),
            )
            .await
            .unwrap();
        assert!(purged >= 1, "the round was purged");
        let front_worker = spawn_worker(&front);
        wait_done(&front, parent).await;
        front_worker.stop().await;
        let results = tool_results(&state_of(&front, parent).await);
        let (_, text, is_error) = result_of(&results, "c2");
        assert!(*is_error, "{text}");
        assert!(text.contains("no session"), "in words: {text}");
        assert!(text.contains("subagent_list"), "it says what to do: {text}");
    }

    /// A round that only closes a session is not work: a run that ends its turn while that round
    /// has not run yet neither waits for it (it would read the last report a second time and ask
    /// the model again) nor cancels it when it ends. The round closes the session when it runs.
    pub async fn a_round_that_only_closes_a_session_is_neither_waited_for_nor_cancelled(
        store: DynStore,
    ) {
        let rig = Rig::new();
        rig.child_mock.push_text("answer one");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let front = rig.front(&store, &parent_agent);
        let back = rig.back(&store, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&front, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![close_call("c3", session, false)])
            .push_text("finished");
        // The parent parks on the round; the round runs to its end; nobody steps the children after.
        let front_worker = spawn_worker(&front);
        wait_waiting_on_a_session(&front, parent).await;
        front_worker.stop().await;
        let back_worker = spawn_worker(&back);
        wait_done(&back, session).await;
        back_worker.stop().await;
        // The parent reads the report, closes the session (a round that only closes it, which
        // nobody steps) and says its last words: the run ends there.
        let front_worker = spawn_worker(&front);
        let done = wait_done(&front, parent).await;
        front_worker.stop().await;
        assert_eq!(
            done.output.expect("output")["text"],
            "finished",
            "nothing was cancelled, so nothing is said about it"
        );
        assert_eq!(
            rig.parent_mock.requests().len(),
            4,
            "no turn after the last"
        );
        let state = state_of(&front, parent).await;
        assert!(
            !state
                .messages
                .iter()
                .flat_map(|m| m.tool_calls())
                .any(|c| c.id.starts_with("wait")),
            "the closing round was not waited for"
        );
        let listed = front
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        let closing = listed.sessions[0].latest_run;
        assert_eq!(listed.sessions[0].round, 2);
        // The round was left to run: it closes the session.
        let back_worker = spawn_worker(&back);
        wait_done(&back, closing).await;
        back_worker.stop().await;
        let listed = front
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(listed.sessions[0].state, SessionState::Closed);
        assert_eq!(rig.child_mock.requests().len(), 1, "it called no model");
    }

    /// The wait at the end of a turn is for the rounds **this task** started. A kept-open session an
    /// earlier task of the conversation left working is neither waited for nor cancelled by this
    /// task's end (ADR 0045 decision 4: "a round it started in that task"; decision 7: a later task
    /// finds the sessions of the conversation and may send to them, which makes the round its own).
    pub async fn the_turn_end_wait_is_for_this_tasks_rounds_only(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock
            .push_text("this task's round")
            .push_text("the stranded one");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        // An earlier task of the conversation: it ended, and a round it started still works.
        rig.parent_mock.push_text("the earlier task");
        let earlier = rig.start(&rt, &conv).await;
        let worker = spawn_worker(&rt);
        wait_done(&rt, earlier).await;
        let stranded = child_run_id(earlier, "old");
        let header = SessionHeader {
            id: stranded,
            agent: rig.child_name.clone(),
            description: "left working".into(),
            mode: adam_runtime::SessionMode::Open,
            closed: false,
            closing: false,
            deleted: false,
            round: 1,
            root: None,
            workspace: None,
            visible: false,
            config: None,
            spent: 0,
            editing: false,
            edits: Vec::new(),
        };
        let mut first = user_message("old work");
        first.payload["session"] = serde_json::to_value(&header).unwrap();
        rt.start_child_continuing_within(
            earlier,
            stranded,
            &rig.child_name,
            first,
            &adam_runtime::session_conversation_id(&conv, stranded),
            None,
            None,
        )
        .await
        .unwrap();
        reached(&rig.child_gate.reached, "the stranded round's model call").await;

        // This task starts a round of its own, answers, and ends with the other one still working.
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_text("started mine")
            .push_text("mine said it");
        let this = rig.start(&rt, &conv).await;
        wait_done(&rt, this).await;
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        let other = list.sessions.iter().find(|s| s.id == stranded).unwrap();
        assert_eq!(
            other.state,
            SessionState::Working,
            "not waited for, not cancelled"
        );
        assert_eq!(other.outcome, None);
        rig.child_gate.release.notify_one();
        wait_for(&rt, stranded, "the stranded round to end", |v| {
            v.status == RunStatus::Done
        })
        .await;
        worker.stop().await;
    }

    /// A task whose only session call is a send to a kept-open session of an earlier task still
    /// waits for the round it made: its answer in text does not end the run.
    pub async fn a_task_that_only_sends_waits_for_its_round(store: DynStore) {
        let rig = Rig::new().holding(1);
        rig.child_mock.push_text("round one").push_text("round two");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let first = rig.start(&rt, &conv).await;
        let session = child_run_id(first, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_text("one round done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, first).await;

        rig.parent_mock
            .push_tool_calls(vec![send_call("d1", session, "and now this")])
            .push_text("sent it")
            .push_text("it said round two");
        let second = rig.start(&rt, &conv).await;
        reached(&rig.child_gate.reached, "round two").await;
        let parked = wait_waiting_on_a_session(&rt, second).await;
        assert!(matches!(
            &conversation(&rt, &parked).await.pending_wait,
            Some(PendingWait::Session(PendingSession { call_id, tool, session: s, .. }))
                if call_id == "wait_1" && tool == "subagent_read" && *s == session
        ));
        rig.child_gate.release.notify_one();
        let done = wait_done(&rt, second).await;
        worker.stop().await;
        assert_eq!(done.output.expect("output")["text"], "it said round two");
        let results = tool_results(&state_of(&rt, second).await);
        let report = &result_of(&results, "wait_1").1;
        assert!(
            report.contains("round two") && report.contains("round 2"),
            "{report}"
        );
    }

    /// Two reads that wait, on two sessions, in one model turn: each result is for its own call and
    /// its own session, whichever round ends first.
    pub async fn two_waiting_reads_in_one_turn_each_get_their_own_report(store: DynStore) {
        for held in [0, 1] {
            let rig = Rig::new().holding(held);
            rig.child_mock
                .push_text("answer one")
                .push_text("answer two");
            let (parent_agent, child_agent) = (rig.parent(), rig.child());
            let rt = rig.together(&store, &parent_agent, &child_agent);
            let parent = rig.start(&rt, &conv_id()).await;
            let (a, b) = (child_run_id(parent, "c1"), child_run_id(parent, "c2"));
            rig.parent_mock
                .push_tool_calls(vec![start_call("c1", false)])
                .push_tool_calls(vec![start_call("c2", false)])
                .push_tool_calls(vec![read_call("r1", a, true), read_call("r2", b, true)])
                .push_text("both read");
            let worker = spawn_worker(&rt);
            reached(&rig.child_gate.reached, "the held round").await;
            // The parent is parked on a round that works while the other has ended: a wake that
            // is not the held round's end (a notice again) must not give either read the other's
            // report.
            wait_waiting_on_a_session(&rt, parent).await;
            for session in [a, b] {
                let notice = Inbound::new(
                    CHILD_REPORTED_KIND,
                    json!({"status": "done", "output": {"text": "forged"}}),
                )
                .with_id(session.to_string());
                // The run may have ended already: then there is nobody to wake.
                let _ = rt.deliver(parent, notice).await;
            }
            rig.child_gate.release.notify_one();
            wait_done(&rt, parent).await;
            worker.stop().await;
            let results = tool_results(&state_of(&rt, parent).await);
            for (call, session, other) in [("r1", a, b), ("r2", b, a)] {
                let said = rt.view(session).await.unwrap().unwrap().output.unwrap()["text"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let said_by_other = rt.view(other).await.unwrap().unwrap().output.unwrap()["text"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let (_, report, is_error) = result_of(&results, call);
                assert!(!is_error, "{call}: {report}");
                assert!(
                    report.starts_with(&format!("session {session} ")),
                    "held {held}, {call}: {report}"
                );
                assert!(
                    report.contains(&said) && !report.contains(&said_by_other),
                    "held {held}, {call}: {report}"
                );
                assert!(report.contains("report: done"), "{report}");
            }
        }
    }

    /// A send that steered a working round is tried again: the message reached the child once, and
    /// no round is made for its text. The second try can find the round ended (it reads the id in
    /// the round's state) or still working (it steers again, and the child drops the copy without
    /// a turn of its own); the worker decides which, and both end the same way.
    pub async fn a_steer_retried_after_the_round_ended_reaches_the_child_once(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock
            .push_text("first try")
            .push_text("changed course");
        let attempted = Arc::new(Notify::new());
        let blipped = attempted.clone();
        let parent_agent = rig.parent_with(move |tool| {
            if tool.spec().name == "subagent_send" {
                Arc::new(BlipOn {
                    inner: tool,
                    call: "c2".into(),
                    attempted: blipped.clone(),
                })
            } else {
                tool
            }
        });
        let child_agent = rig.child();
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![send_call("c2", session, "steer me")])
            .push_tool_calls(vec![read_call("c3", session, true)])
            .push_text("steered once");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        reached(&attempted, "the steer").await;
        // The first try steered the round and failed; before its retry the round reads the message
        // and ends.
        rig.child_gate.release.notify_one();
        wait_for(&rt, session, "the round to end", |v| {
            v.status == RunStatus::Done
        })
        .await;
        let ticker = tick(&rig.clock);
        wait_done(&rt, parent).await;
        ticker.abort();
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let sent = as_json(&result_of(&results, "c2").1);
        assert_eq!(sent["delivered"], "steered", "{sent}");
        assert_eq!(sent["round"], 1);
        assert!(result_of(&results, "c3").1.contains("changed course"));
        let requests = rig.child_mock.requests();
        assert_eq!(requests.len(), 2, "the message made no round of its own");
        let said = |r: &ModelRequest| {
            r.messages
                .iter()
                .filter(|m| **m == Message::user_text("steer me"))
                .count()
        };
        assert_eq!(said(&requests[1]), 1);
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].round, 1);
    }

    /// Every id the loop invents for a tool call is one every provider accepts
    /// (`^[a-zA-Z0-9_-]{1,64}$`). The loop invents one: the read that waits at the end of a turn
    /// (`wait_<turn>`); a model's own ids are the provider's (and `call_<16 hex>` when a provider
    /// gives none, in the model clients).
    pub async fn the_ids_the_loop_invents_are_ones_every_provider_accepts(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("late answer");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_text("started")
            .push_text("read it");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        let ids: Vec<&str> = state
            .messages
            .iter()
            .flat_map(|m| m.tool_calls())
            .map(|c| c.id.as_str())
            .collect();
        assert!(ids.iter().any(|id| id.starts_with("wait")), "{ids:?}");
        let results = tool_results(&state);
        assert!(results.iter().any(|(id, _, _)| id.starts_with("wait")));
        for id in ids
            .into_iter()
            .chain(results.iter().map(|(id, _, _)| id.as_str()))
        {
            assert!(
                (1..=64).contains(&id.len())
                    && id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
                "`{id}` is not an id every provider accepts"
            );
        }
    }

    // -----------------------------------------------------------------------------------------
    // The tokens of a round are counted once
    // -----------------------------------------------------------------------------------------

    /// A report read twice counts its tokens once.
    pub async fn a_report_read_twice_counts_its_tokens_once(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock
            .push_response(answer_with("counted", 100, 10));
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![read_call("c3", session, false)])
            .push_text("read twice");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        assert_eq!(tokens(&state), (100, 10));
        assert!(
            state.rounds_started.is_empty(),
            "{:?}",
            state.rounds_started
        );
    }

    /// A round whose report is never read, in a session that is then closed, is counted.
    pub async fn a_round_never_read_is_counted_when_its_session_closes(store: DynStore) {
        // The parent of a build that does not tell the model of a round that ended: nothing reads
        // it. (One that does reads it at its next model call, and counts it then.)
        let rig = Rig::new().with_hold().without_reports();
        rig.child_mock.push_response(answer_with("unread", 100, 10));
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_tool_calls(vec![close_call("x1", session, false)])
            .push_tool_calls(vec![call("h2", "hold", json!({}))])
            .push_text("closed without reading");
        let worker = spawn_worker(&rt);
        // The round ends while the parent does something else, and nobody reads it.
        reached(&hold.reached, "the parent's other work").await;
        wait_done(&rt, session).await;
        hold.release.notify_one();
        // The close of the idle session is a round of its own; it has ended before the turn does.
        reached(&hold.reached, "the parent's other work, again").await;
        wait_done(&rt, child_run_id(parent, "x1")).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        assert_eq!(as_json(&result_of(&results, "x1").1)["state"], "closed");
        assert!(
            !state.messages.iter().any(|m| m.text().contains("unread")),
            "the report was never read"
        );
        assert_eq!(tokens(&state), (100, 10));
    }

    /// A round whose report is never read, in a run that ends, is counted when the run ends
    /// (`sessions_end`): the parent of a build that does not tell the model of an ended round.
    pub async fn a_round_never_read_is_counted_when_the_parent_ends(store: DynStore) {
        let rig = Rig::new().with_hold().without_reports();
        rig.child_mock.push_response(answer_with("unread", 100, 10));
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("ended without reading");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        wait_done(&rt, session).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        assert_eq!(tokens(&state), (100, 10));
        assert!(state.rounds_started.is_empty());
    }

    /// A store error on the read of a round's usage is tried again, not swallowed: the tokens are
    /// counted once, after the retry.
    pub async fn a_store_error_on_the_usage_read_is_retried(store: DynStore) {
        // As above: nothing reads the round before the run ends.
        let rig = Rig::new().with_hold().without_reports();
        rig.child_mock.push_response(answer_with("unread", 100, 10));
        let hold = rig.hold.clone().unwrap();
        let (inner, dynamic) = faulty(store);
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&dynamic, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            // The end of the run is tried again after the failed read, with the model asked again.
            .push_text("ended without reading")
            .push_text("ended without reading, again");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        wait_done(&rt, session).await;
        // The round is read once more, at the end of the parent's run, and that read fails once.
        inner.fail_run(Method::LoadRun, session, 1);
        hold.release.notify_one();
        let ticker = tick(&rig.clock);
        wait_done(&rt, parent).await;
        ticker.abort();
        worker.stop().await;
        assert_eq!(inner.injected(Method::LoadRun), 1, "the read failed once");
        assert_eq!(tokens(&state_of(&rt, parent).await), (100, 10));
    }

    /// The journal of a run that counted rounds, read or not, gives a replay the same totals with
    /// no child running and no model asked.
    pub async fn a_replay_counts_the_same_tokens(store: DynStore) {
        let rig = Rig::new().with_hold().holding(1);
        rig.child_mock
            .push_response(answer_with("round one", 100, 10))
            .push_response(answer_with("round two", 50, 5));
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![send_call("c3", session, "again")])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("the second round was told by the loop");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        reached(&rig.child_gate.reached, "round two").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, child_run_id(parent, "c3")).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let original = state_of(&rt, parent).await;
        assert_eq!(tokens(&original), (150, 15), "both rounds, once each");

        let again = Rig::new().with_hold();
        let (parent_agent, child_agent) = (again.parent(), again.child());
        let again_rt = again.together(&store, &parent_agent, &child_agent);
        let copy = again.start(&again_rt, &conv_id()).await;
        let mut seq = 0;
        while let Some(entry) = store.journal_get(parent, seq).await.unwrap() {
            store.journal_put(copy, entry).await.unwrap();
            seq += 1;
        }
        let worker = spawn_worker(&again_rt);
        let clock = again.clock.clone();
        let ticker = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(15)).await;
                clock.advance(Duration::from_secs(61));
            }
        });
        wait_done(&again_rt, copy).await;
        ticker.abort();
        worker.stop().await;
        let replayed = state_of(&again_rt, copy).await;
        assert_eq!(tokens(&replayed), tokens(&original));
        assert_eq!(replayed.usage_totals, original.usage_totals);
        assert_eq!(again.child_mock.requests().len(), 0, "no child ran");
        assert_eq!(again.parent_mock.requests().len(), 0, "no model was asked");
    }

    /// Observers see a one-shot child and a kept-open session in one golden order (ADR 0050, slice
    /// H7).
    pub async fn observers_see_a_child_and_a_session_in_order(store: DynStore) {
        observed_script(store, true).await;
    }

    /// A replay of a session's journal gives the observers the same events in the same order. (A
    /// one-shot child's id comes from its parent's run id, so a copy of the journal under another
    /// run cannot replay it: its events are held by the test above.)
    pub async fn observers_see_a_sessions_events_again_on_a_replay(store: DynStore) {
        observed_script(store, false).await;
    }

    async fn observed_script(store: DynStore, with_child: bool) {
        let order = |watches: &Watches, run: RunId| -> Vec<(String, String)> {
            watches.0.read(|state| {
                state
                    .iter()
                    .filter(|e| {
                        let name = e.kind.name();
                        name.starts_with("child.") || name.starts_with("session.")
                    })
                    .map(|e| {
                        (
                            e.kind.name().to_owned(),
                            e.header.key.replace(&run.to_string(), "RUN"),
                        )
                    })
                    .collect()
            })
        };
        let build = |watches: &Arc<Watches>| {
            let rig = Rig::new();
            let leaf_name = uniq("leaf");
            let leaf_mock = Arc::new(MockModel::new());
            leaf_mock.push_text("leaf done");
            rig.child_mock
                .push_text("round one")
                .push_text("round two")
                .push_text("closed");
            let model: DynModel = rig.parent_mock.clone();
            let mut builder = LlmAgent::builder(&rig.parent_name, model, "m")
                .session_agents([rig.child_name.clone()])
                .tool(Spawn {
                    target: leaf_name.clone(),
                })
                .plugin(SharedWatches(watches.clone()));
            for tool in rig.roster().tools() {
                builder = builder.dyn_tool(tool);
            }
            let leaf_model: DynModel = leaf_mock.clone();
            let leaf = LlmAgent::builder(&leaf_name, leaf_model, "m").build();
            (rig, builder.build(), leaf)
        };

        let watches = Arc::new(Watches::default());
        let (rig, parent_agent, leaf) = build(&watches);
        let child_agent = rig.child();
        let rt = rig
            .builder(&store, "w")
            .agent(parent_agent)
            .agent(child_agent)
            .agent(leaf)
            .build();
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        if with_child {
            rig.parent_mock
                .push_tool_calls(vec![call("c0", "spawn", json!({}))]);
        }
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("r1", session, true)])
            .push_tool_calls(vec![send_call("s1", session, "again")])
            .push_tool_calls(vec![read_call("r2", session, true)])
            .push_tool_calls(vec![close_call("x1", session, false)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;

        let got = order(&watches, parent);
        let key = |name: &str, call: &str| (name.to_owned(), format!("RUN/tool:{call}/{name}/0"));
        let mut golden = vec![
            key("session.started", "c1"),
            key("session.round.ended", "r1"),
            key("session.round.started", "s1"),
            key("session.round.ended", "r2"),
            key("session.closed", "x1"),
        ];
        let seen = watches.0.get();
        if with_child {
            golden.insert(0, key("child.ended", "c0"));
            golden.insert(0, key("child.started", "c0"));
            let ended = seen
                .iter()
                .find(|e| e.kind.name() == "child.ended")
                .unwrap();
            assert_eq!(ended.fields["status"], json!("done"));
        }
        assert_eq!(got, golden);
        let started = seen
            .iter()
            .find(|e| e.kind.name() == "session.started")
            .unwrap();
        assert_eq!(started.fields["session"], json!(session.to_string()));
        assert_eq!(started.fields["keep_open"], json!(true));
        assert_eq!(
            started.fields["mode"],
            json!("open"),
            "what keep_open true meant"
        );

        if with_child {
            return;
        }
        // The same journal, run again by a worker that asks no model: the same events.
        let again = Arc::new(Watches::default());
        let (rig2, parent_agent, leaf) = build(&again);
        let child_agent = rig2.child();
        let rt2 = rig2
            .builder(&store, "w2")
            .agent(parent_agent)
            .agent(child_agent)
            .agent(leaf)
            .build();
        let copy = rig2.start(&rt2, &conv_id()).await;
        let mut seq = 0;
        while let Some(entry) = store.journal_get(parent, seq).await.unwrap() {
            store.journal_put(copy, entry).await.unwrap();
            seq += 1;
        }
        let worker = spawn_worker(&rt2);
        let clock = rig2.clock.clone();
        let ticker = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(15)).await;
                clock.advance(Duration::from_secs(61));
            }
        });
        wait_done(&rt2, copy).await;
        ticker.abort();
        worker.stop().await;
        assert_eq!(rig2.parent_mock.requests().len(), 0, "no model was asked");
        assert_eq!(order(&again, copy), got, "the replay's events and order");
    }

    /// A report is counted when the model reads it, not only when the run ends: the totals of a run
    /// that is parked on a later round already hold the round it read.
    pub async fn a_report_is_counted_when_it_is_read(store: DynStore) {
        let rig = Rig::new().holding(1);
        rig.child_mock
            .push_response(answer_with("first", 100, 10))
            .push_text("second");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let (a, b) = (child_run_id(parent, "c1"), child_run_id(parent, "c3"));
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![read_call("c2", a, true)])
            .push_tool_calls(vec![start_call("c3", false)])
            .push_tool_calls(vec![read_call("c4", b, true)])
            .push_text("both read");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the second round").await;
        let parked = wait_for(&rt, parent, "parked on the second round", |v| {
            matches!(
                serde_json::from_value::<Conversation>(v.state.clone())
                    .expect("the head is a Conversation")
                    .pending_wait,
                Some(PendingWait::Session(ref wait)) if wait.call_id == "c4"
            )
        })
        .await;
        let state = conversation(&rt, &parked).await;
        assert_eq!(
            tokens(&state),
            (100, 10),
            "the first round is counted, once read"
        );
        assert_eq!(
            state.rounds_started,
            vec!["c3".to_owned()],
            "the second is still owed"
        );
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        assert_eq!(tokens(&state), (100, 10));
        assert!(state.rounds_started.is_empty());
    }

    /// The cancel of the parent closes a session that was not kept open, as it leaves a kept-open
    /// one idle: nothing more can be sent to it.
    pub async fn cancelling_the_parent_closes_a_session_that_was_not_kept_open(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("never said");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let first = rig.start(&rt, &conv).await;
        let session = child_run_id(first, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_text("started");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, first).await;
        rt.cancel(first, "the person stopped it").await.unwrap();
        wait_for(&rt, session, "the round to be cancelled", |v| {
            v.status == RunStatus::Failed
        })
        .await;
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].state, SessionState::Closed);
        rig.parent_mock
            .push_tool_calls(vec![send_call("d1", session, "carry on")])
            .push_text("refused");
        let second = rig.start(&rt, &conv).await;
        wait_done(&rt, second).await;
        let results = tool_results(&state_of(&rt, second).await);
        let (_, refusal, is_error) = result_of(&results, "d1");
        assert!(*is_error && refusal.contains("is closed"), "{refusal}");
        rig.child_gate.release.notify_one();
        worker.stop().await;
    }

    // -----------------------------------------------------------------------
    // Limits, idle sessions and cancel (ADR 0045, slice 4)
    // -----------------------------------------------------------------------

    /// A `config` on `subagent_start` is held to the subagent's bounds by `admit`: above one the
    /// start is refused in words naming the option, and nothing runs; an unknown option is refused;
    /// a config within them is recorded in the session's header and says what the round runs with.
    pub async fn a_start_config_beyond_the_bounds_is_refused_and_one_within_is_recorded(
        store: DynStore,
    ) {
        let rig = Rig::new();
        rig.child_mock.push_text("round one says 1");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let start = |id: &str, config: Value| {
            call(
                id,
                "subagent_start",
                json!({"agent": "helper", "description": "look at it", "prompt": "do the work",
                       "keep_open": true, "config": config}),
            )
        };
        let session = child_run_id(parent, "ok");
        rig.parent_mock
            .push_tool_calls(vec![start("over", json!({"max_turns": 51}))])
            .push_tool_calls(vec![start("zero", json!({"max_output_tokens": 0}))])
            .push_tool_calls(vec![start("rounds", json!({"max_rounds": 21}))])
            .push_tool_calls(vec![start("unknown", json!({"max_turn": 3}))])
            .push_tool_calls(vec![start("ok", json!({"max_turns": 3, "time_limit": 5}))])
            .push_tool_calls(vec![read_call("r", session, true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        let view = session_until(&rt, &conv, session, |v| v.state == SessionState::Idle).await;
        worker.stop().await;

        let results = tool_results(&state_of(&rt, parent).await);
        for (id, words) in [
            ("over", "config.max_turns is 51; at most 50"),
            ("zero", "config.max_output_tokens is 0"),
            ("rounds", "config.max_rounds is 21; at most 20"),
            ("unknown", "config.max_turn is not an option"),
        ] {
            let (_, text, is_error) = result_of(&results, id);
            assert!(*is_error && text.contains(words), "{id}: {text}");
        }
        assert_eq!(
            rig.child_mock.requests().len(),
            1,
            "only the admitted start ran a round"
        );
        let config = view.header.expect("a header").config.expect("a config");
        assert_eq!(config.max_turns, Some(3));
        assert_eq!(config.time_limit, Some(5));
        assert_eq!(config.max_tool_calls, None, "nothing is filled in");
    }

    /// The listing row and the head of a read show the session's config, compact and in the
    /// option's own name, and show nothing for a session that has none (ADR 0054 decision 3).
    pub async fn list_and_read_show_the_sessions_config_and_nothing_without_one(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("one says 1");
        rig.child_mock.push_text("two says 2");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let start = |id: &str, extra: Value| {
            let mut args = json!({"agent": "helper", "description": id, "prompt": "do the work",
                                  "keep_open": true});
            if !extra.is_null() {
                args["config"] = extra;
            }
            call(id, "subagent_start", args)
        };
        let configured = child_run_id(parent, "configured");
        let plain = child_run_id(parent, "plain");
        rig.parent_mock
            .push_tool_calls(vec![start(
                "configured",
                json!({"max_turns": 3, "time_limit": 5}),
            )])
            .push_tool_calls(vec![start("plain", Value::Null)])
            .push_tool_calls(vec![read_call("r1", configured, true)])
            .push_tool_calls(vec![read_call("r2", plain, true)])
            .push_tool_calls(vec![call("l", "subagent_list", json!({}))])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;

        let results = tool_results(&state_of(&rt, parent).await);
        let (_, one, _) = result_of(&results, "r1");
        assert!(
            one.contains("config: max_turns 3, time_limit 5"),
            "the read says the config: {one}"
        );
        let (_, two, _) = result_of(&results, "r2");
        assert!(!two.contains("config"), "no config, nothing said: {two}");
        let (_, list, _) = result_of(&results, "l");
        let row = |id: RunId| {
            list.lines()
                .find(|l| l.starts_with(&id.to_string()))
                .unwrap_or_else(|| panic!("a row for {id}: {list}"))
        };
        assert!(
            row(configured).ends_with("config: max_turns 3, time_limit 5"),
            "the row says the config: {}",
            row(configured)
        );
        assert!(!row(plain).contains("config"), "{}", row(plain));
    }

    /// A remote subagent takes only `time_limit` and `max_rounds` (ADR 0054 decision 4): any other
    /// option is refused by name, since nothing would enforce it, and nothing starts.
    pub async fn a_remote_subagent_refuses_every_option_but_time_limit_and_max_rounds(
        store: DynStore,
    ) {
        let _far = FAR_SUITE.lock().await;
        let rig = Rig::new();
        let far_mock = Arc::new(MockModel::new());
        far_mock.push_text("the far answer");
        let far_model: DynModel = far_mock.clone();
        let far = LlmAgent::builder("far", far_model, "m").build();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig
            .builder(&store, "w")
            .agent(parent_agent.clone())
            .agent(child_agent)
            .agent(far)
            .build();
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let start = |id: &str, config: Value| {
            call(
                id,
                "subagent_start",
                json!({"agent": "far", "description": "d", "prompt": "p", "config": config}),
            )
        };
        rig.parent_mock
            .push_tool_calls(vec![start("turns", json!({"max_turns": 5}))])
            .push_tool_calls(vec![start("ok", json!({"time_limit": 5}))])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let (_, text, is_error) = result_of(&results, "turns");
        assert!(
            *is_error && text.contains("config.max_turns is not an option of a remote subagent"),
            "{text}"
        );
        let (_, text, is_error) = result_of(&results, "ok");
        assert!(!*is_error, "{text}");
        let listed = rt.list_sessions(&conv, &["far"], 0, 10).await.unwrap();
        assert_eq!(
            listed.sessions.len(),
            1,
            "only the admitted start opened one"
        );
    }

    /// A `report_schema` is held to ADR 0054 decision 4 at the start: an outside `$ref`, one over
    /// 16 KiB, a schema that does not compile and a value that is no object are each refused naming
    /// the option, and nothing runs; a good one is recorded in the header, shown by a read, and
    /// the round's report is the answer that matches it.
    pub async fn a_report_schema_is_refused_at_start_when_it_cannot_be_enforced_and_recorded_when_it_can(
        store: DynStore,
    ) {
        let rig = Rig::new();
        rig.child_mock.push_text(r#""round one says 1""#);
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let start = |id: &str, schema: Value| {
            call(
                id,
                "subagent_start",
                json!({"agent": "helper", "description": "look at it", "prompt": "do the work",
                       "keep_open": true, "config": {"report_schema": schema}}),
            )
        };
        let session = child_run_id(parent, "ok");
        rig.parent_mock
            .push_tool_calls(vec![start(
                "outside",
                json!({"properties": {"a": {"$ref": "https://example.com/a.json"}}}),
            )])
            .push_tool_calls(vec![start(
                "big",
                json!({"description": "x".repeat(17 * 1024)}),
            )])
            .push_tool_calls(vec![start("broken", json!({"type": "no-such-type"}))])
            .push_tool_calls(vec![start("scalar", json!("a string"))])
            .push_tool_calls(vec![start("ok", json!({"type": "string"}))])
            .push_tool_calls(vec![read_call("r", session, true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        let view = session_until(&rt, &conv, session, |v| v.state == SessionState::Idle).await;
        worker.stop().await;

        let results = tool_results(&state_of(&rt, parent).await);
        for (id, words) in [
            ("outside", "refer only to itself"),
            ("big", "at most 16384 (16 KiB)"),
            ("broken", "draft 2020-12 that compiles"),
            (
                "scalar",
                "config.report_schema must be a JSON Schema, an object",
            ),
        ] {
            let (_, text, is_error) = result_of(&results, id);
            assert!(
                *is_error && text.contains("config.report_schema") && text.contains(words),
                "{id}: {text}"
            );
        }
        assert_eq!(
            rig.child_mock.requests().len(),
            1,
            "only the admitted start ran a round"
        );
        let config = view.header.expect("a header").config.expect("a config");
        assert_eq!(config.report_schema, Some(json!({"type": "string"})));
        let (_, read, is_error) = result_of(&results, "r");
        assert!(!*is_error, "{read}");
        assert!(read.contains("config: report_schema set"), "{read}");
        assert!(read.contains("report: done"), "{read}");
        assert!(read.contains("round one says 1"), "{read}");
    }

    /// A remote subagent refuses a `report_schema` by name: its loop is another system's, and
    /// nothing would check the answer.
    pub async fn a_remote_subagent_refuses_a_report_schema(store: DynStore) {
        let _far = FAR_SUITE.lock().await;
        let rig = Rig::new();
        let far_mock = Arc::new(MockModel::new());
        far_mock.push_text("the far answer");
        let far_model: DynModel = far_mock.clone();
        let far = LlmAgent::builder("far", far_model, "m").build();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig
            .builder(&store, "w")
            .agent(parent_agent.clone())
            .agent(child_agent)
            .agent(far)
            .build();
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        rig.parent_mock
            .push_tool_calls(vec![call(
                "schema",
                "subagent_start",
                json!({"agent": "far", "description": "d", "prompt": "p",
                       "config": {"report_schema": {"type": "string"}}}),
            )])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let (_, text, is_error) = result_of(&results, "schema");
        assert!(
            *is_error
                && text.contains("config.report_schema is not an option of a remote subagent"),
            "{text}"
        );
        let listed = rt.list_sessions(&conv, &["far"], 0, 10).await.unwrap();
        assert!(listed.sessions.is_empty(), "nothing was started");
    }

    /// A `skills` selection the model asks for reaches the header and the round's catalog, not
    /// only the guide's option list: `config_of` reads it, `admit` holds it to the skills the
    /// helper's folder selects, and the child's prompt offers only the names it kept (ADR 0054,
    /// slice 7). A name the folder does not select, and any selection on a remote subagent, are
    /// refused by name and nothing starts.
    pub async fn a_start_with_skills_narrows_the_sessions_catalog(store: DynStore) {
        let rig = Rig::new().with_helper_skills(&["alpha", "beta"]);
        rig.child_mock.push_text("the child answer");
        let far_mock = Arc::new(MockModel::new());
        far_mock.push_text("the far answer");
        let far_model: DynModel = far_mock.clone();
        let far = LlmAgent::builder("far", far_model, "m").build();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig
            .builder(&store, "w")
            .agent(parent_agent.clone())
            .agent(child_agent)
            .agent(far)
            .build();
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "ok");
        rig.parent_mock
            .push_tool_calls(vec![
                call(
                    "far",
                    "subagent_start",
                    json!({"agent": "far", "description": "d", "prompt": "p",
                           "config": {"skills": ["alpha"]}}),
                ),
                start_call_with_config("unlisted", true, json!({"skills": ["gamma"]})),
                start_call_with_config("ok", true, json!({"skills": ["alpha"]})),
            ])
            .push_tool_calls(vec![read_call("r", session, true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        let view = session_until(&rt, &conv, session, |v| v.state == SessionState::Idle).await;
        worker.stop().await;

        let results = tool_results(&state_of(&rt, parent).await);
        let (_, text, is_error) = result_of(&results, "far");
        assert!(
            *is_error && text.contains("config.skills is not an option of a remote subagent"),
            "{text}"
        );
        let (_, text, is_error) = result_of(&results, "unlisted");
        assert!(
            *is_error
                && text.contains(
                    "config.skills has \"gamma\", which is not one of the skills this agent \
                     selects: alpha, beta"
                ),
            "{text}"
        );
        let (_, text, is_error) = result_of(&results, "ok");
        assert!(!*is_error, "{text}");

        // The selection is in the header, and a read says it.
        let config = view.header.expect("a header").config.expect("a config");
        assert_eq!(config.skills, Some(vec!["alpha".to_owned()]));
        let (_, read, is_error) = result_of(&results, "r");
        assert!(!*is_error, "{read}");
        assert!(read.contains("config: skills alpha"), "{read}");
        assert!(read.contains("report: done"), "{read}");
        assert!(read.contains("the child answer"), "{read}");

        // And the round the session ran was offered that name alone.
        let requests = rig.child_mock.requests();
        assert_eq!(requests.len(), 1, "only the admitted start ran a round");
        let system = requests[0].system.clone().unwrap_or_default();
        // The catalog of the admitted skill, after the sentence about `after_previous` every agent
        // above a parallel limit of one is sent.
        assert_eq!(
            system,
            format!(
                "{}\n\ncatalog: alpha",
                adam_llm_agent::AFTER_PREVIOUS_INSTRUCTION
            )
        );
        assert!(!system.contains("beta"), "{system}");
    }

    /// A value of the wrong type is refused naming its option and never echoing what was written.
    pub async fn a_config_value_of_the_wrong_type_is_refused_naming_the_option(store: DynStore) {
        let rig = Rig::new();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let start = |id: &str, config: Value| {
            call(
                id,
                "subagent_start",
                json!({"agent": "helper", "description": "d", "prompt": "p", "config": config}),
            )
        };
        let long = "x".repeat(5_000);
        rig.parent_mock
            .push_tool_calls(vec![
                start("string", json!({"max_turns": long})),
                start("negative", json!({"max_tool_calls": -1})),
                start("fraction", json!({"time_limit": 1.5})),
                start("huge", json!({"max_rounds": 4_294_967_296_u64})),
            ])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        for (id, option) in [
            ("string", "max_turns"),
            ("negative", "max_tool_calls"),
            ("fraction", "time_limit"),
            ("huge", "max_rounds"),
        ] {
            let (_, text, is_error) = result_of(&results, id);
            assert!(
                *is_error && text.contains(&format!("config.{option} must be a positive integer")),
                "{id}: {text}"
            );
            assert!(!text.contains("xxxx"), "{id}: the value is never echoed");
        }
        assert!(rig.child_mock.requests().is_empty(), "nothing started");
    }

    /// Round 2 copies the session's config and **clamps it to the bounds of that moment** (ADR 0054
    /// decision 3), and it is the clamped `time_limit` that its deadline is. The header here holds
    /// values a deployment that lowered its limits since would refuse (a person's session, as an
    /// older build wrote it): the bounds of the roster are the ones of now.
    pub async fn round_two_carries_the_config_clamped_to_the_bounds_of_now(store: DynStore) {
        let rig = Rig::new().holding(1);
        rig.child_mock
            .push_text("round one says 1")
            .push_text("never said");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        rig.parent_mock.push_text("first task");
        let first = rig.start(&rt, &conv).await;
        let worker = spawn_worker(&rt);
        wait_done(&rt, first).await;
        let mut asked = adam_runtime::SessionConfig::default();
        asked.max_turns = Some(150);
        asked.max_tool_calls = Some(400);
        asked.max_output_tokens = Some(9_000);
        asked.context_window = Some(100_000);
        asked.max_parallel_tool_calls = Some(30);
        asked.time_limit = Some(90);
        asked.max_rounds = Some(50);
        let session = start_persons_round_with(&rt, &rig, &conv, "asked", Some(asked)).await;
        // Round one is unclamped: it is the header as it was written.
        wait_done(&rt, session).await;
        let view = rt.session_view(&conv, session).await.unwrap().unwrap();
        assert_eq!(view.header.unwrap().config.unwrap().max_turns, Some(150));

        rig.parent_mock
            .push_tool_calls(vec![send_call("s1", session, "more")])
            .push_tool_calls(vec![read_call("r1", session, true)])
            .push_text("sent");
        let second = rt
            .start_continuing(&rig.parent_name, user_message("second"), Some(&conv), first)
            .await
            .unwrap();
        reached(&rig.child_gate.reached, "round two's model call").await;
        let view = rt.session_view(&conv, session).await.unwrap().unwrap();
        assert_eq!(view.round, 2);
        let config = view.header.expect("a header").config.expect("a config");
        let got = (
            config.max_turns,
            config.max_tool_calls,
            config.max_output_tokens,
            config.context_window,
            config.max_parallel_tool_calls,
            config.time_limit,
            config.max_rounds,
        );
        assert_eq!(
            got,
            (
                Some(50),
                Some(200),
                Some(4_096),
                // No model window is known, so the ask stands.
                Some(100_000),
                Some(10),
                Some(30),
                Some(20),
            ),
            "each option is the bound of now, and none is raised"
        );
        // The deadline of the round is the clamped 30 minutes, not the 90 the header held.
        wait_waiting_on_a_session(&rt, second).await;
        rig.clock.advance(Duration::from_secs(31 * 60));
        let clock = rig.clock.clone();
        let ticker = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(15)).await;
                clock.advance(Duration::from_secs(61));
            }
        });
        wait_done(&rt, second).await;
        ticker.abort();
        rig.child_gate.release.notify_one();
        worker.stop().await;
        let results = tool_results(&state_of(&rt, second).await);
        let (_, report, _) = result_of(&results, "r1");
        assert!(
            report.contains("time limit: the run did not finish within 30 min"),
            "{report}"
        );
    }

    /// The names of the tools a model request offers.
    fn offered(request: &ModelRequest) -> Vec<String> {
        request.tools.iter().map(|t| t.name.clone()).collect()
    }

    /// A session started with `tools: ["read_file"]` is **not shown** `write_file` and a call to it
    /// is refused without running it, and `read_output` stays offered (ADR 0054 slice 3). A session
    /// with no config sees every tool it always did.
    pub async fn a_hidden_tool_is_not_offered_and_a_call_to_it_is_refused_unrun(store: DynStore) {
        let (rig, ran) = Rig::new().with_child_tools();
        // The narrowed session calls the hidden tool, then ends; the plain one calls both.
        rig.child_mock
            .push_tool_calls(vec![call("w", "write_file", json!({}))])
            .push_text("narrowed done")
            .push_tool_calls(vec![
                call("r", "read_file", json!({})),
                call("w", "write_file", json!({})),
            ])
            .push_text("plain done");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let narrowed = child_run_id(parent, "narrowed");
        let plain = child_run_id(parent, "plain");
        let start = |id: &str, extra: Value| {
            let mut args = json!({"agent": "helper", "description": "look at it",
                                  "prompt": "do the work"});
            if !extra.is_null() {
                args["config"] = extra;
            }
            call(id, "subagent_start", args)
        };
        rig.parent_mock
            .push_tool_calls(vec![start("narrowed", json!({"tools": ["read_file"]}))])
            .push_tool_calls(vec![read_call("r1", narrowed, true)])
            .push_tool_calls(vec![start("plain", Value::Null)])
            .push_tool_calls(vec![read_call("r2", plain, true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;

        let requests = rig.child_mock.requests();
        assert_eq!(requests.len(), 4, "two turns per session");
        let names = |i: usize| {
            let mut names = offered(&requests[i]);
            names.sort();
            names
        };
        assert_eq!(
            names(0),
            ["current_time", "read_file", "read_output"],
            "the allow-list leaves `write_file` out of the request, and `read_output` and \
             `current_time` stay"
        );
        assert_eq!(
            names(1),
            ["current_time", "read_file", "read_output"],
            "and on every turn"
        );
        let all = ["current_time", "read_file", "read_output", "write_file"];
        assert_eq!(names(2), all, "a session with no config sees every tool");
        let results = tool_results(&state_of(&rt, narrowed).await);
        let (_, refusal, is_error) = result_of(&results, "w");
        assert!(
            *is_error && refusal.contains("`write_file` is not offered to this session"),
            "{refusal}"
        );
        assert!(refusal.contains("Do not look for another way"), "{refusal}");
        let results = tool_results(&state_of(&rt, plain).await);
        assert!(!result_of(&results, "w").2, "the plain session may write");
        assert_eq!(
            ran.get(),
            ["read_file", "write_file"],
            "the refused call ran nothing: only the plain session's two calls ran"
        );
    }

    /// The narrowing holds on an agent that has a tool source too: a source's tool is hidden from the
    /// request and refused unrun like the agent's own, and a session with no config is offered it.
    pub async fn a_sources_tool_is_narrowed_like_the_agents_own(store: DynStore) {
        let (rig, _ran) = Rig::new().with_child_tools();
        let (rig, source_ran) = rig.with_child_source();
        rig.child_mock
            .push_tool_calls(vec![call("x", "extra_tool", json!({}))])
            .push_text("narrowed done")
            .push_text("plain done");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let narrowed = child_run_id(parent, "narrowed");
        let plain = child_run_id(parent, "plain");
        rig.parent_mock
            .push_tool_calls(vec![call(
                "narrowed",
                "subagent_start",
                json!({"agent": "helper", "description": "d", "prompt": "p",
                       "config": {"deny_tools": ["extra_*"]}}),
            )])
            .push_tool_calls(vec![read_call("r1", narrowed, true)])
            .push_tool_calls(vec![start_call("plain", false)])
            .push_tool_calls(vec![read_call("r2", plain, true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let requests = rig.child_mock.requests();
        assert!(
            !offered(&requests[0]).contains(&"extra_tool".to_owned()),
            "{:?}",
            offered(&requests[0])
        );
        assert!(offered(&requests[2]).contains(&"extra_tool".to_owned()));
        let results = tool_results(&state_of(&rt, narrowed).await);
        let (_, refusal, is_error) = result_of(&results, "x");
        assert!(
            *is_error && refusal.contains("`extra_tool` is not offered"),
            "{refusal}"
        );
        assert!(
            source_ran.read(|state| state.is_empty()),
            "the source ran nothing"
        );
    }

    /// `deny_tools` is applied after `tools`: a tool both lists name is hidden, and a pattern in
    /// either list selects what it matches.
    pub async fn deny_tools_wins_over_tools_and_a_pattern_selects(store: DynStore) {
        let (rig, ran) = Rig::new().with_child_tools();
        rig.child_mock
            .push_tool_calls(vec![call("w", "write_file", json!({}))])
            .push_text("done");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![call(
                "c1",
                "subagent_start",
                json!({"agent": "helper", "description": "look at it", "prompt": "do the work",
                       "config": {"tools": ["read_*", "write_file"],
                                  "deny_tools": ["write_*"]}}),
            )])
            .push_tool_calls(vec![read_call("r", session, true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let mut names = offered(&rig.child_mock.requests()[0]);
        names.sort();
        assert_eq!(
            names,
            ["current_time", "read_file", "read_output"],
            "the deny-list won"
        );
        let results = tool_results(&state_of(&rt, session).await);
        assert!(result_of(&results, "w").2);
        assert!(ran.read(|state| state.is_empty()), "nothing ran");
    }

    /// Round 2 writes the key again, from the config the header carries (clamped): a send's round
    /// narrows its tools like round 1, and a session with no config writes an empty value.
    pub async fn round_two_carries_the_tools_its_config_narrows(store: DynStore) {
        let (rig, _ran) = Rig::new().with_child_tools();
        rig.child_mock.push_text("one").push_text("two");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![call(
                "c1",
                "subagent_start",
                json!({"agent": "helper", "description": "look at it", "prompt": "do the work",
                       "keep_open": true,
                       "config": {"tools": ["read_file"], "deny_tools": ["write_*"]}}),
            )])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![send_call("c3", session, "again")])
            .push_tool_calls(vec![read_call("c4", session, true)])
            .push_text("ok");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        let second = list.sessions[0].latest_run;
        assert_ne!(second, session);
        for run in [session, second] {
            let c = state_of(&rt, run).await;
            assert_eq!(
                c.context.get(adam_llm_agent::SESSION_TOOLS_CONTEXT_KEY),
                Some(&json!({"tools": ["read_file"], "denyTools": ["write_*"]})),
                "{run}"
            );
        }
        let requests = rig.child_mock.requests();
        assert_eq!(requests.len(), 2);
        for request in &requests {
            let mut names = offered(request);
            names.sort();
            assert_eq!(names, ["current_time", "read_file", "read_output"]);
        }
    }

    /// A session with no config (or a config that sets neither list) carries an empty value, never
    /// another round's, and a child of the round does not inherit the key.
    pub async fn a_session_without_tools_carries_an_empty_value(store: DynStore) {
        let (rig, _ran) = Rig::new().with_child_tools();
        rig.child_mock.push_text("one");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_text("ok");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let c = state_of(&rt, session).await;
        assert_eq!(
            c.context.get(adam_llm_agent::SESSION_TOOLS_CONTEXT_KEY),
            Some(&json!({}))
        );
        assert!(
            !adam_llm_agent::PROTECTED_CONTEXT_KEYS
                .contains(&adam_llm_agent::SESSION_TOOLS_CONTEXT_KEY),
            "a child of a session must not inherit its narrowing"
        );
    }

    /// Bad `tools` and `deny_tools` are refused in words naming the option, and a remote subagent
    /// takes neither.
    pub async fn a_bad_tools_list_is_refused_and_a_remote_subagent_takes_none(store: DynStore) {
        let rig = Rig::new();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let start = |id: &str, agent: &str, config: Value| {
            call(
                id,
                "subagent_start",
                json!({"agent": agent, "description": "d", "prompt": "p", "config": config}),
            )
        };
        let too_many: Vec<String> = (0..33).map(|n| format!("t{n}")).collect();
        rig.parent_mock
            .push_tool_calls(vec![start("str", "helper", json!({"tools": "read_file"}))])
            .push_tool_calls(vec![start("num", "helper", json!({"deny_tools": [1]}))])
            .push_tool_calls(vec![start("blank", "helper", json!({"tools": ["a", " "]}))])
            .push_tool_calls(vec![start("many", "helper", json!({"tools": too_many}))])
            .push_tool_calls(vec![start("far", "far", json!({"tools": ["a"]}))])
            .push_tool_calls(vec![start("far2", "far", json!({"deny_tools": ["a"]}))])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        for (id, words) in [
            ("str", "config.tools must be a list of tool names"),
            ("num", "config.deny_tools must be a list of tool names"),
            ("blank", "config.tools must be a list of tool names"),
            ("many", "config.tools has 33 entries; at most 32"),
            ("far", "config.tools is not an option of a remote subagent"),
            (
                "far2",
                "config.deny_tools is not an option of a remote subagent",
            ),
        ] {
            let (_, text, is_error) = result_of(&results, id);
            assert!(*is_error && text.contains(words), "{id}: {text}");
        }
        assert!(rig.child_mock.requests().is_empty(), "nothing started");
    }

    /// The listing row and the head of a read say the lists: `tools read_file, *`.
    pub async fn list_and_read_show_the_tools_a_session_narrows(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("one says 1");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![call(
                "c1",
                "subagent_start",
                json!({"agent": "helper", "description": "d", "prompt": "p", "keep_open": true,
                       "config": {"tools": ["read_file", "*"], "deny_tools": ["write_file"]}}),
            )])
            .push_tool_calls(vec![read_call("r1", session, true)])
            .push_tool_calls(vec![call("l1", "subagent_list", json!({}))])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let read = &result_of(&results, "r1").1;
        assert!(
            read.contains("config: tools read_file, *, deny_tools write_file"),
            "{read}"
        );
        assert!(
            result_of(&results, "l1")
                .1
                .contains("config: tools read_file, *, deny_tools write_file"),
            "{}",
            result_of(&results, "l1").1
        );
    }

    /// A session's own `time_limit` is the deadline of its rounds, under the folder's: 5 minutes
    /// of a 30-minute folder fails at 6, and the folder's own 30 is no longer the limit.
    pub async fn a_sessions_time_limit_is_the_deadline_of_its_round(store: DynStore) {
        let mut rig = Rig::new().holding(0);
        rig.within = Some(Duration::from_secs(30 * 60));
        rig.child_mock.push_text("never said");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![call(
                "c1",
                "subagent_start",
                json!({"agent": "helper", "description": "look at it", "prompt": "do the work",
                       "keep_open": true, "config": {"time_limit": 5}}),
            )])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_text("it ran out of time");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rig.clock.advance(Duration::from_secs(6 * 60));
        let clock = rig.clock.clone();
        let ticker = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(15)).await;
                clock.advance(Duration::from_secs(61));
            }
        });
        wait_done(&rt, parent).await;
        ticker.abort();
        rig.child_gate.release.notify_one();
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let (_, report, _) = result_of(&results, "c2");
        assert!(
            report.contains("time limit: the run did not finish within 5 min"),
            "{report}"
        );
    }

    /// A session's own `max_rounds` is enforced by `subagent_send`, below the deployment's 20, and
    /// a header that holds more than the bounds allow is held to the bounds: the check reads the
    /// clamped copy.
    pub async fn a_sessions_own_max_rounds_is_enforced_by_a_send(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock
            .push_text("round one says 1")
            .push_text("round two says 2")
            .push_text("round three says 3");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        let start = call(
            "c1",
            "subagent_start",
            json!({"agent": "helper", "description": "look at it", "prompt": "do the work",
                   "keep_open": true, "config": {"max_rounds": 2}}),
        );
        rig.parent_mock
            .push_tool_calls(vec![start])
            .push_tool_calls(vec![read_call("r1", session, true)])
            .push_tool_calls(vec![send_call("s2", session, "round two")])
            .push_tool_calls(vec![read_call("r2", session, true)])
            .push_tool_calls(vec![send_call("s3", session, "round three")])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        assert!(
            !result_of(&results, "s2").2,
            "{:?}",
            result_of(&results, "s2")
        );
        let (_, words, is_error) = result_of(&results, "s3");
        assert!(
            *is_error && words.contains("has had 2 rounds"),
            "the session's own limit of 2, not the deployment's 20: {words}"
        );
        assert_eq!(rig.child_mock.requests().len(), 2, "no third round ran");
    }

    /// Each limit refuses in words: `max_working` on a start and on a send that would start a
    /// round (and never on a steer into a working round), `max_open` on a start, `max_rounds` on a
    /// send and not on a close.
    pub async fn each_limit_refuses_in_words(store: DynStore) {
        let mut rig = Rig::new().holding(1);
        rig.limits = Some(SessionLimits::new(2, 1, 2).unwrap());
        for text in ["a0", "a1", "a1 again", "a2", "a2 again"] {
            rig.child_mock.push_text(text);
        }
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let (s0, s1) = (child_run_id(parent, "c0"), child_run_id(parent, "c1"));
        for calls in [
            vec![start_call("c0", true)],
            vec![read_call("r0", s0, true)],
            vec![start_call("c1", true)],
            vec![send_call("m0", s0, "more")],
            vec![send_call("st", s1, "steer")],
            vec![start_call("c2", true)],
            vec![read_call("r1", s1, true)],
            vec![start_call("c3", true)],
            vec![close_call("x0", s0, false)],
            vec![send_call("n2", s1, "round two")],
            vec![read_call("r2", s1, true)],
            vec![send_call("n3", s1, "round three")],
            vec![close_call("x1", s1, false)],
        ] {
            rig.parent_mock.push_tool_calls(calls);
        }
        rig.parent_mock.push_text("done").push_text("done again");
        let worker = spawn_worker(&rt);
        // The second round is held in its model call, so it works while the parent refuses; the
        // parent parks at `r1`, after every refusal.
        reached(&rig.child_gate.reached, "the second round's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;

        let results = tool_results(&state_of(&rt, parent).await);
        let text = |id: &str| result_of(&results, id).clone();
        for id in ["m0", "c2"] {
            let (_, words, is_error) = text(id);
            assert!(
                is_error && words.contains("1 subagent rounds are already working"),
                "{id}: {words}"
            );
        }
        let (_, steered, is_error) = text("st");
        assert!(
            !is_error,
            "a steer into a working round starts none: {steered}"
        );
        let (_, words, is_error) = text("c3");
        assert!(is_error && words.contains("2 open sessions"), "{words}");
        assert_eq!(as_json(&text("x0").1)["state"], "closed");
        assert!(!text("n2").2, "{:?}", text("n2"));
        let (_, words, is_error) = text("n3");
        assert!(is_error && words.contains("2 rounds"), "{words}");
        assert_eq!(
            as_json(&text("x1").1)["state"],
            "closed",
            "a close is never refused"
        );
    }

    /// A round that only closes a session works for no one: it calls no model and ends by itself, so
    /// it does not count against `max_working`. The child's worker is stopped after round 1, so the
    /// closing round stays open and the test does not race its claim.
    async fn a_closing_round_is_not_counted_as_working(store: DynStore, then_start: bool) {
        let (mut rig, gate) = Rig::new().holding_parent(4);
        rig.limits = Some(SessionLimits::new(4, 1, 20).unwrap());
        rig.child_mock.push_text("a0").push_text("a1");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let (front, back) = (
            rig.front(&store, &parent_agent),
            rig.back(&store, &child_agent),
        );
        let parent = rig.start(&front, &conv_id()).await;
        let (s0, s1) = (child_run_id(parent, "c0"), child_run_id(parent, "c1"));
        for calls in [
            vec![start_call("c0", true)],
            vec![read_call("r0", s0, true)],
            vec![start_call("c1", true)],
            vec![read_call("r1", s1, true)],
            vec![close_call("x0", s0, false)],
            vec![if then_start {
                start_call("next", true)
            } else {
                send_call("next", s1, "more")
            }],
        ] {
            rig.parent_mock.push_tool_calls(calls);
        }
        rig.parent_mock.push_text("done").push_text("done again");
        let (front_worker, back_worker) = (spawn_worker(&front), spawn_worker(&back));
        reached(&gate.reached, "the parent's call before the close").await;
        back_worker.stop().await;
        gate.release.notify_one();
        wait_waiting_on_a_session(&front, parent).await;
        let results = tool_results(&state_of(&front, parent).await);
        let (_, text, is_error) = result_of(&results, "x0");
        assert!(!*is_error, "{text}");
        let (_, text, is_error) = result_of(&results, "next");
        assert!(
            !*is_error,
            "the closing round of the session just closed is no working round: {text}"
        );
        front_worker.stop().await;
    }

    pub async fn a_close_then_a_start_is_not_refused_by_the_closing_round(store: DynStore) {
        a_closing_round_is_not_counted_as_working(store, true).await;
    }

    pub async fn a_close_then_a_send_is_not_refused_by_the_closing_round(store: DynStore) {
        a_closing_round_is_not_counted_as_working(store, false).await;
    }

    /// A kept-open session nobody has written to for the idle TTL reads closed: a send is refused
    /// as to a closed session and says why, and the session no longer counts toward `max_open`.
    pub async fn an_idle_expired_session_refuses_a_send_as_closed(store: DynStore) {
        let mut rig = Rig::new();
        rig.limits = Some(SessionLimits::new(1, 1, 20).unwrap());
        rig.idle_ttl = Some(Duration::from_secs(3600));
        rig.child_mock.push_text("a0").push_text("a1");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let first = rig.start(&rt, &conv).await;
        let session = child_run_id(first, "c0");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c0", true)])
            .push_tool_calls(vec![read_call("r0", session, true)])
            .push_text("one");
        let worker = spawn_worker(&rt);
        wait_done(&rt, first).await;
        let listed = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(listed.sessions[0].state, SessionState::Idle);

        rig.clock.advance(Duration::from_secs(2 * 3600));
        rig.parent_mock
            .push_tool_calls(vec![call("l0", "subagent_list", json!({}))])
            .push_tool_calls(vec![send_call("d0", session, "back")])
            .push_tool_calls(vec![start_call("c1", true)])
            .push_text("two")
            .push_text("two, and it reported");
        let second = rt
            .start_continuing(&rig.parent_name, user_message("again"), Some(&conv), first)
            .await
            .unwrap();
        wait_done(&rt, second).await;
        worker.stop().await;

        let results = tool_results(&state_of(&rt, second).await);
        assert!(
            result_of(&results, "l0").1.contains("closed"),
            "{results:?}"
        );
        let (_, words, is_error) = result_of(&results, "d0");
        assert!(
            *is_error && words.contains("is closed") && words.contains("idle"),
            "{words}"
        );
        assert!(
            !result_of(&results, "c1").2,
            "an expired session frees its place under max_open"
        );
    }

    /// The report of a round nobody has been told of stays due when its session has since
    /// expired: it is told once, by the next task's first model call, and not again.
    pub async fn an_expired_sessions_report_is_still_told_once(store: DynStore) {
        let mut rig = Rig::new();
        rig.idle_ttl = Some(Duration::from_secs(3600));
        rig.child_mock.push_text("the person's round says 9");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        rig.parent_mock.push_text("first task");
        let first = rig.start(&rt, &conv).await;
        let worker = spawn_worker(&rt);
        wait_done(&rt, first).await;
        let theirs = start_persons_round(&rt, &rig, &conv, "asked by a person").await;
        wait_done(&rt, theirs).await;
        rig.clock.advance(Duration::from_secs(2 * 3600));
        let listed = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert!(listed.sessions[0].idle_expired);
        assert_eq!(listed.sessions[0].state, SessionState::Closed);

        let next = |prior: RunId, text: &'static str| {
            let rt = rt.clone();
            let (name, conv) = (rig.parent_name.clone(), conv.clone());
            async move {
                rt.start_continuing(&name, user_message(text), Some(&conv), prior)
                    .await
                    .unwrap()
            }
        };
        rig.parent_mock.push_text("second task");
        let second = next(first, "second").await;
        wait_done(&rt, second).await;
        rig.parent_mock.push_text("third task");
        let third = next(second, "third").await;
        wait_done(&rt, third).await;
        worker.stop().await;

        let requests = rig.parent_mock.requests();
        assert_eq!(requests.len(), 3);
        let told = report_calls(&requests[1].messages);
        assert_eq!(told.len(), 1, "{:?}", requests[1].messages);
        assert_eq!(told[0].id, report_id(theirs));
        assert!(matches!(
            requests[1].messages.last(),
            Some(Message::Tool { content, .. }) if content.contains("round says 9")
        ));
        assert_eq!(
            report_calls(&requests[2].messages).len(),
            1,
            "not told again"
        );
        assert_eq!(state_of(&rt, third).await.reported_rounds, vec![theirs]);
    }

    /// A parent whose model fails for good stops the rounds it started.
    pub async fn a_parent_that_fails_stops_its_rounds(store: DynStore) {
        let rig = Rig::new().holding(0);
        rig.child_mock.push_text("never said");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_error(ModelError::Auth("bad key".into()));
        let worker = spawn_worker(&rt);
        wait_for(&rt, parent, "the parent to fail", |v| {
            v.status == RunStatus::Failed
        })
        .await;
        let round = wait_for(&rt, session, "the round to be cancelled", |v| {
            v.status == RunStatus::Failed
        })
        .await;
        assert_eq!(
            round.error.as_deref(),
            Some("cancelled: the parent run ended")
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.sessions[0].state, SessionState::Idle, "kept open");
        rig.child_gate.release.notify_one();
        worker.stop().await;
    }

    /// A cancelled parent frees the working slots: the next task starts a round under
    /// `max_working` 1.
    pub async fn a_cancel_frees_the_working_slots_for_the_next_task(store: DynStore) {
        let mut rig = Rig::new().holding(0);
        rig.limits = Some(SessionLimits::new(2, 1, 20).unwrap());
        rig.child_mock
            .push_text("never said")
            .push_text("c2 says 5");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let first = rig.start(&rt, &conv).await;
        let session = child_run_id(first, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_text("started");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, first).await;
        rt.cancel(first, "the person stopped it").await.unwrap();
        wait_for(&rt, session, "the round to be cancelled", |v| {
            v.status == RunStatus::Failed
        })
        .await;

        rig.parent_mock
            .push_tool_calls(vec![start_call("c2", true)])
            .push_text("started the second")
            .push_text("the second said 5");
        let second = rt
            .start_continuing(&rig.parent_name, user_message("again"), Some(&conv), first)
            .await
            .unwrap();
        wait_done(&rt, second).await;
        let results = tool_results(&state_of(&rt, second).await);
        let (_, started, is_error) = result_of(&results, "c2");
        assert!(
            !*is_error,
            "no slot is held by the cancelled round: {started}"
        );
        rig.child_gate.release.notify_one();
        worker.stop().await;
    }

    // -----------------------------------------------------------------------
    // Reports during a turn (ADR 0045, slice 3)
    // -----------------------------------------------------------------------

    /// A round that ends while the parent does something else is reported to the model by the
    /// next model call: a `subagent_read` call and its result are appended before the request, with
    /// no read by the model and no wait.
    pub async fn a_report_that_ends_mid_turn_reaches_the_next_model_call(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock.push_text("child says 42");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_response(answer_with("the helper said 42", 500, 5));
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, session).await;
        hold.release.notify_one();
        let done = wait_done(&rt, parent).await;
        worker.stop().await;
        assert_eq!(done.output.expect("output")["text"], "the helper said 42");

        let requests = rig.parent_mock.requests();
        assert_eq!(requests.len(), 3, "no wait, no extra call");
        let id = report_id(session);
        let sent = &requests[2].messages;
        let n = sent.len();
        match &sent[n - 2] {
            Message::Assistant { tool_calls, .. } => {
                assert_eq!(tool_calls.len(), 1);
                assert_eq!(tool_calls[0].name, "subagent_read");
                assert_eq!(tool_calls[0].id, id);
                assert_eq!(tool_calls[0].arguments["session"], session.to_string());
            }
            other => panic!("the report's call comes first: {other:?}"),
        }
        match &sent[n - 1] {
            Message::Tool {
                call_id,
                content,
                is_error,
                ..
            } => {
                assert_eq!(*call_id, id);
                assert!(!*is_error);
                assert!(content.contains("report: done"), "{content}");
                assert!(content.contains("child says 42"), "{content}");
                assert!(!content.contains("started by the person"), "{content}");
            }
            other => panic!("the report's result is last: {other:?}"),
        }
        let state = state_of(&rt, parent).await;
        assert_eq!(report_calls(&state.messages).len(), 1);
        assert_eq!(state.reported_rounds, vec![session]);
        assert!(
            !state
                .messages
                .iter()
                .flat_map(|m| m.tool_calls())
                .any(|c| c.id.starts_with("wait_")),
            "the report was not waited for"
        );
        // The report counted the round's tokens, as a read does.
        assert!(
            state.rounds_started.is_empty(),
            "{:?}",
            state.rounds_started
        );
        assert_eq!(state.turns, 3);
        // The call that was told the report counted the messages it was given, the report's two
        // included: the next estimate starts from them.
        let prompt = state.last_prompt.expect("the provider counted the prompt");
        assert_eq!(prompt.messages, n, "{prompt:?}");
        // Every session was closed when the report was told: the loop stops looking.
        assert!(!state.sessions_open);
    }

    /// Every request of a run that is told a report in the middle of a turn starts with the one
    /// before it, and the system and the tools are the same bytes: the report is only appended.
    pub async fn reports_during_a_turn_keep_the_prefix(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock.push_text("child says 42");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, session).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        assert!(state.shortenings.is_empty());
        let requests = rig.parent_mock.requests();
        assert_eq!(requests.len(), 3);
        for pair in requests.windows(2) {
            assert_eq!(
                serde_json::to_string(&(&pair[0].system, &pair[0].tools)).unwrap(),
                serde_json::to_string(&(&pair[1].system, &pair[1].tools)).unwrap(),
                "system and tools are the same bytes"
            );
            assert!(
                starts_with(&pair[1].messages, &pair[0].messages),
                "a request starts with the one before it:\n{:?}\n{:?}",
                pair[0].messages,
                pair[1].messages
            );
        }
        assert_eq!(report_calls(&requests[2].messages).len(), 1);
        // What the model was sent last is the history it now has.
        assert!(starts_with(&state.messages, &requests[2].messages));
    }

    /// A round that ends while the parent's last model call is out is not lost: the turn does not
    /// end on that answer. It is read from the store, as a round that still works is waited for.
    pub async fn a_report_during_the_final_model_call_reopens_the_turn(store: DynStore) {
        let (rig, parent_gate) = Rig::new().holding(0).holding_parent(1);
        rig.child_mock.push_text("child says 42");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_text("started it, and that is all")
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);
        reached(&parent_gate.reached, "the parent's last model call").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, session).await;
        parent_gate.release.notify_one();
        let done = wait_done(&rt, parent).await;
        worker.stop().await;
        assert_eq!(
            done.output.expect("output")["text"],
            "the helper said 42",
            "the run did not end on the answer the report missed"
        );
        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        let report = &result_of(&results, "wait_1").1;
        assert!(report.contains("child says 42"), "{report}");
        assert_eq!(rig.parent_mock.requests().len(), 3);
        assert_eq!(state.reported_rounds, vec![session]);
    }

    /// The notice that a round ended is a wake-up: when it is lost (the commit that would deliver
    /// it fails) the next model call finds the report in the store, with no timer.
    pub async fn a_report_is_found_in_the_store_when_its_notice_is_lost(store: DynStore) {
        let rig = Rig::new().with_hold();
        rig.child_mock.push_text("found without a notice");
        let hold = rig.hold.clone().unwrap();
        let (inner, dynamic) = faulty(store);
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let front = rig.front(&dynamic, &parent_agent);
        let back = rig.back(&dynamic, &child_agent);
        let parent = rig.start(&front, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("found it");
        let front_worker = spawn_worker(&front);
        reached(&hold.reached, "the parent's other work").await;
        // The commit that would deliver the notice to the parent fails.
        inner.fail_run(Method::CommitRun, parent, 1);
        let back_worker = spawn_worker(&back);
        let deadline = Instant::now() + Duration::from_secs(20);
        while inner.injected(Method::CommitRun) < 1 {
            assert!(Instant::now() < deadline, "the notice was never sent");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        wait_done(&back, session).await;
        back_worker.stop().await;
        assert_eq!(
            front.view(parent).await.unwrap().unwrap().pending_inbox,
            0,
            "the notice was lost"
        );
        hold.release.notify_one();
        let done = wait_done(&front, parent).await;
        front_worker.stop().await;
        assert_eq!(done.output.expect("output")["text"], "found it");
        let requests = rig.parent_mock.requests();
        assert_eq!(requests.len(), 3);
        assert!(
            matches!(
                requests[2].messages.last(),
                Some(Message::Tool { content, .. }) if content.contains("found without a notice")
            ),
            "{:?}",
            requests[2].messages.last()
        );
    }

    /// A parent parked on its turn-end wait whose notice is lost is woken by its timer, reads the
    /// report and goes on: the loss costs the timer and one model call, no more.
    pub async fn a_lost_notice_while_the_parent_is_parked_costs_one_turn(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("found by the timer");
        let (inner, dynamic) = faulty(store);
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let front = rig.front(&dynamic, &parent_agent);
        let back = rig.back(&dynamic, &child_agent);
        let parent = rig.start(&front, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_text("started it")
            .push_text("the helper said so");
        let front_worker = spawn_worker(&front);
        wait_waiting_on_a_session(&front, parent).await;
        inner.fail_run(Method::CommitRun, parent, 1);
        let back_worker = spawn_worker(&back);
        let deadline = Instant::now() + Duration::from_secs(20);
        while inner.injected(Method::CommitRun) < 1 {
            assert!(Instant::now() < deadline, "the notice was never sent");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        wait_done(&back, session).await;
        back_worker.stop().await;
        let still = wait_waiting_on_a_session(&front, parent).await;
        assert_eq!(still.pending_inbox, 0, "the notice was lost");
        assert_eq!(rig.parent_mock.requests().len(), 2, "parked, no call");

        rig.clock.advance(Duration::from_secs(61));
        let done = wait_done(&front, parent).await;
        front_worker.stop().await;
        assert_eq!(done.output.expect("output")["text"], "the helper said so");
        assert_eq!(
            rig.parent_mock.requests().len(),
            3,
            "one call after the timer"
        );
        let results = tool_results(&state_of(&front, parent).await);
        assert!(
            result_of(&results, "wait_1")
                .1
                .contains("found by the timer")
        );
    }

    /// A closing round that follows a round the parent has not looked at does not hide that
    /// round's report: the report is of the latest round that worked.
    pub async fn a_closing_round_does_not_hide_the_report_of_the_round_before(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock.push_text("child says 42");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            // The round ends during the hold, and the call after it closes the idle session.
            .push_tool_calls(vec![
                call("h1", "hold", json!({})),
                close_call("x1", session, false),
            ])
            .push_text("closed it")
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, session).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        let told = tool_results(&state)
            .iter()
            .filter(|(id, text, _)| {
                (id.starts_with("report_") || id.starts_with("wait_"))
                    && text.contains("child says 42")
            })
            .count();
        assert_eq!(told, 1, "{:?}", tool_results(&state));
        assert_eq!(state.reported_rounds, vec![session]);
    }

    /// The journal of a run whose answer was recorded with reports, and that is replayed after a
    /// message arrived (the commit was lost), takes the same steps as the first try: the round is
    /// counted once and the stale answer is dropped.
    pub async fn a_replay_of_a_stale_answer_counts_each_round_once(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock
            .push_response(answer_with("child says 42", 100, 10));
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, session).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let original = state_of(&rt, parent).await;
        assert_eq!(tokens(&original), (100, 10));

        let again = Rig::new().with_hold();
        again.parent_mock.push_text("answered again");
        let (parent_agent, child_agent) = (again.parent(), again.child());
        let again_rt = again.together(&store, &parent_agent, &child_agent);
        let copy = again.start(&again_rt, &conv_id()).await;
        let mut seq = 0;
        // What a worker that crashed left: the journal up to the round's count, before the step
        // that decides whether the turn may end.
        while let Some(entry) = store.journal_get(parent, seq).await.unwrap() {
            if entry.name.starts_with("sessions:") {
                break;
            }
            store.journal_put(copy, entry).await.unwrap();
            seq += 1;
        }
        // A message that came in before the worker that replays took the run: every recorded
        // answer predates it.
        again_rt
            .deliver(copy, user_message("one more thing").with_id("steer-1"))
            .await
            .unwrap();
        let worker = spawn_worker(&again_rt);
        let done = wait_for(&again_rt, copy, "the replay to end", |v| {
            v.status.is_terminal()
        })
        .await;
        worker.stop().await;
        assert_eq!(done.status, RunStatus::Done, "{done:?}");
        let replayed = conversation(&again_rt, &done).await;
        assert_eq!(tokens(&replayed), (100, 10), "counted once");
        assert!(replayed.rounds_started.is_empty());
        // The answer that predated the message was dropped, and the model answered again.
        assert_eq!(again.parent_mock.requests().len(), 1, "one live call");
        assert_eq!(done.output.expect("output")["text"], "answered again");
    }

    /// A notice that comes again, before the report and after it, matches nothing: the loop never
    /// reads one, so there is no second report and no extra model call.
    pub async fn a_duplicate_report_notice_matches_nothing(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock.push_text("once");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("done");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        // Before the round has ended.
        for _ in 0..2 {
            rt.deliver(parent, forged_notice(session)).await.unwrap();
        }
        rig.child_gate.release.notify_one();
        wait_done(&rt, session).await;
        // After it has, still before the parent has looked.
        rt.deliver(parent, forged_notice(session)).await.unwrap();
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        assert_eq!(report_calls(&state.messages).len(), 1);
        assert_eq!(rig.parent_mock.requests().len(), 3, "no extra model call");
        assert!(!state.messages.iter().any(|m| m.text().contains("forged")));
        let late = rt.deliver(parent, forged_notice(session)).await;
        assert!(
            matches!(late, Err(RuntimeError::Finished { .. })),
            "{late:?}"
        );
    }

    /// A round a person started in the conversation is reported to the model, marked as theirs,
    /// without the person's words: it is a tool result, never a message of the person.
    pub async fn a_persons_round_is_reported_as_the_persons(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock
            .push_text("child says 42")
            .push_text("the person's round says 7");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let mine = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("both reports read");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, mine).await;
        let theirs = start_persons_round(&rt, &rig, &conv, "a private thing the person said").await;
        wait_done(&rt, theirs).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;

        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        let of_theirs = &result_of(&results, &report_id(theirs)).1;
        assert!(of_theirs.contains("started by the person"), "{of_theirs}");
        assert!(
            of_theirs.contains("the person's round says 7"),
            "{of_theirs}"
        );
        assert!(
            !of_theirs.contains("a private thing"),
            "the person's words are not in it: {of_theirs}"
        );
        let of_mine = &result_of(&results, &report_id(mine)).1;
        assert!(!of_mine.contains("started by the person"), "{of_mine}");
        assert!(of_mine.contains("child says 42"), "{of_mine}");
        // Both are results of calls the loop made, never messages of a user.
        assert!(
            !state
                .messages
                .iter()
                .any(|m| matches!(m, Message::User { .. }) && m.text().contains("private")),
        );
        assert_eq!(rig.parent_mock.requests().len(), 3);
    }

    /// A person's round that ended between two tasks is reported at the first model call of the
    /// task that **continues** the first, once: the task after that is not told again, because
    /// `reported_rounds` is carried.
    pub async fn a_persons_round_is_reported_in_a_later_task(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("the person's round says 7");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        rig.parent_mock.push_text("first task");
        let first = rig.start(&rt, &conv).await;
        let worker = spawn_worker(&rt);
        wait_done(&rt, first).await;
        let theirs = start_persons_round(&rt, &rig, &conv, "asked by a person").await;
        wait_done(&rt, theirs).await;

        let next = |prior: RunId, text: &'static str| {
            let rt = rt.clone();
            let (name, conv) = (rig.parent_name.clone(), conv.clone());
            async move {
                rt.start_continuing(&name, user_message(text), Some(&conv), prior)
                    .await
                    .unwrap()
            }
        };
        rig.parent_mock.push_text("second task");
        let second = next(first, "second").await;
        wait_done(&rt, second).await;
        rig.parent_mock.push_text("third task");
        let third = next(second, "third").await;
        wait_done(&rt, third).await;
        worker.stop().await;

        let requests = rig.parent_mock.requests();
        assert_eq!(requests.len(), 3);
        assert!(report_calls(&requests[0].messages).is_empty());
        let told = report_calls(&requests[1].messages);
        assert_eq!(told.len(), 1, "{:?}", requests[1].messages);
        assert_eq!(told[0].id, report_id(theirs));
        assert!(matches!(
            requests[1].messages.last(),
            Some(Message::Tool { content, .. })
                if content.contains("started by the person") && content.contains("round says 7")
        ));
        assert_eq!(
            report_calls(&requests[2].messages).len(),
            1,
            "the third task has the report in its history and is not told again"
        );
        assert_eq!(
            state_of(&rt, second).await.reported_rounds,
            vec![theirs],
            "told once"
        );
        assert_eq!(
            state_of(&rt, third).await.reported_rounds,
            vec![theirs],
            "carried to the next task"
        );
    }

    /// A round that only cancels what the round before left running (a closing round in a session
    /// that stays open) is the platform's, not the person's: it is not counted against
    /// `max_rounds`, the next `subagent_send` starts an ordinary round (not another cleanup), and a
    /// close that really closes is not taken for one.
    pub async fn a_cleanup_round_is_not_counted_and_the_next_send_is_an_ordinary_round(
        store: DynStore,
    ) {
        let mut rig = Rig::new();
        rig.limits = Some(SessionLimits::new(4, 2, 2).unwrap());
        rig.child_mock
            .push_text("round one says 1")
            .push_text("round three says 3");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        rig.parent_mock.push_text("first task");
        let first = rig.start(&rt, &conv).await;
        let worker = spawn_worker(&rt);
        wait_done(&rt, first).await;
        let session = start_persons_round(&rt, &rig, &conv, "asked by a person").await;
        wait_done(&rt, session).await;

        let cleanup = RunId::new();
        let header = SessionHeader {
            id: session,
            agent: rig.child_name.clone(),
            description: "asked by a person".into(),
            mode: adam_runtime::SessionMode::Open,
            closed: false,
            closing: true,
            deleted: false,
            round: 2,
            root: None,
            workspace: None,
            visible: false,
            config: None,
            spent: 0,
            editing: false,
            edits: Vec::new(),
        };
        rt.start_child_continuing(
            cleanup,
            cleanup,
            &rig.child_name,
            Inbound::new("message", adam_runtime::closing_round_payload(&header)),
            &adam_runtime::session_conversation_id(&conv, session),
            Some(session),
        )
        .await
        .unwrap();
        wait_done(&rt, cleanup).await;
        let view = rt.session_view(&conv, session).await.unwrap().unwrap();
        assert_eq!((view.round, view.cleanup_rounds), (2, 1));

        // Two rounds are the most, and one of them is ours: the person's second is still allowed.
        rig.parent_mock
            .push_tool_calls(vec![send_call("s1", session, "more")])
            // The parent reads the round it started, so its turn has one model call more whether
            // the round ends before the next call or after it.
            .push_tool_calls(vec![read_call("r1", session, true)])
            .push_text("sent");
        let second = rt
            .start_continuing(&rig.parent_name, user_message("second"), Some(&conv), first)
            .await
            .unwrap();
        wait_done(&rt, second).await;
        let results = tool_results(&state_of(&rt, second).await);
        let (_, words, is_error) = result_of(&results, "s1");
        assert!(
            !is_error,
            "a cleanup round does not use the person's rounds: {words}"
        );
        let view = session_until(&rt, &conv, session, |v| {
            v.round == 3 && v.state == SessionState::Idle
        })
        .await;
        let latest = view.header.clone().expect("a header");
        assert!(
            !latest.closing,
            "the round after a cleanup is an ordinary round"
        );
        assert_eq!(view.cleanup_rounds, 1);

        // A close that closes is not a cleanup round.
        rig.parent_mock
            .push_tool_calls(vec![close_call("x1", session, false)])
            .push_text("closed");
        let third = rt
            .start_continuing(&rig.parent_name, user_message("third"), Some(&conv), second)
            .await
            .unwrap();
        wait_done(&rt, third).await;
        let view = session_until(&rt, &conv, session, |v| v.state == SessionState::Closed).await;
        assert_eq!(
            view.cleanup_rounds, 1,
            "a closing round that closes is not a cleanup"
        );
        worker.stop().await;
    }

    /// A task that does not continue another (a fresh `init`) does not tell the model of a
    /// person's round that ended before it began, however old: nothing records that it was told.
    /// It does tell one that ended after it began.
    pub async fn a_fresh_task_tells_only_the_persons_rounds_that_ended_after_it_began(
        store: DynStore,
    ) {
        let rig = Rig::new().with_hold();
        rig.child_mock
            .push_text("old round says 1")
            .push_text("child says 42")
            .push_text("new round says 7");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        rig.parent_mock.push_text("first task");
        let first = rig.start(&rt, &conv).await;
        let worker = spawn_worker(&rt);
        wait_done(&rt, first).await;
        let old = start_persons_round(&rt, &rig, &conv, "an old one").await;
        wait_done(&rt, old).await;
        // The second task must begin strictly after the old round ended: a round that ends in the
        // same instant as the chain starts is told (the rule is `ended >= chain_started`), and on
        // the memory store both can fall in one clock tick. Wait for the runtime's clock to pass
        // the round's last update; no fixed sleep, and no clock advance (the new round's end must
        // stay after the chain's start).
        let ended = store.load_run(old).await.unwrap().unwrap().updated_at;
        while adam_runtime::Clock::now(&rig.clock) <= ended {
            tokio::task::yield_now().await;
        }

        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("done");
        let second = rig.start(&rt, &conv).await;
        let mine = child_run_id(second, "c1");
        reached(&hold.reached, "the second task's other work").await;
        wait_done(&rt, mine).await;
        let new = start_persons_round(&rt, &rig, &conv, "a new one").await;
        wait_done(&rt, new).await;
        hold.release.notify_one();
        wait_done(&rt, second).await;
        worker.stop().await;

        let state = state_of(&rt, second).await;
        let told: Vec<String> = report_calls(&state.messages)
            .iter()
            .map(|c| c.id.clone())
            .collect();
        assert!(
            !told.contains(&report_id(old)),
            "the old round is not told: {told:?}"
        );
        assert!(
            told.contains(&report_id(new)),
            "{told:?}: new {new} mine {mine} old {old}"
        );
        assert!(told.contains(&report_id(mine)), "{told:?}");
        assert_eq!(told.len(), 2, "{told:?}");
    }

    /// A report the model read itself (a read that waited for it) is not appended again.
    pub async fn a_report_read_by_the_model_is_not_appended_again(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock.push_text("child says 42");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("read it myself");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rig.child_gate.release.notify_one();
        reached(&hold.reached, "the parent's other work").await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        assert!(
            report_calls(&state.messages).is_empty(),
            "{:?}",
            report_calls(&state.messages)
        );
        assert_eq!(state.reported_rounds, vec![session]);
        let results = tool_results(&state);
        assert!(result_of(&results, "c2").1.contains("child says 42"));
        assert_eq!(rig.parent_mock.requests().len(), 4);
    }

    /// A run that never opens a session asks the store for them at its first model call and no
    /// more: the later calls of its turns cost nothing.
    pub async fn a_run_without_sessions_lists_only_at_its_first_model_call(store: DynStore) {
        let rig = Rig::new().with_hold();
        let hold = rig.hold.clone().unwrap();
        let (inner, dynamic) = faulty(store);
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&dynamic, &parent_agent, &child_agent);
        let worker = spawn_worker(&rt);

        rig.parent_mock.push_text("one call");
        let before = inner.calls(Method::CountRuns);
        let one = rig.start(&rt, &conv_id()).await;
        wait_done(&rt, one).await;
        let listing = inner.calls(Method::CountRuns) - before;
        assert!(listing > 0, "the first call looks");

        rig.parent_mock
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_tool_calls(vec![call("h2", "hold", json!({}))])
            .push_text("three calls");
        let before = inner.calls(Method::CountRuns);
        let three = rig.start(&rt, &conv_id()).await;
        for _ in 0..2 {
            reached(&hold.reached, "the parent's other work").await;
            hold.release.notify_one();
        }
        wait_done(&rt, three).await;
        worker.stop().await;
        assert_eq!(
            inner.calls(Method::CountRuns) - before,
            listing,
            "three model calls, one listing"
        );
        assert_eq!(rig.parent_mock.requests().len(), 4);
    }

    /// A report that was due and could not be read (the store failed) keeps the listing on: the next
    /// model call looks again and tells it, instead of leaving it for the end of the turn.
    pub async fn a_report_that_could_not_be_read_is_looked_at_again(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock.push_text("child says 42");
        let hold = rig.hold.clone().unwrap();
        let (inner, dynamic) = faulty(store);
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&dynamic, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_tool_calls(vec![call("h2", "hold", json!({}))])
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's first other work").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, session).await;
        // The read of the report that the next model call makes fails once.
        inner.fail_run(Method::LoadRun, session, 1);
        hold.release.notify_one();
        reached(&hold.reached, "the parent's second other work").await;
        assert_eq!(inner.injected(Method::LoadRun), 1, "the read failed once");
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;

        let state = state_of(&rt, parent).await;
        let told: Vec<String> = report_calls(&state.messages)
            .iter()
            .map(|c| c.id.clone())
            .collect();
        assert_eq!(
            told,
            vec![report_id(session)],
            "told by the call that looked again"
        );
        assert!(
            !tool_results(&state)
                .iter()
                .any(|(id, _, _)| id.starts_with("wait_")),
            "it was not left for the turn end"
        );
        assert_eq!(rig.parent_mock.requests().len(), 4, "no extra call");
    }

    /// A report the model read itself without waiting (the round had ended) is not told again by
    /// the next model call, while another session keeps the listing on.
    pub async fn a_report_read_without_waiting_is_not_told_again(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock.push_text("child says 42");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            // The other work first, so that the round has ended when the read runs.
            .push_tool_calls(vec![
                call("h1", "hold", json!({})),
                read_call("c2", session, false),
            ])
            .push_text("read it myself");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, session).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;

        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        assert!(result_of(&results, "c2").1.contains("child says 42"));
        assert!(
            report_calls(&state.messages).is_empty(),
            "{:?}",
            report_calls(&state.messages)
        );
        assert_eq!(state.reported_rounds, vec![session]);
        assert_eq!(rig.parent_mock.requests().len(), 3);
    }

    /// A person's round that ends while the run's last model call is written is waited for, though
    /// the run never started a session: the listing of the first call saw it work.
    pub async fn a_persons_round_that_ends_during_the_final_model_call_is_reported(
        store: DynStore,
    ) {
        let (rig, parent_gate) = Rig::new().holding(0).holding_parent(0);
        rig.child_mock.push_text("the person's round says 7");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let theirs = start_persons_round(&rt, &rig, &conv, "a private thing").await;
        let parent = rig.start(&rt, &conv).await;
        rig.parent_mock
            .push_text("nothing to do")
            .push_text("the person's round said 7");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the person's round").await;
        reached(&parent_gate.reached, "the parent's only model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, theirs).await;
        parent_gate.release.notify_one();
        let done = wait_done(&rt, parent).await;
        worker.stop().await;

        assert_eq!(
            done.output.expect("output")["text"],
            "the person's round said 7"
        );
        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        let report = &result_of(&results, "wait_0").1;
        assert!(report.contains("started by the person"), "{report}");
        assert!(report.contains("the person's round says 7"), "{report}");
        assert_eq!(state.reported_rounds, vec![theirs]);
        assert_eq!(rig.parent_mock.requests().len(), 2);
    }

    /// A recorded answer that predates a message the run has read is not the last word, nor is its
    /// listing: the reports it was given are left out of the history (the next call finds them
    /// again) and the loop keeps looking, even though the record's listing saw every session closed.
    pub async fn a_stale_answer_leaves_its_reports_and_its_listing_for_the_next_call(
        store: DynStore,
    ) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock.push_text("child says 42");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            // The call that is told the report also calls a tool: the answer is kept when stale.
            .push_tool_calls(vec![call("h2", "hold", json!({}))])
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's first other work").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, session).await;
        hold.release.notify_one();
        reached(&hold.reached, "the parent's second other work").await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let original = state_of(&rt, parent).await;
        assert_eq!(report_calls(&original.messages).len(), 1);

        let again = Rig::new().with_hold();
        again.parent_mock.push_text("answered again");
        let (inner, dynamic) = faulty(store.clone());
        let (parent_agent, child_agent) = (again.parent(), again.child());
        let again_rt = again.together(&dynamic, &parent_agent, &child_agent);
        let copy = again.start(&again_rt, &conv_id()).await;
        let mut seq = 0;
        // What a worker that crashed left: the journal up to the last model call.
        while let Some(entry) = store.journal_get(parent, seq).await.unwrap() {
            if entry.name == "model:3" {
                break;
            }
            store.journal_put(copy, entry).await.unwrap();
            seq += 1;
        }
        again_rt
            .deliver(copy, user_message("one more thing").with_id("steer-1"))
            .await
            .unwrap();
        let worker = spawn_worker(&again_rt);
        let done = wait_for(&again_rt, copy, "the replay to end", |v| {
            v.status.is_terminal()
        })
        .await;
        worker.stop().await;
        assert_eq!(done.status, RunStatus::Done, "{done:?}");
        let replayed = conversation(&again_rt, &done).await;
        assert!(
            report_calls(&replayed.messages).is_empty(),
            "the stale answer's reports were not appended: {:?}",
            report_calls(&replayed.messages)
        );
        // The call after it listed (the record said every session was closed, and the loop did not
        // believe a record it left half applied): its listing and the one of the turn's end.
        assert_eq!(inner.calls(Method::CountRuns), 6);
    }

    /// A send starts a round that may end: it turns the listing on, even when the listing before it
    /// failed and left the loop not knowing of the session.
    pub async fn a_send_turns_the_listing_on(store: DynStore) {
        let rig = Rig::new().with_hold();
        rig.child_mock
            .push_text("the first round says 1")
            .push_text("the second round says 2");
        let hold = rig.hold.clone().unwrap();
        let (inner, dynamic) = faulty(store);
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&dynamic, &parent_agent, &child_agent);
        let conv = conv_id();
        let worker = spawn_worker(&rt);
        let theirs = start_persons_round(&rt, &rig, &conv, "a first thing").await;
        wait_done(&rt, theirs).await;

        // The listing of the first model call fails: the loop does not know of the session.
        inner.fail(Method::CountRuns, 1);
        rig.parent_mock
            .push_tool_calls(vec![send_call("s1", theirs, "and now this")])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("the second round said 2");
        let parent = rig.start(&rt, &conv).await;
        reached(&hold.reached, "the parent's other work").await;
        assert_eq!(inner.injected(Method::CountRuns), 1);
        let round = child_run_id(parent, "s1");
        wait_done(&rt, round).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;

        let state = state_of(&rt, parent).await;
        let told: Vec<String> = report_calls(&state.messages)
            .iter()
            .map(|c| c.id.clone())
            .collect();
        assert_eq!(
            told,
            vec![report_id(round)],
            "told by the call after the work"
        );
        assert!(
            !tool_results(&state)
                .iter()
                .any(|(id, _, _)| id.starts_with("wait_")),
            "it was not left for the turn end"
        );
    }

    /// The report of a session that was closed is the newest round that worked, not the first: two
    /// rounds, and a closing one after them.
    pub async fn a_closing_round_does_not_hide_the_newest_round_that_worked(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock
            .push_text("answer one")
            .push_text("answer two");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        let second = child_run_id(parent, "c3");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", true)])
            .push_tool_calls(vec![read_call("c2", session, true)])
            .push_tool_calls(vec![send_call("c3", session, "and now this")])
            // The second round ends during the hold, and the call after it closes the idle session.
            .push_tool_calls(vec![
                call("h1", "hold", json!({})),
                close_call("x1", session, false),
            ])
            .push_text("closed it")
            .push_text("the helper said two");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's first model call").await;
        rig.child_gate.release.notify_one();
        reached(&hold.reached, "the parent's other work").await;
        wait_done(&rt, second).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        let told: Vec<String> = tool_results(&state)
            .iter()
            .filter(|(id, text, _)| {
                (id.starts_with("report_") || id.starts_with("wait_"))
                    && text.contains("answer two")
            })
            .map(|(id, _, _)| id.clone())
            .collect();
        assert_eq!(told.len(), 1, "{:?}", tool_results(&state));
        assert_eq!(state.reported_rounds, vec![session, second]);
    }

    /// A journal written before reports existed (no listing in its model steps) replays to the
    /// same history under a build that has them, with no model asked and no disagreement.
    pub async fn a_journal_from_before_reports_replays_to_the_same_history(store: DynStore) {
        let rig = Rig::new().holding(0).without_reports();
        rig.child_mock.push_text("child says 42");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_text("started it")
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);
        reached(&rig.child_gate.reached, "the child's model call").await;
        wait_waiting_on_a_session(&rt, parent).await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let original = state_of(&rt, parent).await;
        assert!(!original.sessions_open, "the old build listed nothing");

        let again = Rig::new();
        let (parent_agent, child_agent) = (again.parent(), again.child());
        let again_rt = again.together(&store, &parent_agent, &child_agent);
        let copy = again.start(&again_rt, &conv_id()).await;
        let mut seq = 0;
        while let Some(entry) = store.journal_get(parent, seq).await.unwrap() {
            store.journal_put(copy, entry).await.unwrap();
            seq += 1;
        }
        assert!(seq > 4, "the journal has the steps of the run: {seq}");
        let worker = spawn_worker(&again_rt);
        let clock = again.clock.clone();
        let ticker = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(15)).await;
                clock.advance(Duration::from_secs(61));
            }
        });
        wait_done(&again_rt, copy).await;
        ticker.abort();
        worker.stop().await;
        let replayed = state_of(&again_rt, copy).await;
        let text = |c: &Conversation, run: RunId| {
            serde_json::to_string(&c.messages)
                .unwrap()
                .replace(&run.to_string(), "<run>")
        };
        assert_eq!(text(&replayed, copy), text(&original, parent));
        assert_eq!(again.parent_mock.requests().len(), 0, "no model was asked");
        assert_eq!(again.child_mock.requests().len(), 0, "no child ran");
    }

    /// The journal of a run that was told a report in the middle of a turn replays to the same
    /// history: the same report, under the same call id, with no model and no child.
    pub async fn a_replay_appends_the_same_reports(store: DynStore) {
        let rig = Rig::new().with_hold().holding(0);
        rig.child_mock.push_text("child says 42");
        let hold = rig.hold.clone().unwrap();
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_call("c1", false)])
            .push_tool_calls(vec![call("h1", "hold", json!({}))])
            .push_text("the helper said 42");
        let worker = spawn_worker(&rt);
        reached(&hold.reached, "the parent's other work").await;
        reached(&rig.child_gate.reached, "the child's model call").await;
        rig.child_gate.release.notify_one();
        wait_done(&rt, session).await;
        hold.release.notify_one();
        wait_done(&rt, parent).await;
        worker.stop().await;
        let original = state_of(&rt, parent).await;
        assert_eq!(report_calls(&original.messages).len(), 1);

        let again = Rig::new().with_hold();
        let (parent_agent, child_agent) = (again.parent(), again.child());
        let again_rt = again.together(&store, &parent_agent, &child_agent);
        let copy = again.start(&again_rt, &conv_id()).await;
        let mut seq = 0;
        while let Some(entry) = store.journal_get(parent, seq).await.unwrap() {
            store.journal_put(copy, entry).await.unwrap();
            seq += 1;
        }
        let worker = spawn_worker(&again_rt);
        wait_done(&again_rt, copy).await;
        worker.stop().await;
        let replayed = state_of(&again_rt, copy).await;
        let text = |c: &Conversation, run: RunId| {
            serde_json::to_string(&c.messages)
                .unwrap()
                .replace(&run.to_string(), "<run>")
        };
        assert_eq!(text(&replayed, copy), text(&original, parent));
        assert_eq!(replayed.reported_rounds, original.reported_rounds);
        assert_eq!(again.parent_mock.requests().len(), 0, "no model was asked");
        assert_eq!(again.child_mock.requests().len(), 0, "no child ran");
    }

    /// ADR 0045 decision 9, row 8, tests 1 and 2: a round of a kept-open session a person sees
    /// asks them and parks `input-required`; the parent's report on it says `blocked` and what it
    /// asked; and the person's answer in the round's own thread resumes it.
    pub async fn a_persons_round_that_asks_the_person_is_blocked_and_the_answer_resumes_it(
        store: DynStore,
    ) {
        let rig = Rig::new().asking();
        rig.child_mock
            .push_tool_calls(vec![ask_call("q1", "which branch?")])
            .push_text("pushed to main");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let session = start_persons_round(&rt, &rig, &conv, "do the work").await;
        let worker = spawn_worker(&rt);

        let waiting = wait_for(&rt, session, "parked on the question", |v| v.waiting).await;
        assert_eq!(
            waiting.status,
            RunStatus::Parked,
            "it waits, it does not end"
        );
        let view = session_until(&rt, &conv, session, |v| v.waiting).await;
        assert_eq!(view.waiting_reason.as_deref(), Some("which branch?"));

        // A parent task reads the session without waiting: the report says blocked, and why.
        rig.parent_mock
            .push_tool_calls(vec![read_call("r1", session, false)])
            .push_text("told");
        let reader = rig.start(&rt, &conv).await;
        wait_done(&rt, reader).await;
        let said = tool_results(&state_of(&rt, reader).await);
        let (_, blocked, is_error) = result_of(&said, "r1");
        assert!(!is_error, "{blocked}");
        assert!(blocked.contains("report: blocked"), "{blocked}");
        assert!(blocked.contains("which branch?"), "{blocked}");

        // The person answers in the round's own thread: the round resumes and ends with it.
        rt.deliver(session, user_message("main")).await.unwrap();
        let done = wait_done(&rt, session).await;
        assert_eq!(
            done.output
                .as_ref()
                .and_then(|o| o.get("text"))
                .and_then(Value::as_str),
            Some("pushed to main")
        );
        worker.stop().await;
    }

    /// ADR 0045 decision 9, row 8, test 3: a child run that is no round of a shown kept-open
    /// session cannot ask. It is told so instead of parking for an answer nobody can give.
    pub async fn a_child_run_that_is_no_shown_session_cannot_ask(store: DynStore) {
        let rig = Rig::new().asking();
        rig.child_mock
            .push_tool_calls(vec![ask_call("q1", "which branch?")])
            .push_text("did it without asking");
        let parent: DynModel = rig.parent_mock.clone();
        let parent_agent = LlmAgent::builder(&rig.parent_name, parent, "m")
            .tool(Spawn {
                target: rig.child_name.clone(),
            })
            .build();
        let rt = rig
            .builder(&store, "w")
            .agent(parent_agent)
            .agent(rig.child())
            .build();
        let conv = conv_id();
        rig.parent_mock
            .push_tool_calls(vec![call("s1", "spawn", json!({}))])
            .push_text("done");
        let parent_run = rig.start(&rt, &conv).await;
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent_run).await;

        let child = child_run_id(parent_run, "s1");
        let child_view = wait_done(&rt, child).await;
        let state = conversation(&rt, &child_view).await;
        let said = tool_results(&state);
        let (_, refusal, is_error) = result_of(&said, "q1");
        assert!(is_error, "{refusal}");
        assert!(refusal.contains("nobody can answer this run"), "{refusal}");
        assert!(refusal.contains("which branch?"), "{refusal}");
        worker.stop().await;
    }

    /// ADR 0045 decision 9, row 8, test 3 for a session the model starts: its round may ask only
    /// when the client that started the run shows child sessions (`vymalo.childSessions`).
    pub async fn a_model_started_session_asks_only_when_the_client_shows_child_sessions(
        store: DynStore,
    ) {
        for (shown, mode) in [(false, "open"), (true, "open"), (true, "sealed")] {
            let rig = Rig::new().asking();
            rig.child_mock
                .push_tool_calls(vec![ask_call("q1", "which branch?")])
                .push_text("asked and told");
            let (parent_agent, child_agent) = (rig.parent(), rig.child());
            let rt = rig.together(&store, &parent_agent, &child_agent);
            let conv = conv_id();
            let mut first = user_message("go");
            if shown {
                first.payload["context"] = json!({ CHILD_SESSIONS_CONTEXT_KEY: true });
            }
            let parent = rt
                .start(&rig.parent_name, first, Some(&conv))
                .await
                .unwrap();
            rig.parent_mock
                .push_tool_calls(vec![start_with("c1", json!({"mode": mode}))])
                .push_text("started");
            let worker = spawn_worker(&rt);
            let session = child_run_id(parent, "c1");
            let view = session_until(&rt, &conv, session, |v| {
                v.waiting || v.state == SessionState::Idle
            })
            .await;
            // A sealed round has nobody to answer it, shown or not (ADR 0089): the person cannot
            // write to it.
            assert_eq!(
                view.waiting,
                shown && mode == "open",
                "shown = {shown}, mode = {mode}"
            );
            worker.stop().await;
        }
    }

    /// A one-shot or sealed helper the parent waits for asks the person: the parent waits with no
    /// timer and shows the question, and the person's answer to the parent is the helper's. A second
    /// question is asked the same way, and nothing the person answered is in the parent's history.
    pub async fn a_helper_the_parent_waits_for_asks_the_person_through_it(store: DynStore) {
        for mode in ["one_shot", "sealed"] {
            let rig = Rig::new().asking();
            rig.child_mock
                .push_tool_calls(vec![ask_call("q1", "which branch?")])
                .push_tool_calls(vec![ask_call("q2", "sure?")])
                .push_text("pushed to main");
            rig.parent_mock
                .push_tool_calls(vec![start_with("c1", json!({"mode": mode, "wait": true}))])
                .push_text("all done");
            let (parent_agent, child_agent) = (rig.parent(), rig.child());
            let rt = rig.together(&store, &parent_agent, &child_agent);
            let parent = rig.start(&rt, &conv_id()).await;
            let worker = spawn_worker(&rt);

            for (question, id, answer) in [("which branch?", "m1", "main"), ("sure?", "m2", "yes")]
            {
                let asked = json!({ "question": question });
                let view = wait_for(&rt, parent, question, |v| {
                    v.waiting && v.state.pointer("/pending_wait/child_question") == Some(&asked)
                })
                .await;
                assert_eq!(view.status, RunStatus::Parked);
                let answer = user_message(answer).with_id(id);
                rt.deliver(parent, answer.clone()).await.unwrap();
                // A second copy of the same message says nothing.
                let _ = rt.deliver(parent, answer).await;
            }
            wait_done(&rt, parent).await;
            let child = state_of(&rt, child_run_id(parent, "c1")).await;
            let said = tool_results(&child);
            assert_eq!(result_of(&said, "q1").1, "main");
            assert_eq!(result_of(&said, "q2").1, "yes");
            let state = state_of(&rt, parent).await;
            assert!(
                result_of(&tool_results(&state), "c1")
                    .1
                    .contains("pushed to main")
            );
            let words: Vec<String> = state
                .messages
                .iter()
                .filter(|m| matches!(m, Message::User { .. }))
                .map(Message::text)
                .collect();
            assert_eq!(words, ["go"], "{mode}");
            worker.stop().await;
        }
    }

    /// Nobody waits for a helper in the background, so it is told that nobody can answer it.
    pub async fn a_helper_in_the_background_cannot_ask_through_the_parent(store: DynStore) {
        let rig = Rig::new().asking();
        rig.child_mock
            .push_tool_calls(vec![ask_call("q1", "which branch?")])
            .push_text("did it without asking");
        rig.parent_mock
            .push_tool_calls(vec![start_with("c1", json!({"wait": false}))])
            .push_text("started")
            .push_text("all done");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let parent = rig.start(&rt, &conv_id()).await;
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        let said = tool_results(&state_of(&rt, child_run_id(parent, "c1")).await);
        let (_, refusal, is_error) = result_of(&said, "q1");
        assert!(
            *is_error && refusal.contains("nobody can answer this run"),
            "{refusal}"
        );
        worker.stop().await;
    }

    /// A helper of a helper asks through both: each run that waits shows the question of the one
    /// under it, and the answer goes down the same way.
    pub async fn a_helper_of_a_helper_asks_through_both(store: DynStore) {
        let rig = Rig::new().asking();
        let middle_name = format!("middle-{}", RunId::new());
        let middle_mock = Arc::new(MockModel::new());
        let one = |agent: &str| {
            SessionTools::new([SessionAgent {
                name: "helper".into(),
                agent: agent.to_owned(),
                description: "Does a piece of work.".into(),
                within: None,
                remote: false,
                bounds: adam_runtime::SessionBounds::default(),
                session: adam_llm_agent::SessionDefaults::default(),
            }])
        };
        let build = |name: &str, mock: &Arc<MockModel>, helper: &str| {
            let model: DynModel = mock.clone();
            let mut agent = LlmAgent::builder(name, model, "m").session_agents([helper.to_owned()]);
            for tool in one(helper).tools() {
                agent = agent.dyn_tool(tool);
            }
            agent.build()
        };
        rig.child_mock
            .push_tool_calls(vec![ask_call("q1", "which branch?")])
            .push_text("pushed");
        for (mock, end) in [
            (&middle_mock, "middle done"),
            (&rig.parent_mock, "all done"),
        ] {
            mock.push_tool_calls(vec![start_with("c1", json!({"wait": true}))])
                .push_text(end);
        }
        let rt = rig
            .builder(&store, "w")
            .agent(build(&rig.parent_name, &rig.parent_mock, &middle_name))
            .agent(build(&middle_name, &middle_mock, &rig.child_name))
            .agent(rig.child())
            .build();
        let parent = rig.start(&rt, &conv_id()).await;
        let worker = spawn_worker(&rt);
        wait_for(&rt, parent, "the question two levels up", |v| {
            v.waiting && v.state["pending_wait"]["child_question"]["question"] == "which branch?"
        })
        .await;
        rt.deliver(parent, user_message("main")).await.unwrap();
        wait_done(&rt, parent).await;
        let child = child_run_id(child_run_id(parent, "c1"), "c1");
        let said = tool_results(&state_of(&rt, child).await);
        assert_eq!(result_of(&said, "q1").1, "main");
        worker.stop().await;
    }

    /// ADR 0089 slice C2: each `mode` is the session's header, and what happens after the first
    /// round follows it: `one_shot` closes and refuses a send, `sealed` and `open` stay idle and
    /// take the parent's next round.
    pub async fn each_mode_is_kept_in_the_header_and_decides_what_follows_the_round(
        store: DynStore,
    ) {
        for (mode, wanted, after) in [
            ("one_shot", SessionMode::OneShot, SessionState::Closed),
            ("sealed", SessionMode::Sealed, SessionState::Idle),
            ("open", SessionMode::Open, SessionState::Idle),
        ] {
            let rig = Rig::new();
            rig.child_mock.push_text("first").push_text("second");
            let (parent_agent, child_agent) = (rig.parent(), rig.child());
            let rt = rig.together(&store, &parent_agent, &child_agent);
            let conv = conv_id();
            let parent = rig.start(&rt, &conv).await;
            let session = child_run_id(parent, "c1");
            rig.parent_mock
                .push_tool_calls(vec![start_with("c1", json!({"mode": mode}))])
                .push_tool_calls(vec![read_call("r1", session, true)])
                .push_tool_calls(vec![send_call("s1", session, "more")])
                .push_tool_calls(vec![read_call("r2", session, true)])
                .push_text("done");
            let worker = spawn_worker(&rt);
            wait_done(&rt, parent).await;
            worker.stop().await;
            let results = tool_results(&state_of(&rt, parent).await);
            assert_eq!(as_json(&result_of(&results, "c1").1)["mode"], mode);
            let view = rt.session_view(&conv, session).await.unwrap().unwrap();
            assert_eq!(view.header.as_ref().map(|h| h.mode), Some(wanted), "{mode}");
            let (_, sent, refused) = result_of(&results, "s1");
            match after {
                SessionState::Closed => {
                    assert!(*refused && sent.contains("is closed"), "{mode}: {sent}");
                    assert_eq!(view.round, 1, "{mode}");
                    assert_eq!(view.state, SessionState::Closed, "{mode}");
                }
                _ => {
                    assert!(!refused, "{mode}: the parent sends to it: {sent}");
                    assert_eq!(as_json(sent)["delivered"], "new_round", "{mode}");
                    assert_eq!((view.round, view.state), (2, SessionState::Idle), "{mode}");
                    assert!(result_of(&results, "r2").1.contains("second"), "{mode}");
                }
            }
        }
    }

    /// ADR 0089 slice C2: `wait: true` parks the start on its round and answers the first report,
    /// as a read that waits does; the report is counted as read, so it is never told again as a
    /// report of the session. Observers see the start when it parks and the report when it settles.
    pub async fn a_start_that_waits_answers_its_first_report_once(store: DynStore) {
        let watches = Arc::new(Watches::default());
        let rig = Rig::new();
        rig.child_mock.push_text("the first report");
        let model: DynModel = rig.parent_mock.clone();
        let mut builder = LlmAgent::builder(&rig.parent_name, model, "m")
            .session_agents([rig.child_name.clone()])
            .plugin(SharedWatches(watches.clone()));
        for tool in rig.roster().tools() {
            builder = builder.dyn_tool(tool);
        }
        let (parent_agent, child_agent) = (builder.build(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        rig.parent_mock
            .push_tool_calls(vec![start_with(
                "c1",
                json!({"mode": "sealed", "wait": true}),
            )])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let state = state_of(&rt, parent).await;
        let results = tool_results(&state);
        let (_, report, is_error) = result_of(&results, "c1");
        assert!(!is_error, "{report}");
        assert!(
            report.starts_with(&format!(
                "session {session} (helper, \"look at it\"): round 1, idle"
            )),
            "the session id comes with the report: {report}"
        );
        assert!(
            report.contains("report: done") && report.contains("the first report"),
            "{report}"
        );
        assert!(
            report_calls(&state.messages).is_empty(),
            "the report is the call's result, not a second report: {:#?}",
            state.messages
        );
        assert_eq!(
            rig.parent_mock.requests().len(),
            2,
            "one call to start, one after it"
        );
        let seen = watches.0.get();
        let named = |name: &str| {
            seen.iter()
                .filter(|e| e.kind.name() == name)
                .collect::<Vec<_>>()
        };
        let started = named("session.started");
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].fields["session"], json!(session.to_string()));
        assert_eq!(started[0].fields["agent"], json!("helper"));
        assert_eq!(started[0].fields["mode"], json!("sealed"));
        assert_eq!(started[0].fields["keep_open"], json!(true));
        assert_eq!(started[0].fields["wait"], json!(true));
        assert_eq!(named("session.round.ended").len(), 1, "the report, settled");
    }

    /// ADR 0089 slice C2: `keep_open` is read for one release and mapped onto `mode`; the two
    /// disagreeing is an error result naming both, and so is a mode that is none of the three.
    /// Nothing is started for a refused call.
    pub async fn keep_open_maps_onto_mode_and_a_disagreement_is_refused(store: DynStore) {
        let rig = Rig::new();
        rig.child_mock.push_text("one").push_text("two");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        rig.parent_mock
            .push_tool_calls(vec![
                start_with("c1", json!({"keep_open": true, "mode": "sealed"})),
                start_with("c2", json!({"mode": "ajar"})),
                start_with("c3", json!({"wait": "yes"})),
            ])
            .push_tool_calls(vec![start_with(
                "c4",
                json!({"keep_open": true, "mode": "open"}),
            )])
            .push_tool_calls(vec![start_with("c5", json!({"keep_open": false}))])
            .push_tool_calls(vec![read_call("r4", child_run_id(parent, "c4"), true)])
            .push_tool_calls(vec![read_call("r5", child_run_id(parent, "c5"), true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let (_, clash, refused) = result_of(&results, "c1");
        assert!(
            *refused && clash.contains("`keep_open` (true)") && clash.contains("`mode` (sealed)"),
            "{clash}"
        );
        let (_, unknown, refused) = result_of(&results, "c2");
        assert!(
            *refused && unknown.contains("one_shot, sealed, open"),
            "{unknown}"
        );
        assert!(result_of(&results, "c3").2, "`wait` is true or false");
        for (id, mode) in [("c4", "open"), ("c5", "one_shot")] {
            let (_, started, refused) = result_of(&results, id);
            assert!(!refused, "{started}");
            assert_eq!(as_json(started)["mode"], mode, "{id}");
        }
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.total, 2, "the refused calls started nothing");
    }

    /// ADR 0089 slice C3: a subagent filed `session.mode: sealed` starts `sealed` when a call names
    /// no mode, and a call may narrow it (`one_shot`, or `keep_open: false`), never widen it:
    /// `open`, or `keep_open: true`, is an error result naming the mode asked, the ceiling and the
    /// subagent, and starts nothing.
    pub async fn a_filed_mode_is_the_default_and_the_ceiling_of_a_start(store: DynStore) {
        let rig = Rig::new().filed(Some(SessionMode::Sealed), None);
        rig.child_mock
            .push_text("one")
            .push_text("two")
            .push_text("three");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        rig.parent_mock
            .push_tool_calls(vec![
                start_with("c1", json!({})),
                start_with("c2", json!({"mode": "one_shot"})),
                start_with("c3", json!({"mode": "open"})),
                start_with("c4", json!({"keep_open": true})),
                start_with("c5", json!({"keep_open": false})),
            ])
            .push_tool_calls(vec![
                read_call("r1", child_run_id(parent, "c1"), true),
                read_call("r2", child_run_id(parent, "c2"), true),
                read_call("r5", child_run_id(parent, "c5"), true),
            ])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        for (id, mode, wanted) in [
            ("c1", "sealed", SessionMode::Sealed),
            ("c2", "one_shot", SessionMode::OneShot),
            ("c5", "one_shot", SessionMode::OneShot),
        ] {
            let (_, started, refused) = result_of(&results, id);
            assert!(!refused, "{id}: {started}");
            assert_eq!(as_json(started)["mode"], mode, "{id}");
            let view = rt
                .session_view(&conv, child_run_id(parent, id))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(view.header.map(|h| h.mode), Some(wanted), "{id}");
        }
        let (_, wider, refused) = result_of(&results, "c3");
        assert!(*refused, "{wider}");
        assert_eq!(
            wider,
            "`mode` is open; at most sealed for helper, as its file's `session.mode` says: one of \
             one_shot, sealed"
        );
        let (_, kept, refused) = result_of(&results, "c4");
        assert!(*refused, "{kept}");
        assert!(
            kept.starts_with("`keep_open` true is mode open; at most sealed for helper"),
            "the refusal repeats what the call wrote: {kept}"
        );
        let list = rt
            .list_sessions(&conv, &[&rig.child_name], 0, 10)
            .await
            .unwrap();
        assert_eq!(list.total, 3, "the refused calls started nothing");
    }

    /// ADR 0089, amended 2026-11-28: `subagent_edit` changes the config, never the mode. An edit
    /// that names a mode wider than the subagent's filed `session.mode` is refused in
    /// `subagent_start`'s words for the ceiling; one that names a narrower mode, or the `keep_open`
    /// of before, beside `config` or in it, is refused too; and each names the mode the session
    /// keeps and changes nothing.
    pub async fn an_edit_changes_no_mode_and_names_the_ceiling(store: DynStore) {
        let rig = Rig::new().filed(Some(SessionMode::Sealed), None);
        rig.child_mock.push_text("one");
        let (parent_agent, child_agent) = (rig.parent(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let session = child_run_id(parent, "c1");
        let edit = |id: &str, extra: Value| {
            let mut args = json!({"session": session.to_string()});
            if let (Some(args), Some(extra)) = (args.as_object_mut(), extra.as_object()) {
                args.extend(extra.clone());
            }
            call(id, "subagent_edit", args)
        };
        rig.parent_mock
            .push_tool_calls(vec![start_with("c1", json!({}))])
            .push_tool_calls(vec![read_call("r1", session, true)])
            .push_tool_calls(vec![
                edit("e1", json!({"mode": "open", "config": {"max_turns": 5}})),
                edit(
                    "e2",
                    json!({"config": {"mode": "one_shot", "max_turns": 5}}),
                ),
                edit("e3", json!({"keep_open": true})),
            ])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let stays = format!(
            "`subagent_edit` changes a session's config, never its mode: session `{session}` \
             stays sealed, the mode it was started with"
        );
        let (_, wider, refused) = result_of(&results, "e1");
        assert!(*refused, "{wider}");
        assert!(
            wider.starts_with(
                "`mode` is open; at most sealed for helper, as its file's `session.mode` says: \
                 one of one_shot, sealed; "
            ) && wider.contains(&stays),
            "{wider}"
        );
        let (_, narrower, refused) = result_of(&results, "e2");
        assert!(*refused, "{narrower}");
        assert!(
            narrower.starts_with("`mode` is one_shot; ") && narrower.contains(&stays),
            "{narrower}"
        );
        let (_, kept, refused) = result_of(&results, "e3");
        assert!(*refused, "{kept}");
        assert!(
            kept.starts_with("`keep_open` true is mode open; at most sealed for helper")
                && kept.contains(&stays),
            "the refusal repeats what the call wrote: {kept}"
        );
        let view = rt
            .session_view(&conv, session)
            .await
            .unwrap()
            .expect("the session");
        let header = view.header.expect("a round of a session has a header");
        assert_eq!(header.mode, SessionMode::Sealed, "the mode is unchanged");
        assert!(header.config.is_none(), "{:?}", header.config);
        assert!(header.edits.is_empty(), "a refused edit is no edit");
        assert_eq!(view.round, 1, "a refusal starts no round");
    }

    /// ADR 0089 slice C3: a subagent filed `session.wait: true` makes a start that does not say
    /// wait for its first report, and a start that says `wait: false` returns at once; `wait` is a
    /// default, never a ceiling. The `session.started` of the start that waited names the filed
    /// mode, which the call did not.
    pub async fn a_filed_wait_is_a_default_a_call_may_turn_off(store: DynStore) {
        let watches = Arc::new(Watches::default());
        let rig = Rig::new().filed(Some(SessionMode::Sealed), Some(true));
        rig.child_mock
            .push_text("the first report")
            .push_text("the second report");
        let model: DynModel = rig.parent_mock.clone();
        let roster = rig.roster();
        let mut builder = LlmAgent::builder(&rig.parent_name, model, "m")
            .session_agents([rig.child_name.clone()])
            .session_default_modes(roster.default_modes())
            .plugin(SharedWatches(watches.clone()));
        for tool in roster.tools() {
            builder = builder.dyn_tool(tool);
        }
        let (parent_agent, child_agent) = (builder.build(), rig.child());
        let rt = rig.together(&store, &parent_agent, &child_agent);
        let conv = conv_id();
        let parent = rig.start(&rt, &conv).await;
        let (waited, at_once) = (child_run_id(parent, "c1"), child_run_id(parent, "c2"));
        rig.parent_mock
            .push_tool_calls(vec![start_with("c1", json!({}))])
            .push_tool_calls(vec![start_with("c2", json!({"wait": false}))])
            .push_tool_calls(vec![read_call("r2", at_once, true)])
            .push_text("done");
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        worker.stop().await;
        let results = tool_results(&state_of(&rt, parent).await);
        let (_, report, refused) = result_of(&results, "c1");
        assert!(!refused, "{report}");
        assert!(
            report.starts_with(&format!(
                "session {waited} (helper, \"look at it\"): round 1"
            )) && report.contains("the first report"),
            "the filed wait parked the start on its report: {report}"
        );
        let (_, started, refused) = result_of(&results, "c2");
        assert!(!refused, "{started}");
        assert_eq!(as_json(started)["state"], "working", "`wait: false` wins");
        assert_eq!(as_json(started)["mode"], "sealed");
        let seen = watches.0.get();
        let parked: Vec<_> = seen
            .iter()
            .filter(|e| {
                e.kind.name() == "session.started"
                    && e.fields["session"] == json!(waited.to_string())
            })
            .collect();
        assert_eq!(parked.len(), 1, "{seen:#?}");
        assert_eq!(parked[0].fields["mode"], json!("sealed"));
        assert_eq!(parked[0].fields["wait"], json!(true));
    }
}

#[test]
fn limits_do_not_change_the_specs() {
    let agents = || {
        [SessionAgent {
            name: "helper".into(),
            agent: "helper".into(),
            description: "Does a piece of work.".into(),
            within: None,
            remote: false,
            bounds: adam_runtime::SessionBounds::default(),
            session: adam_llm_agent::SessionDefaults::default(),
        }]
    };
    let specs = |tools: SessionTools| {
        serde_json::to_string(&tools.tools().iter().map(|t| t.spec()).collect::<Vec<_>>()).unwrap()
    };
    let default = specs(SessionTools::new(agents()));
    let limited = SessionLimits::new(3, 2, 5).unwrap();
    assert_eq!(
        default,
        specs(SessionTools::new(agents()).with_limits(limited))
    );
}

/// ADR 0089 slice C3: the roster of `subagent_start` says a subagent's filed `session:` only on that
/// subagent's line, so a folder without the block keeps the bytes of every spec (the pinned file
/// below), and one with it changes that line alone.
#[test]
fn a_filed_session_changes_only_its_roster_line() {
    let agent = |name: &str, session| SessionAgent {
        name: name.into(),
        agent: format!("coder/{name}"),
        description: format!("The {name}."),
        within: None,
        remote: false,
        bounds: adam_runtime::SessionBounds::default(),
        session,
    };
    let start = |session| {
        let roster = SessionTools::new([
            agent("explorer", adam_llm_agent::SessionDefaults::default()),
            agent("reviewer", session),
        ]);
        roster.tools()[0].spec()
    };
    let plain = start(adam_llm_agent::SessionDefaults::default());
    for (session, note) in [
        (
            (Some(SessionMode::Sealed), None),
            " (mode sealed by default, at most sealed)",
        ),
        (
            (Some(SessionMode::OneShot), Some(true)),
            " (mode one_shot by default, at most one_shot; waits by default)",
        ),
        ((Some(SessionMode::Open), None), " (mode open by default)"),
        ((None, Some(true)), " (waits by default)"),
    ] {
        let (mode, wait) = session;
        let filed = start(adam_llm_agent::SessionDefaults { mode, wait });
        assert_eq!(
            filed.description,
            plain.description.replace(
                "- reviewer: The reviewer.",
                &format!("- reviewer: The reviewer.{note}")
            ),
            "{note}"
        );
        assert_eq!(filed.parameters, plain.parameters, "the schema is the same");
    }
    // `wait: false` is the tool's own default: nothing to say.
    let quiet = start(adam_llm_agent::SessionDefaults {
        mode: None,
        wait: Some(false),
    });
    assert_eq!(quiet, plain);
}

/// The tools and arguments the guide documents, in its own order: each `- `tool` (`arg`, `opt?`):`
/// line, with the arguments sorted and whether each is required.
fn documented(guide: &str) -> Vec<(String, Vec<(String, bool)>)> {
    guide
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("- `")?;
            let (name, rest) = rest.split_once("` (")?;
            let (args, _) = rest.split_once("): ")?;
            let mut args: Vec<(String, bool)> = args
                .split(", ")
                .map(|arg| {
                    let arg = arg.trim_matches('`');
                    match arg.strip_suffix('?') {
                        Some(name) => (name.to_owned(), false),
                        None => (arg.to_owned(), true),
                    }
                })
                .collect();
            args.sort();
            Some((name.to_owned(), args))
        })
        .collect()
}

/// The options of `config` the guide lists, sorted.
fn documented_options(guide: &str) -> Vec<String> {
    let line = guide
        .lines()
        .find_map(|line| line.strip_prefix("Options of `config`: "))
        .expect("the guide lists the options of `config`");
    let list = line.split(". ").next().unwrap();
    let mut options: Vec<String> = list
        .split(", ")
        .map(|option| option.trim_matches('`').to_owned())
        .collect();
    options.sort();
    options
}

/// What the specs say, in the guide's shape: each tool and its arguments (sorted, with whether
/// each is in `required`).
fn specified(specs: &[adam_model::ToolSpec]) -> Vec<(String, Vec<(String, bool)>)> {
    specs
        .iter()
        .map(|spec| {
            let required: Vec<&str> = spec.parameters["required"]
                .as_array()
                .map(|names| names.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let mut args: Vec<(String, bool)> = spec.parameters["properties"]
                .as_object()
                .unwrap()
                .keys()
                .map(|key| (key.clone(), required.contains(&key.as_str())))
                .collect();
            args.sort();
            (spec.name.clone(), args)
        })
        .collect()
}

/// Every way `guide` and `specs` disagree: a tool, an argument, whether it is required, an option
/// of `config` the guide and `subagent_start` name differently, or one `subagent_start` and
/// `subagent_edit` do. Empty when they agree.
fn drift(guide: &str, specs: &[adam_model::ToolSpec]) -> Vec<String> {
    let (said, made) = (documented(guide), specified(specs));
    let mut found = Vec::new();
    if said
        .iter()
        .map(|(name, _)| name)
        .ne(made.iter().map(|(name, _)| name))
    {
        found.push(format!(
            "tools: the guide has {:?}, the specs {:?}",
            said.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            made.iter().map(|(name, _)| name).collect::<Vec<_>>()
        ));
    }
    for (name, args) in &said {
        let Some((_, spec_args)) = made.iter().find(|(spec, _)| spec == name) else {
            continue;
        };
        if args != spec_args {
            found.push(format!(
                "{name}: the guide has {args:?}, the specs {spec_args:?}"
            ));
        }
    }
    let config_options = |name: &str| -> Option<Vec<String>> {
        let spec = specs.iter().find(|spec| spec.name == name)?;
        let mut keys: Vec<String> = spec.parameters["properties"]["config"]["properties"]
            .as_object()?
            .keys()
            .cloned()
            .collect();
        keys.sort();
        Some(keys)
    };
    let options = config_options("subagent_start");
    if let Some(options) = &options
        && documented_options(guide) != *options
    {
        found.push(format!(
            "config: the guide has {:?}, the specs {options:?}",
            documented_options(guide)
        ));
    }
    // The two tools that take `config` take the same options: one member accepted by one of them
    // and refused by the other is half-reachable, since a provider that enforces the schema would
    // never let the model pass it (ANR-214 added `skills` to both).
    if let (Some(start), Some(edit)) = (options.as_ref(), config_options("subagent_edit").as_ref())
        && start != edit
    {
        found.push(format!(
            "config: `subagent_edit` takes {edit:?}, `subagent_start` {start:?}"
        ));
    }
    found
}

fn guide_roster() -> SessionTools {
    SessionTools::new(["reviewer", "explorer"].map(|name| SessionAgent {
        name: name.into(),
        agent: format!("coder/{name}"),
        description: "Does a piece of work.".into(),
        within: None,
        remote: false,
        bounds: adam_runtime::SessionBounds::default(),
        session: adam_llm_agent::SessionDefaults::default(),
    }))
}

/// A tool or an argument the guide names that the specs lack, or the other way round, fails here
/// (ADR 0054 decision 9): the guide and the specs are held to each other, whichever one moves.
#[test]
fn the_guide_and_the_specs_name_the_same_tools_and_arguments() {
    let roster = guide_roster();
    let specs: Vec<adam_model::ToolSpec> = roster.tools().iter().map(|t| t.spec()).collect();
    let guide = roster.guide();
    assert_eq!(drift(&guide, &specs), Vec::<String>::new());
    let names: Vec<String> = documented(&guide)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, adam_llm_agent::SESSION_TOOLS);
}

/// The check can fail: an argument renamed in the guide alone, or in a spec alone, a tool dropped
/// from either, an option of `config` renamed, and an option one of the two `config` tools takes
/// and the other refuses are each found.
#[test]
fn the_drift_check_finds_each_way_the_guide_and_the_specs_part() {
    let roster = guide_roster();
    let specs: Vec<adam_model::ToolSpec> = roster.tools().iter().map(|t| t.spec()).collect();
    let guide = roster.guide();

    let renamed_in_the_guide = guide.replace("`cancel?`", "`stop?`");
    assert_ne!(renamed_in_the_guide, guide, "the guide documents `cancel`");
    assert!(!drift(&renamed_in_the_guide, &specs).is_empty());

    let mut renamed_in_a_spec = specs.clone();
    let close = renamed_in_a_spec
        .iter_mut()
        .find(|spec| spec.name == "subagent_close")
        .unwrap();
    let properties = close.parameters["properties"].as_object_mut().unwrap();
    *properties = std::mem::take(properties)
        .into_iter()
        .map(|(key, value)| {
            let key = if key == "cancel" {
                "stop".to_owned()
            } else {
                key
            };
            (key, value)
        })
        .collect();
    assert!(!drift(&guide, &renamed_in_a_spec).is_empty());

    let without_a_tool: String = guide
        .lines()
        .filter(|line| !line.starts_with("- `subagent_list`"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!drift(&without_a_tool, &specs).is_empty());
    assert!(!drift(&guide, &specs[..4]).is_empty());

    let renamed_option = guide.replace("`max_rounds`", "`most_rounds`");
    assert_ne!(renamed_option, guide, "the guide lists `max_rounds`");
    assert!(!drift(&renamed_option, &specs).is_empty());

    // An option one tool takes and the other refuses: the model could never pass it to the second.
    let mut without_skills = specs.clone();
    let edit = without_skills
        .iter_mut()
        .find(|spec| spec.name == "subagent_edit")
        .unwrap();
    let properties = edit.parameters["properties"]["config"]["properties"]
        .as_object_mut()
        .unwrap();
    let _ = properties.remove("skills");
    assert!(
        drift(&guide, &without_skills)
            .iter()
            .any(|why| why.contains("`subagent_edit` takes")),
        "an option one tool takes and the other refuses is found"
    );
}

/// The guide names the tools and the helpers and nothing per session: the same bytes under any
/// limits, and whatever order the helpers are given in, which sorts them as the roster does.
#[test]
fn the_guide_is_the_same_bytes_under_any_limits_and_any_order() {
    let default = guide_roster().guide();
    let limited = SessionLimits::new(3, 2, 5).unwrap();
    assert_eq!(default, guide_roster().with_limits(limited).guide());
    let big = SessionLimits::new(20, 8, 99).unwrap();
    assert_eq!(default, guide_roster().with_limits(big).guide());
    assert_eq!(default, SessionTools::guide_for(["explorer", "reviewer"]));
    assert_eq!(default, SessionTools::guide_for(["reviewer", "explorer"]));
    assert!(
        default.contains("`explorer`, `reviewer`."),
        "the helpers are sorted: {default}"
    );
    // No limit and no count: not one digit.
    assert!(
        !default.chars().any(|c| c.is_ascii_digit()),
        "the guide has a number in it: {default}"
    );
}

/// The six specs, as the model sees them, pinned: a spec is the model's contract, so a change is
/// deliberate. Regenerate with `ADAM_UPDATE_SNAPSHOTS=1 cargo test -p adam-llm-agent --test sessions`.
#[test]
fn the_six_specs_are_pinned() {
    let roster = SessionTools::new([
        SessionAgent {
            name: "reviewer".into(),
            agent: "coder/reviewer".into(),
            description: "Reviews a diff.".into(),
            within: None,
            remote: false,
            bounds: adam_runtime::SessionBounds::default(),
            session: adam_llm_agent::SessionDefaults::default(),
        },
        SessionAgent {
            name: "explorer".into(),
            agent: "coder/explorer".into(),
            description: "Reads the repository and answers where and how.".into(),
            within: None,
            remote: false,
            bounds: adam_runtime::SessionBounds::default(),
            session: adam_llm_agent::SessionDefaults::default(),
        },
    ]);
    let specs: Vec<adam_model::ToolSpec> = roster.tools().iter().map(|t| t.spec()).collect();
    let mut text = serde_json::to_string_pretty(&specs).unwrap();
    text.push('\n');
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/session-tools.json");
    if std::env::var_os("ADAM_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let pinned = std::fs::read_to_string(&path).expect("tests/fixtures/session-tools.json");
    assert_eq!(
        text, pinned,
        "the session tools' specs changed: review the diff, then regenerate"
    );
}

// ---------------------------------------------------------------------------
// Instantiate every case per store
// ---------------------------------------------------------------------------

macro_rules! session_suite {
    ($module:ident, $make:path) => {
        mod $module {
            session_suite!(@cases $make;
                a_start_returns_at_once_and_the_turn_end_waits_for_the_report,
                every_round_names_the_root_that_opened_its_session,
                everything_under_a_persons_round_names_what_the_round_names,
                a_session_report_keeps_the_prefix,
                the_start_result_survives_a_history_far_over_budget,
                a_read_without_wait_answers_working_and_parks_nothing,
                a_read_with_wait_parks_and_resumes_once_with_the_report,
                a_session_closes_by_default_and_refuses_a_send,
                spent_carries_across_rounds_and_the_listing_reads_it,
                a_send_to_a_session_that_spent_its_token_budget_is_refused,
                a_kept_open_session_continues_in_round_two,
                a_message_to_a_working_round_is_steered,
                closing_an_idle_session_takes_a_round_that_calls_no_model,
                an_edit_of_a_working_round_changes_its_next_model_call,
                an_edit_of_an_idle_session_is_a_round_that_calls_no_model,
                an_edit_past_a_bound_is_refused_and_changes_nothing,
                a_retried_edit_applies_once,
                an_edit_of_instructions_applies_from_the_next_round,
                closing_a_working_session_lets_the_round_finish,
                closing_with_cancel_stops_the_round,
                deleting_a_working_session_hides_it_at_the_moment_it_stops,
                deleting_a_closed_session_writes_the_tombstone,
                the_list_orders_open_sessions_first_and_pages,
                a_session_that_is_not_ours_is_refused_in_words,
                a_remote_subagent_starts_a_round_of_its_registered_agent,
                a_send_to_a_round_that_queues_says_queued,
                a_replayed_send_to_a_round_that_queues_says_queued,
                a_retried_try_starts_nothing_twice,
                a_closed_session_reports_the_round_that_worked,
                a_run_that_cannot_wait_cancels_its_rounds,
                a_close_request_survives_a_cancel,
                the_caps_refuse_in_words,
                the_round_cap_refuses_a_send_and_not_a_close,
                every_round_inherits_the_protected_context,
                reads_page_and_failures_read_as_failed,
                a_failed_try_later_in_the_turn_starts_no_second_session,
                every_step_replays_from_the_journal_to_the_same_history,
                a_lost_notice_is_recovered_by_the_timer,
                a_duplicate_notice_is_ignored,
                cancelling_the_parent_leaves_a_kept_open_session_idle,
                polling_is_refused_and_waiting_is_not,
                the_specs_are_byte_stable,
                observers_see_a_child_and_a_session_in_order,
                observers_see_a_sessions_events_again_on_a_replay,
                a_report_is_counted_when_it_is_read,
                cancelling_the_parent_closes_a_session_that_was_not_kept_open,
                a_blipped_start_of_the_last_session_still_answers_started,
                a_round_past_its_deadline_reads_as_failed_with_the_reason,
                a_purged_session_wakes_a_parked_parent_with_an_error,
                a_round_that_only_closes_a_session_is_neither_waited_for_nor_cancelled,
                the_turn_end_wait_is_for_this_tasks_rounds_only,
                a_task_that_only_sends_waits_for_its_round,
                two_waiting_reads_in_one_turn_each_get_their_own_report,
                a_steer_retried_after_the_round_ended_reaches_the_child_once,
                the_ids_the_loop_invents_are_ones_every_provider_accepts,
                a_report_read_twice_counts_its_tokens_once,
                a_round_never_read_is_counted_when_its_session_closes,
                a_round_never_read_is_counted_when_the_parent_ends,
                a_store_error_on_the_usage_read_is_retried,
                a_replay_counts_the_same_tokens,
                a_report_that_ends_mid_turn_reaches_the_next_model_call,
                reports_during_a_turn_keep_the_prefix,
                a_report_during_the_final_model_call_reopens_the_turn,
                a_report_is_found_in_the_store_when_its_notice_is_lost,
                a_lost_notice_while_the_parent_is_parked_costs_one_turn,
                a_closing_round_does_not_hide_the_report_of_the_round_before,
                a_replay_of_a_stale_answer_counts_each_round_once,
                a_fresh_task_tells_only_the_persons_rounds_that_ended_after_it_began,
                a_duplicate_report_notice_matches_nothing,
                a_persons_round_is_reported_as_the_persons,
                a_persons_round_is_reported_in_a_later_task,
                a_report_read_by_the_model_is_not_appended_again,
                a_run_without_sessions_lists_only_at_its_first_model_call,
                a_journal_from_before_reports_replays_to_the_same_history,
                a_replay_appends_the_same_reports,
                a_report_that_could_not_be_read_is_looked_at_again,
                a_report_read_without_waiting_is_not_told_again,
                a_persons_round_that_ends_during_the_final_model_call_is_reported,
                a_stale_answer_leaves_its_reports_and_its_listing_for_the_next_call,
                a_send_turns_the_listing_on,
                a_closing_round_does_not_hide_the_newest_round_that_worked,
                each_limit_refuses_in_words,
                a_start_config_beyond_the_bounds_is_refused_and_one_within_is_recorded,
                list_and_read_show_the_sessions_config_and_nothing_without_one,
                a_remote_subagent_refuses_every_option_but_time_limit_and_max_rounds,
                a_report_schema_is_refused_at_start_when_it_cannot_be_enforced_and_recorded_when_it_can,
                a_remote_subagent_refuses_a_report_schema,
                a_start_with_skills_narrows_the_sessions_catalog,
                a_config_value_of_the_wrong_type_is_refused_naming_the_option,
                round_two_carries_the_config_clamped_to_the_bounds_of_now,
                a_hidden_tool_is_not_offered_and_a_call_to_it_is_refused_unrun,
                a_sources_tool_is_narrowed_like_the_agents_own,
                deny_tools_wins_over_tools_and_a_pattern_selects,
                round_two_carries_the_tools_its_config_narrows,
                a_session_without_tools_carries_an_empty_value,
                a_bad_tools_list_is_refused_and_a_remote_subagent_takes_none,
                list_and_read_show_the_tools_a_session_narrows,
                a_sessions_time_limit_is_the_deadline_of_its_round,
                a_sessions_own_max_rounds_is_enforced_by_a_send,
                a_close_then_a_start_is_not_refused_by_the_closing_round,
                a_close_then_a_send_is_not_refused_by_the_closing_round,
                an_idle_expired_session_refuses_a_send_as_closed,
                an_expired_sessions_report_is_still_told_once,
                a_parent_that_fails_stops_its_rounds,
                a_cancel_frees_the_working_slots_for_the_next_task,
                a_cleanup_round_is_not_counted_and_the_next_send_is_an_ordinary_round,
                a_persons_round_that_asks_the_person_is_blocked_and_the_answer_resumes_it,
                a_child_run_that_is_no_shown_session_cannot_ask,
                a_model_started_session_asks_only_when_the_client_shows_child_sessions,
                a_helper_the_parent_waits_for_asks_the_person_through_it,
                a_helper_in_the_background_cannot_ask_through_the_parent,
                a_helper_of_a_helper_asks_through_both,
                each_mode_is_kept_in_the_header_and_decides_what_follows_the_round,
                a_start_that_waits_answers_its_first_report_once,
                keep_open_maps_onto_mode_and_a_disagreement_is_refused,
                a_filed_mode_is_the_default_and_the_ceiling_of_a_start,
                a_filed_wait_is_a_default_a_call_may_turn_off,
                an_edit_changes_no_mode_and_names_the_ceiling,
            );
        }
    };
    (@cases $make:path; $($case:ident),+ $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            async fn $case() {
                let Some(store) = $make().await else {
                    return;
                };
                super::cases::$case(store).await;
            }
        )+
    };
}

session_suite!(memory, super::memory_store);
session_suite!(postgres, super::postgres_store);
session_suite!(mongodb, super::mongodb_store);
