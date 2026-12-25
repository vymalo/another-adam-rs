//! Behavioural suite of the runtime, run against `MemoryStore` always,
//! against PostgreSQL when `ADAM_TEST_POSTGRES_URL` is set and against MongoDB
//! when `ADAM_TEST_MONGODB_URI` is set:
//!
//! ```sh
//! ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@localhost:5432/adam_test \
//! ADAM_TEST_MONGODB_URI=mongodb://localhost:27017 \
//!     cargo test -p adam-runtime
//! ```
//!
//! Every case takes a fresh agent name from [`uniq`], so cases can share one
//! database and run in parallel without cleanup.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use adam_cell::Cell;
use adam_cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use adam_core::{
    ClaimScope, DynStore, JournalEntry, MemoryStore, NewRun, RunId, RunStatus, RunUpdate,
};
use adam_runtime::{
    Agent, AgentError, AgentStarter, Artifact, BroadcastSink, CHILD_PARKED_KIND,
    CHILD_REPORTED_KIND, ChildStatus, Classify, Clock, CollectingSink, Ctx, FileSource, Inbound,
    LocalNotifier, MAX_RETRY_AFTER, ManualClock, RUN_FINISHED_KIND, RetryPolicy, RoundOutcome,
    RunEvent, RunView, Runtime, RuntimeBuilder, RuntimeError, SessionState, Transition,
    child_run_id, parse_session_conversation_id, session_conversation_id,
};
use adam_store_testkit::counting::CountingStore;
use adam_store_testkit::fault::{FaultyStore, Method};
use async_trait::async_trait;
use futures::FutureExt;
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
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
    let uri = std::env::var("ADAM_TEST_MONGODB_URI").ok()?;
    let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let store = adam_store_mongodb::MongoStore::connect(&uri, &db)
        .await
        .expect("connect to mongodb")
        // Own collections, so migrating here never races the conformance
        // suite's cases that run in another test binary at the same time.
        .with_collection_prefix("adam_rt_")
        .expect("collection prefix");
    adam_core::Store::migrate(&store).await.expect("migrate");
    Some(Arc::new(store))
}

/// `store` behind a [`FaultyStore`]: the handle to script faults and the
/// `DynStore` the runtime is built on.
fn faulty(store: DynStore) -> (Arc<FaultyStore>, DynStore) {
    let faulty = Arc::new(FaultyStore::new(store));
    let dynamic: DynStore = faulty.clone();
    (faulty, dynamic)
}

fn uniq(prefix: &str) -> String {
    format!("{prefix}-{}", uuid_like())
}

fn uuid_like() -> String {
    RunId::new().to_string()
}

fn inbound() -> Inbound {
    Inbound::new("start", json!({}))
}

/// A person's message that arrives while a run steps.
fn late() -> Inbound {
    Inbound::new("message", json!({"text": "late"}))
}

/// The id of a message the agent of the "finishing" cases says it has read (`Ctx::read_already`).
const READ_BEFORE: &str = "read-before";

/// A copy of a message the run has read, delivered again under the same id.
fn copy_of_a_read_message() -> Inbound {
    Inbound::new("message", json!({"text": "copy"})).with_id(READ_BEFORE)
}

/// The notice of a child that finished, as the runtime sends it to the parent.
fn finished_notice() -> Inbound {
    Inbound::new(RUN_FINISHED_KIND, json!({"status": "done", "output": "42"}))
        .with_id(RunId::new().to_string())
}

type StepResult = Result<Transition<Value>, AgentError>;
type StepFn = dyn for<'a> Fn(&'a mut Ctx, Value) -> BoxFuture<'a, StepResult> + Send + Sync;

fn step_fn<F>(f: F) -> Arc<StepFn>
where
    F: for<'a> Fn(&'a mut Ctx, Value) -> BoxFuture<'a, StepResult> + Send + Sync + 'static,
{
    Arc::new(f)
}

/// An agent whose state is JSON (initially the start payload) and whose step
/// is a closure, so each case states its behaviour inline.
#[derive(Clone)]
struct FnAgent {
    name: String,
    step: Arc<StepFn>,
    /// What `Agent::on_cancelled` was called with, in order.
    cancelled: Arc<Cell<Vec<(RunId, Value)>>>,
}

fn fn_agent(name: &str, step: Arc<StepFn>) -> FnAgent {
    FnAgent {
        name: name.to_owned(),
        step,
        cancelled: Arc::default(),
    }
}

impl FnAgent {
    fn hook_calls(&self) -> Vec<(RunId, Value)> {
        self.cancelled.get()
    }
}

#[async_trait]
impl Agent for FnAgent {
    type State = Value;

    fn name(&self) -> &str {
        &self.name
    }

    fn init(&self, input: Inbound) -> Result<Value, AgentError> {
        Ok(input.payload)
    }

    async fn step(&self, ctx: &mut Ctx, state: Value) -> StepResult {
        (self.step)(ctx, state).await
    }

    async fn on_cancelled(&self, run: RunId, state: Value) {
        self.cancelled.with(|inner| inner.push((run, state)));
    }
}

/// An agent whose state is a number, to meet a starter whose state is not.
struct CountAgent(String);

#[async_trait]
impl Agent for CountAgent {
    type State = u32;

    fn name(&self) -> &str {
        &self.0
    }

    fn init(&self, _input: Inbound) -> Result<u32, AgentError> {
        Ok(0)
    }

    async fn step(&self, _ctx: &mut Ctx, state: u32) -> Result<Transition<u32>, AgentError> {
        Ok(Transition::Done {
            state,
            output: json!(state),
        })
    }
}

/// A start-only registration whose state is the start payload, like
/// [`FnAgent`].
struct JsonStarter(String);

impl AgentStarter for JsonStarter {
    type State = Value;

    fn name(&self) -> &str {
        &self.0
    }

    fn init(&self, input: Inbound) -> Result<Value, AgentError> {
        Ok(input.payload)
    }
}

fn builder(store: &DynStore, worker: &str, agent: &FnAgent) -> RuntimeBuilder {
    Runtime::builder(store.clone())
        .agent(agent.clone())
        .worker_id(worker)
        .poll_interval(Duration::from_millis(20))
        .lease_ttl(Duration::from_secs(10))
}

fn runtime(store: &DynStore, agent: &FnAgent) -> Runtime {
    builder(store, &uniq("w"), agent).build()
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

/// A clock that stands still until [`advance`](Self::advance)d, for asserting
/// on exact schedules. It starts a minute ahead of the wall clock so that
/// timestamps the store stamps in real time (a new run is due at its
/// `updated_at`) are never in its future.
#[derive(Clone)]
struct FrozenClock(Arc<Cell<adam_core::time::Timestamp>>);

impl FrozenClock {
    fn new() -> Self {
        let start = adam_core::store::now() + jiff::SignedDuration::from_mins(1);
        Self(Arc::new(Cell::new(start)))
    }

    fn advance(&self, by: Duration) {
        let by = jiff::SignedDuration::try_from(by).expect("in range");
        self.0.with(|state| *state += by);
    }
}

impl Clock for FrozenClock {
    fn now(&self) -> adam_core::time::Timestamp {
        self.0.get()
    }
}

async fn wait_for(
    rt: &Runtime,
    run: RunId,
    what: &str,
    pred: impl Fn(&RunView) -> bool,
) -> RunView {
    wait_for_within(rt, run, Duration::from_secs(20), what, pred).await
}

async fn wait_for_within(
    rt: &Runtime,
    run: RunId,
    within: Duration,
    what: &str,
    pred: impl Fn(&RunView) -> bool,
) -> RunView {
    let deadline = Instant::now() + within;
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

async fn wait_done(rt: &Runtime, run: RunId) -> RunView {
    wait_for(rt, run, "done", |v| v.status == RunStatus::Done).await
}

async fn wait_failed(rt: &Runtime, run: RunId) -> RunView {
    wait_for(rt, run, "failed", |v| v.status == RunStatus::Failed).await
}

async fn wait_waiting(rt: &Runtime, run: RunId) -> RunView {
    wait_for(rt, run, "parked and waiting", |v| v.waiting).await
}

async fn notified(n: &Notify, what: &str) {
    tokio::time::timeout(Duration::from_secs(20), n.notified())
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

/// Polls `cond` until it holds. It fails, naming `what`, after 20 s: a bound
/// for a bug, never a duration the test relies on.
async fn wait_until(what: &str, cond: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// An agent that finishes at once: a probe for [`claim_pass`].
fn probe_agent() -> FnAgent {
    fn_agent(
        &uniq("probe"),
        step_fn(|_ctx, state| {
            async move {
                Ok(Transition::Done {
                    state,
                    output: json!(null),
                })
            }
            .boxed()
        }),
    )
}

/// Returns once a worker of `rt` has claimed a run that was started *after*
/// this call began, that is, after a whole claim pass that saw everything due
/// at the time. It is how a test proves "a worker looked and left the run
/// alone" without sleeping: `rt` must have `probe` registered, and a worker
/// running.
async fn claim_pass(rt: &Runtime, probe: &FnAgent) {
    let run = rt
        .start(&probe.name, inbound(), None)
        .await
        .expect("start the probe");
    wait_done(rt, run).await;
}

fn phase(state: &Value) -> u64 {
    state.get("phase").and_then(Value::as_u64).unwrap_or(0)
}

fn count(c: &AtomicUsize) -> usize {
    c.load(SeqCst)
}

// ---------------------------------------------------------------------------
// Child runs: a parent that starts a child and waits for it
// ---------------------------------------------------------------------------

/// The runtime a parent's step starts its child on. A step is built before the runtime it runs on,
/// so the runtime is put here afterwards.
type RtCell = Arc<OnceCell<Runtime>>;

/// What a test learns about a parent from the outside.
#[derive(Default)]
struct Watch {
    /// Times the child was really started (a replayed step does not count).
    effects: AtomicUsize,
    /// Steps of the parent, all phases.
    steps: AtomicUsize,
    /// Steps after the park: how often the parent resumed.
    resumes: AtomicUsize,
    /// The first step of the parent stops here until released (see [`Hold`]).
    hold: Option<Hold>,
}

/// A gate on the first step of the parent, after it has started its child.
#[derive(Default)]
struct Hold {
    reached: Notify,
    release: Notify,
    first: AtomicBool,
}

impl Hold {
    fn new() -> Self {
        Self {
            first: AtomicBool::new(true),
            ..Self::default()
        }
    }
}

const WAIT: jiff::SignedDuration = jiff::SignedDuration::from_secs(60);

/// A small file for the artifact tests.
const SVG: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>";

/// A parent: in its first step it starts a child of `child_agent` in a journaled step, as a tool
/// does, then parks on a 60 s timer; on the next step it reads the child's finished message, or
/// (woken without one) the child itself, and finishes with `{"via": "notice" | "read", "status"}`.
fn parent_of(name: &str, child_agent: &str, cell: &RtCell, watch: &Arc<Watch>) -> FnAgent {
    let (child_agent, cell, watch) = (child_agent.to_owned(), cell.clone(), watch.clone());
    fn_agent(
        name,
        step_fn(move |ctx, state| {
            let (child_agent, cell, watch) = (child_agent.clone(), cell.clone(), watch.clone());
            async move {
                watch.steps.fetch_add(1, SeqCst);
                let parent = ctx.run_id();
                let child = child_run_id(parent, "call-1");
                if phase(&state) == 0 {
                    let rt = cell.get().expect("the runtime is set").clone();
                    let effects = watch.clone();
                    let started: Result<bool, String> = ctx
                        .step("start-child", move || async move {
                            effects.effects.fetch_add(1, SeqCst);
                            rt.start_child(
                                parent,
                                child,
                                &child_agent,
                                Inbound::new("start", json!({"n": 1})),
                            )
                            .await
                            .map_err(|e| e.to_string())
                        })
                        .await?;
                    started.map_err(AgentError::permanent)?;
                    if let Some(hold) = &watch.hold
                        && hold.first.swap(false, SeqCst)
                    {
                        hold.reached.notify_one();
                        hold.release.notified().await;
                    }
                    return Ok(Transition::Park {
                        state: json!({"phase": 1}),
                        wake_at: Some(ctx.now() + WAIT),
                    });
                }
                watch.resumes.fetch_add(1, SeqCst);
                let notice = ctx
                    .take_inbox()
                    .iter()
                    .filter_map(ChildStatus::from_notice)
                    .find(|(run, _)| *run == child);
                let (via, status) = match notice {
                    Some((_, status)) => ("notice", status),
                    None => match ctx.child_status(child).await? {
                        Some(status) if status.is_finished() => ("read", status),
                        Some(_) => {
                            return Ok(Transition::Park {
                                state,
                                wake_at: Some(ctx.now() + WAIT),
                            });
                        }
                        None => ("gone", ChildStatus::vanished()),
                    },
                };
                Ok(Transition::Done {
                    state,
                    output: json!({"via": via, "status": status}),
                })
            }
            .boxed()
        }),
    )
}

/// A child that finishes at once with `output`.
fn child_done(name: &str, output: Value) -> FnAgent {
    fn_agent(
        name,
        step_fn(move |_ctx, state| {
            let output = output.clone();
            async move { Ok(Transition::Done { state, output }) }.boxed()
        }),
    )
}

/// A child that fails at once with `error`.
fn child_failing(name: &str, error: &str) -> FnAgent {
    let error = error.to_owned();
    fn_agent(
        name,
        step_fn(move |_ctx, state| {
            let error = error.clone();
            async move { Ok(Transition::Fail { state, error }) }.boxed()
        }),
    )
}

/// A child that waits for a message that never comes.
fn child_parked(name: &str) -> FnAgent {
    fn_agent(
        name,
        step_fn(|_ctx, state| {
            async move {
                Ok(Transition::Park {
                    state,
                    wake_at: None,
                })
            }
            .boxed()
        }),
    )
}

/// A child that says it started, waits to be released, then reports whether it was cancelled.
fn child_gated(name: &str, started: &Arc<Notify>, release: &Arc<Notify>) -> FnAgent {
    let (started, release) = (started.clone(), release.clone());
    fn_agent(
        name,
        step_fn(move |ctx, state| {
            let (started, release) = (started.clone(), release.clone());
            async move {
                started.notify_one();
                release.notified().await;
                Ok(Transition::Done {
                    state,
                    output: json!({"saw_cancel": ctx.is_cancelled()}),
                })
            }
            .boxed()
        }),
    )
}

/// A child that says it started and works until its token fires (the run was cancelled), then
/// says so.
fn child_listening(name: &str, started: &Arc<Notify>, saw: &Arc<AtomicBool>) -> FnAgent {
    let (started, saw) = (started.clone(), saw.clone());
    fn_agent(
        name,
        step_fn(move |ctx, _state| {
            let (started, saw) = (started.clone(), saw.clone());
            async move {
                started.notify_one();
                ctx.cancelled().await;
                saw.store(true, SeqCst);
                Err(AgentError::permanent("stopped"))
            }
            .boxed()
        }),
    )
}

/// A child that starts a child of its own, `leaf_agent`, in a journaled step, says it started, and
/// works until its token fires.
fn child_with_child(
    name: &str,
    leaf_agent: &str,
    cell: &RtCell,
    started: &Arc<Notify>,
    saw: &Arc<AtomicBool>,
) -> FnAgent {
    let (leaf_agent, cell, started, saw) = (
        leaf_agent.to_owned(),
        cell.clone(),
        started.clone(),
        saw.clone(),
    );
    fn_agent(
        name,
        step_fn(move |ctx, _state| {
            let (leaf_agent, cell, started, saw) = (
                leaf_agent.clone(),
                cell.clone(),
                started.clone(),
                saw.clone(),
            );
            async move {
                let me = ctx.run_id();
                let leaf = child_run_id(me, "call-1");
                let rt = cell.get().expect("the runtime is set").clone();
                let made: Result<bool, String> = ctx
                    .step("start-leaf", move || async move {
                        rt.start_child(me, leaf, &leaf_agent, inbound())
                            .await
                            .map_err(|e| e.to_string())
                    })
                    .await?;
                made.map_err(AgentError::permanent)?;
                started.notify_one();
                ctx.cancelled().await;
                saw.store(true, SeqCst);
                Err(AgentError::permanent("stopped"))
            }
            .boxed()
        }),
    )
}

/// Two instants of a clock that is the wall clock plus an offset are the same within a second or two.
fn near(a: adam_core::time::Timestamp, b: adam_core::time::Timestamp) {
    assert!((a - b).as_millis().abs() < 2_000, "{a} is not near {b}");
}

/// A child that parks on a timer of `minutes` minutes, and does so again at each wake.
fn child_parked_on_a_timer(name: &str, minutes: i64) -> FnAgent {
    fn_agent(
        name,
        step_fn(move |ctx, state| {
            async move {
                Ok(Transition::Park {
                    state,
                    wake_at: Some(ctx.now() + jiff::SignedDuration::from_mins(minutes)),
                })
            }
            .boxed()
        }),
    )
}

/// Waits for a message for at most ten minutes, then ends with how many it was given.
fn waits_ten_minutes(name: &str, steps: &Arc<AtomicUsize>) -> FnAgent {
    let steps = steps.clone();
    fn_agent(
        name,
        step_fn(move |ctx, state| {
            let steps = steps.clone();
            async move {
                steps.fetch_add(1, SeqCst);
                if phase(&state) == 0 {
                    return Ok(Transition::Wait {
                        state: json!({"phase": 1}),
                        until: ctx.now() + jiff::SignedDuration::from_mins(10),
                    });
                }
                let got = ctx.take_inbox().len();
                Ok(Transition::Done {
                    state,
                    output: json!(got),
                })
            }
            .boxed()
        }),
    )
}

/// One runtime that holds a parent and its child, on a manual clock.
fn family(
    store: &DynStore,
    parent: &FnAgent,
    child: &FnAgent,
    cell: &RtCell,
    clock: &ManualClock,
) -> Runtime {
    let rt = builder(store, &uniq("w"), parent)
        .agent(child.clone())
        .clock(clock.clone())
        .build();
    cell.set(rt.clone()).ok().expect("set once");
    rt
}

/// Wait until the store has injected at least `at_least` faults of `method`.
async fn wait_injected(faulty: &FaultyStore, method: Method, at_least: u64, what: &str) {
    wait_until(what, || faulty.injected(method) >= at_least).await;
}

// ---------------------------------------------------------------------------
// Cases
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Continuing another run
// ---------------------------------------------------------------------------

/// A state that remembers what it continued, so a continuation is visible in the stored run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Chain {
    text: String,
    /// The texts of the runs before this one, oldest first.
    before: Vec<String>,
}

fn said(input: &Inbound) -> String {
    input.payload["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn say(text: &str) -> Inbound {
    Inbound::new("message", json!({ "text": text }))
}

fn chain_start(input: &Inbound) -> Chain {
    Chain {
        text: said(input),
        before: Vec::new(),
    }
}

fn chain_continued(input: &Inbound, prior: &Chain) -> Chain {
    let mut before = prior.before.clone();
    before.push(prior.text.clone());
    Chain {
        text: said(input),
        before,
    }
}

fn chain_of(view: &RunView) -> Chain {
    serde_json::from_value(view.state.clone()).expect("the run holds a Chain")
}

/// An agent that finishes at its first step and carries `before` over a continuation.
struct ChainAgent(String);

#[async_trait]
impl Agent for ChainAgent {
    type State = Chain;

    fn name(&self) -> &str {
        &self.0
    }

    fn init(&self, input: Inbound) -> Result<Chain, AgentError> {
        Ok(chain_start(&input))
    }

    fn init_continuing(
        &self,
        input: Inbound,
        prior: &Chain,
        _prior_run: RunId,
    ) -> Result<Chain, AgentError> {
        Ok(chain_continued(&input, prior))
    }

    async fn step(&self, _ctx: &mut Ctx, state: Chain) -> Result<Transition<Chain>, AgentError> {
        Ok(Transition::Done {
            output: json!({"text": state.text}),
            state,
        })
    }
}

/// A starter that refuses every input, continuing or not.
struct RefusingStarter(String);

impl AgentStarter for RefusingStarter {
    type State = Chain;

    fn name(&self) -> &str {
        &self.0
    }

    fn init(&self, _input: Inbound) -> Result<Chain, AgentError> {
        Err(AgentError::permanent("unusable start message: no"))
    }

    fn init_continuing(
        &self,
        _input: Inbound,
        _prior: &Chain,
        _prior_run: RunId,
    ) -> Result<Chain, AgentError> {
        Err(AgentError::permanent("unusable start message: no"))
    }
}

/// The start-only half of [`ChainAgent`], what an A2A front registers.
struct ChainStarter(String);

impl AgentStarter for ChainStarter {
    type State = Chain;

    fn name(&self) -> &str {
        &self.0
    }

    fn init(&self, input: Inbound) -> Result<Chain, AgentError> {
        Ok(chain_start(&input))
    }

    fn init_continuing(
        &self,
        input: Inbound,
        prior: &Chain,
        _prior_run: RunId,
    ) -> Result<Chain, AgentError> {
        Ok(chain_continued(&input, prior))
    }
}

/// The state of a session round: what it said, what the rounds before it said, and the messages
/// that were steered into it while it worked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Round {
    text: String,
    before: Vec<String>,
    steered: Vec<String>,
}

/// A session round's agent. It carries `before` over a continuation like [`ChainAgent`]; when
/// `waits` it parks until a message arrives (a steer) and finishes with it, otherwise it finishes
/// at its first step.
struct RoundAgent {
    name: String,
    waits: bool,
}

#[async_trait]
impl Agent for RoundAgent {
    type State = Round;

    fn name(&self) -> &str {
        &self.name
    }

    fn init(&self, input: Inbound) -> Result<Round, AgentError> {
        Ok(Round {
            text: said(&input),
            before: Vec::new(),
            steered: Vec::new(),
        })
    }

    fn init_continuing(
        &self,
        input: Inbound,
        prior: &Round,
        _prior_run: RunId,
    ) -> Result<Round, AgentError> {
        let mut before = prior.before.clone();
        before.push(prior.text.clone());
        Ok(Round {
            text: said(&input),
            before,
            steered: Vec::new(),
        })
    }

    async fn step(&self, ctx: &mut Ctx, mut state: Round) -> Result<Transition<Round>, AgentError> {
        if self.waits {
            let inbox = ctx.take_inbox();
            if inbox.is_empty() {
                return Ok(Transition::Park {
                    state,
                    wake_at: None,
                });
            }
            state.steered.extend(inbox.iter().map(said));
        }
        Ok(Transition::Done {
            output: json!({"text": state.text}),
            state,
        })
    }
}

/// A session round that parks on a 60 s timer while `park` is set (a round waiting for a child of
/// its own, as an `LlmAgent` does) and finishes at its first step once it is not.
struct TimedRound {
    name: String,
    park: Arc<AtomicBool>,
}

#[async_trait]
impl Agent for TimedRound {
    type State = Round;

    fn name(&self) -> &str {
        &self.name
    }

    fn init(&self, input: Inbound) -> Result<Round, AgentError> {
        Ok(Round {
            text: said(&input),
            before: Vec::new(),
            steered: Vec::new(),
        })
    }

    fn init_continuing(
        &self,
        input: Inbound,
        prior: &Round,
        _prior_run: RunId,
    ) -> Result<Round, AgentError> {
        let mut before = prior.before.clone();
        before.push(prior.text.clone());
        Ok(Round {
            text: said(&input),
            before,
            steered: Vec::new(),
        })
    }

    async fn step(&self, ctx: &mut Ctx, state: Round) -> Result<Transition<Round>, AgentError> {
        if self.park.load(SeqCst) {
            return Ok(Transition::Park {
                state,
                wake_at: Some(ctx.now() + WAIT),
            });
        }
        Ok(Transition::Done {
            output: json!({"text": state.text}),
            state,
        })
    }
}

fn round_of(view: &RunView) -> Round {
    serde_json::from_value(view.state.clone()).expect("the run holds a Round")
}

/// A parent that records every message it is sent and finishes at the first one.
fn collecting_parent(name: &str, seen: &Arc<Cell<Vec<Inbound>>>) -> FnAgent {
    let seen = seen.clone();
    fn_agent(
        name,
        step_fn(move |ctx, state| {
            let seen = seen.clone();
            async move {
                let inbox = ctx.take_inbox();
                if inbox.is_empty() {
                    return Ok(Transition::Park {
                        state,
                        wake_at: None,
                    });
                }
                seen.with(|state| state.extend(inbox));
                Ok(Transition::Done {
                    state,
                    output: json!(null),
                })
            }
            .boxed()
        }),
    )
}

/// The documented shape of a session conversation id, held beyond the doctest.
#[test]
fn the_session_conversation_id_has_the_documented_shape() {
    let session = RunId::new();
    for parent in ["alice:ctx1", "a/s/b", "100%", "/", ""] {
        let id = session_conversation_id(parent, session);
        assert!(id.ends_with(&format!("/s/{session}")), "{id}");
        assert_eq!(
            parse_session_conversation_id(&id),
            Some((parent.to_owned(), session))
        );
        assert!(id.starts_with(&adam_runtime::session_conversation_prefix(parent)));
    }
    assert_eq!(
        session_conversation_id("alice:ctx1", session),
        format!("alice:ctx1/s/{session}")
    );
    assert_ne!(
        session_conversation_id("alice:ctx1", session),
        session_conversation_id("alice:ctx10", session)
    );
}

mod cases {
    use super::*;

    /// A step records a side effect, the worker dies before committing,
    /// another worker takes over: the effect does not run again.
    pub async fn crash_safety(store: DynStore) {
        let name = uniq("crash");
        let effects = Arc::new(AtomicUsize::new(0));
        let first = Arc::new(AtomicBool::new(true));
        let reached = Arc::new(Notify::new());
        let agent = fn_agent(
            &name,
            step_fn({
                let (effects, first, reached) = (effects.clone(), first.clone(), reached.clone());
                move |ctx, state| {
                    let (effects, first, reached) =
                        (effects.clone(), first.clone(), reached.clone());
                    async move {
                        let charged: Result<u32, String> = ctx
                            .step("charge", || async move {
                                effects.fetch_add(1, SeqCst);
                                Ok(7)
                            })
                            .await?;
                        if first.swap(false, SeqCst) {
                            // Side effect recorded; die before committing.
                            reached.notify_one();
                            std::future::pending::<()>().await;
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!(charged.unwrap_or(0)),
                        })
                    }
                    .boxed()
                }
            }),
        );

        let short = |worker: &str| {
            builder(&store, worker, &agent)
                .lease_ttl(Duration::from_millis(300))
                .build()
        };
        let (a, b) = (short("crash-a"), short("crash-b"));
        let run = a.start(&name, inbound(), None).await.expect("start");

        let doomed = spawn_worker(&a);
        notified(&reached, "the side effect").await;
        doomed.handle.abort(); // the worker vanishes, mid-step, lease held
        assert!(doomed.handle.await.expect_err("aborted").is_cancelled());
        assert_eq!(count(&effects), 1);
        assert_eq!(
            a.view(run).await.expect("view").expect("run").status,
            RunStatus::Runnable
        );

        let survivor = spawn_worker(&b);
        let view = wait_done(&b, run).await;
        survivor.stop().await;

        assert_eq!(view.output, Some(json!(7)));
        assert_eq!(count(&effects), 1, "the recorded effect must not run again");
    }

    /// 8 workers over 50 runs: steps of one run are linear, all end `Done`.
    pub async fn no_double_advance(store: DynStore) {
        const RUNS: usize = 50;
        const STEPS: u64 = 5;
        let name = uniq("linear");
        let active = Arc::new(Cell::new(HashSet::<RunId>::new()));
        let seen = Arc::new(Cell::new(HashMap::<RunId, Vec<u64>>::new()));
        let violations = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let (active, seen, violations) = (active.clone(), seen.clone(), violations.clone());
                move |ctx, state| {
                    let (active, seen, violations) =
                        (active.clone(), seen.clone(), violations.clone());
                    async move {
                        let run = ctx.run_id();
                        let n = state.get("n").and_then(Value::as_u64).unwrap_or(0);
                        if !active.with(|state| state.insert(run)) {
                            violations.fetch_add(1, SeqCst);
                        }
                        seen.with(|state| state.entry(run).or_default().push(n));
                        tokio::time::sleep(Duration::from_millis(3)).await;
                        active.with(|state| state.remove(&run));
                        Ok(if n + 1 >= STEPS {
                            Transition::Done {
                                state,
                                output: json!(n),
                            }
                        } else {
                            Transition::Continue(json!({ "n": n + 1 }))
                        })
                    }
                    .boxed()
                }
            }),
        );

        let runtimes: Vec<Runtime> = (0..8)
            .map(|i| {
                builder(&store, &format!("lin-{i}"), &agent)
                    .concurrency(2)
                    .build()
            })
            .collect();
        let mut runs = Vec::new();
        for _ in 0..RUNS {
            runs.push(
                runtimes[0]
                    .start(&name, Inbound::new("start", json!({"n": 0})), None)
                    .await
                    .expect("start"),
            );
        }
        let workers: Vec<Worker> = runtimes.iter().map(spawn_worker).collect();
        for run in &runs {
            wait_done(&runtimes[0], *run).await;
        }
        for w in workers {
            w.stop().await;
        }

        assert_eq!(count(&violations), 0, "two steps of one run overlapped");
        seen.with(|seen| {
            assert_eq!(seen.len(), RUNS);
            for run in &runs {
                assert_eq!(seen[run], (0..STEPS).collect::<Vec<_>>(), "run {run}");
            }
        })
    }

    /// Parks, `deliver` wakes it, the next step sees the message.
    pub async fn park_and_deliver(store: DynStore) {
        let name = uniq("park");
        let steps = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let steps = steps.clone();
                move |ctx, state| {
                    let steps = steps.clone();
                    async move {
                        steps.fetch_add(1, SeqCst);
                        if phase(&state) == 0 {
                            return Ok(Transition::Park {
                                state: json!({"phase": 1, "question": "name?"}),
                                wake_at: None,
                            });
                        }
                        let texts: Vec<Value> = ctx
                            .take_inbox()
                            .into_iter()
                            .map(|m| m.payload["text"].clone())
                            .collect();
                        Ok(Transition::Done {
                            state,
                            output: json!(texts),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);

        let parked = wait_waiting(&rt, run).await;
        assert_eq!(
            parked.state["question"], "name?",
            "view exposes the parked state"
        );
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(
            count(&steps),
            1,
            "a parked run without timer is never stepped"
        );

        rt.deliver(run, Inbound::new("message", json!({"text": "ada"})))
            .await
            .expect("deliver");
        let done = wait_done(&rt, run).await;
        worker.stop().await;

        assert_eq!(done.output, Some(json!(["ada"])));
        assert_eq!(done.pending_inbox, 0);
        assert_eq!(count(&steps), 2);
    }

    /// A message delivered while a step is in flight neither is lost nor
    /// discards the step: it is merged into the commit.
    ///
    /// The step is held at a gate until the message is delivered, so it is
    /// always delivered *during* the step (a sleep in the step let a loaded
    /// machine deliver it after the step had committed).
    pub async fn deliver_during_step_is_merged(store: DynStore) {
        let name = uniq("merge");
        let phase0_runs = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let agent = fn_agent(
            &name,
            step_fn({
                let (phase0_runs, started, gate) =
                    (phase0_runs.clone(), started.clone(), gate.clone());
                move |ctx, state| {
                    let (phase0_runs, started, gate) =
                        (phase0_runs.clone(), started.clone(), gate.clone());
                    async move {
                        if phase(&state) == 0 {
                            phase0_runs.fetch_add(1, SeqCst);
                            started.notify_one();
                            notified(&gate, "the message to be delivered").await;
                            return Ok(Transition::Continue(json!({"phase": 1})));
                        }
                        let texts: Vec<Value> = ctx
                            .take_inbox()
                            .into_iter()
                            .map(|m| m.payload["text"].clone())
                            .collect();
                        Ok(Transition::Done {
                            state,
                            output: json!(texts),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);

        notified(&started, "step 0").await;
        rt.deliver(run, Inbound::new("message", json!({"text": "late"})))
            .await
            .expect("deliver");
        gate.notify_one(); // only now may the step return and commit
        let done = wait_done(&rt, run).await;
        worker.stop().await;

        assert_eq!(done.output, Some(json!(["late"])));
        assert_eq!(
            count(&phase0_runs),
            1,
            "the in-flight step must not be replayed"
        );
    }

    /// One agent for the cases below: phase 0 holds at a gate (so `deliver` is delivered *during*
    /// the step), says what `Ctx::arrived` reported, and returns `Done`; phase 1 reads the inbox and
    /// returns `Done` with the texts it read (a child's notice has none). `reopen` is whether it
    /// asked to go on. It says it has read the message `READ_BEFORE`.
    async fn finishing_agent(
        store: &DynStore,
        name: &str,
        reopen: bool,
        deliver: &[Inbound],
    ) -> (Runtime, RunId, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let phase0_runs = Arc::new(AtomicUsize::new(0));
        let arrived = Arc::new(AtomicUsize::new(usize::MAX));
        let started = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let agent = fn_agent(
            name,
            step_fn({
                let (phase0_runs, arrived, started, gate) = (
                    phase0_runs.clone(),
                    arrived.clone(),
                    started.clone(),
                    gate.clone(),
                );
                move |ctx, state| {
                    let (phase0_runs, arrived, started, gate) = (
                        phase0_runs.clone(),
                        arrived.clone(),
                        started.clone(),
                        gate.clone(),
                    );
                    async move {
                        if phase(&state) == 0 {
                            phase0_runs.fetch_add(1, SeqCst);
                            if reopen {
                                ctx.reopen_on_arrival();
                            }
                            ctx.read_already(&[READ_BEFORE.to_owned()]);
                            started.notify_one();
                            notified(&gate, "the message to be delivered").await;
                            arrived.store(ctx.arrived().await.expect("arrived"), SeqCst);
                            return Ok(Transition::Done {
                                state: json!({"phase": 1}),
                                output: json!("first"),
                            });
                        }
                        let texts: Vec<Value> = ctx
                            .take_inbox()
                            .into_iter()
                            .filter(|m| m.kind != RUN_FINISHED_KIND)
                            .map(|m| m.payload["text"].clone())
                            .collect();
                        Ok(Transition::Done {
                            state,
                            output: json!(texts),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(store, &agent);
        let run = rt.start(name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&started, "step 0").await;
        for message in deliver {
            rt.deliver(run, message.clone()).await.expect("deliver");
        }
        gate.notify_one(); // only now may the step return and commit
        wait_done(&rt, run).await;
        worker.stop().await;
        (rt, run, phase0_runs, arrived)
    }

    /// An agent that asked to go on is not finished past a message that arrived while it stepped:
    /// the `Done` is committed as a step that goes on, the next transition reads the message, and
    /// only the `Done` after it ends the run. The first transition is not replayed, and
    /// `Ctx::arrived` said one message had come meanwhile.
    pub async fn a_done_that_asked_to_reopen_goes_on_when_a_message_arrived(store: DynStore) {
        let name = uniq("reopen");
        let (rt, run, phase0_runs, arrived) = finishing_agent(&store, &name, true, &[late()]).await;
        let view = rt.view(run).await.unwrap().unwrap();
        assert_eq!(view.status, RunStatus::Done);
        assert_eq!(
            view.output,
            Some(json!(["late"])),
            "the run finished after reading the message, not with the first answer"
        );
        assert_eq!(view.pending_inbox, 0, "nothing is left unread");
        assert_eq!(
            count(&phase0_runs),
            1,
            "the first transition is not replayed"
        );
        assert_eq!(arrived.load(SeqCst), 1);
    }

    /// Asking to go on costs nothing when nothing arrived: the `Done` ends the run as always.
    pub async fn a_done_that_asked_to_reopen_finishes_when_nothing_arrived(store: DynStore) {
        let name = uniq("reopen-quiet");
        let (rt, run, phase0_runs, arrived) = finishing_agent(&store, &name, true, &[]).await;
        let view = rt.view(run).await.unwrap().unwrap();
        assert_eq!(view.status, RunStatus::Done);
        assert_eq!(view.output, Some(json!("first")));
        assert_eq!(count(&phase0_runs), 1);
        assert_eq!(arrived.load(SeqCst), 0);
    }

    /// A child's notice that lands while the run finishes is not news: the run read its children
    /// already (from the notice or the store), and the same notice a moment later, after the
    /// commit, is refused. `Ctx::arrived` does not count it and the commit does not reopen the run,
    /// so a parent that settled its wait at its timer does not take another turn (a model call)
    /// because the child's notice raced the timer.
    pub async fn a_childs_notice_that_lands_while_a_run_finishes_does_not_reopen_it(
        store: DynStore,
    ) {
        let name = uniq("reopen-notice");
        let (rt, run, phase0_runs, arrived) =
            finishing_agent(&store, &name, true, &[finished_notice()]).await;
        let view = rt.view(run).await.unwrap().unwrap();
        assert_eq!(view.status, RunStatus::Done);
        assert_eq!(view.output, Some(json!("first")), "the first answer stands");
        assert_eq!(count(&phase0_runs), 1);
        assert_eq!(arrived.load(SeqCst), 0, "a notice is not an arrival");
        assert_eq!(view.pending_inbox, 1, "it stays in a run that is over");
        let after = rt.deliver(run, finished_notice()).await;
        assert!(
            matches!(after, Err(RuntimeError::Finished { .. })),
            "the same notice after the commit is refused: {after:?}"
        );
    }

    /// A notice beside a message does not hide it: the message counts and reopens the run, alone.
    pub async fn a_message_beside_a_childs_notice_still_reopens_the_run(store: DynStore) {
        let name = uniq("reopen-both");
        let (rt, run, phase0_runs, arrived) =
            finishing_agent(&store, &name, true, &[finished_notice(), late()]).await;
        let view = rt.view(run).await.unwrap().unwrap();
        assert_eq!(view.status, RunStatus::Done);
        assert_eq!(view.output, Some(json!(["late"])));
        assert_eq!(count(&phase0_runs), 1);
        assert_eq!(arrived.load(SeqCst), 1, "only the message counts");
    }

    /// A copy of a message the run has read, delivered again while the run finishes, is not news:
    /// `Ctx::arrived` does not count it and the commit does not reopen the run, so the run does not
    /// take a turn (a model call) with nothing new to answer.
    pub async fn a_copy_of_a_message_the_run_read_does_not_reopen_it(store: DynStore) {
        let name = uniq("reopen-copy");
        let (rt, run, phase0_runs, arrived) =
            finishing_agent(&store, &name, true, &[copy_of_a_read_message()]).await;
        let view = rt.view(run).await.unwrap().unwrap();
        assert_eq!(view.status, RunStatus::Done);
        assert_eq!(view.output, Some(json!("first")), "the first answer stands");
        assert_eq!(count(&phase0_runs), 1);
        assert_eq!(arrived.load(SeqCst), 0, "a copy is not an arrival");
        assert_eq!(view.pending_inbox, 1, "it stays in a run that is over");
    }

    /// A copy beside a new message does not hide it: the new one counts and reopens the run.
    pub async fn a_message_beside_a_copy_still_reopens_the_run(store: DynStore) {
        let name = uniq("reopen-copy-both");
        let (rt, run, phase0_runs, arrived) =
            finishing_agent(&store, &name, true, &[copy_of_a_read_message(), late()]).await;
        let view = rt.view(run).await.unwrap().unwrap();
        assert_eq!(view.status, RunStatus::Done);
        assert_eq!(view.output, Some(json!(["copy", "late"])));
        assert_eq!(count(&phase0_runs), 1);
        assert_eq!(arrived.load(SeqCst), 1, "only the new message counts");
    }

    /// An agent that did not ask is committed exactly as before: it finishes, and the message that
    /// arrived meanwhile stays unread in a run that is over.
    pub async fn a_done_that_did_not_ask_finishes_past_a_message(store: DynStore) {
        let name = uniq("reopen-off");
        let (rt, run, _, _) = finishing_agent(&store, &name, false, &[late()]).await;
        let view = rt.view(run).await.unwrap().unwrap();
        assert_eq!(view.status, RunStatus::Done);
        assert_eq!(view.output, Some(json!("first")));
        assert_eq!(view.pending_inbox, 1);
    }

    /// A message arriving during the step that parks must not be slept through.
    /// The step is held at a gate until the message is delivered.
    pub async fn message_during_parking_step_wakes_the_run(store: DynStore) {
        let name = uniq("nosleep");
        let started = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let agent = fn_agent(
            &name,
            step_fn({
                let (started, gate) = (started.clone(), gate.clone());
                move |ctx, state| {
                    let (started, gate) = (started.clone(), gate.clone());
                    async move {
                        if phase(&state) == 0 {
                            started.notify_one();
                            notified(&gate, "the message to be delivered").await;
                            return Ok(Transition::Park {
                                state: json!({"phase": 1}),
                                wake_at: None,
                            });
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!(ctx.take_inbox().len()),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&started, "step 0").await;
        rt.deliver(run, Inbound::new("message", json!({})))
            .await
            .expect("deliver");
        gate.notify_one(); // only now may the step park
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!(1)));
    }

    /// A parked run with `wake_at` is not stepped before it, and is at it.
    ///
    /// The clock is frozen, so the run stays parked until the test moves time
    /// (sampling a 500 ms window for "parked" missed it on a loaded machine,
    /// and a wall-clock sleep only made "not stepped early" hold by chance).
    /// One millisecond short of `wake_at`, a probe run proves a claim pass
    /// really looked at the parked run and left it alone.
    pub async fn timers(store: DynStore) {
        let name = uniq("timer");
        let steps = Arc::new(AtomicUsize::new(0));
        let stepped_at = Arc::new(Cell::new(Vec::new()));
        let agent = fn_agent(
            &name,
            step_fn({
                let (steps, stepped_at) = (steps.clone(), stepped_at.clone());
                move |ctx, state| {
                    let (steps, stepped_at) = (steps.clone(), stepped_at.clone());
                    async move {
                        steps.fetch_add(1, SeqCst);
                        stepped_at.with(|state| state.push(ctx.now()));
                        if phase(&state) == 0 {
                            return Ok(Transition::Park {
                                state: json!({"phase": 1}),
                                wake_at: Some(ctx.now() + jiff::SignedDuration::from_millis(500)),
                            });
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!("woke"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let probe = probe_agent();
        let clock = FrozenClock::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .agent(probe.clone())
            .clock(clock.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);

        let parked = wait_for(&rt, run, "parked on a timer", |v| {
            v.status == RunStatus::Parked
        })
        .await;
        let wake_at = parked.wake_at.expect("timer set");
        assert!(!parked.waiting, "a timer is not 'waiting for input'");

        clock.advance(Duration::from_millis(499));
        claim_pass(&rt, &probe).await;
        assert_eq!(count(&steps), 1, "not stepped before wake_at");
        let view = rt.view(run).await.expect("view").expect("run");
        assert_eq!(view.status, RunStatus::Parked);

        clock.advance(Duration::from_millis(1));
        wait_done(&rt, run).await;
        worker.stop().await;
        stepped_at.with(|stepped_at| {
            assert_eq!(stepped_at.len(), 2);
            assert!(
                stepped_at[1] >= wake_at,
                "stepped at {} before {wake_at}",
                stepped_at[1]
            );
        })
    }

    /// Same with a timer of one hour, fired by advancing an injected clock.
    pub async fn timers_with_manual_clock(store: DynStore) {
        let name = uniq("clock");
        let steps = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let steps = steps.clone();
                move |ctx, state| {
                    let steps = steps.clone();
                    async move {
                        steps.fetch_add(1, SeqCst);
                        if phase(&state) == 0 {
                            return Ok(Transition::Park {
                                state: json!({"phase": 1}),
                                wake_at: Some(ctx.now() + jiff::SignedDuration::from_hours(1)),
                            });
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!(null),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .clock(clock.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);

        wait_for(&rt, run, "parked", |v| v.status == RunStatus::Parked).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(count(&steps), 1);
        clock.advance(Duration::from_secs(2 * 3600));
        wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(count(&steps), 2);
    }

    /// `Transition::Wait`: the run waits for the person, not on a timer, until the limit steps it
    /// with an empty inbox; a message ends the wait before that.
    pub async fn a_wait_reads_as_waiting_and_ends_at_its_limit(store: DynStore) {
        for answered in [false, true] {
            let name = uniq("wait");
            let steps = Arc::new(AtomicUsize::new(0));
            let agent = waits_ten_minutes(&name, &steps);
            let probe = probe_agent();
            let clock = FrozenClock::new();
            let rt = builder(&store, &uniq("w"), &agent)
                .agent(probe.clone())
                .clock(clock.clone())
                .build();
            let run = rt.start(&name, inbound(), None).await.expect("start");
            let worker = spawn_worker(&rt);
            let parked = wait_for(&rt, run, "waiting", |v| v.waiting).await;
            assert_eq!(parked.wake_at, None, "the limit is no timer of the agent");

            clock.advance(Duration::from_secs(599));
            claim_pass(&rt, &probe).await;
            assert_eq!(count(&steps), 1, "not stepped before the limit");
            if answered {
                rt.deliver(run, inbound()).await.expect("deliver");
            } else {
                clock.advance(Duration::from_secs(1));
            }
            let done = wait_done(&rt, run).await;
            worker.stop().await;
            assert_eq!(done.output, Some(json!(usize::from(answered))));
            assert_eq!(count(&steps), 2);
        }
    }

    /// A child is looked at every minute for its parent: those looks neither end its wait nor lose
    /// the limit, which still steps it.
    pub async fn a_childs_wait_outlives_the_looks_at_its_parent(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("waits"));
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let steps = Arc::new(AtomicUsize::new(0));
        let clock = ManualClock::new();
        let rt = family(
            &store,
            &parent_of(&name, &child_name, &cell, &watch),
            &waits_ten_minutes(&child_name, &steps),
            &cell,
            &clock,
        );
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let child = child_run_id(parent, "call-1");
        wait_for(&rt, parent, "the parent parked", |v| {
            v.status == RunStatus::Parked
        })
        .await;
        let mut version = wait_for(&rt, child, "the child waiting", |v| v.waiting)
            .await
            .version;
        for _ in 0..3 {
            clock.advance(Duration::from_secs(61));
            let looked =
                wait_for(&rt, child, "a look at the parent", |v| v.version > version).await;
            assert!(looked.waiting && looked.wake_at.is_none(), "{looked:?}");
            assert_eq!(count(&steps), 1, "a look does not step the child");
            version = looked.version;
        }
        clock.advance(Duration::from_secs(600));
        wait_done(&rt, child).await;
        wait_done(&rt, parent).await;
        worker.stop().await;
        assert_eq!(count(&steps), 2);
    }

    /// Transient errors retry with growing `wake_at`, then fail.
    ///
    /// The clock is frozen, so a scheduled retry stays scheduled until the
    /// test moves time: each backoff is read from the stored `wake_at` at
    /// leisure and is exact, instead of sampling a window of `initial` ms
    /// (150) that a stalled poll on a loaded machine can miss entirely.
    pub async fn retries_back_off_then_fail(store: DynStore) {
        let name = uniq("retry");
        let calls = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let calls = calls.clone();
                move |ctx, _state| {
                    let calls = calls.clone();
                    async move {
                        let r: Result<u32, String> = ctx
                            .step("flaky", || async move {
                                calls.fetch_add(1, SeqCst);
                                Err("boom".to_owned())
                            })
                            .await?;
                        match r {
                            Ok(_) => Err(AgentError::permanent("unreachable")),
                            Err(e) => Err(AgentError::transient(e)),
                        }
                    }
                    .boxed()
                }
            }),
        );
        let policy =
            RetryPolicy::new(3).with_backoff(Duration::from_millis(150), Duration::from_secs(5));
        let sink = CollectingSink::new();
        let clock = FrozenClock::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .retry(policy)
            .clock(clock.clone())
            .event_sink(sink.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);

        // After each failed try the run waits, runnable, for its backoff to
        // pass. Time is frozen, so `wake_at - now` is exactly that backoff,
        // and the run cannot be tried again before the test advances time.
        let mut delays: Vec<i128> = Vec::new();
        for failed_tries in 1..=2u32 {
            let v = wait_for(&rt, run, "a retry is scheduled", |v| {
                v.attempt == failed_tries && v.wake_at.is_some()
            })
            .await;
            assert_eq!(v.status, RunStatus::Runnable);
            let delay = v.wake_at.expect("wake_at") - clock.now();
            assert_eq!(
                count(&calls),
                failed_tries as usize,
                "not tried again before its backoff has passed"
            );
            delays.push(delay.as_millis());
            clock.advance(std::time::Duration::try_from(delay).expect("a backoff in the future"));
        }
        let last = wait_for(&rt, run, "gave up", |v| v.status == RunStatus::Failed).await;
        worker.stop().await;

        assert_eq!(delays, [150, 300], "two retries with doubling backoff");
        assert_eq!(last.attempt, 3);
        let error = last.error.expect("error");
        assert!(
            error.contains("gave up after 3 attempts") && error.contains("boom"),
            "{error}"
        );
        assert_eq!(count(&calls), 3, "each try re-runs its steps");
        let retry_events = sink
            .events_for(run)
            .into_iter()
            .filter(|e| matches!(e, RunEvent::Status { status: RunStatus::Runnable, detail: Some(d) } if d.contains("retrying")))
            .count();
        assert_eq!(retry_events, 2);
    }

    /// An error of a step that names its policy (ADR 0061): `rate_limited` makes it a rate limit,
    /// else it is a plain transient error.
    #[derive(Debug, Serialize, Deserialize)]
    struct Flaky {
        message: String,
        rate_limited: bool,
    }

    impl std::fmt::Display for Flaky {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.message)
        }
    }

    impl std::error::Error for Flaky {}

    impl Classify for Flaky {
        fn class(&self) -> adam_error::ErrorClass {
            if self.rate_limited {
                adam_error::ErrorClass::RateLimited
            } else {
                adam_error::ErrorClass::Transient
            }
        }
    }

    /// An agent whose every transition runs `key`'s step under `policy(attempt)`, failing with a
    /// [`Flaky`] (a rate limit when `rate_limited`), and whose `calls` count the tries.
    fn flaky_agent(
        name: &str,
        calls: &Arc<AtomicUsize>,
        rate_limited: bool,
        policy: fn(u32) -> (&'static str, RetryPolicy),
    ) -> FnAgent {
        fn_agent(
            name,
            step_fn({
                let calls = calls.clone();
                move |ctx, _state| {
                    let calls = calls.clone();
                    async move {
                        let (key, policy) = policy(ctx.attempt());
                        let r: Result<u32, Flaky> = ctx
                            .step_retrying("fetch", key, policy, || async move {
                                calls.fetch_add(1, SeqCst);
                                Err(Flaky {
                                    message: "down".to_owned(),
                                    rate_limited,
                                })
                            })
                            .await?;
                        Err(AgentError::permanent(format!("not retryable: {r:?}")))
                    }
                    .boxed()
                }
            }),
        )
    }

    /// A step that names its policy is retried under it, not the runtime's: its backoff, its
    /// attempts, counted under its key (ADR 0061, decisions 3 and 4).
    pub async fn a_step_retries_under_its_own_policy(store: DynStore) {
        let name = uniq("own-policy");
        let calls = Arc::new(AtomicUsize::new(0));
        let agent = flaky_agent(&name, &calls, false, |_| {
            (
                "fetch",
                RetryPolicy::new(2).with_backoff(Duration::from_millis(70), Duration::from_secs(1)),
            )
        });
        let clock = FrozenClock::new();
        let sink = CollectingSink::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .retry(RetryPolicy::new(9).with_backoff(Duration::from_secs(5), Duration::from_secs(5)))
            .clock(clock.clone())
            .event_sink(sink.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let v = wait_for(&rt, run, "a retry is scheduled", |v| {
            v.attempt == 1 && v.wake_at.is_some()
        })
        .await;
        let delay = v.wake_at.expect("wake_at") - clock.now();
        assert_eq!(
            delay.as_millis(),
            70,
            "the step's backoff, not the runtime's"
        );
        clock.advance(Duration::from_millis(70));
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        let error = failed.error.expect("error");
        assert!(
            error.contains("gave up after 2 attempts of `fetch`") && error.contains("down"),
            "{error}"
        );
        assert_eq!((failed.attempt, count(&calls)), (2, 2));
        let detail = sink
            .events_for(run)
            .into_iter()
            .find_map(|e| match e {
                RunEvent::Status {
                    status: RunStatus::Runnable,
                    detail: Some(d),
                } if d.contains("retrying") => Some(d),
                _ => None,
            })
            .expect("a retry event");
        assert!(
            detail.starts_with("attempt 1 of 2 of `fetch` failed"),
            "{detail}"
        );
    }

    /// A policy retries only the classes it names: a transient error under a policy that retries
    /// rate limits fails the run at once.
    pub async fn a_policy_retries_only_its_classes(store: DynStore) {
        let name = uniq("classes");
        let calls = Arc::new(AtomicUsize::new(0));
        let agent = flaky_agent(&name, &calls, false, |_| {
            (
                "fetch",
                RetryPolicy::new(5).with_retry_on(adam_runtime::RetryClasses::of([
                    adam_error::ErrorClass::RateLimited,
                ])),
            )
        });
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        let error = failed.error.expect("error");
        assert!(
            error.contains("the policy of `fetch` does not retry transient"),
            "{error}"
        );
        assert_eq!(count(&calls), 1);

        // The same policy retries a rate limit.
        let name = uniq("classes-rl");
        let calls = Arc::new(AtomicUsize::new(0));
        let agent = flaky_agent(&name, &calls, true, |_| {
            (
                "fetch",
                RetryPolicy::new(3)
                    .with_backoff(Duration::ZERO, Duration::ZERO)
                    .with_retry_on(adam_runtime::RetryClasses::of([
                        adam_error::ErrorClass::RateLimited,
                    ])),
            )
        });
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        assert!(
            failed
                .error
                .expect("error")
                .contains("gave up after 3 attempts of `fetch`")
        );
        assert_eq!(count(&calls), 3);

        // A plain transient error with a hint is a rate limit: a policy that retries only
        // transient errors does not retry it.
        let name = uniq("classes-hint");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, _state| {
                async move {
                    Err(
                        AgentError::transient_after("slow down", Duration::from_millis(1))
                            .with_retry(
                                "fetch",
                                RetryPolicy::new(5).with_retry_on(adam_runtime::RetryClasses::of(
                                    [adam_error::ErrorClass::Transient],
                                )),
                            ),
                    )
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        let error = failed.error.expect("error");
        assert!(
            error.contains("the policy of `fetch` does not retry rate-limited"),
            "{error}"
        );
    }

    /// A key's policy is recorded at its first failure: code that names another policy for a later
    /// attempt (a deploy in between) does not change the retries of a run already failing.
    pub async fn the_recorded_policy_outlives_a_change_in_code(store: DynStore) {
        let name = uniq("recorded");
        let calls = Arc::new(AtomicUsize::new(0));
        let agent = flaky_agent(&name, &calls, false, |attempt| {
            let attempts = if attempt == 0 { 3 } else { 10 };
            (
                "fetch",
                RetryPolicy::new(attempts).with_backoff(Duration::ZERO, Duration::ZERO),
            )
        });
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        assert!(
            failed
                .error
                .expect("error")
                .contains("gave up after 3 attempts of `fetch`")
        );
        assert_eq!(
            count(&calls),
            3,
            "the first failure's policy, not the later code's"
        );
    }

    /// `Ctx::retries_left` is what the worker decides: under a policy of three attempts a transition
    /// that keeps failing sees 2, 1 and 0, and the failure of the one that saw 0 fails the run.
    pub async fn retries_left_counts_down_to_the_failure_that_ends_the_run(store: DynStore) {
        let name = uniq("retries-left");
        let seen = Arc::new(Cell::new(Vec::new()));
        let agent = fn_agent(
            &name,
            step_fn({
                let seen = seen.clone();
                move |ctx, _state| {
                    seen.with(|state| state.push(ctx.retries_left()));
                    async move { Err(AgentError::transient("unreachable")) }.boxed()
                }
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .retry(RetryPolicy::new(3).with_backoff(Duration::ZERO, Duration::ZERO))
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        assert!(
            failed
                .error
                .expect("error")
                .contains("gave up after 3 attempts: unreachable")
        );
        assert_eq!(
            seen.get(),
            vec![2, 1, 0],
            "one try per value, and none after the 0"
        );
    }

    /// An agent that reads `0` knows its failure would end the run, and can do something else
    /// (as an agent parks on an unreachable model once its retries are spent): the run is not failed.
    pub async fn the_last_attempt_is_known_before_it_fails(store: DynStore) {
        let name = uniq("retries-last");
        let seen = Arc::new(Cell::new(Vec::new()));
        let agent = fn_agent(
            &name,
            step_fn({
                let seen = seen.clone();
                move |ctx, state| {
                    let left = ctx.retries_left();
                    seen.with(|state| state.push(left));
                    async move {
                        if left == 0 {
                            Ok(Transition::Done {
                                state,
                                output: json!("waited instead"),
                            })
                        } else {
                            Err(AgentError::transient("unreachable"))
                        }
                    }
                    .boxed()
                }
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .retry(RetryPolicy::new(2).with_backoff(Duration::ZERO, Duration::ZERO))
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!("waited instead")));
        assert_eq!(seen.get(), vec![1, 0]);
    }

    /// The runtime's own policy is recorded at a run's first failure too: a worker that steps the
    /// run later under another runtime policy (a deploy in between) gives up where the first said.
    pub async fn the_runtime_policy_is_recorded_too(store: DynStore) {
        let name = uniq("runtime-recorded");
        let calls = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let calls = calls.clone();
                move |_ctx, _state| {
                    let calls = calls.clone();
                    async move {
                        calls.fetch_add(1, SeqCst);
                        Err(AgentError::transient("down"))
                    }
                    .boxed()
                }
            }),
        );
        let clock = FrozenClock::new();
        let first = builder(&store, &uniq("w"), &agent)
            .retry(RetryPolicy::new(2).with_backoff(Duration::from_secs(1), Duration::from_secs(1)))
            .clock(clock.clone())
            .build();
        let run = first.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&first);
        wait_for(&first, run, "a retry is scheduled", |v| {
            v.attempt == 1 && v.wake_at.is_some()
        })
        .await;
        worker.stop().await;

        let second = builder(&store, &uniq("w"), &agent)
            .retry(RetryPolicy::new(9).with_backoff(Duration::ZERO, Duration::ZERO))
            .clock(clock.clone())
            .build();
        clock.advance(Duration::from_secs(1));
        let worker = spawn_worker(&second);
        let failed = wait_failed(&second, run).await;
        worker.stop().await;
        let error = failed.error.expect("error");
        assert!(error.contains("gave up after 2 attempts: down"), "{error}");
        assert_eq!(
            count(&calls),
            2,
            "the policy of the first failure, not the second runtime's"
        );
    }

    /// Two steps that fail by turns, each under a policy that never runs out, stop at the run's
    /// ceiling of consecutive failures.
    pub async fn steps_that_fail_by_turns_stop_at_the_ceiling(store: DynStore) {
        let name = uniq("ceiling");
        let calls = Arc::new(AtomicUsize::new(0));
        let agent = flaky_agent(&name, &calls, false, |attempt| {
            let key = if attempt % 2 == 0 { "a" } else { "b" };
            (
                key,
                RetryPolicy::new(u32::MAX).with_backoff(Duration::ZERO, Duration::ZERO),
            )
        });
        let rt = builder(&store, &uniq("w"), &agent)
            .poll_interval(Duration::from_millis(1))
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let failed = wait_for_within(&rt, run, Duration::from_secs(120), "the ceiling", |v| {
            v.status == RunStatus::Failed
        })
        .await;
        worker.stop().await;
        let error = failed.error.expect("error");
        assert!(
            error.contains(&format!(
                "gave up after {} consecutive failed transitions",
                adam_runtime::MAX_CONSECUTIVE_FAILURES
            )),
            "{error}"
        );
        assert_eq!(failed.attempt, adam_runtime::MAX_CONSECUTIVE_FAILURES);
        assert_eq!(
            count(&calls),
            adam_runtime::MAX_CONSECUTIVE_FAILURES as usize
        );
    }

    /// A transition that succeeds clears the record: a step that fails once between successes is
    /// never given up on, however often that happens.
    pub async fn a_success_clears_the_record(store: DynStore) {
        let name = uniq("clears");
        let calls = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let calls = calls.clone();
                move |ctx, state| {
                    let calls = calls.clone();
                    async move {
                        let turns = state["turns"].as_u64().unwrap_or(0);
                        if turns == 4 {
                            return Ok(Transition::Done {
                                state,
                                output: json!("ok"),
                            });
                        }
                        let fail = ctx.attempt() == 0;
                        let r: Result<u32, Flaky> = ctx
                            .step_retrying(
                                "fetch",
                                "fetch",
                                RetryPolicy::new(2).with_backoff(Duration::ZERO, Duration::ZERO),
                                || async move {
                                    calls.fetch_add(1, SeqCst);
                                    if fail {
                                        Err(Flaky {
                                            message: "once".to_owned(),
                                            rate_limited: false,
                                        })
                                    } else {
                                        Ok(1)
                                    }
                                },
                            )
                            .await?;
                        assert!(r.is_ok());
                        Ok(Transition::Continue(json!({"turns": turns + 1})))
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.attempt, 0);
        assert_eq!(
            count(&calls),
            8,
            "each of four turns failed once, then passed"
        );
    }

    /// A transient error that clears ends `Done`, with the attempt reset.
    pub async fn retry_recovers_and_resets_attempt(store: DynStore) {
        let name = uniq("recover");
        let attempts_seen = Arc::new(Cell::new(Vec::new()));
        let agent = fn_agent(
            &name,
            step_fn({
                let attempts_seen = attempts_seen.clone();
                move |ctx, state| {
                    let attempts_seen = attempts_seen.clone();
                    async move {
                        attempts_seen.with(|state| state.push(ctx.attempt()));
                        if ctx.attempt() < 2 {
                            return Err(AgentError::transient("not yet"));
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!("ok"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .retry(
                RetryPolicy::new(5)
                    .with_backoff(Duration::from_millis(20), Duration::from_millis(100)),
            )
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(
            done.attempt, 0,
            "a successful transition resets the attempt"
        );
        assert_eq!(attempts_seen.get(), vec![0, 1, 2]);
    }

    /// `Permanent` fails at once, without retrying.
    pub async fn permanent_fails_immediately(store: DynStore) {
        let name = uniq("perm");
        let calls = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let calls = calls.clone();
                move |_ctx, _state| {
                    let calls = calls.clone();
                    async move {
                        calls.fetch_add(1, SeqCst);
                        Err(AgentError::permanent("no such customer"))
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let failed = wait_failed(&rt, run).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        worker.stop().await;
        assert_eq!(failed.error.as_deref(), Some("no such customer"));
        assert_eq!(count(&calls), 1);
    }

    /// The agent itself may fail a run.
    pub async fn agent_fail_transition(store: DynStore) {
        let name = uniq("agentfail");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, state| {
                async move {
                    Ok(Transition::Fail {
                        state,
                        error: "gave up".into(),
                    })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        assert_eq!(failed.error.as_deref(), Some("gave up"));
        assert_eq!(failed.output, None);
    }

    /// A different step name at a recorded seq fails the run, clearly.
    pub async fn non_determinism_fails_the_run(store: DynStore) {
        let name = uniq("nondet");
        let executed = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let executed = executed.clone();
                move |ctx, state| {
                    let executed = executed.clone();
                    async move {
                        let _: Result<u32, String> = ctx
                            .step("new-name", || async move {
                                executed.fetch_add(1, SeqCst);
                                Ok(1)
                            })
                            .await?;
                        Ok(Transition::Done {
                            state,
                            output: json!(null),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        store
            .journal_put(run, JournalEntry::ok(0, "old-name", json!(1)))
            .await
            .expect("seed journal");
        let worker = spawn_worker(&rt);
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        let error = failed.error.expect("error");
        assert!(
            error.contains("non-deterministic")
                && error.contains("old-name")
                && error.contains("new-name"),
            "{error}"
        );
        assert_eq!(count(&executed), 0);
    }

    /// A recorded `Err` is replayed as `Err`, without running the closure.
    pub async fn journal_replays_recorded_err(store: DynStore) {
        let name = uniq("replay-err");
        let executed = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let executed = executed.clone();
                move |ctx, state| {
                    let executed = executed.clone();
                    async move {
                        let r: Result<u32, String> = ctx
                            .step("call", || async move {
                                executed.fetch_add(1, SeqCst);
                                Ok(1)
                            })
                            .await?;
                        Ok(Transition::Done {
                            state,
                            output: json!(r.err()),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        store
            .journal_put(run, JournalEntry::err(0, "call", json!("boom")))
            .await
            .expect("seed journal");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!("boom")));
        assert_eq!(count(&executed), 0);
    }

    /// A contender of a race: what it answers after `delay_ms`, counting its runs, and setting
    /// `stopped` when its token fires.
    type Contender = Box<
        dyn FnOnce(adam_runtime::CancelToken) -> BoxFuture<'static, Result<String, String>> + Send,
    >;

    fn contender(
        answer: Result<&'static str, &'static str>,
        delay_ms: u64,
        runs: &Arc<AtomicUsize>,
        stopped: &Arc<AtomicBool>,
    ) -> Contender {
        let (runs, stopped) = (runs.clone(), stopped.clone());
        Box::new(move |token: adam_runtime::CancelToken| {
            runs.fetch_add(1, SeqCst);
            // The token outlives the dropped future: a task that watches it is what a contender's
            // own work (a process, a spawned task) would be.
            let watch = token.clone();
            tokio::spawn(async move {
                watch.cancelled().await;
                stopped.store(true, SeqCst);
            });
            async move {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                answer.map(str::to_owned).map_err(str::to_owned)
            }
            .boxed()
        })
    }

    /// An agent that races `contenders()` under the step `race` and ends with the outcome.
    fn racing(name: &str, contenders: Arc<dyn Fn() -> Vec<Contender> + Send + Sync>) -> FnAgent {
        fn_agent(
            name,
            step_fn(move |ctx, state| {
                let contenders = contenders();
                async move {
                    let raced: Result<(usize, String), Vec<String>> =
                        ctx.step_race("race", contenders).await?;
                    Ok(Transition::Done {
                        state,
                        output: serde_json::to_value(raced).expect("serialises"),
                    })
                }
                .boxed()
            }),
        )
    }

    /// The first success wins, an earlier failure does not end the race, and the losers' tokens
    /// fire (ADR 0062).
    pub async fn a_race_is_won_by_the_first_success_and_the_losers_are_stopped(store: DynStore) {
        let name = uniq("race");
        let runs = Arc::new(AtomicUsize::new(0));
        let stops: Vec<Arc<AtomicBool>> =
            (0..3).map(|_| Arc::new(AtomicBool::new(false))).collect();
        let agent = racing(&name, {
            let (runs, stops) = (runs.clone(), stops.clone());
            Arc::new(move || {
                vec![
                    contender(Err("down"), 0, &runs, &stops[0]),
                    contender(Ok("fast"), 30, &runs, &stops[1]),
                    contender(Ok("slow"), 5_000, &runs, &stops[2]),
                ]
            })
        });
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!({"Ok": [1, "fast"]})));
        assert_eq!(count(&runs), 3);
        wait_until("the loser's token fires", || stops[2].load(SeqCst)).await;
        assert!(!stops[1].load(SeqCst), "the winner is not told to stop");
        let journal = store.journal_list(run).await.expect("journal");
        assert_eq!(journal.len(), 1, "one step: the race");
        assert_eq!(journal[0].name, "race");
    }

    /// A race nobody wins records every error, in contender order, not the order they ended.
    pub async fn a_race_with_no_winner_records_every_error_in_order(store: DynStore) {
        let name = uniq("race-lost");
        let runs = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let agent = racing(&name, {
            let (runs, stop) = (runs.clone(), stop.clone());
            Arc::new(move || {
                vec![
                    contender(Err("first, late"), 40, &runs, &stop),
                    contender(Err("second, early"), 0, &runs, &stop),
                ]
            })
        });
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(
            done.output,
            Some(json!({"Err": ["first, late", "second, early"]}))
        );
    }

    /// A recorded race returns its winner and runs no contender: a replay picks the same one.
    pub async fn a_recorded_race_returns_its_winner_and_runs_nobody(store: DynStore) {
        let name = uniq("race-replay");
        let runs = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let agent = racing(&name, {
            let (runs, stop) = (runs.clone(), stop.clone());
            Arc::new(move || {
                vec![
                    contender(Ok("a"), 0, &runs, &stop),
                    contender(Ok("b"), 0, &runs, &stop),
                ]
            })
        });
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        store
            .journal_put(run, JournalEntry::ok(0, "race", json!([1, "b"])))
            .await
            .expect("seed journal");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!({"Ok": [1, "b"]})));
        assert_eq!(count(&runs), 0, "no contender ran");
    }

    /// A record for other contenders than the code races is a non-deterministic replay: an index
    /// it no longer has, or another number of errors (ADR 0062).
    pub async fn a_race_recorded_for_other_contenders_fails_the_run(store: DynStore) {
        for (entry, what) in [
            (
                JournalEntry::ok(0, "race", json!([5, "x"])),
                "an index out of range",
            ),
            (
                JournalEntry::err(0, "race", json!(["only one"])),
                "one error for two",
            ),
        ] {
            let name = uniq("race-other");
            let runs = Arc::new(AtomicUsize::new(0));
            let stop = Arc::new(AtomicBool::new(false));
            let agent = racing(&name, {
                let (runs, stop) = (runs.clone(), stop.clone());
                Arc::new(move || {
                    vec![
                        contender(Ok("a"), 0, &runs, &stop),
                        contender(Ok("b"), 0, &runs, &stop),
                    ]
                })
            });
            let rt = runtime(&store, &agent);
            let run = rt.start(&name, inbound(), None).await.expect("start");
            store.journal_put(run, entry).await.expect("seed journal");
            let worker = spawn_worker(&rt);
            let failed = wait_failed(&rt, run).await;
            worker.stop().await;
            let error = failed.error.expect("error");
            assert!(
                error.contains("non-deterministic replay") && error.contains("other contenders"),
                "{what}: {error}"
            );
            assert_eq!(count(&runs), 0, "{what}: no contender ran");
        }
    }

    /// A contender that panics ends the race, and the others' tokens still fire, before their
    /// futures are dropped: what they spawned stops (ADR 0062).
    pub async fn a_panicking_contender_still_stops_the_others(store: DynStore) {
        /// Asserts, as it is dropped, that its token fired first.
        struct FiredFirst(adam_runtime::CancelToken, Arc<AtomicBool>);
        impl Drop for FiredFirst {
            fn drop(&mut self) {
                self.1.store(self.0.is_cancelled(), SeqCst);
            }
        }
        let name = uniq("race-panic");
        let fired_before_drop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let agent = fn_agent(
            &name,
            step_fn({
                let (fired_before_drop, stopped) = (fired_before_drop.clone(), stopped.clone());
                move |ctx, state| {
                    let (fired_before_drop, stopped) = (fired_before_drop.clone(), stopped.clone());
                    async move {
                        if ctx.attempt() > 0 {
                            return Ok(Transition::Done {
                                state,
                                output: json!("after the panic"),
                            });
                        }
                        let contenders: Vec<Contender> = vec![
                            Box::new(|_token| {
                                async {
                                    tokio::time::sleep(Duration::from_millis(20)).await;
                                    panic!("a contender panics");
                                }
                                .boxed()
                            }),
                            Box::new(move |token: adam_runtime::CancelToken| {
                                let watch = token.clone();
                                tokio::spawn(async move {
                                    watch.cancelled().await;
                                    stopped.store(true, SeqCst);
                                });
                                let guard = FiredFirst(token, fired_before_drop);
                                async move {
                                    let _guard = guard;
                                    tokio::time::sleep(Duration::from_secs(5)).await;
                                    Ok("slow".to_owned())
                                }
                                .boxed()
                            }),
                        ];
                        let _: Result<(usize, String), Vec<String>> =
                            ctx.step_race("race", contenders).await?;
                        Err(AgentError::permanent("the race should not end"))
                    }
                    .boxed()
                }
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .retry(
                RetryPolicy::new(3)
                    .with_backoff(Duration::from_millis(5), Duration::from_millis(5)),
            )
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!("after the panic")));
        wait_until("the loser's spawned work stops", || stopped.load(SeqCst)).await;
        assert!(
            fired_before_drop.load(SeqCst),
            "the token fires before the future is dropped"
        );
    }

    /// A race with no contender is the code's mistake: the run fails and nothing is journaled.
    pub async fn a_race_with_no_contender_fails_the_run(store: DynStore) {
        let name = uniq("race-empty");
        let agent = racing(&name, Arc::new(Vec::new));
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        assert!(
            failed
                .error
                .expect("error")
                .contains("the race `race` has no contender")
        );
        assert!(store.journal_list(run).await.expect("journal").is_empty());
    }

    /// The journal is one sequence across transitions.
    pub async fn journal_seq_spans_transitions(store: DynStore) {
        let name = uniq("seq");
        let agent = fn_agent(
            &name,
            step_fn(|ctx, state| {
                async move {
                    if phase(&state) == 0 {
                        let _: Result<u32, String> = ctx.step("a", || async { Ok(1) }).await?;
                        return Ok(Transition::Continue(json!({"phase": 1})));
                    }
                    let _: Result<u32, String> = ctx.step("b", || async { Ok(2) }).await?;
                    let _ = ctx.now_journaled().await?;
                    Ok(Transition::Done {
                        state,
                        output: json!(null),
                    })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        wait_done(&rt, run).await;
        worker.stop().await;
        let journal = store.journal_list(run).await.expect("journal");
        let seen: Vec<(u64, &str)> = journal.iter().map(|e| (e.seq, e.name.as_str())).collect();
        assert_eq!(seen, vec![(0, "a"), (1, "b"), (2, "ctx.now")]);
    }

    /// Ctx accessors.
    pub async fn ctx_accessors(store: DynStore) {
        let name = uniq("ctx");
        let agent = fn_agent(
            &name,
            step_fn(|ctx, state| {
                async move {
                    let out = json!({
                        "run": ctx.run_id().to_string(),
                        "agent": ctx.agent(),
                        "conversation": ctx.conversation_id(),
                        "attempt": ctx.attempt(),
                    });
                    Ok(Transition::Done { state, output: out })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt
            .start(&name, inbound(), Some("conv-x"))
            .await
            .expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(
            done.output,
            Some(
                json!({"run": run.to_string(), "agent": name, "conversation": "conv-x", "attempt": 0})
            )
        );
        assert_eq!(done.conversation_id.as_deref(), Some("conv-x"));
    }

    /// A parked run ends `Failed` with the reason.
    pub async fn cancel_parked(store: DynStore) {
        let name = uniq("cancel-parked");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, _state| {
                async move {
                    Ok(Transition::Park {
                        state: json!({"phase": 1}),
                        wake_at: None,
                    })
                }
                .boxed()
            }),
        );
        let sink = CollectingSink::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .event_sink(sink.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, run).await;
        rt.cancel(run, "user pressed stop").await.expect("cancel");
        worker.stop().await;
        let view = rt.view(run).await.expect("view").expect("run");
        assert_eq!(view.status, RunStatus::Failed);
        assert_eq!(view.error.as_deref(), Some("cancelled: user pressed stop"));
        assert!(sink.events_for(run).iter().any(|e| matches!(
            e,
            RunEvent::Status { status: RunStatus::Failed, detail: Some(d) } if d.contains("user pressed stop")
        )));
        // Cancelling again is a no-op, and a message can no longer be delivered.
        rt.cancel(run, "again").await.expect("cancel twice");
        assert_eq!(
            rt.view(run)
                .await
                .expect("view")
                .expect("run")
                .error
                .as_deref(),
            Some("cancelled: user pressed stop")
        );
        let err = rt.deliver(run, inbound()).await.expect_err("finished");
        assert!(matches!(
            err,
            RuntimeError::Finished {
                status: RunStatus::Failed,
                ..
            }
        ));
    }

    /// A runnable run that no worker has touched yet.
    pub async fn cancel_runnable(store: DynStore) {
        let name = uniq("cancel-runnable");
        let steps = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let steps = steps.clone();
                move |_ctx, state| {
                    let steps = steps.clone();
                    async move {
                        steps.fetch_add(1, SeqCst);
                        Ok(Transition::Done {
                            state,
                            output: json!(null),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        rt.cancel(run, "changed my mind").await.expect("cancel");
        let worker = spawn_worker(&rt);
        tokio::time::sleep(Duration::from_millis(150)).await;
        worker.stop().await;
        let view = rt.view(run).await.expect("view").expect("run");
        assert_eq!(view.status, RunStatus::Failed);
        assert_eq!(view.error.as_deref(), Some("cancelled: changed my mind"));
        assert_eq!(count(&steps), 0);
    }

    /// A finished run is unaffected.
    pub async fn cancel_done_is_untouched(store: DynStore) {
        let name = uniq("cancel-done");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, state| {
                async move {
                    Ok(Transition::Done {
                        state,
                        output: json!({"answer": 42}),
                    })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let before = wait_done(&rt, run).await;
        worker.stop().await;
        rt.cancel(run, "too late").await.expect("cancel");
        let after = rt.view(run).await.expect("view").expect("run");
        assert_eq!(after, before);
        assert_eq!(after.output, Some(json!({"answer": 42})));
        assert!(matches!(
            rt.cancel(RunId::new(), "x").await,
            Err(RuntimeError::NotFound(_))
        ));
    }

    /// Cancelling a run under a worker: the worker's commit is rejected and
    /// its result dropped.
    ///
    /// The step is held at a gate until the cancel has returned, so the cancel
    /// always lands before the step can commit. (A fixed sleep in the step made
    /// this a race: a cancel delayed past it, by a loaded database, found the
    /// run already `Done`.)
    pub async fn cancel_running_drops_the_workers_commit(store: DynStore) {
        let name = uniq("cancel-running");
        let started = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let finished = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let (started, gate, finished) = (started.clone(), gate.clone(), finished.clone());
                move |_ctx, state| {
                    let (started, gate, finished) =
                        (started.clone(), gate.clone(), finished.clone());
                    async move {
                        started.notify_one();
                        notified(&gate, "the cancel to land").await;
                        finished.fetch_add(1, SeqCst);
                        Ok(Transition::Done {
                            state,
                            output: json!("too late"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let sink = CollectingSink::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .event_sink(sink.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&started, "the step").await;
        assert_eq!(count(&finished), 0, "the step is still held at the gate");
        rt.cancel(run, "abort").await.expect("cancel");
        gate.notify_one(); // only now may the step return and the worker commit
        worker.stop().await; // waits for the in-flight step to finish
        assert_eq!(count(&finished), 1, "the step ran to its end");
        let view = rt.view(run).await.expect("view").expect("run");
        assert_eq!(view.status, RunStatus::Failed);
        assert_eq!(view.error.as_deref(), Some("cancelled: abort"));
        assert_eq!(view.output, None);
        assert!(
            !sink.events_for(run).iter().any(|e| matches!(
                e,
                RunEvent::Status {
                    status: RunStatus::Done,
                    ..
                }
            )),
            "a dropped result must not be announced"
        );
    }

    /// A step longer than the lease TTL keeps its lease by renewal.
    ///
    /// Time is a frozen clock that the test moves, so the lease can only lapse
    /// if a renewal really fails to extend it: nothing depends on how quickly a
    /// loaded machine schedules the renewer or answers the store. The clock
    /// moves 60% of a TTL at a time, four times (well past one TTL), and after
    /// each move the test waits for renewals that began after it; without them
    /// the second move would have expired the lease.
    pub async fn lease_renewal_keeps_the_lease(store: DynStore) {
        let (faults, store) = faulty(store);
        let name = uniq("renew");
        let calls = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let agent = fn_agent(
            &name,
            step_fn({
                let (calls, started, gate) = (calls.clone(), started.clone(), gate.clone());
                move |_ctx, state| {
                    let (calls, started, gate) = (calls.clone(), started.clone(), gate.clone());
                    async move {
                        calls.fetch_add(1, SeqCst);
                        started.notify_one();
                        notified(&gate, "the lease to outlive several TTLs").await;
                        Ok(Transition::Done {
                            state,
                            output: json!("slow but ours"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let probe = probe_agent();
        let clock = FrozenClock::new();
        let ttl = Duration::from_millis(90); // renewed every 30 ms of real time
        let short = |w: &str| {
            builder(&store, w, &agent)
                .agent(probe.clone())
                .lease_ttl(ttl)
                .clock(clock.clone())
                .build()
        };
        let (a, b) = (short("renew-a"), short("renew-b"));
        let run = a.start(&name, inbound(), None).await.expect("start");
        let wa = spawn_worker(&a);
        notified(&started, "the step").await;
        let wb = spawn_worker(&b);

        for _ in 0..4 {
            clock.advance(ttl * 6 / 10);
            // Renewal n+1 may have read the clock before the move; n+2 began
            // after n+1 finished, so n+2 read it after, and n+3 starting means
            // n+2 has been applied.
            let seen = faults.calls(Method::RenewLease);
            wait_until("renewals after the clock moved", || {
                faults.calls(Method::RenewLease) >= seen + 3 || count(&calls) > 1
            })
            .await;
            assert_eq!(count(&calls), 1, "nobody took the run over");
        }
        // The other worker has looked, at the final time, and left the run.
        claim_pass(&b, &probe).await;
        assert_eq!(count(&calls), 1, "nobody took the run over");
        gate.notify_one();
        let done = wait_done(&a, run).await;
        wa.stop().await;
        wb.stop().await;
        assert_eq!(done.output, Some(json!("slow but ours")));
        assert_eq!(count(&calls), 1, "nobody took the run over");
    }

    /// A worker told to stop while a step is slow gives up after its drain grace: the step is
    /// aborted, its lease released, and a second worker finishes the run at once, with one
    /// commit and no step done twice.
    pub async fn drain_grace_releases_the_lease_of_a_slow_step(store: DynStore) {
        let name = uniq("drain");
        let invocations = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let agent = fn_agent(
            &name,
            step_fn({
                let (invocations, started) = (invocations.clone(), started.clone());
                move |_ctx, state| {
                    let (invocations, started) = (invocations.clone(), started.clone());
                    async move {
                        if invocations.fetch_add(1, SeqCst) == 0 {
                            started.notify_one();
                            tokio::time::sleep(Duration::from_secs(3600)).await;
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!("finished"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let a = builder(&store, "drain-a", &agent)
            .drain_grace(Duration::from_millis(300))
            .build();
        let b = builder(&store, "drain-b", &agent).build();
        let run = a.start(&name, inbound(), None).await.expect("start");
        let wa = spawn_worker(&a);
        notified(&started, "the slow step").await;

        let stopping = std::time::Instant::now();
        wa.stop().await;
        assert!(
            stopping.elapsed() < Duration::from_secs(5),
            "the worker stops within its grace"
        );
        let mid = b.view(run).await.expect("view").expect("run");
        assert!(
            mid.output.is_none(),
            "nothing was committed by the aborted step"
        );

        // The lease was released, not left to expire (it is 10 s here).
        let wb = spawn_worker(&b);
        let done = tokio::time::timeout(Duration::from_secs(5), wait_done(&b, run))
            .await
            .expect("the second worker takes the run over at once");
        assert_eq!(done.output, Some(json!("finished")));
        assert_eq!(
            count(&invocations),
            2,
            "the aborted step ran once more, committed once"
        );
        wb.stop().await;
    }

    /// Without renewal a second worker takes over, and the stale commit of the
    /// first is rejected by the version CAS.
    ///
    /// The first worker's step is held at a gate until the second has
    /// finished the run, so the stale commit always comes second; the lease
    /// lapses because the frozen clock is moved past it. (A 900 ms sleep in
    /// the step let a stalled second worker arrive after the first had
    /// committed, and then the "stale" commit was the valid one.)
    pub async fn stale_commit_is_rejected_without_renewal(store: DynStore) {
        let name = uniq("stale");
        let invocations = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let slow_finished = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let (invocations, started, gate, slow_finished) = (
                    invocations.clone(),
                    started.clone(),
                    gate.clone(),
                    slow_finished.clone(),
                );
                move |_ctx, state| {
                    let (invocations, started, gate, slow_finished) = (
                        invocations.clone(),
                        started.clone(),
                        gate.clone(),
                        slow_finished.clone(),
                    );
                    async move {
                        if invocations.fetch_add(1, SeqCst) == 0 {
                            started.notify_one();
                            notified(&gate, "the takeover to finish").await;
                            slow_finished.fetch_add(1, SeqCst);
                            return Ok(Transition::Done {
                                state,
                                output: json!("slow"),
                            });
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!("fast"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let sink = CollectingSink::new();
        let clock = FrozenClock::new();
        let a = builder(&store, "stale-a", &agent)
            .lease_ttl(Duration::from_millis(200))
            .lease_renewal(false)
            .clock(clock.clone())
            .event_sink(sink.clone())
            .build();
        let b = builder(&store, "stale-b", &agent)
            .clock(clock.clone())
            .event_sink(sink.clone())
            .build();
        let run = a.start(&name, inbound(), None).await.expect("start");
        let wa = spawn_worker(&a);
        notified(&started, "the slow step").await;
        clock.advance(Duration::from_millis(250)); // the first lease lapses
        let wb = spawn_worker(&b);

        let done = wait_done(&b, run).await;
        assert_eq!(done.output, Some(json!("fast")));
        assert_eq!(count(&slow_finished), 0, "the slow step is still held");
        let committed_version = done.version;

        // Only now may the slow step finish and attempt its commit.
        gate.notify_one();
        wait_until("the slow step to finish", || count(&slow_finished) == 1).await;
        wa.stop().await; // waits for its commit attempt
        wb.stop().await;

        let after = b.view(run).await.expect("view").expect("run");
        assert_eq!(
            after.output,
            Some(json!("fast")),
            "stale result must not win"
        );
        assert_eq!(
            after.version, committed_version,
            "stale commit changed nothing"
        );
        assert_eq!(count(&invocations), 2);
        let done_events = sink
            .events_for(run)
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    RunEvent::Status {
                        status: RunStatus::Done,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(done_events, 1, "only the winning commit is announced");
    }

    /// In-flight steps finish and leases are released on shutdown.
    pub async fn graceful_shutdown(store: DynStore) {
        let name = uniq("shutdown");
        let started = Arc::new(Notify::new());
        let agent = fn_agent(
            &name,
            step_fn({
                let started = started.clone();
                move |_ctx, state| {
                    let started = started.clone();
                    async move {
                        if phase(&state) == 0 {
                            started.notify_one();
                            tokio::time::sleep(Duration::from_millis(300)).await;
                            return Ok(Transition::Continue(json!({"phase": 1})));
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!(null),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = builder(&store, "shutdown-a", &agent).concurrency(1).build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&started, "the step").await;
        worker.stop().await; // returns only after the step committed

        let view = rt.view(run).await.expect("view").expect("run");
        assert_eq!(
            view.status,
            RunStatus::Runnable,
            "no new claim after shutdown"
        );
        assert_eq!(phase(&view.state), 1, "the in-flight step was committed");

        // The lease was released: another worker can claim it right away.
        let leases = store
            .claim_due(
                std::slice::from_ref(&name),
                "someone-else",
                adam_core::ClaimScope::Any,
                &[],
                adam_core::store::now(),
                Duration::from_secs(30),
                10,
            )
            .await
            .expect("claim");
        assert_eq!(leases.len(), 1, "lease must have been released");
        assert_eq!(leases[0].run.id, run);
    }

    /// A conversation has one open run; further starts deliver into it.
    pub async fn conversation_delivers_to_the_open_run(store: DynStore) {
        let name = uniq("conv");
        let agent = fn_agent(
            &name,
            step_fn(|ctx, state| {
                async move {
                    if phase(&state) == 0 {
                        return Ok(Transition::Park {
                            state: json!({"phase": 1}),
                            wake_at: None,
                        });
                    }
                    Ok(Transition::Done {
                        state,
                        output: json!(ctx.take_inbox().len()),
                    })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let first = rt
            .start(&name, inbound(), Some("chat-1"))
            .await
            .expect("start");
        let again = rt
            .start(&name, inbound(), Some("chat-1"))
            .await
            .expect("start again");
        let other = rt
            .start(&name, inbound(), Some("chat-2"))
            .await
            .expect("other chat");
        assert_eq!(first, again);
        assert_ne!(first, other);
        assert_eq!(
            rt.view(first)
                .await
                .expect("view")
                .expect("run")
                .pending_inbox,
            1
        );

        // Racing starts still create exactly one run.
        let racers = futures::future::join_all((0..8).map(|_| {
            let (rt, name) = (rt.clone(), name.clone());
            tokio::spawn(async move { rt.start(&name, inbound(), Some("chat-3")).await })
        }))
        .await;
        let ids: HashSet<RunId> = racers
            .into_iter()
            .map(|r| r.expect("join").expect("start"))
            .collect();
        assert_eq!(ids.len(), 1, "one run for the conversation: {ids:?}");
        let raced = ids.into_iter().next().expect("one id");
        assert_eq!(
            rt.view(raced)
                .await
                .expect("view")
                .expect("run")
                .pending_inbox,
            7
        );

        // Once it finished, the conversation gets a new run.
        rt.cancel(first, "reset").await.expect("cancel");
        let fresh = rt
            .start(&name, inbound(), Some("chat-1"))
            .await
            .expect("restart");
        assert_ne!(fresh, first);
    }

    /// Caller-chosen ids give fire-once semantics.
    pub async fn start_with_id_is_idempotent(store: DynStore) {
        let name = uniq("once");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, state| {
                async move {
                    Ok(Transition::Park {
                        state,
                        wake_at: None,
                    })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let id = RunId::new();
        assert!(
            rt.start_with_id(id, &name, inbound(), None)
                .await
                .expect("first")
        );
        assert!(
            !rt.start_with_id(id, &name, inbound(), None)
                .await
                .expect("second")
        );
        assert_eq!(rt.view(id).await.expect("view").expect("run").agent, name);

        let conv = RunId::new();
        assert!(
            rt.start_with_id(conv, &name, inbound(), Some("c"))
                .await
                .expect("c")
        );
        let busy = rt
            .start_with_id(RunId::new(), &name, inbound(), Some("c"))
            .await;
        assert!(
            matches!(busy, Err(RuntimeError::ConversationBusy { .. })),
            "{busy:?}"
        );
    }

    /// `Ctx::run_starter` starts root runs from a step, idempotently, and only in `adam.schedule:`
    /// conversations (ADR 0060, decision 2).
    pub async fn a_step_starts_root_runs_only_in_schedule_conversations(store: DynStore) {
        let name = uniq("starter");
        // Unique per case, so a run a crashed case left on a shared database cannot make this busy.
        let fired_conv = format!("adam.schedule:{name}/daily@2026-12-24T18:00:00Z");
        let scheduler_conv = format!("adam.schedule:{name}/daily");
        let fired = RunId::new();
        let agent_name = name.clone();
        let conv = fired_conv.clone();
        let agent = fn_agent(
            &name,
            step_fn(move |ctx, state| {
                let starter = ctx.run_starter();
                let name = agent_name.clone();
                let conv = conv.clone();
                async move {
                    if state["role"] == "fired" {
                        return Ok(Transition::Done {
                            state,
                            output: json!("fired"),
                        });
                    }
                    let input = || Inbound::new("start", json!({"role": "fired"}));
                    let fail = |e: RuntimeError| AgentError::permanent(e.to_string());
                    let first = starter
                        .start_with_id(fired, &name, input(), &conv)
                        .await
                        .map_err(fail)?;
                    let again = starter
                        .start_with_id(fired, &name, input(), &conv)
                        .await
                        .map_err(fail)?;
                    // Not under the prefix: a person's conversation, the prefix inside another one,
                    // and the namespace's name without its separator.
                    let mut refused = true;
                    for other in ["token-1:chat", "token-1:adam.schedule:x", "adam.schedule"] {
                        let foreign = starter
                            .start_with_id(RunId::new(), &name, input(), other)
                            .await;
                        refused &= matches!(
                            &foreign,
                            Err(e @ RuntimeError::ForeignConversation { conversation_id })
                                if conversation_id == other
                                    && e.class() == adam_runtime::ErrorClass::Invalid
                        );
                    }
                    Ok(Transition::Done {
                        state,
                        output: json!([first, again, refused]),
                    })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let worker = spawn_worker(&rt);
        let scheduler = rt
            .start(
                &name,
                Inbound::new("start", json!({"role": "scheduler"})),
                Some(scheduler_conv.as_str()),
            )
            .await
            .expect("start");
        let done = wait_done(&rt, scheduler).await;
        assert_eq!(done.output, Some(json!([true, false, true])));
        let fired_view = wait_done(&rt, fired).await;
        assert_eq!(fired_view.agent, name);
        assert_eq!(
            fired_view.conversation_id.as_deref(),
            Some(fired_conv.as_str())
        );
        assert_eq!(fired_view.output, Some(json!("fired")));
        // The refused start wrote nothing: the agent has the scheduler's run and the fired one.
        let runs = store
            .count_runs(&adam_core::RunQuery::new(
                &name,
                adam_core::ConversationScope::Prefix(String::new()),
                10,
            ))
            .await
            .expect("count");
        assert_eq!(runs, 2);
        worker.stop().await;
    }

    /// Error surface of the control API.
    pub async fn api_errors(store: DynStore) {
        let name = uniq("errors");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, state| {
                async move {
                    Ok(Transition::Done {
                        state,
                        output: json!(1),
                    })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        assert!(matches!(
            rt.start("nobody", inbound(), None).await,
            Err(RuntimeError::UnknownAgent(n)) if n == "nobody"
        ));
        let ghost = RunId::new();
        assert!(matches!(
            rt.deliver(ghost, inbound()).await,
            Err(RuntimeError::NotFound(id)) if id == ghost
        ));
        assert!(rt.view(ghost).await.expect("view").is_none());
        assert_eq!(rt.agent_names(), vec![name]);
    }

    /// A header is one store call: the runtime asks the store for it and reads neither the lease
    /// nor the record beside it (an adapter answers it from a projection; the trait's default is
    /// two reads inside the store, not beside it). A view reads both, because its state is the
    /// record.
    pub async fn a_header_is_one_store_call(store: DynStore) {
        let (faulty, store) = faulty(store);
        let rt = Runtime::builder(store.clone()).build();
        let name = uniq("header");
        let run = store
            .create_run(NewRun::new(&name, json!({"turn": 0})))
            .await
            .unwrap();
        let before = (
            faulty.calls(Method::RunHeader),
            faulty.calls(Method::LoadRun),
            faulty.calls(Method::LeaseUntil),
        );
        let header = rt.header(run.id).await.expect("header").expect("the run");
        assert_eq!((header.id, header.version), (run.id, 1));
        assert_eq!(
            faulty.calls(Method::RunHeader),
            before.0 + 1,
            "one header read"
        );
        assert_eq!(
            faulty.calls(Method::LoadRun),
            before.1,
            "the runtime reads no record beside it"
        );
        assert_eq!(
            faulty.calls(Method::LeaseUntil),
            before.2,
            "nor a lease beside it"
        );
        assert!(rt.header(RunId::new()).await.expect("header").is_none());
    }

    /// A start-only runtime (`RuntimeBuilder::starter`) creates runs but never
    /// steps them; a runtime with the full agent over the same store does.
    pub async fn a_starter_only_runtime_starts_and_a_full_runtime_steps(store: DynStore) {
        let name = uniq("starter");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, state| {
                async move {
                    Ok(Transition::Done {
                        state,
                        output: json!("stepped"),
                    })
                }
                .boxed()
            }),
        );
        let front = Runtime::builder(store.clone())
            .starter(JsonStarter(name.clone()))
            .worker_id(uniq("front"))
            .poll_interval(Duration::from_millis(20))
            .build();
        assert_eq!(front.agent_names(), vec![name.clone()]);
        assert!(matches!(
            front.start("nobody", inbound(), None).await,
            Err(RuntimeError::UnknownAgent(n)) if n == "nobody"
        ));

        // The front starts a run and keeps it Runnable however long its worker
        // loop polls: it has nothing to step it with.
        let run = front
            .start(&name, Inbound::new("start", json!({"k": 1})), None)
            .await
            .unwrap();
        let idle = spawn_worker(&front);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let view = front.view(run).await.unwrap().unwrap();
        idle.stop().await;
        assert_eq!(view.status, RunStatus::Runnable);
        assert_eq!(view.agent, name);
        assert_eq!(view.state, json!({"k": 1}));
        let version = view.version;

        // A conversation start and an idempotent start work the same way.
        let by_id = RunId::new();
        assert!(
            front
                .start_with_id(by_id, &name, inbound(), Some(&uniq("conv")))
                .await
                .unwrap()
        );

        // A second runtime with the full agent, over the same store, steps it.
        let worker = runtime(&store, &agent);
        let stepping = spawn_worker(&worker);
        let done = wait_done(&worker, run).await;
        wait_done(&worker, by_id).await;
        stepping.stop().await;
        assert_eq!(done.output, Some(json!("stepped")));
        assert!(done.version > version);
        assert_eq!(done.state, json!({"k": 1}));

        // The last registration of a name wins, whichever kind it is.
        let agent_last = Runtime::builder(store.clone())
            .starter(JsonStarter(name.clone()))
            .agent(agent.clone())
            .worker_id(uniq("agent-last"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let run = agent_last.start(&name, inbound(), None).await.unwrap();
        let w = spawn_worker(&agent_last);
        wait_done(&agent_last, run).await;
        w.stop().await;

        let starter_last = Runtime::builder(store.clone())
            .agent(agent)
            .starter(JsonStarter(name.clone()))
            .worker_id(uniq("starter-last"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let run = starter_last.start(&name, inbound(), None).await.unwrap();
        let w = spawn_worker(&starter_last);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let view = starter_last.view(run).await.unwrap().unwrap();
        w.stop().await;
        assert_eq!(view.status, RunStatus::Runnable);

        // A starter whose State is not the agent's: the start succeeds, and the
        // worker's first step fails the run, naming the agent and the cause.
        let typed = uniq("starter-typed");
        let front = Runtime::builder(store.clone())
            .starter(JsonStarter(typed.clone()))
            .worker_id(uniq("typed-front"))
            .build();
        let run = front
            .start(&typed, Inbound::new("start", json!({"k": 1})), None)
            .await
            .unwrap();
        let worker = Runtime::builder(store.clone())
            .agent(CountAgent(typed.clone()))
            .worker_id(uniq("typed-worker"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let w = spawn_worker(&worker);
        let failed = wait_failed(&worker, run).await;
        w.stop().await;
        let error = failed.error.unwrap_or_default();
        assert!(error.contains(&format!("{typed:?}")), "{error}");
        assert!(error.contains("AgentStarter"), "{error}");
    }

    /// Events, durable artifacts, and reconstruction after a restart.
    /// A worker that takes a run says so before it steps it, and `RunView::claimed` is true from
    /// then until the lease ends: nothing is committed while the first step is in the air, so the
    /// record alone cannot tell a run being stepped from one nobody has taken. Only the first claim
    /// is announced: after a commit the run is known to be in progress.
    pub async fn a_claimed_run_says_so_before_its_first_commit(store: DynStore) {
        let name = uniq("claimed");
        let (started, gate) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let agent = fn_agent(
            &name,
            step_fn({
                let (started, gate) = (started.clone(), gate.clone());
                move |_ctx, state| {
                    let (started, gate) = (started.clone(), gate.clone());
                    async move {
                        if phase(&state) == 0 {
                            started.notify_one();
                            notified(&gate, "the test to look at the run").await;
                            return Ok(Transition::Continue(json!({"phase": 1})));
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!("finished"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let sink = CollectingSink::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .event_sink(sink.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let before = rt.view(run).await.expect("view").expect("run");
        assert_eq!(
            (before.status, before.version, before.claimed),
            (RunStatus::Runnable, 1, false),
            "created, and nobody has taken it"
        );

        let worker = spawn_worker(&rt);
        notified(&started, "the first step").await;
        let during = rt.view(run).await.expect("view").expect("run");
        assert_eq!(
            (during.status, during.version, during.claimed),
            (RunStatus::Runnable, 1, true),
            "a worker holds it, and nothing is committed yet"
        );
        gate.notify_one();
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert!(!done.claimed, "a finished run is nobody's");

        let claimed = |e: &RunEvent| matches!(e, RunEvent::Status { status: RunStatus::Runnable, detail: Some(d) } if d == "claimed");
        let events = sink.events_for(run);
        assert_eq!(
            events.iter().filter(|e| claimed(e)).count(),
            1,
            "the first claim is announced once, not the claim of the second step: {events:?}"
        );
        assert!(
            events.get(1).is_some_and(claimed),
            "announced right after the start, before anything the step did: {events:?}"
        );
    }

    /// A lease that ran out (the worker died, or the step outlived it) is no claim: the run reads
    /// as unclaimed again until a worker takes it.
    pub async fn a_lease_that_ran_out_is_not_a_claim(store: DynStore) {
        let name = uniq("claim-lapse");
        let (started, gate) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let agent = fn_agent(
            &name,
            step_fn({
                let (started, gate) = (started.clone(), gate.clone());
                move |_ctx, state| {
                    let (started, gate) = (started.clone(), gate.clone());
                    async move {
                        started.notify_one();
                        notified(&gate, "the clock to move past the lease").await;
                        Ok(Transition::Done {
                            state,
                            output: json!("late"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .lease_renewal(false)
            .clock(clock.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&started, "the step").await;
        assert!(rt.view(run).await.unwrap().unwrap().claimed);

        clock.advance(Duration::from_secs(11)); // the 10 s lease lapses under the step
        let lapsed = rt.view(run).await.unwrap().unwrap();
        assert_eq!(
            (lapsed.status, lapsed.version, lapsed.claimed),
            (RunStatus::Runnable, 1, false)
        );
        gate.notify_one();
        wait_done(&rt, run).await;
        worker.stop().await;
    }

    /// ADR 0050, H4: one event per park, end, failed try and kept artifact, after the commit.
    pub async fn observers_get_one_event_per_park_end_failed_try_and_artifact(store: DynStore) {
        struct Seen(Arc<Cell<Vec<(String, String)>>>);
        impl adam_plugin::Plugin for Seen {
            fn name(&self) -> &str {
                "seen"
            }
            fn observe(
                &self,
                event: &adam_plugin::HookEvent,
            ) -> Result<(), adam_plugin::HookError> {
                self.0.with(|state| {
                    state.push((event.kind.name().to_owned(), event.header.key.clone()))
                });
                Ok(())
            }
        }
        let name = uniq("observed");
        let failed = Arc::new(AtomicBool::new(false));
        let agent = fn_agent(
            &name,
            step_fn({
                let failed = failed.clone();
                move |ctx, state| {
                    let failed = failed.clone();
                    async move {
                        match phase(&state) {
                            0 => {
                                ctx.emit(RunEvent::Artifact {
                                    id: None,
                                    name: "report".into(),
                                    mime_type: Some("text/markdown".into()),
                                    data: json!("# hi"),
                                    file: None,
                                })
                                .await;
                                Ok(Transition::Continue(json!({"phase": 1})))
                            }
                            1 => Ok(Transition::Park {
                                state: json!({"phase": 2}),
                                wake_at: None,
                            }),
                            _ if !failed.swap(true, SeqCst) => Err(AgentError::transient("once")),
                            _ => Ok(Transition::Done {
                                state,
                                output: json!("ok"),
                            }),
                        }
                    }
                    .boxed()
                }
            }),
        );
        let seen = Arc::new(Cell::new(Vec::new()));
        let rt = builder(&store, &uniq("w"), &agent)
            .retry(
                RetryPolicy::new(3)
                    .with_backoff(Duration::from_millis(10), Duration::from_millis(20)),
            )
            .observers(adam_plugin::HookSet::new().with(Arc::new(Seen(seen.clone()))))
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, run).await;
        rt.deliver(run, late()).await.expect("deliver");
        wait_done(&rt, run).await;
        worker.stop().await;

        let seen = seen.get();
        let names: Vec<&str> = seen.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            ["artifact.kept", "run.parked", "run.error", "run.ended"],
            "exactly one event each, in commit order: {seen:?}"
        );
        let keys: HashSet<&String> = seen.iter().map(|(_, k)| k).collect();
        assert_eq!(keys.len(), 4, "keys are distinct: {seen:?}");
    }

    pub async fn events_and_durable_artifacts(store: DynStore) {
        let name = uniq("events");
        let agent = fn_agent(
            &name,
            step_fn(|ctx, state| {
                async move {
                    if phase(&state) == 0 {
                        ctx.emit(RunEvent::Progress {
                            message: "working".into(),
                        })
                        .await;
                        ctx.emit(RunEvent::Artifact {
                            id: None,
                            name: "report".into(),
                            mime_type: Some("text/markdown".into()),
                            data: json!("# hi"),
                            file: None,
                        })
                        .await;
                        ctx.emit(RunEvent::from(
                            Artifact::file("chart", "image/svg+xml", "chart.svg", SVG.to_vec())
                                .expect("a small file"),
                        ))
                        .await;
                        return Ok(Transition::Continue(json!({"phase": 1})));
                    }
                    ctx.emit(RunEvent::Custom {
                        kind: "k".into(),
                        payload: json!(1),
                    })
                    .await;
                    Ok(Transition::Done {
                        state,
                        output: json!("finished"),
                    })
                }
                .boxed()
            }),
        );
        let sink = CollectingSink::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .event_sink(sink.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        wait_done(&rt, run).await;
        worker.stop().await;

        let events = sink.events_for(run);
        assert_eq!(
            events,
            vec![
                RunEvent::Status {
                    status: RunStatus::Runnable,
                    detail: Some("started".into())
                },
                RunEvent::Status {
                    status: RunStatus::Runnable,
                    detail: Some("claimed".into())
                },
                RunEvent::Progress {
                    message: "working".into()
                },
                RunEvent::Artifact {
                    id: None,
                    name: "report".into(),
                    mime_type: Some("text/markdown".into()),
                    data: json!("# hi"),
                    file: None,
                },
                RunEvent::from(
                    Artifact::file("chart", "image/svg+xml", "chart.svg", SVG.to_vec())
                        .expect("a small file")
                ),
                RunEvent::Custom {
                    kind: "k".into(),
                    payload: json!(1)
                },
                RunEvent::Status {
                    status: RunStatus::Done,
                    detail: None
                },
            ]
        );
        assert!(sink.events().iter().all(|e| e.agent == name));

        // "Restart": a brand-new runtime over the same store sees it all.
        let fresh = runtime(&store, &agent);
        let view = fresh.view(run).await.expect("view").expect("run");
        assert_eq!(view.status, RunStatus::Done);
        assert_eq!(view.output, Some(json!("finished")));
        assert_eq!(view.artifacts.len(), 2);
        assert_eq!(view.artifacts[0].name, "report");
        assert_eq!(view.artifacts[0].data, json!("# hi"));
        assert_eq!(view.artifacts[0].file, None);
        // A file comes back from the store byte for byte, with its name and type.
        let chart = &view.artifacts[1];
        assert_eq!(chart.mime_type.as_deref(), Some("image/svg+xml"));
        let file = chart.file.as_ref().expect("the file");
        assert_eq!(file.filename, "chart.svg");
        assert_eq!(file.size, SVG.len() as u64);
        assert_eq!(
            file.source,
            FileSource::Inline(SVG.to_vec()),
            "a run with no head carries its file's bytes inline"
        );
        // The step that made it also put its bytes under their digest (ADR 0055): a store that
        // keeps blobs answers them by id, and the digest is the one `blob_id` computes.
        if store.keeps_blobs() {
            let id = adam_runtime::blob_id(SVG);
            assert_eq!(
                store.get_blob(&id).await.expect("read the blob"),
                Some(SVG.to_vec()),
                "the commit referenced the file's bytes"
            );
        }
    }

    /// Live fan-out through `BroadcastSink`.
    pub async fn broadcast_sink_streams_a_run(store: DynStore) {
        let name = uniq("broadcast");
        let agent = fn_agent(
            &name,
            step_fn(|ctx, state| {
                async move {
                    ctx.emit(RunEvent::Progress {
                        message: "p".into(),
                    })
                    .await;
                    Ok(Transition::Done {
                        state,
                        output: json!(null),
                    })
                }
                .boxed()
            }),
        );
        let sink = BroadcastSink::new(64);
        let rt = builder(&store, &uniq("w"), &agent)
            .event_sink(sink.clone())
            .build();
        let mut all = sink.subscribe();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let mut mine = sink.subscribe_run(run);
        let worker = spawn_worker(&rt);
        let mut seen = Vec::new();
        while let Ok(Some(event)) = tokio::time::timeout(Duration::from_secs(10), mine.recv()).await
        {
            let done = matches!(
                event,
                RunEvent::Status {
                    status: RunStatus::Done,
                    ..
                }
            );
            seen.push(event);
            if done {
                break;
            }
        }
        worker.stop().await;
        assert!(
            seen.contains(&RunEvent::Progress {
                message: "p".into()
            }),
            "{seen:?}"
        );
        assert!(matches!(
            seen.last(),
            Some(RunEvent::Status {
                status: RunStatus::Done,
                ..
            })
        ));
        let first = all.recv().await.expect("global subscriber sees events too");
        assert_eq!(first.run, run);
    }

    /// A panicking agent is treated as a transient failure.
    pub async fn panic_is_a_transient_failure(store: DynStore) {
        let name = uniq("panic");
        let first = Arc::new(AtomicBool::new(true));
        let agent = fn_agent(
            &name,
            step_fn({
                let first = first.clone();
                move |_ctx, state| {
                    let first = first.clone();
                    async move {
                        if first.swap(false, SeqCst) {
                            panic!("agent bug");
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!("recovered"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .retry(
                RetryPolicy::new(3)
                    .with_backoff(Duration::from_millis(20), Duration::from_millis(50)),
            )
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!("recovered")));
    }

    /// `deliver` on the same runtime wakes its workers without waiting for a poll.
    pub async fn deliver_wakes_local_workers_immediately(store: DynStore) {
        let name = uniq("wake");
        let agent = fn_agent(
            &name,
            step_fn(|ctx, state| {
                async move {
                    if phase(&state) == 0 {
                        return Ok(Transition::Park {
                            state: json!({"phase": 1}),
                            wake_at: None,
                        });
                    }
                    Ok(Transition::Done {
                        state,
                        output: json!(ctx.take_inbox().len()),
                    })
                }
                .boxed()
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .poll_interval(Duration::from_secs(30))
            .build();
        let worker = spawn_worker(&rt);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        wait_for_within(
            &rt,
            run,
            Duration::from_secs(5),
            "parked despite a 30s poll",
            |v| v.waiting,
        )
        .await;
        rt.deliver(run, inbound()).await.expect("deliver");
        let done = wait_for_within(
            &rt,
            run,
            Duration::from_secs(5),
            "done despite a 30s poll",
            |v| v.status == RunStatus::Done,
        )
        .await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!(1)));
    }

    /// A state of an unknown envelope version fails the run instead of being
    /// misread.
    pub async fn unknown_envelope_version_is_rejected(store: DynStore) {
        let name = uniq("corrupt");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, state| {
                async move {
                    Ok(Transition::Done {
                        state,
                        output: json!(1),
                    })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let run = RunId::new();
        store
            .create_run(NewRun::new(&name, json!({"v": 99, "agent": null})).with_id(run))
            .await
            .expect("create");
        assert!(matches!(
            rt.view(run).await,
            Err(RuntimeError::Corrupt { .. })
        ));
        assert!(matches!(
            rt.deliver(run, inbound()).await,
            Err(RuntimeError::Corrupt { .. })
        ));
        let worker = spawn_worker(&rt);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let rec = store.load_run(run).await.expect("load").expect("run");
            if rec.status == RunStatus::Failed {
                break;
            }
            assert!(Instant::now() < deadline, "run was not failed");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        worker.stop().await;
    }

    // -----------------------------------------------------------------------
    // Retry hints (`AgentError::with_retry_after`)
    // -----------------------------------------------------------------------

    /// A retry hint (a rate limit's `Retry-After`) delays the retry at least
    /// that long: not stepped 5 s before the hint is up, stepped after it.
    pub async fn transient_with_minimum_delay_waits_at_least_that_long(store: DynStore) {
        let name = uniq("hint");
        let steps = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let steps = steps.clone();
                move |ctx, state| {
                    let steps = steps.clone();
                    async move {
                        steps.fetch_add(1, SeqCst);
                        if ctx.attempt() == 0 {
                            return Err(AgentError::transient_after(
                                "slow down",
                                Duration::from_secs(30),
                            ));
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!("through"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let clock = ManualClock::new();
        let t0 = clock.now();
        let sink = CollectingSink::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .clock(clock.clone())
            .event_sink(sink.clone())
            .retry(
                RetryPolicy::new(3)
                    .with_backoff(Duration::from_millis(10), Duration::from_millis(50)),
            )
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);

        let scheduled = wait_for(&rt, run, "the retry to be scheduled", |v| {
            v.attempt == 1 && v.status == RunStatus::Runnable
        })
        .await;
        let wake_at = scheduled.wake_at.expect("a retry carries a timer");
        let thirty = jiff::SignedDuration::from_secs(30);
        assert!(wake_at >= t0 + thirty, "hint ignored: wake_at {wake_at}");
        assert!(
            wake_at <= clock.now() + thirty,
            "the hint is a minimum, not a bonus on top of the backoff: {wake_at}"
        );

        // 5 s before the hint is up: several polls later, still not stepped.
        let gap = std::time::Duration::try_from(
            wake_at - clock.now() - jiff::SignedDuration::from_secs(5),
        )
        .expect("the timer is in the future");
        clock.advance(gap);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(count(&steps), 1, "stepped before the hint elapsed");
        assert_eq!(
            rt.view(run).await.expect("view").expect("run").status,
            RunStatus::Runnable
        );

        clock.advance(Duration::from_secs(10));
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!("through")));
        assert_eq!(count(&steps), 2);
        let retry_events: Vec<String> = sink
            .events_for(run)
            .into_iter()
            .filter_map(|e| match e {
                RunEvent::Status {
                    status: RunStatus::Runnable,
                    detail: Some(d),
                } if d.contains("retrying") => Some(d),
                _ => None,
            })
            .collect();
        assert_eq!(retry_events.len(), 1);
        assert!(
            retry_events[0].contains("retrying in 30s") && retry_events[0].contains("slow down"),
            "{retry_events:?}"
        );
    }

    /// The hint can lengthen the wait, never shorten the policy's backoff, and
    /// it is a floor (`max`), not an addition.
    pub async fn retry_hint_never_shortens_the_backoff(store: DynStore) {
        let name = uniq("hint-short");
        let agent = fn_agent(
            &name,
            step_fn(|ctx, state| {
                async move {
                    if ctx.attempt() == 0 {
                        return Err(AgentError::transient_after(
                            "tiny hint",
                            Duration::from_secs(1),
                        ));
                    }
                    Ok(Transition::Done {
                        state,
                        output: json!(null),
                    })
                }
                .boxed()
            }),
        );
        let clock = ManualClock::new();
        let t0 = clock.now();
        let rt = builder(&store, &uniq("w"), &agent)
            .clock(clock.clone())
            .retry(
                RetryPolicy::new(3).with_backoff(Duration::from_secs(20), Duration::from_secs(60)),
            )
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let scheduled = wait_for(&rt, run, "the retry to be scheduled", |v| v.attempt == 1).await;
        let wake_at = scheduled.wake_at.expect("timer");
        let twenty = jiff::SignedDuration::from_secs(20);
        assert!(wake_at >= t0 + twenty, "backoff was shortened: {wake_at}");
        assert!(
            wake_at <= clock.now() + twenty,
            "hint and backoff must not add up: {wake_at}"
        );
        clock.advance(Duration::from_secs(25));
        wait_done(&rt, run).await;
        worker.stop().await;
    }

    /// A hostile or broken hint (`Duration::MAX`) neither overflows the
    /// timestamp arithmetic nor parks the run forever: it is capped.
    pub async fn huge_retry_hint_is_capped_and_does_not_panic(store: DynStore) {
        let name = uniq("hint-huge");
        let agent = fn_agent(
            &name,
            step_fn(|ctx, state| {
                async move {
                    if ctx.attempt() == 0 {
                        return Err(AgentError::transient_after("forever", Duration::MAX));
                    }
                    Ok(Transition::Done {
                        state,
                        output: json!(null),
                    })
                }
                .boxed()
            }),
        );
        let clock = ManualClock::new();
        let t0 = clock.now();
        let rt = builder(&store, &uniq("w"), &agent)
            .clock(clock.clone())
            .retry(
                RetryPolicy::new(3)
                    .with_backoff(Duration::from_millis(10), Duration::from_millis(50)),
            )
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let scheduled = wait_for(&rt, run, "the retry to be scheduled", |v| v.attempt == 1).await;
        let cap = jiff::SignedDuration::try_from(MAX_RETRY_AFTER).expect("cap fits");
        let wake_at = scheduled.wake_at.expect("timer");
        assert!(wake_at >= t0 + cap, "capped too low: {wake_at}");
        assert!(wake_at <= clock.now() + cap, "not capped: {wake_at}");
        clock.advance(MAX_RETRY_AFTER + Duration::from_secs(60));
        wait_done(&rt, run).await;
        worker.stop().await;
    }

    /// A hinted retry still counts as an attempt: the budget bounds retries.
    ///
    /// The test moves the clock once per scheduled retry, after seeing it
    /// scheduled, and the lease outlives all of it. (It used to step the clock
    /// by 6 s every 30 ms against a 10 s lease: on a loaded machine the lease
    /// lapsed before the first step even began, the claim loop picked the run
    /// up again from a record read before that step committed, and the step
    /// ran a second time on the same attempt. The stale run was discarded by
    /// the version check, but it made the call count 4.)
    pub async fn hinted_retries_still_exhaust_the_attempt_budget(store: DynStore) {
        let name = uniq("hint-budget");
        let calls = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let calls = calls.clone();
                move |_ctx, _state| {
                    let calls = calls.clone();
                    async move {
                        calls.fetch_add(1, SeqCst);
                        Err(AgentError::transient_after(
                            "still limited",
                            Duration::from_secs(5),
                        ))
                    }
                    .boxed()
                }
            }),
        );
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .clock(clock.clone())
            .lease_ttl(Duration::from_secs(24 * 3600))
            .retry(
                RetryPolicy::new(3)
                    .with_backoff(Duration::from_millis(10), Duration::from_millis(50)),
            )
            .build();
        let t0 = clock.now();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        // Each failure schedules a retry at least 5 s away (the hint, not the
        // 10-50 ms policy). Nothing steps before the test moves the clock.
        let hint = jiff::SignedDuration::from_secs(5);
        for attempt in 1..3 {
            let scheduled = wait_for(&rt, run, "the retry to be scheduled", |v| {
                v.attempt == attempt
            })
            .await;
            let wake_at = scheduled.wake_at.expect("timer");
            assert!(wake_at >= t0 + hint, "the hint was not honoured: {wake_at}");
            assert_eq!(count(&calls), attempt as usize, "stepped before its time");
            clock.advance(Duration::from_secs(6));
        }
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        assert_eq!(count(&calls), 3);
        let error = failed.error.expect("error");
        assert!(
            error.contains("gave up after 3 attempts") && error.contains("still limited"),
            "{error}"
        );
    }

    // -----------------------------------------------------------------------
    // Store outages (`FaultyStore`)
    // -----------------------------------------------------------------------

    /// `claim_due` failing five times in a row does not stop the worker; the
    /// run ends `Done` once the store answers again, and it ran once.
    pub async fn store_outage_during_claim_is_survived(store: DynStore) {
        let (faults, store) = faulty(store);
        let name = uniq("claim-outage");
        let effects = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let effects = effects.clone();
                move |ctx, state| {
                    let effects = effects.clone();
                    async move {
                        let _: Result<u8, String> = ctx
                            .step("effect", || async move {
                                effects.fetch_add(1, SeqCst);
                                Ok(1)
                            })
                            .await?;
                        Ok(Transition::Done {
                            state,
                            output: json!("finished"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        faults.fail(Method::ClaimDue, 5);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        assert!(
            !worker.handle.is_finished(),
            "the worker must outlive the outage"
        );
        worker.stop().await;
        assert_eq!(done.output, Some(json!("finished")));
        assert_eq!(faults.injected(Method::ClaimDue), 5);
        assert_eq!(count(&effects), 1);
    }

    /// A commit that fails leaves the lease to expire; the next claim replays
    /// the journal, so the effect still ran once, and the run finishes.
    ///
    /// The clock is frozen, so the lease lapses only when the test says so.
    /// Before that, a probe run proves a claim pass looked at the run and left
    /// it (an elapsed-time bound could not tell "not yet due" from "not yet
    /// polled").
    pub async fn commit_failure_leaves_run_to_lease_expiry(store: DynStore) {
        let (faults, store) = faulty(store);
        let name = uniq("commit-fail");
        let effects = Arc::new(AtomicUsize::new(0));
        let invocations = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let (effects, invocations) = (effects.clone(), invocations.clone());
                move |ctx, state| {
                    let (effects, invocations) = (effects.clone(), invocations.clone());
                    async move {
                        invocations.fetch_add(1, SeqCst);
                        let _: Result<u8, String> = ctx
                            .step("effect", || async move {
                                effects.fetch_add(1, SeqCst);
                                Ok(1)
                            })
                            .await?;
                        Ok(Transition::Done {
                            state,
                            output: json!("finished"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let probe = probe_agent();
        let clock = FrozenClock::new();
        let ttl = Duration::from_millis(300);
        let rt = builder(&store, &uniq("w"), &agent)
            .agent(probe.clone())
            .lease_ttl(ttl)
            .clock(clock.clone())
            .build();
        faults.fail(Method::CommitRun, 1);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        wait_until("the commit to fail", || {
            faults.injected(Method::CommitRun) == 1
        })
        .await;

        // The lease is still ours: a claim pass leaves the run alone.
        claim_pass(&rt, &probe).await;
        assert_eq!(
            count(&invocations),
            1,
            "the run was retried before its lease expired"
        );
        let waiting = rt.view(run).await.expect("view").expect("run");
        assert_eq!(waiting.status, RunStatus::Runnable);

        clock.advance(ttl);
        let done = wait_done(&rt, run).await;
        worker.stop().await;

        assert_eq!(done.output, Some(json!("finished")));
        assert_eq!(faults.injected(Method::CommitRun), 1);
        assert_eq!(count(&invocations), 2, "stepped again after the failure");
        assert_eq!(
            count(&effects),
            1,
            "the journal kept the effect from re-running"
        );
    }

    /// The commit *was* applied but its acknowledgement was lost: the run
    /// carries on from the committed state, nothing before it re-runs.
    pub async fn commit_ack_lost_is_survived(store: DynStore) {
        let (faults, store) = faulty(store);
        let name = uniq("ack-lost");
        let effects = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
        let agent = fn_agent(
            &name,
            step_fn({
                let effects = effects.clone();
                move |ctx, _state| {
                    let effects = effects.clone();
                    async move {
                        let (index, phase) = (phase(&_state) as usize, phase(&_state));
                        let _: Result<u8, String> = ctx
                            .step(&format!("effect-{phase}"), || async move {
                                effects[index].fetch_add(1, SeqCst);
                                Ok(1)
                            })
                            .await?;
                        Ok(if phase == 0 {
                            Transition::Continue(json!({"phase": 1}))
                        } else {
                            Transition::Done {
                                state: json!({"phase": 1}),
                                output: json!("finished"),
                            }
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .lease_ttl(Duration::from_millis(300))
            .build();
        faults.fail_after_apply(Method::CommitRun, 1);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;

        assert_eq!(done.output, Some(json!("finished")));
        assert_eq!(faults.injected(Method::CommitRun), 1);
        assert_eq!(count(&effects[0]), 1, "phase 0 was committed, never redone");
        assert_eq!(count(&effects[1]), 1);
        let journal = store.journal_list(run).await.expect("journal");
        let names: Vec<_> = journal.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["effect-0", "effect-1"]);
    }

    /// A journal write that fails after the effect ran is the one place an
    /// effect can run twice (the crash window between doing and recording):
    /// the run still completes, with exactly one more execution.
    pub async fn journal_write_failure_reruns_the_step_after_the_lease_expires(store: DynStore) {
        let (faults, store) = faulty(store);
        let name = uniq("journal-fail");
        let effects = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let effects = effects.clone();
                move |ctx, state| {
                    let effects = effects.clone();
                    async move {
                        let seen: Result<usize, String> = ctx
                            .step(
                                "effect",
                                || async move { Ok(effects.fetch_add(1, SeqCst) + 1) },
                            )
                            .await?;
                        Ok(Transition::Done {
                            state,
                            output: json!(seen.unwrap_or(0)),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .lease_ttl(Duration::from_millis(300))
            .build();
        faults.fail(Method::JournalPut, 1);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;

        assert_eq!(faults.injected(Method::JournalPut), 1);
        assert_eq!(count(&effects), 2, "unrecorded, so it ran again");
        assert_eq!(
            done.output,
            Some(json!(2)),
            "and only the second result was recorded"
        );
    }

    /// A lease that cannot be renewed expires under a slow step; another
    /// worker takes the run over and finishes it, and the slow worker's late
    /// commit is rejected.
    ///
    /// As in the test without renewal, the slow step is held at a gate until
    /// the takeover has committed, and the lease lapses by moving a frozen
    /// clock, after a renewal has been seen to fail.
    pub async fn renew_failure_lets_another_worker_take_over(store: DynStore) {
        let (faults, faulty_store) = faulty(store.clone());
        let name = uniq("renew-fail");
        let invocations = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());
        let slow_finished = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let (invocations, started, gate, slow_finished) = (
                    invocations.clone(),
                    started.clone(),
                    gate.clone(),
                    slow_finished.clone(),
                );
                move |_ctx, state| {
                    let (invocations, started, gate, slow_finished) = (
                        invocations.clone(),
                        started.clone(),
                        gate.clone(),
                        slow_finished.clone(),
                    );
                    async move {
                        if invocations.fetch_add(1, SeqCst) == 0 {
                            started.notify_one();
                            notified(&gate, "the takeover to finish").await;
                            slow_finished.fetch_add(1, SeqCst);
                            return Ok(Transition::Done {
                                state,
                                output: json!("slow"),
                            });
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!("fast"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        faults.fail_always(Method::RenewLease);
        let clock = FrozenClock::new();
        let a = builder(&faulty_store, "renew-fail-a", &agent)
            .lease_ttl(Duration::from_millis(300))
            .clock(clock.clone())
            .build();
        let b = builder(&store, "renew-fail-b", &agent)
            .clock(clock.clone())
            .build();
        let run = a.start(&name, inbound(), None).await.expect("start");
        let wa = spawn_worker(&a);
        notified(&started, "the slow step").await;
        wait_until("a renewal to be attempted and fail", || {
            faults.injected(Method::RenewLease) >= 1
        })
        .await;
        clock.advance(Duration::from_millis(350)); // the unrenewed lease lapses
        let wb = spawn_worker(&b);

        let done = wait_done(&b, run).await;
        assert_eq!(done.output, Some(json!("fast")));
        assert_eq!(count(&slow_finished), 0, "the slow step is still held");
        let committed_version = done.version;

        // Only now may the slow step finish and attempt its commit.
        gate.notify_one();
        wait_until("the slow step to finish", || count(&slow_finished) == 1).await;
        wa.stop().await; // waits for its commit attempt
        wb.stop().await;

        let after = b.view(run).await.expect("view").expect("run");
        assert_eq!(after.output, Some(json!("fast")), "the late commit lost");
        assert_eq!(after.version, committed_version);
        assert_eq!(count(&invocations), 2);
    }

    /// A worker does not claim a run it is still stepping, even when the lease on it has lapsed.
    /// The claim would lease the run a second time to the worker that holds it: its snapshot is
    /// older than what the running step commits next (so a step could start on it, and run
    /// twice for one wake-up), and the release at the end of the first step would clear the new
    /// lease. Another worker may still take the run over once the lease has expired (see
    /// `renew_failure_lets_another_worker_take_over`).
    ///
    /// The step waits at a gate while the clock moves past its lease and whole claim passes
    /// follow; the store has handed the run out once, at the start, and the step ran once.
    pub async fn a_step_that_outlives_its_lease_is_not_claimed_again_by_its_worker(
        store: DynStore,
    ) {
        let (faults, store) = faulty(store);
        let name = uniq("lapsed");
        let (started, gate) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let steps = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let (started, gate, steps) = (started.clone(), gate.clone(), steps.clone());
                move |_ctx, state| {
                    let (started, gate, steps) = (started.clone(), gate.clone(), steps.clone());
                    async move {
                        steps.fetch_add(1, SeqCst);
                        started.notify_one();
                        notified(&gate, "the clock to move past the lease").await;
                        Ok(Transition::Done {
                            state,
                            output: json!("once"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let probe = probe_agent();
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .agent(probe.clone())
            .lease_renewal(false)
            .clock(clock.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&started, "the step").await;
        assert_eq!(faults.claimed(run), 1);

        clock.advance(Duration::from_secs(11)); // the 10 s lease lapses under the step
        // A worker has claimed a run that started after the clock moved, so a whole claim pass
        // has seen the lapsed lease; twice, so that a claim that returned the run and then
        // handed it back would have come round again.
        claim_pass(&rt, &probe).await;
        claim_pass(&rt, &probe).await;
        assert_eq!(faults.claimed(run), 1, "the store handed the run out again");

        gate.notify_one();
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!("once")));
        assert_eq!(count(&steps), 1, "the step ran once");
        assert_eq!(faults.claimed(run), 1);
    }

    /// A lease that cannot be released simply expires; the run still goes on.
    pub async fn release_failure_is_harmless(store: DynStore) {
        let (faults, store) = faulty(store);
        let name = uniq("release-fail");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, state| {
                async move {
                    Ok(if phase(&state) == 0 {
                        Transition::Continue(json!({"phase": 1}))
                    } else {
                        Transition::Done {
                            state,
                            output: json!("finished"),
                        }
                    })
                }
                .boxed()
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .lease_ttl(Duration::from_millis(200))
            .build();
        faults.fail_always(Method::ReleaseLease);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, run).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!("finished")));
        assert!(faults.injected(Method::ReleaseLease) >= 2);
    }

    /// Every API call reports an outage as a retryable store error and leaves
    /// the run exactly as it was; the same call works once the store is back.
    pub async fn api_calls_surface_store_outage_as_retryable_errors(store: DynStore) {
        let (faults, store) = faulty(store);
        let name = uniq("api-outage");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, state| {
                async move {
                    Ok(Transition::Park {
                        state,
                        wake_at: None,
                    })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let retryable = |e: RuntimeError| {
            assert!(
                matches!(&e, RuntimeError::Store(s) if adam_store_testkit::fault::is_injected(s)),
                "{e:?}"
            );
            assert!(e.is_retryable(), "{e:?}");
        };

        // start, plain and through a conversation lookup
        faults.fail(Method::CreateRun, 1);
        retryable(rt.start(&name, inbound(), None).await.expect_err("outage"));
        faults.fail(Method::OpenRunForConversation, 1);
        retryable(
            rt.start(&name, inbound(), Some("conv"))
                .await
                .expect_err("outage"),
        );
        faults.fail(Method::CreateRun, 1);
        retryable(
            rt.start_with_id(RunId::new(), &name, inbound(), None)
                .await
                .expect_err("outage"),
        );
        let run = rt.start(&name, inbound(), None).await.expect("recovered");

        // view, deliver, cancel: reads and writes both
        faults.fail(Method::LoadHead, 1);
        retryable(rt.view(run).await.expect_err("outage"));
        faults.fail(Method::LoadRun, 1);
        retryable(rt.deliver(run, inbound()).await.expect_err("outage"));
        faults.fail(Method::CommitRun, 1);
        retryable(rt.deliver(run, inbound()).await.expect_err("outage"));
        faults.fail(Method::CommitRun, 1);
        retryable(rt.cancel(run, "x").await.expect_err("outage"));

        let untouched = rt.view(run).await.expect("view").expect("run");
        assert_eq!(untouched.status, RunStatus::Runnable);
        assert_eq!(untouched.pending_inbox, 0, "a failed deliver adds nothing");
        assert_eq!(untouched.error, None, "a failed cancel cancels nothing");

        rt.deliver(run, inbound()).await.expect("deliver recovers");
        rt.cancel(run, "now for real")
            .await
            .expect("cancel recovers");
        let view = rt.view(run).await.expect("view").expect("run");
        assert_eq!(view.status, RunStatus::Failed);
        assert_eq!(view.error.as_deref(), Some("cancelled: now for real"));
    }

    // -----------------------------------------------------------------------
    // Cancellation signal (`Ctx::cancelled`)
    // -----------------------------------------------------------------------

    /// `Runtime::cancel` reaches the step that is running: `Ctx::cancelled`
    /// (also through a cloned token in a spawned task) resolves, the step
    /// stops early, and its result is still dropped.
    pub async fn cancel_signals_the_step_that_is_running(store: DynStore) {
        let name = uniq("cancel-signal");
        let started = Arc::new(Notify::new());
        let observed = Arc::new(Notify::new());
        let spawned_saw = Arc::new(Notify::new());
        let agent = fn_agent(
            &name,
            step_fn({
                let (started, observed, spawned_saw) =
                    (started.clone(), observed.clone(), spawned_saw.clone());
                move |ctx, state| {
                    let (started, observed, spawned_saw) =
                        (started.clone(), observed.clone(), spawned_saw.clone());
                    async move {
                        assert!(!ctx.is_cancelled());
                        let token = ctx.cancel_token();
                        tokio::spawn(async move {
                            token.cancelled().await;
                            spawned_saw.notify_one();
                        });
                        started.notify_one();
                        tokio::select! {
                            () = ctx.cancelled() => {
                                assert!(ctx.is_cancelled());
                                observed.notify_one();
                                Ok(Transition::Done { state, output: json!("stopped early") })
                            }
                            () = tokio::time::sleep(Duration::from_secs(60)) => {
                                Ok(Transition::Done { state, output: json!("ran to the end") })
                            }
                        }
                    }
                    .boxed()
                }
            }),
        );
        let sink = CollectingSink::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .event_sink(sink.clone())
            .build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&started, "the step").await;

        rt.cancel(run, "stop").await.expect("cancel");
        notified(&observed, "the step to see the cancellation").await;
        notified(&spawned_saw, "the cloned token to fire").await;
        // Would take 60 s (and fail `stop`'s timeout) if the step had not
        // been told.
        worker.stop().await;

        let view = rt.view(run).await.expect("view").expect("run");
        assert_eq!(view.status, RunStatus::Failed);
        assert_eq!(view.error.as_deref(), Some("cancelled: stop"));
        assert_eq!(view.output, None, "the stopped step's result is dropped");
        assert!(
            !sink.events_for(run).iter().any(|e| matches!(
                e,
                RunEvent::Status {
                    status: RunStatus::Done,
                    ..
                }
            )),
            "a dropped result must not be announced"
        );
    }

    /// A cancel issued by another process (another `Runtime` on the same
    /// store) reaches the step through the worker's watch on the run.
    pub async fn cancel_issued_elsewhere_signals_the_step(store: DynStore) {
        let name = uniq("cancel-remote");
        let started = Arc::new(Notify::new());
        let observed = Arc::new(Notify::new());
        let agent = fn_agent(
            &name,
            step_fn({
                let (started, observed) = (started.clone(), observed.clone());
                move |ctx, state| {
                    let (started, observed) = (started.clone(), observed.clone());
                    async move {
                        started.notify_one();
                        tokio::select! {
                            () = ctx.cancelled() => {
                                observed.notify_one();
                                Ok(Transition::Done { state, output: json!("stopped early") })
                            }
                            () = tokio::time::sleep(Duration::from_secs(60)) => {
                                Ok(Transition::Done { state, output: json!("ran to the end") })
                            }
                        }
                    }
                    .boxed()
                }
            }),
        );
        let a = builder(&store, "cancel-remote-a", &agent).build();
        let b = builder(&store, "cancel-remote-b", &agent).build();
        let run = a.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&a);
        notified(&started, "the step on a").await;

        b.cancel(run, "from b")
            .await
            .expect("cancel on the other runtime");
        notified(&observed, "a's step to see b's cancellation").await;
        worker.stop().await;
        let view = a.view(run).await.expect("view").expect("run");
        assert_eq!(view.error.as_deref(), Some("cancelled: from b"));
    }

    /// With a shared notifier a run started, and a message delivered, by one
    /// runtime wakes the idle worker of another at once, despite a 30 s poll.
    pub async fn notifier_wakes_a_worker_of_another_runtime(store: DynStore) {
        let name = uniq("notify-wake");
        let agent = fn_agent(
            &name,
            step_fn(|ctx, state| {
                async move {
                    if phase(&state) == 0 {
                        return Ok(Transition::Park {
                            state: json!({"phase": 1}),
                            wake_at: None,
                        });
                    }
                    Ok(Transition::Done {
                        state,
                        output: json!(ctx.take_inbox().len()),
                    })
                }
                .boxed()
            }),
        );
        let notifier = LocalNotifier::default();
        let slow = |worker: &str| {
            builder(&store, worker, &agent)
                .poll_interval(Duration::from_secs(30))
                .notifier(notifier.clone())
                .build()
        };
        let (front, back) = (slow("notify-front"), slow("notify-back"));
        let worker = spawn_worker(&back);
        // Let the worker find nothing and go idle on its 30 s poll.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let run = front.start(&name, inbound(), None).await.expect("start");
        wait_for_within(
            &back,
            run,
            Duration::from_secs(5),
            "parked despite a 30s poll",
            |v| v.waiting,
        )
        .await;
        front.deliver(run, inbound()).await.expect("deliver");
        let done = wait_for_within(
            &back,
            run,
            Duration::from_secs(5),
            "done despite a 30s poll",
            |v| v.status == RunStatus::Done,
        )
        .await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!(1)));
    }

    /// With a shared notifier a cancel issued by one runtime reaches the step
    /// another is running at once, not after a 30 s poll.
    pub async fn notifier_carries_a_cancel_to_another_runtime(store: DynStore) {
        let name = uniq("notify-cancel");
        let started = Arc::new(Notify::new());
        let observed = Arc::new(Notify::new());
        let agent = fn_agent(
            &name,
            step_fn({
                let (started, observed) = (started.clone(), observed.clone());
                move |ctx, state| {
                    let (started, observed) = (started.clone(), observed.clone());
                    async move {
                        started.notify_one();
                        tokio::select! {
                            () = ctx.cancelled() => {
                                observed.notify_one();
                                Ok(Transition::Done { state, output: json!("stopped early") })
                            }
                            () = tokio::time::sleep(Duration::from_secs(60)) => {
                                Ok(Transition::Done { state, output: json!("ran to the end") })
                            }
                        }
                    }
                    .boxed()
                }
            }),
        );
        let notifier = LocalNotifier::default();
        let slow = |worker: &str| {
            builder(&store, worker, &agent)
                .poll_interval(Duration::from_secs(30))
                // The signal is what tells `a`, not its own watch: keep the watch's fallback
                // slower than the assertion's timeout, or it would pass without the notifier.
                .cancel_poll_interval(Duration::from_secs(30))
                .notifier(notifier.clone())
                .build()
        };
        let (a, b) = (slow("notify-cancel-a"), slow("notify-cancel-b"));
        let run = a.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&a);
        notified(&started, "the step on a").await;

        b.cancel(run, "from b").await.expect("cancel on b");
        tokio::time::timeout(Duration::from_secs(5), observed.notified())
            .await
            .expect("a's step sees b's cancellation despite a 30s poll");
        worker.stop().await;
        let view = a.view(run).await.expect("view").expect("run");
        assert_eq!(view.error.as_deref(), Some("cancelled: from b"));
    }

    /// The signal is per run: cancelling one run leaves a concurrent run's
    /// token untouched, and a fresh transition starts with a fresh token.
    pub async fn cancel_only_signals_its_own_run(store: DynStore) {
        let name = uniq("cancel-scoped");
        let started = [Arc::new(Notify::new()), Arc::new(Notify::new())];
        let observed = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let agent = fn_agent(
            &name,
            step_fn({
                let (started, observed, release) =
                    (started.clone(), observed.clone(), release.clone());
                move |ctx, state| {
                    let (started, observed, release) =
                        (started.clone(), observed.clone(), release.clone());
                    async move {
                        let which = state["which"].as_u64().unwrap_or(0) as usize;
                        started[which].notify_one();
                        if which == 0 {
                            ctx.cancelled().await;
                            observed.notify_one();
                            return Ok(Transition::Done {
                                state,
                                output: json!("cancelled"),
                            });
                        }
                        release.notified().await;
                        Ok(Transition::Done {
                            state,
                            output: json!({"saw_cancel": ctx.is_cancelled()}),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        let victim = rt
            .start(&name, Inbound::new("start", json!({"which": 0})), None)
            .await
            .expect("start");
        let bystander = rt
            .start(&name, Inbound::new("start", json!({"which": 1})), None)
            .await
            .expect("start");
        let worker = spawn_worker(&rt);
        notified(&started[0], "the victim's step").await;
        notified(&started[1], "the bystander's step").await;

        rt.cancel(victim, "only you").await.expect("cancel");
        notified(&observed, "the victim to see it").await;
        release.notify_one();
        let done = wait_done(&rt, bystander).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!({"saw_cancel": false})));
        assert_eq!(
            rt.view(victim).await.expect("view").expect("run").status,
            RunStatus::Failed
        );
    }

    const PLACEMENT_WORKERS: [&str; 3] = ["pin-a", "pin-b", "pin-c"];
    const PLACEMENT_STEPS: u64 = 6;

    /// Three runtimes (one worker id each) over one store, and what they stepped.
    struct Placement {
        runtimes: Vec<Runtime>,
        name: String,
        /// Per run, the workers that stepped it, in order.
        seen: Arc<Cell<HashMap<RunId, Vec<String>>>>,
        /// The runs seeded by `seed_placement`, one per seeded worker, in `PLACEMENT_WORKERS` order.
        seeded: Vec<RunId>,
    }

    impl Placement {
        async fn start(&self) -> RunId {
            self.runtimes[0]
                .start(&self.name, Inbound::new("start", json!({"n": 0})), None)
                .await
                .expect("start")
        }

        fn steps(&self, run: RunId) -> Vec<String> {
            self.seen
                .read(|state| state.get(&run).cloned().unwrap_or_default())
        }
    }

    /// Builds the three runtimes and seeds one run for each of the first `seeds` workers: the
    /// worker runs alone, takes its run for exactly one step (which fixes the run's first
    /// claimant, and so its owner under `Pinned`), and is stopped again with the run unfinished.
    /// Which worker first claims a run is otherwise a race that any one worker can win (they all
    /// poll the same store), so leaving it to the scheduler makes "more than one worker took
    /// part" flaky under load. (With `Any` a later seed would also step the earlier runs, so
    /// seed only as many workers as the case needs.)
    async fn seed_placement(store: DynStore, scope: ClaimScope, seeds: usize) -> Placement {
        let name = uniq("placement");
        let seen = Arc::new(Cell::new(HashMap::<RunId, Vec<String>>::new()));
        // While set, the first step of a run waits, so the seeding worker cannot get past it
        // before it is told to stop.
        let hold = Arc::new(AtomicBool::new(true));
        let runtimes: Vec<Runtime> = PLACEMENT_WORKERS
            .into_iter()
            .map(|worker| {
                // One agent per runtime, so a step knows which worker runs it.
                let agent = fn_agent(
                    &name,
                    step_fn({
                        let seen = seen.clone();
                        let hold = hold.clone();
                        move |ctx, state| {
                            let seen = seen.clone();
                            let hold = hold.clone();
                            async move {
                                let n = state.get("n").and_then(Value::as_u64).unwrap_or(0);
                                seen.with(|state| {
                                    state
                                        .entry(ctx.run_id())
                                        .or_default()
                                        .push(worker.to_owned())
                                });
                                let deadline = Instant::now() + Duration::from_secs(30);
                                while n == 0 && hold.load(SeqCst) && Instant::now() < deadline {
                                    tokio::time::sleep(Duration::from_millis(2)).await;
                                }
                                tokio::time::sleep(Duration::from_millis(8)).await;
                                Ok(if n + 1 >= PLACEMENT_STEPS {
                                    Transition::Done {
                                        state,
                                        output: json!(n),
                                    }
                                } else {
                                    Transition::Continue(json!({ "n": n + 1 }))
                                })
                            }
                            .boxed()
                        }
                    }),
                );
                builder(&store, worker, &agent)
                    .claim_scope(scope)
                    .concurrency(2)
                    .build()
            })
            .collect();
        assert!(runtimes.iter().all(|rt| rt.claim_scope() == scope));
        let mut placement = Placement {
            runtimes,
            name,
            seen,
            seeded: Vec::new(),
        };
        for (i, worker) in PLACEMENT_WORKERS.into_iter().enumerate().take(seeds) {
            hold.store(true, SeqCst);
            let run = placement.start().await;
            let running = spawn_worker(&placement.runtimes[i]);
            let deadline = Instant::now() + Duration::from_secs(20);
            while placement.steps(run).is_empty() {
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {worker} to take its run"
                );
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            // Stop first, then let the step go: the worker finishes and commits it, and (as it
            // was told to stop before) claims nothing more.
            let _ = running.stop.send(());
            hold.store(false, SeqCst);
            tokio::time::timeout(Duration::from_secs(10), running.handle)
                .await
                .expect("worker stops in time")
                .expect("worker task")
                .expect("worker result");
            assert_eq!(
                placement.steps(run),
                vec![worker.to_owned()],
                "the seed step ran on {worker} alone"
            );
            let view = placement.runtimes[0]
                .view(run)
                .await
                .expect("view")
                .expect("run");
            assert_ne!(view.status, RunStatus::Done, "the seeded run is unfinished");
            placement.seeded.push(run);
        }
        hold.store(false, SeqCst);
        placement
    }

    /// With `Pinned`, a multi-step run always steps on the worker that first claimed it, while
    /// the runs are shared out between the workers.
    ///
    /// Each worker owns one unfinished run before the others start, so all three necessarily take
    /// part; then all three run together over those runs and nine new ones, and no run may
    /// change hands, however the scheduler orders them.
    pub async fn pinned_workers_step_a_run_only_on_its_owner(store: DynStore) {
        let placement = seed_placement(store, ClaimScope::Pinned, PLACEMENT_WORKERS.len()).await;
        let mut runs = placement.seeded.clone();
        for _ in 0..9 {
            runs.push(placement.start().await);
        }
        let workers: Vec<Worker> = placement.runtimes.iter().map(spawn_worker).collect();
        for run in &runs {
            wait_done(&placement.runtimes[0], *run).await;
        }
        for w in workers {
            w.stop().await;
        }
        let mut took_part = HashSet::new();
        for (i, run) in runs.iter().enumerate() {
            let steps = placement.steps(*run);
            assert_eq!(steps.len(), PLACEMENT_STEPS as usize, "every step ran once");
            let owner = &steps[0];
            assert!(
                steps.iter().all(|w| w == owner),
                "run {i} moved between workers: {steps:?}"
            );
            if let Some(seed) = PLACEMENT_WORKERS.get(i) {
                assert_eq!(owner, seed, "a seeded run stays with its seeding worker");
            }
            took_part.insert(owner.clone());
        }
        assert_eq!(
            took_part.len(),
            PLACEMENT_WORKERS.len(),
            "the work should be shared, only {took_part:?} took part"
        );
    }

    /// The control: with `Any`, a run one worker started can be finished by another, which is
    /// what pinning prevents (and what forked coder runs on separate disks). Here `pin-a`'s
    /// seeded run is finished by `pin-b` alone, so it must move.
    pub async fn any_workers_let_a_run_move_between_workers(store: DynStore) {
        let placement = seed_placement(store, ClaimScope::Any, 1).await;
        let run = placement.seeded[0];
        let only_b = spawn_worker(&placement.runtimes[1]);
        wait_done(&placement.runtimes[0], run).await;
        only_b.stop().await;
        let steps = placement.steps(run);
        assert_eq!(steps.len(), PLACEMENT_STEPS as usize, "every step ran once");
        assert_eq!(steps[0], "pin-a");
        assert!(
            steps[1..].iter().all(|w| w == "pin-b"),
            "the run should have moved to pin-b: {steps:?}"
        );
    }

    // -- child runs -----------------------------------------------------

    /// The child records its parent, and starting the same child twice starts it once.
    pub async fn start_child_records_the_parent_and_is_idempotent(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let parent_agent = child_parked(&name);
        let rt = builder(&store, &uniq("w"), &parent_agent)
            .agent(child_parked(&child_name))
            .build();
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let id = child_run_id(parent, "call-1");

        let first = Inbound::new("start", json!({"which": "first"}));
        assert!(
            rt.start_child(parent, id, &child_name, first)
                .await
                .expect("first")
        );
        let second = Inbound::new("start", json!({"which": "second"}));
        assert!(
            !rt.start_child(parent, id, &child_name, second)
                .await
                .expect("second"),
            "the same id is the same child"
        );

        let rec = store.load_run(id).await.expect("load").expect("child");
        assert_eq!(rec.parent_id, Some(parent));
        assert_eq!(rec.agent, child_name);
        assert_eq!(rec.conversation_id, None);
        let view = rt.view(id).await.expect("view").expect("child");
        assert_eq!(view.state["which"], "first", "the second input was ignored");
        // A run that is not a child has no parent, and the parent is not a child of anyone.
        assert_eq!(
            store.load_run(parent).await.unwrap().unwrap().parent_id,
            None
        );

        let unknown = rt
            .start_child(parent, RunId::new(), "nobody", inbound())
            .await;
        assert!(
            matches!(unknown, Err(RuntimeError::UnknownAgent(_))),
            "{unknown:?}"
        );
    }

    /// `start_child_in` is `start_child` for a child that lives in another conversation: it records
    /// the parent and that conversation, and starting the same child twice starts it once.
    pub async fn start_child_in_records_the_conversation_and_is_idempotent(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let parent_agent = child_parked(&name);
        let rt = builder(&store, &uniq("w"), &parent_agent)
            .agent(child_parked(&child_name))
            .build();
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let id = child_run_id(parent, "timer");
        let conversation = uniq("alice:ctx");

        let first = Inbound::new("start", json!({"which": "first"}));
        assert!(
            rt.start_child_in(parent, id, &child_name, first, &conversation)
                .await
                .expect("first")
        );
        let second = Inbound::new("start", json!({"which": "second"}));
        assert!(
            !rt.start_child_in(parent, id, &child_name, second, &conversation)
                .await
                .expect("second"),
            "the same id is the same child"
        );

        let rec = store.load_run(id).await.expect("load").expect("child");
        assert_eq!(rec.parent_id, Some(parent));
        assert_eq!(rec.conversation_id.as_deref(), Some(conversation.as_str()));
        let view = rt.view(id).await.expect("view").expect("child");
        assert_eq!(view.state["which"], "first", "the second input was ignored");
    }

    /// The child finishes, the parent resumes exactly once with its answer, and it got it from
    /// the message: the timer (an hour off, on a clock nobody moves) could not have.
    pub async fn a_finished_child_wakes_its_parent_once(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let parent_agent = parent_of(&name, &child_name, &cell, &watch);
        let child_agent = child_done(&child_name, json!({"answer": 42}));
        let clock = ManualClock::new();
        let rt = family(&store, &parent_agent, &child_agent, &cell, &clock);
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);

        let done = wait_done(&rt, parent).await;
        worker.stop().await;

        assert_eq!(
            done.output,
            Some(json!({"via": "notice", "status": {"status": "done", "output": {"answer": 42}}}))
        );
        assert_eq!(count(&watch.effects), 1, "one child was started");
        assert_eq!(count(&watch.resumes), 1, "the parent resumed once");
        assert_eq!(count(&watch.steps), 2);
        assert_eq!(done.pending_inbox, 0);
        let child = child_run_id(parent, "call-1");
        let record = store.load_run(child).await.unwrap().unwrap();
        assert_eq!(
            (record.parent_id, record.status),
            (Some(parent), RunStatus::Done)
        );
    }

    /// The child finishes while the parent's first step is still running: the message waits in
    /// the inbox, the step's park turns into a wake-up, and the parent resumes without its timer.
    pub async fn a_notice_that_beats_the_park_is_not_lost(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (cell, watch) = (
            RtCell::default(),
            Arc::new(Watch {
                hold: Some(Hold::new()),
                ..Watch::default()
            }),
        );
        let parent_agent = parent_of(&name, &child_name, &cell, &watch);
        let child_agent = child_done(&child_name, json!("early"));
        let clock = ManualClock::new();
        let rt = family(&store, &parent_agent, &child_agent, &cell, &clock);
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let hold = watch.hold.as_ref().expect("hold");

        // The parent has started its child and is held before it parks.
        notified(&hold.reached, "the parent to start its child").await;
        let child = child_run_id(parent, "call-1");
        wait_done(&rt, child).await;
        wait_for(&rt, parent, "the notice in the parent's inbox", |v| {
            v.pending_inbox == 1
        })
        .await;
        assert_eq!(count(&watch.resumes), 0);

        hold.release.notify_one();
        let done = wait_done(&rt, parent).await;
        worker.stop().await;
        assert_eq!(
            done.output,
            Some(json!({"via": "notice", "status": {"status": "done", "output": "early"}}))
        );
        assert_eq!(count(&watch.resumes), 1);
        assert_eq!(count(&watch.effects), 1);
    }

    /// A child that fails, and one that is cancelled, tell the parent why.
    pub async fn a_failed_or_cancelled_child_tells_its_parent_why(store: DynStore) {
        let (name, failing) = (uniq("parent"), uniq("failing"));
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let parent_agent = parent_of(&name, &failing, &cell, &watch);
        let clock = ManualClock::new();
        let rt = family(
            &store,
            &parent_agent,
            &child_failing(&failing, "the build is red"),
            &cell,
            &clock,
        );
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, parent).await;
        worker.stop().await;
        assert_eq!(
            done.output,
            Some(json!({
                "via": "notice",
                "status": {"status": "failed", "error": "the build is red"}
            }))
        );

        // A child cancelled from outside: the cancel commit is the terminal commit, and it tells.
        let (name, parked) = (uniq("parent"), uniq("parked"));
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let parent_agent = parent_of(&name, &parked, &cell, &watch);
        let rt = family(&store, &parent_agent, &child_parked(&parked), &cell, &clock);
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let child = child_run_id(parent, "call-1");
        wait_for(&rt, parent, "the parent parked", |v| {
            v.status == RunStatus::Parked && v.wake_at.is_some()
        })
        .await;
        wait_for(&rt, child, "the child waiting", |v| v.waiting).await;
        // The child's park wakes the parent, which looks at it once and parks again: the cancel
        // must find it after that look, or the look reads the end from the store instead of the
        // notice. The look is phase 1 of the parent's step; its park is the next one.
        wait_until("the parent's look at the parked child", || {
            count(&watch.resumes) == 1
        })
        .await;
        wait_for(&rt, parent, "the parent parked after its look", |v| {
            v.status == RunStatus::Parked
        })
        .await;
        rt.cancel(child, "not needed").await.expect("cancel");
        let done = wait_done(&rt, parent).await;
        worker.stop().await;
        assert_eq!(
            done.output,
            Some(json!({
                "via": "notice",
                "status": {"status": "failed", "error": "cancelled: not needed"}
            }))
        );
    }

    /// The message is lost: the parent's commit fails when the finished child tries to deliver it.
    /// The parent stays parked on its timer, and when the timer fires it reads the child.
    pub async fn a_lost_notice_is_recovered_by_the_timer(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (faulty, dynamic) = faulty(store);
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let parent_agent = parent_of(&name, &child_name, &cell, &watch);
        let clock = ManualClock::new();
        // The front knows how to start the child; a separate runtime steps it.
        let front = builder(&dynamic, &uniq("front"), &parent_agent)
            .starter(JsonStarter(child_name.clone()))
            .clock(clock.clone())
            .build();
        cell.set(front.clone()).ok().expect("set once");
        let child_agent = child_done(&child_name, json!("late but sure"));
        let back = builder(&dynamic, &uniq("back"), &child_agent).build();

        let parent = front.start(&name, inbound(), None).await.expect("start");
        let child = child_run_id(parent, "call-1");
        let front_worker = spawn_worker(&front);
        wait_for(&front, parent, "the parent parked on its timer", |v| {
            v.status == RunStatus::Parked && v.wake_at.is_some()
        })
        .await;

        // From now on the parent's next commit fails once: the child's message.
        faulty.fail_run(Method::CommitRun, parent, 1);
        let back_worker = spawn_worker(&back);
        wait_done(&back, child).await;
        wait_injected(&faulty, Method::CommitRun, 1, "the message to fail").await;
        back_worker.stop().await;

        let parked = front.view(parent).await.unwrap().unwrap();
        assert_eq!(parked.status, RunStatus::Parked, "nobody woke the parent");
        assert_eq!(parked.pending_inbox, 0, "and no message is waiting for it");
        assert_eq!(count(&watch.resumes), 0);

        clock.advance(Duration::from_secs(61));
        let done = wait_done(&front, parent).await;
        front_worker.stop().await;
        assert_eq!(
            done.output,
            Some(json!({
                "via": "read",
                "status": {"status": "done", "output": "late but sure"}
            }))
        );
        assert_eq!(count(&watch.resumes), 1);
        assert_eq!(count(&watch.effects), 1);
    }

    /// The child's terminal commit is applied but its acknowledgement is lost, so the worker
    /// believes it failed and sends nothing. Same recovery: the timer, then a read.
    pub async fn a_lost_terminal_ack_sends_no_notice_and_the_timer_recovers(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (faulty, dynamic) = faulty(store);
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let parent_agent = parent_of(&name, &child_name, &cell, &watch);
        let clock = ManualClock::new();
        let front = builder(&dynamic, &uniq("front"), &parent_agent)
            .starter(JsonStarter(child_name.clone()))
            .clock(clock.clone())
            .build();
        cell.set(front.clone()).ok().expect("set once");
        let child_agent = child_done(&child_name, json!("done anyway"));
        let back = builder(&dynamic, &uniq("back"), &child_agent).build();

        let parent = front.start(&name, inbound(), None).await.expect("start");
        let child = child_run_id(parent, "call-1");
        let front_worker = spawn_worker(&front);
        wait_for(&front, parent, "the parent parked on its timer", |v| {
            v.status == RunStatus::Parked && v.wake_at.is_some()
        })
        .await;

        faulty.fail_run_after_apply(Method::CommitRun, child, 1);
        let back_worker = spawn_worker(&back);
        wait_injected(&faulty, Method::CommitRun, 1, "the child's ack to be lost").await;
        wait_done(&back, child).await;
        back_worker.stop().await;

        let parked = front.view(parent).await.unwrap().unwrap();
        assert_eq!(
            (parked.status, parked.pending_inbox),
            (RunStatus::Parked, 0)
        );

        clock.advance(Duration::from_secs(61));
        let done = wait_done(&front, parent).await;
        front_worker.stop().await;
        assert_eq!(
            done.output,
            Some(json!({
                "via": "read",
                "status": {"status": "done", "output": "done anyway"}
            }))
        );
        assert_eq!(count(&watch.resumes), 1);
    }

    /// The timer fires while the child still works: the parent looks, sees it is not done, and
    /// parks again on a later timer, without finishing and without starting anything.
    pub async fn a_parent_woken_early_parks_again(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let (started, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let parent_agent = parent_of(&name, &child_name, &cell, &watch);
        let child_agent = child_gated(&child_name, &started, &release);
        let clock = ManualClock::new();
        let rt = family(&store, &parent_agent, &child_agent, &cell, &clock);
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&started, "the child").await;
        let first = wait_for(&rt, parent, "parked on the timer", |v| {
            v.status == RunStatus::Parked && v.wake_at.is_some()
        })
        .await;

        clock.advance(Duration::from_secs(61));
        let second = wait_for(&rt, parent, "parked on a later timer", |v| {
            v.status == RunStatus::Parked && v.wake_at > first.wake_at
        })
        .await;
        assert!(second.wake_at > first.wake_at);
        assert_eq!(count(&watch.resumes), 1, "one look at the child, no answer");
        assert_eq!(count(&watch.effects), 1, "and no second child");

        release.notify_one();
        let done = wait_done(&rt, parent).await;
        worker.stop().await;
        assert_eq!(done.output.expect("output")["via"], "notice");
        assert_eq!(count(&watch.resumes), 2);
    }

    // -----------------------------------------------------------------------
    // The hook a cancel runs (`Agent::on_cancelled`)
    // -----------------------------------------------------------------------

    /// An agent that parks with a state worth telling the hook about.
    fn parks_with_a_task(name: &str) -> FnAgent {
        fn_agent(
            name,
            step_fn(|_ctx, _state| {
                async move {
                    Ok(Transition::Park {
                        state: json!({"task": "t-1"}),
                        wake_at: None,
                    })
                }
                .boxed()
            }),
        )
    }

    /// A cancel runs the hook once, with the state the run last committed, and asking again, or
    /// for a run that has failed, runs nothing more.
    pub async fn a_cancel_runs_the_agents_hook_once_with_its_last_state(store: DynStore) {
        let name = uniq("hook");
        let agent = parks_with_a_task(&name);
        let rt = builder(&store, &uniq("w"), &agent).build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, run).await;
        rt.cancel(run, "stop").await.expect("cancel");
        wait_until("the hook", || agent.hook_calls().len() == 1).await;
        assert_eq!(agent.hook_calls(), vec![(run, json!({"task": "t-1"}))]);
        rt.cancel(run, "again").await.expect("cancel twice");
        // A negative check: the hook is spawned, so "never called again" can only be shown by
        // waiting a while; the first call was awaited above.
        tokio::time::sleep(Duration::from_millis(150)).await;
        worker.stop().await;
        assert_eq!(agent.hook_calls().len(), 1, "once per cancel commit");
        let state = store.load_run(run).await.unwrap().expect("the run").state;
        assert_eq!(
            super::common::v4::V4Envelope::decode(&state)
                .expect("a v4 envelope")
                .v,
            1
        );
    }

    /// A run that finished is not cancelled, so the hook does not run.
    pub async fn a_finished_run_runs_no_hook(store: DynStore) {
        let name = uniq("hook-done");
        let agent = child_done(&name, json!("ok"));
        let rt = builder(&store, &uniq("w"), &agent).build();
        let run = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        wait_done(&rt, run).await;
        rt.cancel(run, "too late").await.expect("cancel");
        // A negative check, as above: nothing to wait for, so a short wait.
        tokio::time::sleep(Duration::from_millis(150)).await;
        worker.stop().await;
        assert!(agent.hook_calls().is_empty());
    }

    /// A process that registered only the starter has no agent to call: it cancels, and the
    /// hook runs where the full agent is registered.
    pub async fn a_process_with_only_a_starter_runs_no_hook(store: DynStore) {
        let name = uniq("hook-front");
        let agent = parks_with_a_task(&name);
        let front = Runtime::builder(store.clone())
            .starter(JsonStarter(name.clone()))
            .worker_id(uniq("front"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let full = builder(&store, &uniq("w"), &agent).build();
        let (first, second) = (
            front.start(&name, inbound(), None).await.expect("start"),
            front.start(&name, inbound(), None).await.expect("start"),
        );
        let worker = spawn_worker(&full);
        wait_waiting(&full, first).await;
        wait_waiting(&full, second).await;
        front.cancel(first, "from the front").await.expect("cancel");
        // A negative check, as above; the second cancel below proves the hook path works.
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(agent.hook_calls().is_empty(), "the front has no agent");
        full.cancel(second, "from the worker")
            .await
            .expect("cancel");
        wait_until("the hook", || agent.hook_calls().len() == 1).await;
        worker.stop().await;
        assert_eq!(agent.hook_calls()[0].0, second);
    }

    /// A child that follows a parent that was cancelled, or a time limit, is cancelled by the
    /// runtime and the hook runs for it too.
    pub async fn a_parent_cascade_and_a_deadline_run_the_hook(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let (started, saw) = (Arc::new(Notify::new()), Arc::new(AtomicBool::new(false)));
        let parent_agent = parent_of(&name, &child_name, &cell, &watch);
        let child_agent = child_listening(&child_name, &started, &saw);
        let clock = ManualClock::new();
        let rt = family(&store, &parent_agent, &child_agent, &cell, &clock);
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&started, "the child").await;
        wait_for(&rt, parent, "the parent parked", |v| {
            v.status == RunStatus::Parked && v.wake_at.is_some()
        })
        .await;
        let limited = child_run_id(parent, "limited");
        rt.start_child_within(
            parent,
            limited,
            &child_name,
            inbound(),
            Some(Duration::from_secs(30)),
        )
        .await
        .expect("limited child");
        notified(&started, "the limited child").await;
        clock.advance(Duration::from_secs(31));
        wait_until("the limited child's hook", || {
            child_agent.hook_calls().iter().any(|(r, _)| *r == limited)
        })
        .await;

        rt.cancel(parent, "changed my mind").await.expect("cancel");
        let child = child_run_id(parent, "call-1");
        wait_until("the child's hook", || {
            child_agent.hook_calls().iter().any(|(r, _)| *r == child)
        })
        .await;
        worker.stop().await;
    }

    /// Cancelling a parent that waits cancels the child it waits for (ADR 0044 slice 10): the child
    /// is running, its worker sees the parent has ended within one poll and fails it, and what the
    /// child would have answered is not kept.
    pub async fn cancelling_a_waiting_parent_cancels_its_child(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let (started, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let parent_agent = parent_of(&name, &child_name, &cell, &watch);
        let child_agent = child_gated(&child_name, &started, &release);
        let clock = ManualClock::new();
        let rt = family(&store, &parent_agent, &child_agent, &cell, &clock);
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&started, "the child").await;
        wait_for(&rt, parent, "the parent parked", |v| {
            v.status == RunStatus::Parked && v.wake_at.is_some()
        })
        .await;

        rt.cancel(parent, "changed my mind").await.expect("cancel");
        let cancelled = rt.view(parent).await.unwrap().unwrap();
        assert_eq!(cancelled.status, RunStatus::Failed);
        let child = child_run_id(parent, "call-1");
        let ended = wait_failed(&rt, child).await;
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: the parent run ended")
        );

        // The child's step, still held at its gate, ends and its answer is dropped.
        release.notify_one();
        worker.stop().await;
        let child_after = rt.view(child).await.unwrap().unwrap();
        assert_eq!(child_after.status, RunStatus::Failed);
        assert_eq!(child_after.output, None, "the answer was not kept");
        let after = rt.view(parent).await.unwrap().unwrap();
        assert_eq!(after.status, RunStatus::Failed);
        assert_eq!(after.error.as_deref(), Some("cancelled: changed my mind"));
        assert_eq!(
            after.version, cancelled.version,
            "nothing touched the parent"
        );
        assert_eq!(count(&watch.resumes), 0);
    }

    /// A running child and the child it started are both told: each worker sees its parent has
    /// ended within one poll, fires the step's token and fails the run, the grandchild after the
    /// child.
    pub async fn a_running_child_and_its_child_are_told_within_one_poll(store: DynStore) {
        let (root_name, mid_name, leaf_name) = (uniq("root"), uniq("mid"), uniq("leaf"));
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let (mid_started, leaf_started) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let (mid_saw, leaf_saw) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let root_agent = parent_of(&root_name, &mid_name, &cell, &watch);
        let mid_agent = child_with_child(&mid_name, &leaf_name, &cell, &mid_started, &mid_saw);
        let leaf_agent = child_listening(&leaf_name, &leaf_started, &leaf_saw);
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &root_agent)
            .agent(mid_agent)
            .agent(leaf_agent)
            .clock(clock.clone())
            .build();
        cell.set(rt.clone()).ok().expect("set once");
        let root = rt.start(&root_name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        notified(&mid_started, "the child").await;
        notified(&leaf_started, "the grandchild").await;
        let mid = child_run_id(root, "call-1");
        let leaf = child_run_id(mid, "call-1");
        assert_eq!(
            store.load_run(leaf).await.unwrap().unwrap().parent_id,
            Some(mid)
        );

        rt.cancel(root, "changed my mind").await.expect("cancel");
        for run in [mid, leaf] {
            let ended = wait_failed(&rt, run).await;
            assert_eq!(
                ended.error.as_deref(),
                Some("cancelled: the parent run ended")
            );
        }
        wait_until("both steps to see their token fire", || {
            mid_saw.load(SeqCst) && leaf_saw.load(SeqCst)
        })
        .await;
        worker.stop().await;
        assert_eq!(
            rt.view(root).await.unwrap().unwrap().error.as_deref(),
            Some("cancelled: changed my mind")
        );
    }

    /// A parent that ended makes no new child step: one started after the cancel is cancelled when
    /// it is claimed, before its step runs, and cancelling it again is a no-op, as is cancelling the
    /// parent twice.
    pub async fn a_child_created_after_the_cancel_never_steps(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let steps = Arc::new(AtomicUsize::new(0));
        let child_agent = {
            let steps = steps.clone();
            fn_agent(
                &child_name,
                step_fn(move |_ctx, state| {
                    let steps = steps.clone();
                    async move {
                        steps.fetch_add(1, SeqCst);
                        Ok(Transition::Done {
                            state,
                            output: json!("stepped"),
                        })
                    }
                    .boxed()
                }),
            )
        };
        let rt = builder(&store, &uniq("w"), &child_parked(&name))
            .agent(child_agent)
            .build();
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        rt.cancel(parent, "stop").await.expect("cancel");
        let child = child_run_id(parent, "late");
        assert!(
            rt.start_child(parent, child, &child_name, inbound())
                .await
                .expect("start child")
        );
        let worker = spawn_worker(&rt);
        let ended = wait_failed(&rt, child).await;
        worker.stop().await;
        assert_eq!(count(&steps), 0, "the child never stepped");
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: the parent run ended")
        );

        // Asking again changes nothing, for the parent and for the cancelled child.
        let parent_before = rt.view(parent).await.unwrap().unwrap();
        rt.cancel(parent, "again").await.expect("second cancel");
        rt.cancel(child, "again")
            .await
            .expect("cancel of a cancelled child");
        let (parent_after, child_after) = (
            rt.view(parent).await.unwrap().unwrap(),
            rt.view(child).await.unwrap().unwrap(),
        );
        assert_eq!(parent_after.version, parent_before.version);
        assert_eq!(parent_after.error.as_deref(), Some("cancelled: stop"));
        assert_eq!(child_after.version, ended.version);
        assert_eq!(
            child_after.error.as_deref(),
            Some("cancelled: the parent run ended")
        );
    }

    /// A parent that is `Done`, or still working, changes nothing for its child; one that failed for
    /// another reason than a cancel does; one that is not in the store is unknown and does not.
    pub async fn a_child_follows_a_parent_that_failed_but_not_one_that_is_done(store: DynStore) {
        let (name, child_name, failing_name) = (uniq("parent"), uniq("child"), uniq("failing"));
        let rt = builder(&store, &uniq("w"), &child_parked(&name))
            .agent(child_parked(&child_name))
            .agent(child_failing(&failing_name, "it broke"))
            .build();

        // A finished parent: the child goes on.
        let done_name = uniq("done");
        let rt_done = builder(&store, &uniq("w"), &child_done(&done_name, json!("ok")))
            .agent(child_parked(&child_name))
            .build();
        let done_parent = rt_done.start(&done_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt_done);
        wait_done(&rt_done, done_parent).await;
        let kept = child_run_id(done_parent, "kept");
        rt_done
            .start_child(done_parent, kept, &child_name, inbound())
            .await
            .unwrap();
        wait_waiting(&rt_done, kept).await;
        worker.stop().await;
        assert_eq!(
            rt_done.view(kept).await.unwrap().unwrap().status,
            RunStatus::Parked,
            "a Done parent does not end its child"
        );

        // A parent that failed on its own: the child follows.
        let failed_parent = rt.start(&failing_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        wait_failed(&rt, failed_parent).await;
        let follows = child_run_id(failed_parent, "follows");
        rt.start_child(failed_parent, follows, &child_name, inbound())
            .await
            .unwrap();
        let ended = wait_failed(&rt, follows).await;
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: the parent run ended")
        );
        assert_eq!(
            rt.view(failed_parent)
                .await
                .unwrap()
                .unwrap()
                .error
                .as_deref(),
            Some("it broke")
        );

        // A parent that cannot be loaded is unknown, and cancels nothing.
        let orphan = RunId::new();
        rt.start_child(RunId::new(), orphan, &child_name, inbound())
            .await
            .unwrap();
        wait_waiting(&rt, orphan).await;
        worker.stop().await;
        assert_eq!(
            rt.view(orphan).await.unwrap().unwrap().status,
            RunStatus::Parked,
            "a parent that is not in the store is not a parent that ended"
        );
    }

    /// A cancelled parent fails the open round of a session, which is waiting on its timer, when it
    /// wakes; the session itself stays usable: a later parent run continues it from that round.
    pub async fn a_cancelled_parent_fails_the_open_round_and_the_session_continues(
        store: DynStore,
    ) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let park = Arc::new(AtomicBool::new(true));
        let clock = ManualClock::new();
        let rt = Runtime::builder(store.clone())
            .agent(child_parked(&parent_name))
            .agent(TimedRound {
                name: agent.clone(),
                park: park.clone(),
            })
            .clock(clock.clone())
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        let session = child_run_id(parent, "call-1");
        let conversation = session_conversation_id(&uniq("u:ctx"), session);
        rt.start_child_continuing(parent, session, &agent, say("one"), &conversation, None)
            .await
            .unwrap();
        wait_for(&rt, session, "the round parked on its timer", |v| {
            v.status == RunStatus::Parked && v.wake_at.is_some()
        })
        .await;

        rt.cancel(parent, "changed my mind").await.unwrap();
        // The round is parked: it learns at its next wake.
        clock.advance(Duration::from_secs(61));
        let ended = wait_failed(&rt, session).await;
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: the parent run ended")
        );

        // The session is not closed: a new parent run continues it from the failed round.
        park.store(false, SeqCst);
        let next_parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let second = child_run_id(next_parent, "call-1");
        assert!(
            rt.start_child_continuing(
                next_parent,
                second,
                &agent,
                say("two"),
                &conversation,
                Some(session)
            )
            .await
            .unwrap()
        );
        let view = wait_done(&rt, second).await;
        worker.stop().await;
        assert_eq!(round_of(&view).text, "two");
        assert_eq!(round_of(&view).before, vec!["one"]);
    }

    /// A child started with a time limit is failed when the runtime's clock passes its deadline
    /// (`cancelled: time limit: ...`): a running one within one poll, its token fired, and a parked
    /// one, which would wait for a message that never comes, at the wake the runtime set at the
    /// deadline. A child with no limit parks with no wake.
    pub async fn a_child_past_its_deadline_fails_and_wakes_at_it(store: DynStore) {
        let (name, parked_name, running_name, free_name) = (
            uniq("parent"),
            uniq("parked"),
            uniq("running"),
            uniq("free"),
        );
        let (started, saw) = (Arc::new(Notify::new()), Arc::new(AtomicBool::new(false)));
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &child_parked(&name))
            .agent(child_parked_on_a_timer(&parked_name, 50))
            .agent(child_parked(&free_name))
            .agent(child_listening(&running_name, &started, &saw))
            .clock(clock.clone())
            .build();
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let limit = Duration::from_secs(30 * 60);
        let deadline = clock.now() + jiff::SignedDuration::from_mins(30);

        let parked = child_run_id(parent, "parked");
        rt.start_child_within(parent, parked, &parked_name, inbound(), Some(limit))
            .await
            .expect("parked child");
        let view = wait_for(&rt, parked, "the child parked", |v| {
            v.status == RunStatus::Parked
        })
        .await;
        assert!(
            view.wake_at.unwrap() > deadline,
            "the view says what the agent asked for: 50 min"
        );
        let stored = store.load_run(parked).await.unwrap().unwrap();
        near(
            stored.wake_at.unwrap(),
            clock.now() + jiff::SignedDuration::from_secs(60),
        );
        assert!(
            deadline > stored.wake_at.unwrap(),
            "the runtime looks at it within the poll"
        );
        let free = child_run_id(parent, "free");
        rt.start_child(parent, free, &free_name, inbound())
            .await
            .expect("child with no limit");
        let view = wait_waiting(&rt, free).await;
        assert_eq!(view.wake_at, None, "no limit, no wake of the agent's");

        let running = child_run_id(parent, "running");
        rt.start_child_within(parent, running, &running_name, inbound(), Some(limit))
            .await
            .expect("running child");
        notified(&started, "the running child").await;

        clock.advance(Duration::from_secs(31 * 60));
        for run in [parked, running] {
            let ended = wait_failed(&rt, run).await;
            assert_eq!(
                ended.error.as_deref(),
                Some("cancelled: time limit: the run did not finish within 30 min")
            );
        }
        wait_until("the running child's token to fire", || saw.load(SeqCst)).await;
        worker.stop().await;
        assert_eq!(
            rt.view(free).await.unwrap().unwrap().status,
            RunStatus::Parked
        );
        // The children's ends are news for the parent, so it may be runnable again when the worker stops: what
        // holds is that no deadline ended it.
        let parent = rt.view(parent).await.unwrap().unwrap();
        assert!(
            matches!(parent.status, RunStatus::Parked | RunStatus::Runnable),
            "the parent has no deadline: {:?}",
            parent.status
        );
        assert_eq!(parent.error, None, "the parent has no deadline");
    }

    /// State written before deadlines existed has no `deadline` and runs as it did.
    pub async fn an_envelope_without_a_deadline_decodes(store: DynStore) {
        let name = uniq("old");
        let rt = runtime(&store, &child_done(&name, json!("ok")));
        let id = RunId::new();
        store
            .create_run(
                NewRun::new(
                    &name,
                    json!({
                        "v": 1, "agent": {}, "inbox": [], "seq": 0, "attempt": 0, "rev": 0,
                        "output": null, "error": null, "artifacts": []
                    }),
                )
                .with_id(id),
            )
            .await
            .expect("create");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, id).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!("ok")));
    }

    /// A child that waits with no timer (it asked a question) is looked at by the runtime once a
    /// minute: when its parent has been cancelled it fails, without anyone answering.
    pub async fn a_child_parked_on_a_question_is_cancelled_when_its_parent_is(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &child_parked(&name))
            .agent(child_parked(&child_name))
            .clock(clock.clone())
            .build();
        let parent = rt.start(&name, inbound(), None).await.unwrap();
        let child = child_run_id(parent, "q");
        rt.start_child(parent, child, &child_name, inbound())
            .await
            .unwrap();
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, child).await;

        rt.cancel(parent, "changed my mind").await.unwrap();
        clock.advance(Duration::from_secs(61));
        let ended = wait_failed(&rt, child).await;
        worker.stop().await;
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: the parent run ended")
        );
    }

    /// The runs under a parked child are reached one level at a time, each at its next look.
    pub async fn a_grandchild_under_a_parked_child_follows(store: DynStore) {
        let (name, mid_name, leaf_name) = (uniq("root"), uniq("mid"), uniq("leaf"));
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &child_parked(&name))
            .agent(child_parked(&mid_name))
            .agent(child_parked(&leaf_name))
            .clock(clock.clone())
            .build();
        let root = rt.start(&name, inbound(), None).await.unwrap();
        let (mid, leaf) = (child_run_id(root, "m"), RunId::new());
        rt.start_child(root, mid, &mid_name, inbound())
            .await
            .unwrap();
        rt.start_child(mid, leaf, &leaf_name, inbound())
            .await
            .unwrap();
        let worker = spawn_worker(&rt);
        // Each look at a watched run parks it again a minute from the clock *as the look reads it*,
        // so the clock moves only when no look is in flight. The leaf's park tells the mid child
        // (`CHILD_PARKED_KIND`) after the leaf's own commit: the mid child is runnable once more,
        // looks at that notice and parks again. Advancing before that look lets it read the
        // advanced clock and park a minute past it, where nothing advances again.
        wait_for(&rt, mid, "parked, told of the leaf and idle", |v| {
            v.waiting && v.pending_inbox == 1 && !v.claimed
        })
        .await;
        wait_for(&rt, leaf, "parked and idle", |v| v.waiting && !v.claimed).await;
        let leaf_before = rt.view(leaf).await.unwrap().unwrap().version;

        rt.cancel(root, "stop").await.unwrap();
        clock.advance(Duration::from_secs(61));
        wait_failed(&rt, mid).await;
        // The leaf is due at the same advance. Wait for its look (it parked again under the mid
        // child, or already failed with it) and for it to let go of the run before the next advance:
        // a look still reading the parent then would read the clock after that advance.
        wait_for(&rt, leaf, "looked at once and idle", |v| {
            (v.status == RunStatus::Failed || v.version > leaf_before) && !v.claimed
        })
        .await;
        clock.advance(Duration::from_secs(61));
        let ended = wait_failed(&rt, leaf).await;
        worker.stop().await;
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: the parent run ended")
        );
    }

    /// The look at the parent costs the agent nothing: a healthy parked child is woken again and
    /// again, its agent is not stepped, nothing is journaled and no model would be called.
    pub async fn a_healthy_parked_child_is_woken_without_stepping_the_agent(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let steps = Arc::new(AtomicUsize::new(0));
        let child_agent = {
            let steps = steps.clone();
            fn_agent(
                &child_name,
                step_fn(move |ctx, state| {
                    let steps = steps.clone();
                    async move {
                        steps.fetch_add(1, SeqCst);
                        let _: Result<u32, String> = ctx.step("work", || async { Ok(1) }).await?;
                        Ok(Transition::Park {
                            state,
                            wake_at: None,
                        })
                    }
                    .boxed()
                }),
            )
        };
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &child_parked(&name))
            .agent(child_agent)
            .clock(clock.clone())
            .build();
        let parent = rt.start(&name, inbound(), None).await.unwrap();
        let child = child_run_id(parent, "c");
        rt.start_child(parent, child, &child_name, inbound())
            .await
            .unwrap();
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, child).await;
        assert_eq!(count(&steps), 1);
        let mut version = rt.view(child).await.unwrap().unwrap().version;

        for _ in 0..5 {
            clock.advance(Duration::from_secs(61));
            let seen = version;
            version = wait_for(&rt, child, "woken and parked again", |v| v.version > seen)
                .await
                .version;
        }
        worker.stop().await;
        assert_eq!(count(&steps), 1, "the agent was not stepped");
        assert!(store.journal_get(child, 0).await.unwrap().is_some());
        assert!(
            store.journal_get(child, 1).await.unwrap().is_none(),
            "and nothing was journaled"
        );
        assert_eq!(
            rt.view(child).await.unwrap().unwrap().status,
            RunStatus::Parked
        );
    }

    /// A child that parks tells its parent once, and the runtime's own look at the parked child —
    /// which parks it again without stepping it — tells it nothing more (ADR 0067 decision 5): a
    /// notice per park, never per heartbeat. The notice names the child, as its finished notice
    /// does.
    pub async fn a_parked_child_tells_its_parent_once_and_a_look_tells_it_nothing(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let parks = Arc::new(AtomicUsize::new(0));
        let cell = RtCell::default();
        let parent_agent = {
            let (parks, cell, child_name) = (parks.clone(), cell.clone(), child_name.clone());
            fn_agent(
                &name,
                step_fn(move |ctx, state| {
                    let (parks, cell, child_name) =
                        (parks.clone(), cell.clone(), child_name.clone());
                    async move {
                        let parent = ctx.run_id();
                        if state["phase"] != json!(1) {
                            let rt = cell.get().expect("the runtime is set").clone();
                            let child = child_run_id(parent, "call-1");
                            let made: Result<bool, String> = ctx
                                .step("start-child", move || async move {
                                    rt.start_child(parent, child, &child_name, inbound())
                                        .await
                                        .map_err(|e| e.to_string())
                                })
                                .await?;
                            made.map_err(AgentError::permanent)?;
                            return Ok(Transition::Park {
                                state: json!({"phase": 1}),
                                wake_at: None,
                            });
                        }
                        let inbox = ctx.take_inbox();
                        let notice = inbox.iter().find(|i| i.kind == CHILD_PARKED_KIND);
                        parks.fetch_add(usize::from(notice.is_some()), SeqCst);
                        let mut state = state;
                        if let Some(notice) = notice {
                            state["notice"] = json!(notice.id);
                        }
                        Ok(Transition::Park {
                            state,
                            wake_at: None,
                        })
                    }
                    .boxed()
                }),
            )
        };
        let child_agent = {
            let child_name = child_name.clone();
            fn_agent(
                &child_name,
                step_fn(|ctx, state| {
                    async move {
                        let _: Result<u32, String> = ctx.step("work", || async { Ok(1) }).await?;
                        Ok(Transition::Park {
                            state,
                            wake_at: None,
                        })
                    }
                    .boxed()
                }),
            )
        };
        let clock = ManualClock::new();
        let rt = family(&store, &parent_agent, &child_agent, &cell, &clock);
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let child = child_run_id(parent, "call-1");
        let worker = spawn_worker(&rt);
        // The parent starts the child in its first step, then parks: the child exists by then.
        wait_waiting(&rt, parent).await;
        wait_waiting(&rt, child).await;
        // The notice wakes the parent, which reads it and parks again.
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let state = rt.state(parent).await.expect("state").expect("the parent");
            if state["notice"] == json!(child.to_string()) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the parent never recorded the notice: {state}"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(count(&parks), 1, "one notice, read once");

        let mut version = rt.view(child).await.unwrap().unwrap().version;
        for _ in 0..3 {
            let seen = version;
            clock.advance(Duration::from_secs(61));
            version = wait_for(&rt, child, "woken and parked again", |v| v.version > seen)
                .await
                .version;
        }
        worker.stop().await;
        assert_eq!(count(&parks), 1, "one notice per park, never per look");
        let parent = rt.view(parent).await.unwrap().unwrap();
        assert_eq!(parent.status, RunStatus::Parked);
        assert!(parent.waiting, "the parent still waits on its child");
        assert_eq!(parent.pending_inbox, 0, "and has nothing left to read");
        assert_eq!(
            rt.view(child).await.unwrap().unwrap().status,
            RunStatus::Parked
        );
    }

    /// P starts a session round R and finishes `Done`; retention purges P; R still works and
    /// finishes: a parent that is not in the store is unknown, not ended.
    pub async fn a_done_parent_that_was_purged_leaves_its_open_child_running(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let clock = ManualClock::new();
        let rt = Runtime::builder(store.clone())
            .agent(child_done(&parent_name, json!("done")))
            .agent(RoundAgent {
                name: agent.clone(),
                waits: true,
            })
            .clock(clock.clone())
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        wait_done(&rt, parent).await;
        let round = child_run_id(parent, "call-1");
        let conversation = session_conversation_id(&uniq("u:ctx"), round);
        rt.start_child_continuing(parent, round, &agent, say("one"), &conversation, None)
            .await
            .unwrap();
        wait_waiting(&rt, round).await;

        let purged = store
            .purge_finished(
                &parent_name,
                adam_core::store::now() + jiff::SignedDuration::from_hours(1),
            )
            .await
            .unwrap();
        // A concurrent sweeper may have taken a row this call then skips (`SKIP LOCKED`), so the
        // count is not exact; the parent being gone is what this case needs.
        assert!(purged >= 1, "purged {purged}");
        assert!(store.load_run(parent).await.unwrap().is_none());
        // Several looks at the missing parent: the round is not cancelled.
        for _ in 0..3 {
            // The version is read before the clock moves: read after, a look that had already
            // happened would be the one waited for, and no other comes until the clock moves again.
            let seen = rt.view(round).await.unwrap().unwrap().version;
            clock.advance(Duration::from_secs(61));
            wait_for(&rt, round, "looked at", |v| v.version > seen).await;
        }
        assert_eq!(
            rt.view(round).await.unwrap().unwrap().status,
            RunStatus::Parked
        );
        rt.deliver(round, say("steer")).await.unwrap();
        let done = wait_done(&rt, round).await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!({"text": "one"})));
    }

    /// The limit is for runaway work: the time a child waits for a person is not counted. A child
    /// with 30 minutes that waits 2 hours for an answer is not failed, and has what was left (all of
    /// it) when it works again.
    pub async fn a_child_waiting_for_a_person_keeps_its_time_for_when_it_works(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (started, saw) = (Arc::new(Notify::new()), Arc::new(AtomicBool::new(false)));
        let child_agent = {
            let (started, saw) = (started.clone(), saw.clone());
            fn_agent(
                &child_name,
                step_fn(move |ctx, state| {
                    let (started, saw) = (started.clone(), saw.clone());
                    async move {
                        if ctx.take_inbox().is_empty() {
                            return Ok(Transition::Park {
                                state,
                                wake_at: None,
                            });
                        }
                        started.notify_one();
                        ctx.cancelled().await;
                        saw.store(true, SeqCst);
                        Err(AgentError::permanent("stopped"))
                    }
                    .boxed()
                }),
            )
        };
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &child_parked(&name))
            .agent(child_agent)
            .clock(clock.clone())
            .build();
        let parent = rt.start(&name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        let child = child_run_id(parent, "q");
        rt.start_child_within(
            parent,
            child,
            &child_name,
            inbound(),
            Some(Duration::from_secs(30 * 60)),
        )
        .await
        .unwrap();
        wait_waiting(&rt, child).await;

        // Two hours of waiting for the answer.
        for _ in 0..2 {
            // The version is read before the clock moves, so the look it causes is the one waited for.
            let seen = rt.view(child).await.unwrap().unwrap().version;
            clock.advance(Duration::from_secs(60 * 60));
            wait_for(&rt, child, "looked at", |v| v.version > seen).await;
        }
        assert_eq!(
            rt.view(child).await.unwrap().unwrap().status,
            RunStatus::Parked,
            "waiting for a person is not time against the limit"
        );

        // The answer comes: the child works, and has its 30 minutes from now.
        rt.deliver(child, say("the answer")).await.unwrap();
        notified(&started, "the child to work").await;
        clock.advance(Duration::from_secs(20 * 60));
        let seen = rt.view(child).await.unwrap().unwrap();
        assert_eq!(
            seen.status,
            RunStatus::Runnable,
            "twenty minutes of work is within the limit"
        );
        assert!(!saw.load(SeqCst));
        clock.advance(Duration::from_secs(11 * 60));
        let ended = wait_failed(&rt, child).await;
        worker.stop().await;
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: time limit: the run did not finish within 30 min")
        );
        assert!(saw.load(SeqCst));
    }

    /// A wake that comes before the deadline (the clock of the store ahead of this one) parks the
    /// child again, to the deadline plus a second, and does not step the agent or loop.
    pub async fn a_wake_before_the_deadline_parks_again_without_stepping(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let steps = Arc::new(AtomicUsize::new(0));
        let child_agent = {
            let steps = steps.clone();
            fn_agent(
                &child_name,
                step_fn(move |ctx, state| {
                    let steps = steps.clone();
                    async move {
                        steps.fetch_add(1, SeqCst);
                        Ok(Transition::Park {
                            state,
                            wake_at: Some(ctx.now() + jiff::SignedDuration::from_mins(50)),
                        })
                    }
                    .boxed()
                }),
            )
        };
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &child_parked(&name))
            .agent(child_agent)
            .clock(clock.clone())
            .build();
        let parent = rt.start(&name, inbound(), None).await.unwrap();
        let child = child_run_id(parent, "c");
        let start = clock.now();
        rt.start_child_within(
            parent,
            child,
            &child_name,
            inbound(),
            Some(Duration::from_secs(1800)),
        )
        .await
        .unwrap();
        let worker = spawn_worker(&rt);
        wait_for(&rt, child, "parked", |v| v.status == RunStatus::Parked).await;
        let deadline = start + jiff::SignedDuration::from_secs(1800);

        // Five seconds before the deadline a wake is due that the deadline did not set.
        clock.advance(Duration::from_secs(1795));
        // The worker may look at the parked child at the same moment (the clock just moved): the
        // write is tried again on the version it left, and the count starts from that version.
        let version = loop {
            let rec = store.load_run(child).await.unwrap().unwrap();
            if rec.status != RunStatus::Parked {
                tokio::time::sleep(Duration::from_millis(5)).await;
                continue;
            }
            let mut update = adam_core::RunUpdate::new(RunStatus::Parked, rec.state.clone());
            update.wake_at = Some(clock.now());
            match store.commit_run(child, rec.version, update).await {
                Ok(_) => break rec.version,
                Err(adam_core::StoreError::Conflict { .. }) => {}
                Err(err) => panic!("the wake was not written: {err}"),
            }
        };
        let parked = wait_for(&rt, child, "parked again", |v| v.version >= version + 2).await;
        assert_eq!(parked.status, RunStatus::Parked);
        let rec = store.load_run(child).await.unwrap().unwrap();
        near(
            rec.wake_at.unwrap(),
            deadline + jiff::SignedDuration::from_secs(1),
        );
        assert_eq!(count(&steps), 1, "the agent was not stepped");
        assert_eq!(rec.version, version + 2, "and there was no loop");
        assert_eq!(
            super::common::v4::V4Envelope::decode(&rec.state)
                .expect("a v4 envelope")
                .v,
            1
        );

        clock.advance(Duration::from_secs(7));
        let ended = wait_failed(&rt, child).await;
        worker.stop().await;
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: time limit: the run did not finish within 30 min")
        );
    }

    /// A child that retries with a wake an hour away and has 30 minutes is failed at 30 minutes:
    /// the wake of a runnable run is clamped to the deadline too.
    pub async fn a_runnable_wake_past_the_deadline_is_clamped_to_it(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let child_agent = fn_agent(
            &child_name,
            step_fn(|_ctx, _state| {
                async move {
                    Err(AgentError::transient_after(
                        "later",
                        Duration::from_secs(3600),
                    ))
                }
                .boxed()
            }),
        );
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &child_parked(&name))
            .agent(child_agent)
            .clock(clock.clone())
            .build();
        let parent = rt.start(&name, inbound(), None).await.unwrap();
        let child = child_run_id(parent, "c");
        let start = clock.now();
        rt.start_child_within(
            parent,
            child,
            &child_name,
            inbound(),
            Some(Duration::from_secs(1800)),
        )
        .await
        .unwrap();
        let worker = spawn_worker(&rt);
        let retrying = wait_for(&rt, child, "retry scheduled", |v| v.attempt == 1).await;
        near(
            retrying.wake_at.unwrap(),
            start + jiff::SignedDuration::from_secs(1800),
        );
        clock.advance(Duration::from_secs(31 * 60));
        let ended = wait_failed(&rt, child).await;
        worker.stop().await;
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: time limit: the run did not finish within 30 min")
        );
    }

    /// The deadline is fixed when the child is made: a child that parks on a 20 minute timer again
    /// and again still fails at 30 minutes, at its second wake.
    pub async fn a_deadline_is_set_once_and_not_moved_by_later_commits(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let steps = Arc::new(AtomicUsize::new(0));
        let child_agent = {
            let steps = steps.clone();
            fn_agent(
                &child_name,
                step_fn(move |ctx, state| {
                    let steps = steps.clone();
                    async move {
                        steps.fetch_add(1, SeqCst);
                        Ok(Transition::Park {
                            state,
                            wake_at: Some(ctx.now() + jiff::SignedDuration::from_mins(20)),
                        })
                    }
                    .boxed()
                }),
            )
        };
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &child_parked(&name))
            .agent(child_agent)
            .clock(clock.clone())
            .build();
        let parent = rt.start(&name, inbound(), None).await.unwrap();
        let child = child_run_id(parent, "c");
        rt.start_child_within(
            parent,
            child,
            &child_name,
            inbound(),
            Some(Duration::from_secs(1800)),
        )
        .await
        .unwrap();
        let worker = spawn_worker(&rt);
        wait_for(&rt, child, "first park", |v| v.status == RunStatus::Parked).await;
        clock.advance(Duration::from_secs(21 * 60));
        wait_for(&rt, child, "second park", |v| {
            count(&steps) == 2 && v.status == RunStatus::Parked
        })
        .await;
        // 31 minutes in: past the first deadline, not past one recomputed at the second commit.
        clock.advance(Duration::from_secs(10 * 60));
        let ended = wait_failed(&rt, child).await;
        worker.stop().await;
        assert_eq!(
            count(&steps),
            2,
            "the third wake failed the run, it did not step"
        );
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: time limit: the run did not finish within 30 min")
        );
    }

    /// A session round takes the time limit of `start_child_continuing_within`, and the session stays
    /// usable: the next round continues from the failed one.
    pub async fn a_round_with_a_limit_fails_past_it(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let park = Arc::new(AtomicBool::new(true));
        let clock = ManualClock::new();
        let rt = Runtime::builder(store.clone())
            .agent(child_parked(&parent_name))
            .agent(TimedRound {
                name: agent.clone(),
                park: park.clone(),
            })
            .clock(clock.clone())
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        let session = child_run_id(parent, "call-1");
        let conversation = session_conversation_id(&uniq("u:ctx"), session);
        rt.start_child_continuing_within(
            parent,
            session,
            &agent,
            say("one"),
            &conversation,
            None,
            Some(Duration::from_secs(600)),
        )
        .await
        .unwrap();
        wait_for(&rt, session, "parked", |v| v.status == RunStatus::Parked).await;
        clock.advance(Duration::from_secs(601));
        let ended = wait_failed(&rt, session).await;
        assert_eq!(
            ended.error.as_deref(),
            Some("cancelled: time limit: the run did not finish within 10 min")
        );
        park.store(false, SeqCst);
        let second = child_run_id(parent, "call-2");
        rt.start_child_continuing(
            parent,
            second,
            &agent,
            say("two"),
            &conversation,
            Some(session),
        )
        .await
        .unwrap();
        let view = wait_done(&rt, second).await;
        worker.stop().await;
        assert_eq!(round_of(&view).before, vec!["one"]);
    }

    /// The cancel watch of a running child reads its parent about once a second, not on every poll.
    ///
    /// The reads of the parent are counted on their own (`calls_about`), so the count does not depend
    /// on how many times the watch polls the child, which a loaded machine changes. The bound is
    /// the one the code guarantees: two reads are at least a second apart, so `n` reads take at
    /// least `n - 1` seconds, measured on the real clock from before the first read counted.
    pub async fn the_watch_reads_the_parent_about_once_a_second(store: DynStore) {
        let (faulty, dynamic) = faulty(store);
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (started, saw) = (Arc::new(Notify::new()), Arc::new(AtomicBool::new(false)));
        let rt = builder(&dynamic, &uniq("w"), &child_parked(&name))
            .agent(child_listening(&child_name, &started, &saw))
            .poll_interval(Duration::from_millis(10))
            // The watch's own interval: a poll every 10 ms, so a watch that did not limit its reads
            // of the parent would make one per poll (the production default is 1 s).
            .cancel_poll_interval(Duration::from_millis(10))
            .build();
        let parent = rt.start(&name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, parent).await;

        let id = RunId::new();
        rt.start_child(parent, id, &child_name, inbound())
            .await
            .unwrap();
        notified(&started, "the child").await;
        // From here: starting the child read its parent once, outside the watch. A watch read that
        // lands before this point is simply not counted, which keeps the bound below true.
        let before = faulty.calls_about(Method::RunHeader, parent);
        let begun = Instant::now();
        // Wait for the third read: it never comes if the watch does not read the parent, and a
        // watch that reads on every poll has made it within a few polls.
        let want = 3;
        let deadline = Instant::now() + Duration::from_secs(60);
        let reads = loop {
            let reads = faulty.calls_about(Method::RunHeader, parent) - before;
            if reads >= want {
                break reads;
            }
            assert!(
                Instant::now() < deadline,
                "the watch read the parent {reads} times in a minute"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let elapsed = begun.elapsed();
        rt.cancel(id, "done measuring").await.unwrap();
        worker.stop().await;
        // Reads a second apart: `reads` of them take at least `reads - 1` seconds.
        assert!(
            elapsed >= Duration::from_secs(reads - 1),
            "the parent was read {reads} times in {elapsed:?}, more than once a second"
        );
    }

    /// The cancel watch of a step reads the run's header on its own interval: a 2.5 s step at the
    /// 1 s default is read about twice, not once per worker poll (the 20 ms idle poll would be
    /// ~125 reads). It never reads the state: the header is a projection.
    pub async fn the_cancel_watch_polls_at_its_own_interval(store: DynStore) {
        let (faulty, dynamic) = faulty(store);
        let name = uniq("watch-poll");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, state| {
                async move {
                    tokio::time::sleep(Duration::from_millis(2500)).await;
                    Ok(Transition::Done {
                        state,
                        output: json!("done"),
                    })
                }
                .boxed()
            }),
        );
        let rt = builder(&dynamic, &uniq("w"), &agent)
            .cancel_poll_interval(Duration::from_secs(1))
            .build();
        let worker = spawn_worker(&rt);
        let run = rt.start(&name, inbound(), None).await.expect("start");
        wait_done(&rt, run).await;
        worker.stop().await;
        let reads = faulty.calls(Method::RunHeader);
        assert!(
            (2..=5).contains(&reads),
            "the watch read the header {reads} times over a 2.5 s step at a 1 s interval"
        );
    }

    /// Fencing. The worker that started the child loses its lease before it commits; another
    /// worker replays the step (the journal keeps the child from being started twice) and parks
    /// the parent, and when the first worker finally commits, the store refuses it. The child
    /// then runs, and the parent resumes once.
    pub async fn a_parent_that_loses_its_lease_does_not_start_or_resume_twice(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (cell_a, cell_b) = (RtCell::default(), RtCell::default());
        let watch = Arc::new(Watch {
            hold: Some(Hold::new()),
            ..Watch::default()
        });
        let parent_a = parent_of(&name, &child_name, &cell_a, &watch);
        let parent_b = parent_of(&name, &child_name, &cell_b, &watch);
        let a = builder(&store, "fence-a", &parent_a)
            .starter(JsonStarter(child_name.clone()))
            .lease_ttl(Duration::from_millis(200))
            .lease_renewal(false)
            .build();
        cell_a.set(a.clone()).ok().expect("set once");
        let b = builder(&store, "fence-b", &parent_b)
            .starter(JsonStarter(child_name.clone()))
            .build();
        cell_b.set(b.clone()).ok().expect("set once");
        let child_steps = Arc::new(AtomicUsize::new(0));
        let child_agent = fn_agent(
            &child_name,
            step_fn({
                let child_steps = child_steps.clone();
                move |_ctx, state| {
                    let child_steps = child_steps.clone();
                    async move {
                        child_steps.fetch_add(1, SeqCst);
                        Ok(Transition::Done {
                            state,
                            output: json!("once"),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let c = builder(&store, "fence-c", &child_agent).build();

        let parent = a.start(&name, inbound(), None).await.expect("start");
        let wa = spawn_worker(&a);
        let hold = watch.hold.as_ref().expect("hold");
        notified(&hold.reached, "worker A to start the child").await;
        assert_eq!(count(&watch.effects), 1);

        // A is stuck holding a lease that runs out. B takes the run over, replays the step (the
        // start is in the journal) and parks the parent.
        let wb = spawn_worker(&b);
        let parked = wait_for(&b, parent, "B to park the parent", |v| {
            v.status == RunStatus::Parked && v.wake_at.is_some()
        })
        .await;
        assert_eq!(
            count(&watch.effects),
            1,
            "the replay found the recorded start"
        );

        // A finally commits its step: the version moved, the store refuses it.
        hold.release.notify_one();
        wa.stop().await;
        let after_a = b.view(parent).await.unwrap().unwrap();
        assert_eq!(
            after_a.version, parked.version,
            "A's stale commit changed nothing"
        );
        assert_eq!(count(&child_steps), 0, "the child has not run yet");

        // Now the child runs, and tells the parent once.
        let wc = spawn_worker(&c);
        let done = wait_done(&b, parent).await;
        wb.stop().await;
        wc.stop().await;
        assert_eq!(done.output.as_ref().expect("output")["via"], "notice");
        assert_eq!(count(&watch.effects), 1, "one child was started");
        assert_eq!(count(&child_steps), 1, "and ran once");
        assert_eq!(count(&watch.resumes), 1, "the parent resumed once");
        let child = child_run_id(parent, "call-1");
        assert_eq!(
            store.load_run(child).await.unwrap().unwrap().parent_id,
            Some(parent)
        );
    }

    /// `Ctx::child_status`, `Ctx::child_look` and `Ctx::resume_child` read and wake the caller's
    /// own children, and nobody else's: an unrelated run is an error, a run that does not exist is
    /// `None` (and waking it is nothing).
    pub async fn child_status_reads_only_the_callers_children(store: DynStore) {
        let (name, child_name, other_name) = (uniq("parent"), uniq("child"), uniq("other"));
        let agent = fn_agent(
            &name,
            step_fn(|ctx, state| {
                async move {
                    // A child's park notice is a wake-up, not the message this case waits for.
                    let inbox = ctx.take_inbox();
                    if !inbox.iter().any(|i| i.kind == "start") {
                        return Ok(Transition::Park {
                            state,
                            wake_at: None,
                        });
                    }
                    let child: RunId = serde_json::from_value(state["child"].clone()).unwrap();
                    let other: RunId = serde_json::from_value(state["other"].clone()).unwrap();
                    let corrupt: RunId =
                        serde_json::from_value(state["corrupt"].clone()).unwrap();
                    let own = ctx.child_status(child).await?;
                    let own_look = ctx.child_look(child).await?;
                    let stranger = ctx.child_status(other).await;
                    let stranger_look = ctx.child_look(other).await;
                    let stranger_wake = ctx.resume_child(other, "r-1").await;
                    let missing = ctx.child_status(RunId::new()).await?;
                    let missing_look = ctx.child_look(RunId::new()).await?;
                    let missing_wake = ctx.resume_child(RunId::new(), "r-2").await;
                    // A child whose record does not decode is nothing to wake: not the parent's
                    // failure, as a look at it reports the damage instead.
                    let corrupt_wake = ctx.resume_child(corrupt, "r-3").await;
                    let corrupt_look = ctx.child_look(corrupt).await?;
                    Ok(Transition::Done {
                        state,
                        output: json!({
                            "own": own,
                            "own_look": own_look.map(|look| json!({
                                "status": look.status,
                                "head": look.head,
                            })),
                            "stranger_is_permanent": matches!(stranger, Err(AgentError::Permanent { .. })),
                            "stranger_look_is_permanent": matches!(stranger_look, Err(AgentError::Permanent { .. })),
                            "stranger_wake_is_permanent": matches!(stranger_wake, Err(AgentError::Permanent { .. })),
                            "missing": missing,
                            "missing_look": missing_look.map(|look| json!({
                                "status": look.status,
                                "head": look.head,
                            })),
                            "missing_wake_is_nothing": missing_wake.is_ok(),
                            "corrupt_wake_is_nothing": corrupt_wake.is_ok(),
                            "corrupt_look": corrupt_look.map(|look| json!({
                                "status": look.status,
                                "head": look.head,
                            })),
                        }),
                    })
                }
                .boxed()
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .agent(child_parked(&child_name))
            .agent(child_parked(&other_name))
            .build();
        let child = RunId::new();
        let other = RunId::new();
        let corrupt = RunId::new();
        let parent = rt
            .start(
                &name,
                Inbound::new(
                    "start",
                    json!({"child": child, "other": other, "corrupt": corrupt}),
                ),
                None,
            )
            .await
            .expect("start");
        // A child of the parent whose state is not an envelope this build can read. It is parked,
        // so no worker claims it and fails it: the record stays unreadable for the accessors.
        store
            .create_run(
                NewRun::new(&other_name, json!({"v": 99}))
                    .with_id(corrupt)
                    .parent(parent)
                    .status(RunStatus::Parked),
            )
            .await
            .expect("corrupt child");
        rt.start_child(parent, child, &child_name, inbound())
            .await
            .expect("child");
        // Not a child of the parent: started with no parent at all.
        rt.start_with_id(other, &other_name, inbound(), None)
            .await
            .expect("other");
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, parent).await;
        wait_waiting(&rt, child).await;

        rt.deliver(parent, inbound()).await.expect("wake");
        let done = wait_done(&rt, parent).await;
        worker.stop().await;
        let out = done.output.expect("output");
        assert_eq!(out["own"], json!({"status": "parked"}));
        assert_eq!(
            out["own_look"],
            json!({"status": {"status": "parked"}, "head": {}})
        );
        assert_eq!(out["stranger_is_permanent"], true);
        assert_eq!(out["stranger_look_is_permanent"], true);
        assert_eq!(out["stranger_wake_is_permanent"], true);
        assert_eq!(out["missing"], Value::Null);
        assert_eq!(out["missing_look"], Value::Null);
        assert_eq!(out["missing_wake_is_nothing"], true);
        assert_eq!(out["corrupt_wake_is_nothing"], true);
        // The look reports the damage instead: the record's own status, and no head.
        assert_eq!(
            out["corrupt_look"]["status"]["status"],
            json!("parked"),
            "{}",
            out["corrupt_look"]
        );
        assert!(out["corrupt_look"]["head"].is_null());
        // The stranger was not woken by the refused call: it still waits for a message.
        assert!(rt.view(other).await.unwrap().unwrap().waiting);
    }

    /// A finished child that was purged before its parent looked is reported, not waited for.
    pub async fn a_purged_child_reads_as_gone(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let (faulty, dynamic) = faulty(store);
        let (cell, watch) = (RtCell::default(), Arc::new(Watch::default()));
        let parent_agent = parent_of(&name, &child_name, &cell, &watch);
        let clock = ManualClock::new();
        let front = builder(&dynamic, &uniq("front"), &parent_agent)
            .starter(JsonStarter(child_name.clone()))
            .clock(clock.clone())
            .build();
        cell.set(front.clone()).ok().expect("set once");
        let back = builder(&dynamic, &uniq("back"), &child_done(&child_name, json!(1))).build();

        let parent = front.start(&name, inbound(), None).await.expect("start");
        let child = child_run_id(parent, "call-1");
        let front_worker = spawn_worker(&front);
        wait_for(&front, parent, "parked", |v| {
            v.status == RunStatus::Parked && v.wake_at.is_some()
        })
        .await;
        faulty.fail_run(Method::CommitRun, parent, 1);
        let back_worker = spawn_worker(&back);
        wait_done(&back, child).await;
        wait_injected(&faulty, Method::CommitRun, 1, "the message to fail").await;
        back_worker.stop().await;

        let purged = dynamic
            .purge_finished(
                &child_name,
                adam_core::store::now() + jiff::SignedDuration::from_hours(1),
            )
            .await
            .expect("purge");
        assert!(purged >= 1);
        clock.advance(Duration::from_secs(61));
        let done = wait_done(&front, parent).await;
        front_worker.stop().await;
        assert_eq!(done.output.expect("output")["via"], "gone");
    }

    /// `Ctx::resume_child` delivers a resume the caller makes to its own child, under the id it
    /// was given, and the child reads it as a wake-up (ADR 0067 decision 5). The accessor's refusal
    /// of a run that is not the caller's child is in `child_status_reads_only_the_callers_children`.
    pub async fn resume_child_wakes_the_callers_child_with_its_id(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let seen = Arc::new(Cell::new(Vec::<Inbound>::new()));
        let child_agent = {
            let seen = seen.clone();
            fn_agent(
                &child_name,
                step_fn(move |ctx, state| {
                    let seen = seen.clone();
                    async move {
                        let inbox = ctx.take_inbox();
                        if inbox.is_empty() {
                            return Ok(Transition::Park {
                                state,
                                wake_at: None,
                            });
                        }
                        seen.with(|state| state.extend(inbox));
                        Ok(Transition::Done {
                            state,
                            output: json!(null),
                        })
                    }
                    .boxed()
                }),
            )
        };
        let cell = RtCell::default();
        let parent_agent = {
            let (child_name, cell) = (child_name.clone(), cell.clone());
            fn_agent(
                &name,
                step_fn(move |ctx, state| {
                    let (child_name, cell) = (child_name.clone(), cell.clone());
                    async move {
                        let parent = ctx.run_id();
                        let child = child_run_id(parent, "call-1");
                        if state["phase"] != json!(1) {
                            let rt = cell.get().expect("the runtime is set").clone();
                            let made: Result<bool, String> = ctx
                                .step("start-child", move || async move {
                                    rt.start_child(parent, child, &child_name, inbound())
                                        .await
                                        .map_err(|e| e.to_string())
                                })
                                .await?;
                            made.map_err(AgentError::permanent)?;
                            ctx.resume_child(child, "r-1").await?;
                            return Ok(Transition::Park {
                                state: json!({"phase": 1}),
                                wake_at: None,
                            });
                        }
                        Ok(Transition::Done {
                            state,
                            output: json!(null),
                        })
                    }
                    .boxed()
                }),
            )
        };
        let clock = ManualClock::new();
        let rt = family(&store, &parent_agent, &child_agent, &cell, &clock);
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        let done = wait_done(&rt, parent).await;
        // The parent does not wait for its child: it can finish before the child's step has taken
        // the resume from its inbox. The child's own effect is what is awaited.
        wait_until("the child to take the resume", || {
            !seen.read(|state| state.is_empty())
        })
        .await;
        worker.stop().await;
        assert_eq!(done.output, Some(json!(null)));
        seen.with(|seen| {
            assert_eq!(seen.len(), 1, "{seen:?}");
            assert_eq!(seen[0].kind, adam_runtime::RESUME_KIND);
            assert_eq!(seen[0].id, "r-1");
        })
    }

    /// A finished-child message only means something to the run it is addressed to: to an
    /// agent that does not read it, it is one more inbox entry, consumed like the rest.
    pub async fn the_notice_is_an_ordinary_inbound_with_the_childs_id(store: DynStore) {
        let (name, child_name) = (uniq("parent"), uniq("child"));
        let seen = Arc::new(Cell::new(Vec::<Inbound>::new()));
        let agent = fn_agent(
            &name,
            step_fn({
                let seen = seen.clone();
                move |ctx, state| {
                    let seen = seen.clone();
                    async move {
                        let inbox = ctx.take_inbox();
                        if inbox.is_empty() {
                            return Ok(Transition::Park {
                                state,
                                wake_at: None,
                            });
                        }
                        seen.with(|state| state.extend(inbox));
                        Ok(Transition::Done {
                            state,
                            output: json!(null),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = builder(&store, &uniq("w"), &agent)
            .agent(child_failing(&child_name, "nope"))
            .build();
        let parent = rt.start(&name, inbound(), None).await.expect("start");
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, parent).await;
        let child = RunId::new();
        rt.start_child(parent, child, &child_name, inbound())
            .await
            .expect("child");
        wait_done(&rt, parent).await;
        worker.stop().await;

        seen.with(|seen| {
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].kind, RUN_FINISHED_KIND);
            assert_eq!(seen[0].id, child.to_string());
            assert_eq!(
                seen[0].payload,
                json!({"status": "failed", "error": "nope"})
            );
        })
    }

    /// A new run continues a finished one from a front that only holds the starter: the state comes
    /// from the prior run's last commit, the run is an ordinary new run, a busy conversation is
    /// refused as for any start, and asking again is idempotent even when the prior run has been
    /// purged meanwhile.
    pub async fn a_run_continues_a_finished_run_from_a_start_only_front(store: DynStore) {
        let name = uniq("chain");
        let conversation = uniq("conv");
        let back = Runtime::builder(store.clone())
            .agent(ChainAgent(name.clone()))
            .worker_id(uniq("back"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let front = Runtime::builder(store.clone())
            .starter(ChainStarter(name.clone()))
            .worker_id(uniq("front"))
            .build();

        let first = RunId::new();
        assert!(
            front
                .start_with_id(first, &name, say("one"), Some(&conversation))
                .await
                .unwrap()
        );
        let worker = spawn_worker(&back);
        wait_done(&back, first).await;
        // Stop the worker before `second` exists: `ChainAgent` finishes in one step, so a worker
        // that is still polling can claim and finish `second` between the insert below and the
        // read of its status, and the `Runnable` assertion would then see `Done`.
        worker.stop().await;

        let second = RunId::new();
        assert!(
            front
                .start_with_id_continuing(second, &name, say("two"), Some(&conversation), first)
                .await
                .unwrap()
        );
        let view = front.view(second).await.unwrap().unwrap();
        assert_eq!(view.status, RunStatus::Runnable);
        assert_eq!(view.conversation_id.as_deref(), Some(conversation.as_str()));
        assert_eq!(
            chain_of(&view),
            Chain {
                text: "two".into(),
                before: vec!["one".into()]
            }
        );
        // A worker steps it like any run; the prior run is untouched.
        let worker = spawn_worker(&back);
        wait_done(&back, second).await;
        assert_eq!(
            chain_of(&back.view(first).await.unwrap().unwrap()).text,
            "one"
        );
        worker.stop().await;

        // A third continues the second: the chain grows.
        let third = RunId::new();
        assert!(
            front
                .start_with_id_continuing(third, &name, say("three"), Some(&conversation), second)
                .await
                .unwrap()
        );
        let expected = Chain {
            text: "three".into(),
            before: vec!["one".into(), "two".into()],
        };
        assert_eq!(
            chain_of(&front.view(third).await.unwrap().unwrap()),
            expected
        );

        // One open run per conversation, as for any start: a fourth, while the third is open,
        // is refused and the third is untouched.
        let fourth = RunId::new();
        let busy = front
            .start_with_id_continuing(fourth, &name, say("four"), Some(&conversation), second)
            .await;
        assert!(
            matches!(busy, Err(RuntimeError::ConversationBusy { .. })),
            "{busy:?}"
        );
        assert!(front.view(fourth).await.unwrap().is_none());

        // Asking again is idempotent, also once the runs it came from are gone (a retry after the
        // prior was purged); with a different id and a prior that is gone, it is not found.
        let fifth = RunId::new();
        assert!(
            front
                .start_with_id_continuing(fifth, &name, say("five"), None, second)
                .await
                .unwrap()
        );
        assert!(
            !front
                .start_with_id_continuing(fifth, &name, say("five"), None, second)
                .await
                .unwrap()
        );
        let purged = store
            .purge_finished(
                &name,
                adam_core::store::now() + jiff::SignedDuration::from_hours(1),
            )
            .await
            .expect("purge");
        assert!(purged >= 2, "purged {purged}");
        assert!(store.load_run(second).await.unwrap().is_none());
        assert!(
            !front
                .start_with_id_continuing(fifth, &name, say("five"), None, second)
                .await
                .unwrap()
        );
        assert_eq!(
            chain_of(&front.view(fifth).await.unwrap().unwrap()),
            Chain {
                text: "five".into(),
                before: vec!["one".into(), "two".into()]
            }
        );
        let gone = front
            .start_with_id_continuing(RunId::new(), &name, say("x"), None, second)
            .await;
        assert!(
            matches!(gone, Err(RuntimeError::NotFound(id)) if id == second),
            "{gone:?}"
        );
    }

    /// The runtime refuses what it can check and leaves no run behind: a prior that does not
    /// exist, a prior of another agent, an input the agent refuses.
    pub async fn continuing_checks_the_prior_run_and_creates_nothing_when_it_refuses(
        store: DynStore,
    ) {
        let (name, other) = (uniq("chain"), uniq("other"));
        let rt = Runtime::builder(store.clone())
            .starter(ChainStarter(name.clone()))
            .starter(JsonStarter(other.clone()))
            .worker_id(uniq("front"))
            .build();
        let foreign = RunId::new();
        assert!(
            rt.start_with_id(foreign, &other, inbound(), None)
                .await
                .unwrap()
        );

        let ghost = RunId::new();
        let id = RunId::new();
        let missing = rt
            .start_with_id_continuing(id, &name, say("x"), None, ghost)
            .await;
        assert!(
            matches!(missing, Err(RuntimeError::NotFound(g)) if g == ghost),
            "{missing:?}"
        );
        let wrong_agent = rt
            .start_with_id_continuing(id, &name, say("x"), None, foreign)
            .await
            .expect_err("another agent's run is not this agent's to continue");
        assert_eq!(wrong_agent.class(), adam_runtime::ErrorClass::Invalid);
        assert!(!wrong_agent.is_retryable());
        assert!(
            matches!(&wrong_agent, RuntimeError::WrongAgent { run, agent } if *run == foreign && *agent == name),
            "{wrong_agent:?}"
        );
        let unknown_agent = rt
            .start_with_id_continuing(id, "nobody", say("x"), None, foreign)
            .await;
        assert!(matches!(unknown_agent, Err(RuntimeError::UnknownAgent(_))));
        assert!(
            store.load_run(id).await.unwrap().is_none(),
            "nothing was created"
        );
        assert!(matches!(
            rt.start_continuing(&name, say("x"), None, ghost).await,
            Err(RuntimeError::NotFound(g)) if g == ghost
        ));

        // The agent's own refusal of the input is the caller's error, not a fallback.
        let prior = RunId::new();
        assert!(
            rt.start_with_id(prior, &name, say("one"), None)
                .await
                .unwrap()
        );
        let refusing = Runtime::builder(store.clone())
            .starter(RefusingStarter(name.clone()))
            .worker_id(uniq("refusing"))
            .build();
        let refused = refusing
            .start_with_id_continuing(id, &name, say("x"), None, prior)
            .await;
        assert!(
            matches!(
                refused,
                Err(RuntimeError::Agent(AgentError::Permanent { .. }))
            ),
            "{refused:?}"
        );
        assert!(store.load_run(id).await.unwrap().is_none());

        // A repeat of a request that already started its run answers `false` before the prior is
        // read or `init_continuing` runs: a prior that is wrong, or gone, changes nothing.
        let started = RunId::new();
        assert!(
            rt.start_with_id_continuing(started, &name, say("two"), None, prior)
                .await
                .unwrap()
        );
        for other_prior in [foreign, ghost] {
            assert!(
                !rt.start_with_id_continuing(started, &name, say("two"), None, other_prior)
                    .await
                    .unwrap(),
                "a repeat is recognised before the prior is looked at"
            );
        }
        // Whereas a request that has not started anything is still refused for it.
        assert!(matches!(
            rt.start_with_id_continuing(RunId::new(), &name, say("x"), None, foreign)
                .await,
            Err(RuntimeError::WrongAgent { .. })
        ));
    }

    /// A prior state the agent cannot decode (another shape under the same name) does not stop a
    /// new run from starting: it starts as `init` says, and the run is fine.
    pub async fn a_prior_state_that_does_not_decode_starts_the_run_fresh(store: DynStore) {
        let name = uniq("chain");
        let old_shape = Runtime::builder(store.clone())
            .starter(JsonStarter(name.clone()))
            .worker_id(uniq("old"))
            .build();
        let prior = RunId::new();
        assert!(
            old_shape
                .start_with_id(prior, &name, Inbound::new("m", json!({"text": 7})), None)
                .await
                .unwrap()
        );

        let rt = Runtime::builder(store.clone())
            .starter(ChainStarter(name.clone()))
            .worker_id(uniq("front"))
            .build();
        let id = RunId::new();
        assert!(
            rt.start_with_id_continuing(id, &name, say("two"), None, prior)
                .await
                .unwrap()
        );
        assert_eq!(
            chain_of(&rt.view(id).await.unwrap().unwrap()),
            Chain {
                text: "two".into(),
                before: Vec::new()
            }
        );
    }

    /// An agent that does not override `init_continuing` gets what `init` makes of the input, so
    /// nothing changes for it, whatever the prior run held.
    pub async fn an_agent_without_an_override_starts_fresh_when_asked_to_continue(store: DynStore) {
        let name = uniq("plain");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, state| {
                async move {
                    Ok(Transition::Done {
                        state,
                        output: json!(1),
                    })
                }
                .boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let prior = rt
            .start(&name, Inbound::new("m", json!({"k": 1})), None)
            .await
            .unwrap();
        let id = RunId::new();
        assert!(
            rt.start_with_id_continuing(id, &name, Inbound::new("m", json!({"k": 2})), None, prior)
                .await
                .unwrap()
        );
        assert_eq!(rt.view(id).await.unwrap().unwrap().state, json!({"k": 2}));
        let by_start = rt
            .start_continuing(&name, Inbound::new("m", json!({"k": 3})), None, prior)
            .await
            .unwrap();
        assert_eq!(
            rt.view(by_start).await.unwrap().unwrap().state,
            json!({"k": 3})
        );
    }

    /// `start_continuing` is `start` for a continuation: it delivers to the conversation's open
    /// run (and does not even read the prior), and creates a continuing run when none is open.
    pub async fn start_continuing_delivers_to_an_open_run_and_otherwise_continues(store: DynStore) {
        let name = uniq("chain");
        let conversation = uniq("conv");
        let rt = Runtime::builder(store.clone())
            .agent(ChainAgent(name.clone()))
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let open = rt
            .start(&name, say("one"), Some(&conversation))
            .await
            .unwrap();
        // The conversation is busy: the message goes to the open run; the prior is not needed.
        let delivered = rt
            .start_continuing(&name, say("more"), Some(&conversation), RunId::new())
            .await
            .unwrap();
        assert_eq!(delivered, open);
        assert_eq!(rt.view(open).await.unwrap().unwrap().pending_inbox, 1);

        rt.cancel(open, "done with it").await.unwrap();
        let next = rt
            .start_continuing(&name, say("two"), Some(&conversation), open)
            .await
            .unwrap();
        assert_ne!(next, open);
        assert_eq!(
            chain_of(&rt.view(next).await.unwrap().unwrap()),
            Chain {
                text: "two".into(),
                before: vec!["one".into()]
            }
        );
    }

    // -- child sessions (ADR 0045, slice 4) -------------------------------

    /// A session whose latest round ended and that nobody wrote to for the idle TTL reads closed,
    /// in a listing and in a single read, and its report is still there to read.
    pub async fn a_session_idle_past_its_ttl_reads_closed(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let clock = ManualClock::new();
        let ttl = Duration::from_secs(3600);
        let rt = Runtime::builder(store.clone())
            .agent(child_parked(&parent_name))
            .agent(RoundAgent {
                name: agent.clone(),
                waits: false,
            })
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .clock(clock.clone())
            .session_idle_ttl(ttl)
            .build();
        assert_eq!(rt.session_idle_ttl(), ttl);
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        let session = child_run_id(parent, "call-1");
        let ctx = uniq("u:ctx");
        rt.start_child_continuing(
            parent,
            session,
            &agent,
            say("one"),
            &session_conversation_id(&ctx, session),
            None,
        )
        .await
        .unwrap();
        wait_done(&rt, session).await;
        worker.stop().await;

        let read = |rt: &Runtime| {
            let (rt, ctx, agent) = (rt.clone(), ctx.clone(), agent.clone());
            async move {
                let listed = rt.list_sessions(&ctx, &[&agent], 0, 10).await.unwrap();
                let view = rt.session_view(&ctx, session).await.unwrap().unwrap();
                (listed.sessions[0].clone(), view)
            }
        };
        let (listed, view) = read(&rt).await;
        assert_eq!(listed.state, SessionState::Idle);
        assert!(!listed.closed && !listed.idle_expired);
        assert!(!view.closed && !view.idle_expired);

        clock.advance(ttl - Duration::from_secs(60));
        let (listed, view) = read(&rt).await;
        assert_eq!(listed.state, SessionState::Idle, "just inside the TTL");
        assert!(!view.idle_expired);

        clock.advance(Duration::from_secs(60));
        let (listed, view) = read(&rt).await;
        assert_eq!(listed.state, SessionState::Closed, "at the TTL");
        assert!(listed.closed && listed.idle_expired);
        assert_eq!(view.state, SessionState::Closed);
        assert!(view.closed && view.idle_expired);
        assert!(listed.report.ended, "the round's report stays readable");
        assert_eq!(view.latest.status, RunStatus::Done);
    }

    /// A round that works never expires, however long it has worked: the TTL is for idle sessions.
    pub async fn a_working_round_never_expires(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let clock = ManualClock::new();
        let rt = Runtime::builder(store.clone())
            .agent(child_parked(&parent_name))
            .agent(RoundAgent {
                name: agent.clone(),
                waits: true,
            })
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .clock(clock.clone())
            .session_idle_ttl(Duration::from_secs(60))
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        let session = child_run_id(parent, "call-1");
        let ctx = uniq("u:ctx");
        rt.start_child_continuing(
            parent,
            session,
            &agent,
            say("one"),
            &session_conversation_id(&ctx, session),
            None,
        )
        .await
        .unwrap();
        wait_waiting(&rt, session).await;
        clock.advance(Duration::from_secs(30 * 24 * 3600));
        let listed = rt.list_sessions(&ctx, &[&agent], 0, 10).await.unwrap();
        assert_eq!(listed.sessions[0].state, SessionState::Working);
        assert!(!listed.sessions[0].closed && !listed.sessions[0].idle_expired);
        let view = rt.session_view(&ctx, session).await.unwrap().unwrap();
        assert!(!view.closed && !view.idle_expired);
        worker.stop().await;
    }

    // -- child sessions (ADR 0045, slice 1) -------------------------------

    /// Round 2 starts from round 1's conversation, round 3 from round 2's, and every round is a
    /// child of the parent with the session's conversation.
    pub async fn a_session_round_carries_the_previous_rounds_conversation(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let rt = Runtime::builder(store.clone())
            .agent(child_parked(&parent_name))
            .agent(RoundAgent {
                name: agent.clone(),
                waits: false,
            })
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);

        let session = child_run_id(parent, "call-1");
        let conversation = session_conversation_id(&uniq("u:ctx"), session);
        assert!(
            rt.start_child_continuing(parent, session, &agent, say("one"), &conversation, None)
                .await
                .unwrap()
        );
        wait_done(&rt, session).await;
        let second = child_run_id(parent, "call-2");
        assert!(
            rt.start_child_continuing(
                parent,
                second,
                &agent,
                say("two"),
                &conversation,
                Some(session)
            )
            .await
            .unwrap()
        );
        wait_done(&rt, second).await;
        let third = child_run_id(parent, "call-3");
        rt.start_child_continuing(
            parent,
            third,
            &agent,
            say("three"),
            &conversation,
            Some(second),
        )
        .await
        .unwrap();
        let view = wait_done(&rt, third).await;
        worker.stop().await;

        let round = round_of(&view);
        assert_eq!(round.text, "three");
        assert_eq!(round.before, vec!["one", "two"]);
        for id in [session, second, third] {
            let rec = store.load_run(id).await.unwrap().unwrap();
            assert_eq!(rec.parent_id, Some(parent));
            assert_eq!(rec.conversation_id.as_deref(), Some(conversation.as_str()));
            assert_eq!(rec.agent, agent);
        }
        assert_eq!(
            round_of(&rt.view(second).await.unwrap().unwrap()).before,
            vec!["one"]
        );

        // A prior of another agent is refused, and nothing is created.
        let stranger = rt.start(&parent_name, inbound(), None).await.unwrap();
        let refused = RunId::new();
        let err = rt
            .start_child_continuing(
                parent,
                refused,
                &agent,
                say("x"),
                &conversation,
                Some(stranger),
            )
            .await;
        assert!(
            matches!(err, Err(RuntimeError::WrongAgent { .. })),
            "{err:?}"
        );
        assert!(store.load_run(refused).await.unwrap().is_none());
    }

    /// A second round cannot start while one is open: the error is `Rejected` and tells the caller
    /// apart (`ConversationBusy`), nothing is created, and `deliver` to the open round is read by it
    /// as a steered message. Once it ends the next round starts.
    pub async fn a_round_is_refused_while_one_is_open_and_deliver_steers(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let rt = Runtime::builder(store.clone())
            .agent(child_parked(&parent_name))
            .agent(RoundAgent {
                name: agent.clone(),
                waits: true,
            })
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        let session = child_run_id(parent, "call-1");
        let conversation = session_conversation_id(&uniq("u:ctx"), session);
        rt.start_child_continuing(parent, session, &agent, say("one"), &conversation, None)
            .await
            .unwrap();
        wait_waiting(&rt, session).await;

        let second = child_run_id(parent, "call-2");
        let err = rt
            .start_child_continuing(
                parent,
                second,
                &agent,
                say("two"),
                &conversation,
                Some(session),
            )
            .await
            .expect_err("the session has an open round");
        assert!(
            matches!(err, RuntimeError::ConversationBusy { .. }),
            "{err:?}"
        );
        assert_eq!(err.class(), adam_runtime::ErrorClass::Rejected);
        assert!(store.load_run(second).await.unwrap().is_none());

        rt.deliver(session, say("steer")).await.unwrap();
        let view = wait_done(&rt, session).await;
        assert_eq!(round_of(&view).steered, vec!["steer"]);

        assert!(
            rt.start_child_continuing(
                parent,
                second,
                &agent,
                say("two"),
                &conversation,
                Some(session)
            )
            .await
            .expect("the round ended, so the next one starts")
        );
        worker.stop().await;
    }

    /// Asking again with the same ids (the tool ran again after a crash before its journal write)
    /// finds the round it started: one row, the first input, and a prior that is wrong or gone
    /// changes nothing. It holds while the round is open too.
    pub async fn a_repeated_session_start_returns_the_same_round(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let rt = Runtime::builder(store.clone())
            .agent(child_parked(&parent_name))
            .agent(RoundAgent {
                name: agent.clone(),
                waits: true,
            })
            .worker_id(uniq("w"))
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let session = child_run_id(parent, "call-1");
        let parent_conversation = uniq("u:ctx");
        let conversation = session_conversation_id(&parent_conversation, session);

        assert!(
            rt.start_child_continuing(parent, session, &agent, say("first"), &conversation, None)
                .await
                .unwrap()
        );
        assert!(
            !rt.start_child_continuing(parent, session, &agent, say("second"), &conversation, None)
                .await
                .expect("a repeat is not an error, open round or not"),
        );
        let view = rt.view(session).await.unwrap().unwrap();
        assert_eq!(round_of(&view).text, "first");
        let listed = rt
            .list_sessions(&parent_conversation, &[&agent], 0, 10)
            .await
            .unwrap();
        assert_eq!(listed.total, 1, "one session, one round");
        assert_eq!(listed.sessions[0].round, 1);
    }

    /// The parent hears of the end of a round as `adam.child.reported`, and of a one-shot child as
    /// `adam.run.finished` exactly as before: the kind follows the conversation, the id and the
    /// payload are the same.
    pub async fn the_notice_kind_depends_on_the_childs_conversation(store: DynStore) {
        let (agent, one_shot) = (uniq("round"), uniq("oneshot"));
        let (session_seen, shot_seen) = (
            Arc::new(Cell::new(Vec::<Inbound>::new())),
            Arc::new(Cell::new(Vec::<Inbound>::new())),
        );
        let (session_parent_name, shot_parent_name) = (uniq("sp"), uniq("op"));
        let rt = Runtime::builder(store.clone())
            .agent(collecting_parent(&session_parent_name, &session_seen))
            .agent(collecting_parent(&shot_parent_name, &shot_seen))
            .agent(RoundAgent {
                name: agent.clone(),
                waits: false,
            })
            .agent(child_done(&one_shot, json!({"n": 1})))
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let session_parent = rt
            .start(&session_parent_name, inbound(), None)
            .await
            .unwrap();
        let shot_parent = rt.start(&shot_parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, session_parent).await;
        wait_waiting(&rt, shot_parent).await;

        let round = child_run_id(session_parent, "call-1");
        let conversation = session_conversation_id(&uniq("u:ctx"), round);
        rt.start_child_continuing(
            session_parent,
            round,
            &agent,
            say("hi"),
            &conversation,
            None,
        )
        .await
        .unwrap();
        let shot = child_run_id(shot_parent, "call-1");
        rt.start_child(shot_parent, shot, &one_shot, inbound())
            .await
            .unwrap();
        wait_done(&rt, session_parent).await;
        wait_done(&rt, shot_parent).await;
        worker.stop().await;

        session_seen.with(|session_seen| {
            assert_eq!(session_seen.len(), 1);
            assert_eq!(session_seen[0].kind, CHILD_REPORTED_KIND);
            assert_eq!(session_seen[0].id, round.to_string());
            assert_eq!(
                session_seen[0].payload,
                json!({"status": "done", "output": {"text": "hi"}})
            );
            let (reported, status) = ChildStatus::from_report(&session_seen[0]).expect("a report");
            assert_eq!(reported, round);
            assert!(status.is_finished());
            assert!(
                ChildStatus::from_notice(&session_seen[0]).is_none(),
                "a report is not a finished notice"
            );

            shot_seen.with(|shot_seen| {
                assert_eq!(shot_seen.len(), 1);
                assert_eq!(shot_seen[0].kind, RUN_FINISHED_KIND);
                assert_eq!(shot_seen[0].id, shot.to_string());
                assert_eq!(
                    shot_seen[0].payload,
                    json!({"status": "done", "output": {"n": 1}})
                );
                assert!(ChildStatus::from_report(&shot_seen[0]).is_none());
            })
        })
    }

    /// The listing of a parent's sessions: the latest round of each, working first and then the
    /// most recently updated, paged; sessions of a parent whose id only starts like this one's
    /// (`ctx1` and `ctx10`), a name that is not a session id and a session's own children are not
    /// in it.
    pub async fn the_sessions_of_a_parent_are_listed_sorted_paged_and_scoped(store: DynStore) {
        let (parent_name, working, idle) = (uniq("parent"), uniq("working"), uniq("idle"));
        let rt = Runtime::builder(store.clone())
            .agent(child_parked(&parent_name))
            .agent(RoundAgent {
                name: working.clone(),
                waits: true,
            })
            .agent(RoundAgent {
                name: idle.clone(),
                waits: false,
            })
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        let owner = uniq("owner");
        let (ctx1, ctx10) = (format!("{owner}:ctx1"), format!("{owner}:ctx10"));
        let pause = || tokio::time::sleep(Duration::from_millis(15));

        // Two idle sessions (the first has two rounds), then one working, then a stranger's.
        let first = child_run_id(parent, "a1");
        let first_conv = session_conversation_id(&ctx1, first);
        rt.start_child_continuing(parent, first, &idle, say("a"), &first_conv, None)
            .await
            .unwrap();
        wait_done(&rt, first).await;
        pause().await;
        let first_2 = child_run_id(parent, "a2");
        rt.start_child_continuing(parent, first_2, &idle, say("a2"), &first_conv, Some(first))
            .await
            .unwrap();
        wait_done(&rt, first_2).await;
        pause().await;
        let second = child_run_id(parent, "b1");
        let second_conv = session_conversation_id(&ctx1, second);
        rt.start_child_continuing(parent, second, &idle, say("b"), &second_conv, None)
            .await
            .unwrap();
        wait_done(&rt, second).await;
        pause().await;
        let busy = child_run_id(parent, "c1");
        let busy_conv = session_conversation_id(&ctx1, busy);
        rt.start_child_continuing(parent, busy, &working, say("c"), &busy_conv, None)
            .await
            .unwrap();
        wait_waiting(&rt, busy).await;
        let other = child_run_id(parent, "d1");
        rt.start_child_continuing(
            parent,
            other,
            &idle,
            say("d"),
            &session_conversation_id(&ctx10, other),
            None,
        )
        .await
        .unwrap();
        // Not sessions of ctx1 itself: a name that is no session id, and a session's own child.
        rt.start(&idle, say("e"), Some(&format!("{ctx1}/s/not-a-session")))
            .await
            .unwrap();
        rt.start(
            &idle,
            say("f"),
            Some(&format!("{busy_conv}/s/{}", RunId::new())),
        )
        .await
        .unwrap();
        wait_done(&rt, other).await;
        worker.stop().await;

        let agents = [working.as_str(), idle.as_str()];
        let all = rt.list_sessions(&ctx1, &agents, 0, 10).await.unwrap();
        assert_eq!(all.total, 3);
        let ids: Vec<RunId> = all.sessions.iter().map(|s| s.id).collect();
        assert_eq!(ids, vec![busy, second, first], "working first, then newest");
        assert_eq!(all.sessions[0].state, SessionState::Working);
        assert_eq!(all.sessions[0].agent, working);
        assert_eq!(all.sessions[0].round, 1);
        assert_eq!(all.sessions[1].state, SessionState::Idle);
        assert_eq!(all.sessions[2].round, 2, "the latest of two rounds");
        assert_eq!(all.sessions[2].latest_run, first_2);
        assert_eq!(all.sessions[2].conversation_id, first_conv);

        let page = rt.list_sessions(&ctx1, &agents, 1, 1).await.unwrap();
        assert_eq!(page.total, 3);
        assert_eq!(
            page.sessions.iter().map(|s| s.id).collect::<Vec<_>>(),
            vec![second]
        );
        assert!(
            rt.list_sessions(&ctx1, &agents, 3, 10)
                .await
                .unwrap()
                .sessions
                .is_empty()
        );

        let stranger = rt.list_sessions(&ctx10, &agents, 0, 10).await.unwrap();
        assert_eq!(
            stranger.sessions.iter().map(|s| s.id).collect::<Vec<_>>(),
            vec![other],
            "ctx10 is not ctx1"
        );
        assert!(
            rt.list_sessions(&format!("{owner}:ctx"), &agents, 0, 10)
                .await
                .unwrap()
                .sessions
                .is_empty(),
            "a shorter context id does not list its longer neighbours' sessions"
        );
    }

    /// A round whose parent is the round itself (a person started it: no run of an agent did) reads
    /// as started outside a run, which a round of a parent run does not; the runtime never
    /// cancels it because another run ended.
    pub async fn a_round_that_is_its_own_parent_is_listed_reads_as_started_outside_and_is_never_cancelled_with_a_parent(
        store: DynStore,
    ) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let rt = rounds_runtime(&store, &parent_name, &[(&agent, true)]);
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        let ctx = uniq("u:ctx");

        let by_agent = child_run_id(parent, "a");
        let by_agent_conv = session_conversation_id(&ctx, by_agent);
        rt.start_child_continuing(parent, by_agent, &agent, say("a"), &by_agent_conv, None)
            .await
            .unwrap();
        let alone = RunId::new();
        let alone_conv = session_conversation_id(&ctx, alone);
        rt.start_child_continuing(alone, alone, &agent, say("b"), &alone_conv, None)
            .await
            .unwrap();
        wait_waiting(&rt, by_agent).await;
        wait_waiting(&rt, alone).await;

        let listed = rt
            .list_sessions(&ctx, &[agent.as_str()], 0, 10)
            .await
            .unwrap();
        let summary = |id: RunId| listed.sessions.iter().find(|s| s.id == id).unwrap();
        assert!(!summary(by_agent).started_outside_a_run());
        assert!(summary(alone).started_outside_a_run());
        assert_eq!(summary(alone).started_by, Some(alone));
        let view = rt.session_view(&ctx, alone).await.unwrap().unwrap();
        assert!(view.started_outside_a_run());
        assert!(
            !rt.session_view(&ctx, by_agent)
                .await
                .unwrap()
                .unwrap()
                .started_outside_a_run()
        );

        // The parent run ends; both rounds are woken. The parent's round is cancelled when it
        // steps, the person's round is not: it steps and finishes.
        rt.cancel(parent, "done").await.unwrap();
        rt.deliver(by_agent, say("again")).await.unwrap();
        rt.deliver(alone, say("again")).await.unwrap();
        wait_failed(&rt, by_agent).await;
        let again = wait_done(&rt, alone).await;
        assert_eq!(
            again.error, None,
            "the parent's end does not cancel a round that is its own parent"
        );
        worker.stop().await;
    }

    /// A round's terminal commit lands but telling the parent fails: the parent has no notice and
    /// learns of the round by reading it (`Ctx::child_status`) at its next step, as it does for a
    /// one-shot child.
    pub async fn a_lost_round_report_is_recovered_by_reading_the_round(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let (faulty, dynamic) = faulty(store);
        let session = Arc::new(Cell::new(None::<RunId>));
        let parent_agent = fn_agent(
            &parent_name,
            step_fn({
                let session = session.clone();
                move |ctx, state| {
                    let session = session.clone();
                    async move {
                        if ctx.take_inbox().is_empty() {
                            return Ok(Transition::Park {
                                state,
                                wake_at: None,
                            });
                        }
                        let round = session.with(|state| state.expect("the round was started"));
                        let status = ctx.child_status(round).await?;
                        Ok(Transition::Done {
                            state,
                            output: json!({"status": status}),
                        })
                    }
                    .boxed()
                }
            }),
        );
        let rt = builder(&dynamic, &uniq("w"), &parent_agent)
            .agent(RoundAgent {
                name: agent.clone(),
                waits: false,
            })
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, parent).await;

        faulty.fail_run(Method::CommitRun, parent, 1);
        let round = child_run_id(parent, "call-1");
        session.set(Some(round));
        let conversation = session_conversation_id(&uniq("u:ctx"), round);
        rt.start_child_continuing(parent, round, &agent, say("hi"), &conversation, None)
            .await
            .unwrap();
        wait_done(&rt, round).await;
        wait_injected(&faulty, Method::CommitRun, 1, "the report to fail").await;
        assert_eq!(
            rt.view(parent).await.unwrap().unwrap().pending_inbox,
            0,
            "the report was lost"
        );

        rt.deliver(parent, inbound()).await.unwrap();
        let done = wait_done(&rt, parent).await;
        worker.stop().await;
        assert_eq!(
            done.output.unwrap()["status"],
            json!({"status": "done", "output": {"text": "hi"}})
        );
    }

    // -- child sessions: what a caller may not make of the entry points --------

    /// A runtime with a parent that only waits and the agent `name` for rounds.
    fn rounds_runtime(store: &DynStore, parent_name: &str, rounds: &[(&str, bool)]) -> Runtime {
        let mut builder = Runtime::builder(store.clone())
            .agent(child_parked(parent_name))
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20));
        for (name, waits) in rounds {
            builder = builder.agent(RoundAgent {
                name: (*name).to_owned(),
                waits: *waits,
            });
        }
        builder.build()
    }

    /// A finished first round of `agent` under `conversation`, started by `parent`.
    async fn finished_first_round(
        rt: &Runtime,
        parent: RunId,
        agent: &str,
        conversation_of: impl Fn(RunId) -> String,
        key: &str,
    ) -> (RunId, String) {
        let session = child_run_id(parent, key);
        let conversation = conversation_of(session);
        rt.start_child_continuing(parent, session, agent, say("one"), &conversation, None)
            .await
            .unwrap();
        let worker = spawn_worker(rt);
        wait_done(rt, session).await;
        worker.stop().await;
        (session, conversation)
    }

    /// `prior` is checked: a finished round of another session, of another agent, a run that is
    /// not a round of the session at all, and a conversation id that is not a session's are each
    /// refused, and nothing is created. A still-open prior is the busy case.
    pub async fn a_prior_must_be_a_finished_round_of_this_session(store: DynStore) {
        let (parent_name, agent, other_agent) = (uniq("parent"), uniq("round"), uniq("other"));
        let rt = rounds_runtime(
            &store,
            &parent_name,
            &[(&agent, false), (&other_agent, true)],
        );
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let alice = uniq("alice:ctx");
        let (a_session, a_conv) = finished_first_round(
            &rt,
            parent,
            &agent,
            |s| session_conversation_id(&alice, s),
            "a",
        )
        .await;
        let other_parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let bob = uniq("bob:ctx");
        let b_session = child_run_id(other_parent, "b");
        let b_conv = session_conversation_id(&bob, b_session);

        let next = RunId::new();
        // Bob's session continues from Alice's finished round: another conversation.
        for (conversation, id, prior, what) in [
            (&b_conv, b_session, None, "round 1 of Bob's"),
            (
                &b_conv,
                next,
                Some(a_session),
                "Alice's round as Bob's prior",
            ),
        ] {
            let res = rt
                .start_child_continuing(other_parent, id, &agent, say("x"), conversation, prior)
                .await;
            if prior.is_none() {
                assert!(res.unwrap(), "{what}");
            } else {
                let err = res.expect_err(what);
                assert_eq!(err.class(), adam_runtime::ErrorClass::Invalid, "{err}");
                assert!(matches!(err, RuntimeError::InvalidSession { .. }), "{err}");
                assert!(store.load_run(id).await.unwrap().is_none(), "{what}");
            }
        }

        // Another agent's run is not this agent's state to read.
        let foreign = rt
            .start(&other_agent, say("f"), Some(&a_conv))
            .await
            .expect("another agent in Alice's conversation");
        let err = rt
            .start_child_continuing(parent, next, &agent, say("x"), &a_conv, Some(foreign))
            .await
            .expect_err("another agent's prior");
        assert_eq!(err.class(), adam_runtime::ErrorClass::Invalid);
        assert!(store.load_run(next).await.unwrap().is_none());

        // A conversation id that is not a session's.
        let err = rt
            .start_child_continuing(parent, next, &agent, say("x"), "alice:plain", None)
            .await
            .expect_err("not a session conversation id");
        assert!(matches!(err, RuntimeError::InvalidSession { .. }), "{err}");
        assert!(store.load_run(next).await.unwrap().is_none());

        // The id of round 1 is the session id, and only round 1's.
        let err = rt
            .start_child_continuing(parent, next, &agent, say("x"), &a_conv, None)
            .await
            .expect_err("round 1 is the session id");
        assert!(matches!(err, RuntimeError::InvalidSession { .. }), "{err}");
        let err = rt
            .start_child_continuing(
                parent,
                a_session,
                &agent,
                say("x"),
                &a_conv,
                Some(a_session),
            )
            .await
            .expect_err("a later round is not the session id");
        assert!(matches!(err, RuntimeError::InvalidSession { .. }), "{err}");

        // A top-level run in a session-shaped conversation is not a round: continuing it is refused.
        let spoof_session = RunId::new();
        let spoof_conv = session_conversation_id(&alice, spoof_session);
        let spoof = rt.start(&agent, say("s"), Some(&spoof_conv)).await.unwrap();
        rt.cancel(spoof, "over").await.unwrap();
        let err = rt
            .start_child_continuing(parent, next, &agent, say("x"), &spoof_conv, Some(spoof))
            .await
            .expect_err("a root run is not a round");
        assert!(matches!(err, RuntimeError::InvalidSession { .. }), "{err}");
        assert!(store.load_run(next).await.unwrap().is_none());

        // An open prior of this session is the busy case, not an invalid one.
        let c_session = child_run_id(parent, "c");
        let c_conv = session_conversation_id(&alice, c_session);
        rt.start_child_continuing(parent, c_session, &other_agent, say("c"), &c_conv, None)
            .await
            .unwrap();
        let err = rt
            .start_child_continuing(
                parent,
                next,
                &other_agent,
                say("x"),
                &c_conv,
                Some(c_session),
            )
            .await
            .expect_err("the round is open");
        assert!(err.is_busy(), "{err}");
        assert!(store.load_run(next).await.unwrap().is_none());
    }

    /// A repeat is a repeat only of the same round: a run with that id that has another agent,
    /// another conversation or (for round 1) another parent is refused, not answered `false`.
    pub async fn a_repeat_is_only_a_repeat_of_the_same_round(store: DynStore) {
        let (parent_name, agent, other_agent) = (uniq("parent"), uniq("round"), uniq("other"));
        let rt = rounds_runtime(
            &store,
            &parent_name,
            &[(&agent, false), (&other_agent, false)],
        );
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let ctx = uniq("u:ctx");
        let (session, conv) = finished_first_round(
            &rt,
            parent,
            &agent,
            |s| session_conversation_id(&ctx, s),
            "a",
        )
        .await;

        // The same round, again: `false`, for round 1 and for a later round.
        assert!(
            !rt.start_child_continuing(parent, session, &agent, say("y"), &conv, None)
                .await
                .unwrap()
        );
        let second = child_run_id(parent, "second");
        assert!(
            rt.start_child_continuing(parent, second, &agent, say("two"), &conv, Some(session))
                .await
                .unwrap()
        );
        assert!(
            !rt.start_child_continuing(parent, second, &agent, say("y"), &conv, Some(session))
                .await
                .unwrap()
        );

        // Another parent for round 1, another agent, or another conversation: refused.
        let stranger = rt.start(&parent_name, inbound(), None).await.unwrap();
        for (who, id, name, conversation, prior) in [
            (stranger, session, &agent, conv.clone(), None),
            (parent, session, &other_agent, conv.clone(), None),
            (parent, second, &other_agent, conv.clone(), Some(session)),
        ] {
            let err = rt
                .start_child_continuing(who, id, name, say("y"), &conversation, prior)
                .await
                .expect_err("an existing run that is not this round");
            assert_eq!(err.class(), adam_runtime::ErrorClass::Invalid, "{err}");
        }
        // The parent's own run id, used as a session id: it exists and is not a round.
        let own_conv = session_conversation_id(&ctx, parent);
        let err = rt
            .start_child_continuing(parent, parent, &agent, say("y"), &own_conv, None)
            .await
            .expect_err("the parent is not a round");
        assert_eq!(err.class(), adam_runtime::ErrorClass::Invalid, "{err}");
        let view = rt.view(parent).await.unwrap().unwrap();
        assert_eq!(view.agent, parent_name, "nothing was changed");
    }

    /// A session has one agent: a round of another agent is refused whether it continues a round
    /// or claims to be round 1, so one open round per session follows from the store's index.
    pub async fn a_session_keeps_one_agent(store: DynStore) {
        let (parent_name, agent, other_agent) = (uniq("parent"), uniq("round"), uniq("other"));
        let rt = rounds_runtime(
            &store,
            &parent_name,
            &[(&agent, true), (&other_agent, true)],
        );
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let ctx = uniq("u:ctx");
        let session = child_run_id(parent, "a");
        let conv = session_conversation_id(&ctx, session);
        rt.start_child_continuing(parent, session, &agent, say("one"), &conv, None)
            .await
            .unwrap();
        let worker = spawn_worker(&rt);
        wait_waiting(&rt, session).await;

        // Round 1 is open: the other agent cannot take its place by naming the session id, nor
        // continue it.
        let err = rt
            .start_child_continuing(parent, session, &other_agent, say("x"), &conv, None)
            .await
            .expect_err("another agent as round 1");
        assert_eq!(err.class(), adam_runtime::ErrorClass::Invalid, "{err}");
        let next = RunId::new();
        let err = rt
            .start_child_continuing(parent, next, &other_agent, say("x"), &conv, Some(session))
            .await
            .expect_err("another agent's round 2");
        assert!(store.load_run(next).await.unwrap().is_none(), "{err}");
        // Nothing of the other agent's is in the conversation.
        let none = store
            .open_run_for_conversation(&other_agent, &conv)
            .await
            .unwrap();
        assert!(none.is_none());
        worker.stop().await;
    }

    /// A session conversation id longer than the bound is refused and names its length.
    pub async fn a_session_conversation_id_has_a_length_limit(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let rt = rounds_runtime(&store, &parent_name, &[(&agent, false)]);
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let session = child_run_id(parent, "a");
        let long = "x".repeat(adam_runtime::MAX_SESSION_CONVERSATION_BYTES);
        let conv = session_conversation_id(&long, session);
        let err = rt
            .start_child_continuing(parent, session, &agent, say("x"), &conv, None)
            .await
            .expect_err("too long");
        assert_eq!(err.class(), adam_runtime::ErrorClass::Invalid);
        assert!(err.to_string().contains(&conv.len().to_string()), "{err}");
        assert!(store.load_run(session).await.unwrap().is_none());
        // Just under the bound it works.
        let fits = session_conversation_id(
            &"x".repeat(adam_runtime::MAX_SESSION_CONVERSATION_BYTES - 39),
            session,
        );
        assert_eq!(fits.len(), adam_runtime::MAX_SESSION_CONVERSATION_BYTES);
        assert!(
            rt.start_child_continuing(parent, session, &agent, say("x"), &fits, None)
                .await
                .unwrap()
        );
    }

    /// The parents' ids hold `/s/`, `%` and `/`, or only start alike: each lists its own sessions
    /// and no other's, and a top-level run in a session-shaped conversation is not a session.
    pub async fn session_listings_do_not_mix_awkward_parent_ids(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let rt = rounds_runtime(&store, &parent_name, &[(&agent, false)]);
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let owner = uniq("owner");
        let parents: Vec<String> = ["ctx1", "ctx10", "a/s/b", "a%2Fs", "a%", "a/", "a"]
            .iter()
            .map(|c| format!("{owner}:{c}"))
            .collect();
        let mut sessions = Vec::new();
        for (i, conversation) in parents.iter().enumerate() {
            let session = child_run_id(parent, &format!("s{i}"));
            rt.start_child_continuing(
                parent,
                session,
                &agent,
                say("x"),
                &session_conversation_id(conversation, session),
                None,
            )
            .await
            .unwrap();
            sessions.push(session);
        }
        // A client's own context that spells a session's conversation id, started at the top.
        let loose = RunId::new();
        rt.start(
            &agent,
            say("loose"),
            Some(&session_conversation_id(&parents[0], loose)),
        )
        .await
        .unwrap();

        for (conversation, session) in parents.iter().zip(&sessions) {
            let listed = rt
                .list_sessions(conversation, &[&agent], 0, 10)
                .await
                .unwrap();
            let ids: Vec<RunId> = listed.sessions.iter().map(|s| s.id).collect();
            assert_eq!(ids, vec![*session], "{conversation:?}");
        }
    }

    /// The agents named twice count once, the page is capped, and the listing reads past one scan
    /// page of the store (more than 200 rounds of one agent).
    pub async fn a_session_listing_dedupes_agents_caps_the_page_and_reads_every_page(
        store: DynStore,
    ) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let rt = rounds_runtime(&store, &parent_name, &[(&agent, false)]);
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let ctx = uniq("u:ctx");
        let mut made = HashSet::new();
        for i in 0..201 {
            let session = child_run_id(parent, &format!("s{i}"));
            rt.start_child_continuing(
                parent,
                session,
                &agent,
                say("x"),
                &session_conversation_id(&ctx, session),
                None,
            )
            .await
            .unwrap();
            made.insert(session);
        }
        let all = rt
            .list_sessions(&ctx, &[&agent, &agent], 0, 1000)
            .await
            .unwrap();
        assert_eq!(all.total, 201, "every round was read, none twice");
        assert_eq!(all.sessions.len(), adam_runtime::MAX_SESSION_PAGE);
        assert!(all.sessions.iter().all(|s| s.round == 1));
        let tail = rt.list_sessions(&ctx, &[&agent], 200, 1000).await.unwrap();
        assert_eq!(tail.sessions.len(), 1);
        let mut seen: HashSet<RunId> = all.sessions.iter().map(|s| s.id).collect();
        for offset in [100, 200] {
            let page = rt
                .list_sessions(&ctx, &[&agent], offset, 100)
                .await
                .unwrap();
            seen.extend(page.sessions.iter().map(|s| s.id));
        }
        assert_eq!(seen, made, "the pages together are every session once");
    }

    /// A listing says how the latest round ended, and a working session comes before a newer idle
    /// one.
    pub async fn a_session_listing_says_how_the_round_ended(store: DynStore) {
        let parent_name = uniq("parent");
        let (done, failed, cancelled, working) = (
            uniq("done"),
            uniq("failed"),
            uniq("cancelled"),
            uniq("working"),
        );
        let rt = Runtime::builder(store.clone())
            .agent(child_parked(&parent_name))
            .agent(RoundAgent {
                name: done.clone(),
                waits: false,
            })
            .agent(child_failing(&failed, "boom"))
            .agent(child_parked(&cancelled))
            .agent(child_parked(&working))
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let ctx = uniq("u:ctx");
        let worker = spawn_worker(&rt);
        let mut ids = HashMap::new();
        // The working one is created first, so every idle one is newer than it.
        for name in [&working, &cancelled, &done, &failed] {
            let session = child_run_id(parent, name);
            rt.start_child_continuing(
                parent,
                session,
                name,
                say("x"),
                &session_conversation_id(&ctx, session),
                None,
            )
            .await
            .unwrap();
            ids.insert(name.clone(), session);
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        wait_waiting(&rt, ids[&working]).await;
        wait_waiting(&rt, ids[&cancelled]).await;
        rt.cancel(ids[&cancelled], "enough").await.unwrap();
        wait_done(&rt, ids[&done]).await;
        wait_failed(&rt, ids[&failed]).await;
        worker.stop().await;

        let names = [
            working.as_str(),
            cancelled.as_str(),
            done.as_str(),
            failed.as_str(),
        ];
        let listed = rt.list_sessions(&ctx, &names, 0, 10).await.unwrap();
        let outcome = |name: &String| {
            listed
                .sessions
                .iter()
                .find(|s| s.id == ids[name])
                .map(|s| (s.state, s.outcome))
                .expect("listed")
        };
        assert_eq!(outcome(&working), (SessionState::Working, None));
        assert_eq!(
            outcome(&done),
            (SessionState::Idle, Some(RoundOutcome::Done))
        );
        assert_eq!(
            outcome(&failed),
            (SessionState::Idle, Some(RoundOutcome::Failed))
        );
        assert_eq!(
            outcome(&cancelled),
            (SessionState::Idle, Some(RoundOutcome::Cancelled))
        );
        assert_eq!(
            listed.sessions[0].id, ids[&working],
            "a working session comes before newer idle ones"
        );
    }

    /// A delete whose round ended before the commit still writes the tombstone, with no cancel: the
    /// session is gone from the listing and from `session_view`, the run stays in the store, and its
    /// header (here a synthesized one: `RoundAgent` keeps none) says `deleted`. The path is the one
    /// `delete_session_round` takes when the tool read a working round that ended meanwhile.
    pub async fn deleting_a_round_that_already_ended_writes_the_tombstone(store: DynStore) {
        let (parent_name, agent) = (uniq("parent"), uniq("round"));
        let rt = Runtime::builder(store.clone())
            .agent(child_parked(&parent_name))
            .agent(RoundAgent {
                name: agent.clone(),
                waits: false,
            })
            .worker_id(uniq("w"))
            .poll_interval(Duration::from_millis(20))
            .build();
        let parent = rt.start(&parent_name, inbound(), None).await.unwrap();
        let ctx = uniq("u:ctx");
        let worker = spawn_worker(&rt);
        let session = child_run_id(parent, "call-1");
        rt.start_child_continuing(
            parent,
            session,
            &agent,
            say("one"),
            &session_conversation_id(&ctx, session),
            None,
        )
        .await
        .unwrap();
        wait_done(&rt, session).await;
        worker.stop().await;

        let view = rt
            .session_view(&ctx, session)
            .await
            .unwrap()
            .expect("a session");
        assert_eq!(view.state, SessionState::Idle, "the round ended first");
        rt.delete_session_round(&view, "the session was deleted")
            .await
            .unwrap();

        assert!(
            rt.session_view(&ctx, session).await.unwrap().is_none(),
            "a deleted session is not a session"
        );
        assert!(
            rt.list_sessions(&ctx, &[&agent], 0, 10)
                .await
                .unwrap()
                .sessions
                .is_empty(),
            "a deleted session is never listed"
        );
        let rec = rt.view(session).await.unwrap().expect("the run stays");
        assert_eq!(rec.status, RunStatus::Done, "the round was not cancelled");
        let header = &rec.state["session"];
        assert_eq!(header["deleted"], true, "{header}");
        assert_eq!(header["closed"], true, "{header}");
    }

    /// A report that lands while a run finishes is not news, as a finished notice is not: no
    /// agent reads it before slice 2.
    pub async fn a_report_that_lands_while_a_run_finishes_does_not_reopen_it(store: DynStore) {
        let name = uniq("reopen-report");
        let report = Inbound::new(
            CHILD_REPORTED_KIND,
            json!({"status": "done", "output": "42"}),
        )
        .with_id(RunId::new().to_string());
        let (rt, run, phase0_runs, arrived) = finishing_agent(&store, &name, true, &[report]).await;
        let view = rt.view(run).await.unwrap().unwrap();
        assert_eq!(view.status, RunStatus::Done);
        assert_eq!(view.output, Some(json!("first")), "the first answer stands");
        assert_eq!(count(&phase0_runs), 1);
        assert_eq!(arrived.load(SeqCst), 0, "a report is not an arrival yet");
    }

    /// A few MiB of transcript, carried through two commits: the state a commit lands is exactly
    /// the one the agent returned, and the turns before it are untouched. A store that truncates,
    /// or a decode that loses a member, fails here; the copy count is the benchmark's business.
    pub async fn a_large_state_lands_unchanged(store: DynStore) {
        const MESSAGES: usize = 48;
        const TEXT: usize = 64 * 1024;
        let name = uniq("large-state");
        let text = "x".repeat(TEXT);
        let transcript: Vec<Value> = (0..MESSAGES)
            .map(|i| {
                json!({
                    "role": if i % 2 == 0 { "user" } else { "assistant" },
                    "text": text,
                })
            })
            .collect();
        let start = json!({"messages": transcript});
        let bytes = serde_json::to_vec(&start)
            .expect("the state serialises")
            .len();
        assert!(
            bytes > 3 * 1024 * 1024,
            "the state is a few MiB, not {bytes} bytes"
        );

        let turns = Arc::new(AtomicUsize::new(0));
        let agent = fn_agent(
            &name,
            step_fn({
                let turns = turns.clone();
                move |_ctx, mut state| {
                    let turns = turns.clone();
                    async move {
                        let messages = state["messages"].as_array_mut().expect("a transcript");
                        let at = messages.len();
                        messages.push(json!({"role": "assistant", "text": format!("turn {at}")}));
                        if turns.fetch_add(1, SeqCst) == 0 {
                            Ok(Transition::Continue(state))
                        } else {
                            Ok(Transition::Done {
                                state,
                                output: json!("finished"),
                            })
                        }
                    }
                    .boxed()
                }
            }),
        );
        let rt = runtime(&store, &agent);
        let worker = spawn_worker(&rt);
        let run = rt
            .start(&name, Inbound::new("start", start.clone()), None)
            .await
            .expect("start");
        let view = wait_done(&rt, run).await;
        worker.stop().await;

        let appended: Vec<Value> = (MESSAGES..MESSAGES + 2)
            .map(|i| json!({"role": "assistant", "text": format!("turn {i}")}))
            .collect();
        let messages = view.state["messages"].as_array().expect("the transcript");
        assert_eq!(messages.len(), MESSAGES + 2, "both turns were appended");
        assert_eq!(
            &messages[..MESSAGES],
            start["messages"]
                .as_array()
                .expect("a transcript")
                .as_slice(),
            "the transcript it started with is the one that landed"
        );
        assert_eq!(&messages[MESSAGES..], appended.as_slice());
        assert_eq!(view.output, Some(json!("finished")));
    }

    /// A permanent failure commits the state the run already had. The step took the agent state
    /// by move, so this is the path that reads it back from the record instead of a drained
    /// envelope: a regression here writes `"agent": null` over the run's state.
    pub async fn a_permanent_failure_keeps_the_agents_state(store: DynStore) {
        let name = uniq("perm-state");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, _state| {
                async move { Err(AgentError::permanent("no such customer")) }.boxed()
            }),
        );
        let rt = runtime(&store, &agent);
        let run = rt
            .start(&name, Inbound::new("start", json!({"k": 1})), None)
            .await
            .expect("start");
        let worker = spawn_worker(&rt);
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        assert_eq!(
            failed.state,
            json!({"k": 1}),
            "the failure kept the agent's state"
        );
    }

    /// The same holds when the retries run out: the last failure commits the state the run had,
    /// not `null` from the envelope the step drained.
    pub async fn exhausted_retries_keep_the_agents_state(store: DynStore) {
        let name = uniq("retry-state");
        let agent = fn_agent(
            &name,
            step_fn(|_ctx, _state| {
                async move { Err(AgentError::transient("still limited")) }.boxed()
            }),
        );
        let clock = ManualClock::new();
        let rt = builder(&store, &uniq("w"), &agent)
            .clock(clock.clone())
            .retry(
                RetryPolicy::new(2)
                    .with_backoff(Duration::from_millis(10), Duration::from_millis(50)),
            )
            .build();
        let run = rt
            .start(&name, Inbound::new("start", json!({"k": 2})), None)
            .await
            .expect("start");
        let worker = spawn_worker(&rt);
        // The first failure schedules a retry; the run may also exhaust both attempts before a
        // reader sees attempt 1, so accept either, then move the clock for a scheduled retry.
        wait_for(&rt, run, "the first failure", |v| {
            v.attempt >= 1 || v.status == RunStatus::Failed
        })
        .await;
        clock.advance(Duration::from_secs(1));
        let failed = wait_failed(&rt, run).await;
        worker.stop().await;
        assert_eq!(
            failed.state,
            json!({"k": 2}),
            "the exhausted retry kept the agent's state"
        );
        let state = store.load_run(run).await.unwrap().expect("the run").state;
        assert_eq!(
            super::common::v4::V4Envelope::decode(&state)
                .expect("a v4 envelope")
                .v,
            1
        );
    }
}

// ---------------------------------------------------------------------------
// Instantiate every case per store
// ---------------------------------------------------------------------------

macro_rules! runtime_suite {
    ($module:ident, $make:path) => {
        mod $module {
            runtime_suite!(@cases $make;
                crash_safety,
                no_double_advance,
                park_and_deliver,
                deliver_during_step_is_merged,
                message_during_parking_step_wakes_the_run,
                a_done_that_asked_to_reopen_goes_on_when_a_message_arrived,
                a_done_that_asked_to_reopen_finishes_when_nothing_arrived,
                a_done_that_did_not_ask_finishes_past_a_message,
                a_childs_notice_that_lands_while_a_run_finishes_does_not_reopen_it,
                a_message_beside_a_childs_notice_still_reopens_the_run,
                a_copy_of_a_message_the_run_read_does_not_reopen_it,
                a_message_beside_a_copy_still_reopens_the_run,
                timers,
                timers_with_manual_clock,
                a_wait_reads_as_waiting_and_ends_at_its_limit,
                a_childs_wait_outlives_the_looks_at_its_parent,
                retries_back_off_then_fail,
                retry_recovers_and_resets_attempt,
                a_step_retries_under_its_own_policy,
                a_policy_retries_only_its_classes,
                the_recorded_policy_outlives_a_change_in_code,
                steps_that_fail_by_turns_stop_at_the_ceiling,
                the_runtime_policy_is_recorded_too,
                retries_left_counts_down_to_the_failure_that_ends_the_run,
                the_last_attempt_is_known_before_it_fails,
                a_success_clears_the_record,
                permanent_fails_immediately,
                agent_fail_transition,
                non_determinism_fails_the_run,
                journal_replays_recorded_err,
                a_race_is_won_by_the_first_success_and_the_losers_are_stopped,
                a_race_with_no_winner_records_every_error_in_order,
                a_recorded_race_returns_its_winner_and_runs_nobody,
                a_race_with_no_contender_fails_the_run,
                a_race_recorded_for_other_contenders_fails_the_run,
                a_panicking_contender_still_stops_the_others,
                journal_seq_spans_transitions,
                ctx_accessors,
                cancel_parked,
                cancel_runnable,
                cancel_done_is_untouched,
                cancel_running_drops_the_workers_commit,
                lease_renewal_keeps_the_lease,
                stale_commit_is_rejected_without_renewal,
                drain_grace_releases_the_lease_of_a_slow_step,
                graceful_shutdown,
                conversation_delivers_to_the_open_run,
                start_with_id_is_idempotent,
                a_step_starts_root_runs_only_in_schedule_conversations,
                api_errors,
                a_header_is_one_store_call,
                a_starter_only_runtime_starts_and_a_full_runtime_steps,
                a_claimed_run_says_so_before_its_first_commit,
                a_lease_that_ran_out_is_not_a_claim,
                events_and_durable_artifacts,
                observers_get_one_event_per_park_end_failed_try_and_artifact,
                broadcast_sink_streams_a_run,
                panic_is_a_transient_failure,
                deliver_wakes_local_workers_immediately,
                unknown_envelope_version_is_rejected,
                transient_with_minimum_delay_waits_at_least_that_long,
                retry_hint_never_shortens_the_backoff,
                huge_retry_hint_is_capped_and_does_not_panic,
                hinted_retries_still_exhaust_the_attempt_budget,
                store_outage_during_claim_is_survived,
                commit_failure_leaves_run_to_lease_expiry,
                commit_ack_lost_is_survived,
                journal_write_failure_reruns_the_step_after_the_lease_expires,
                renew_failure_lets_another_worker_take_over,
                a_step_that_outlives_its_lease_is_not_claimed_again_by_its_worker,
                release_failure_is_harmless,
                api_calls_surface_store_outage_as_retryable_errors,
                cancel_signals_the_step_that_is_running,
                cancel_issued_elsewhere_signals_the_step,
                cancel_only_signals_its_own_run,
                notifier_wakes_a_worker_of_another_runtime,
                notifier_carries_a_cancel_to_another_runtime,
                pinned_workers_step_a_run_only_on_its_owner,
                any_workers_let_a_run_move_between_workers,
                start_child_records_the_parent_and_is_idempotent,
                start_child_in_records_the_conversation_and_is_idempotent,
                a_finished_child_wakes_its_parent_once,
                a_notice_that_beats_the_park_is_not_lost,
                a_failed_or_cancelled_child_tells_its_parent_why,
                a_lost_notice_is_recovered_by_the_timer,
                a_lost_terminal_ack_sends_no_notice_and_the_timer_recovers,
                a_parent_woken_early_parks_again,
                cancelling_a_waiting_parent_cancels_its_child,
                a_running_child_and_its_child_are_told_within_one_poll,
                a_child_created_after_the_cancel_never_steps,
                a_child_follows_a_parent_that_failed_but_not_one_that_is_done,
                a_cancelled_parent_fails_the_open_round_and_the_session_continues,
                a_child_past_its_deadline_fails_and_wakes_at_it,
                an_envelope_without_a_deadline_decodes,
                a_child_parked_on_a_question_is_cancelled_when_its_parent_is,
                a_grandchild_under_a_parked_child_follows,
                a_healthy_parked_child_is_woken_without_stepping_the_agent,
                a_parked_child_tells_its_parent_once_and_a_look_tells_it_nothing,
                a_done_parent_that_was_purged_leaves_its_open_child_running,
                a_child_waiting_for_a_person_keeps_its_time_for_when_it_works,
                a_wake_before_the_deadline_parks_again_without_stepping,
                a_runnable_wake_past_the_deadline_is_clamped_to_it,
                a_deadline_is_set_once_and_not_moved_by_later_commits,
                a_round_with_a_limit_fails_past_it,
                the_watch_reads_the_parent_about_once_a_second,
                the_cancel_watch_polls_at_its_own_interval,
                a_parent_that_loses_its_lease_does_not_start_or_resume_twice,
                child_status_reads_only_the_callers_children,
                resume_child_wakes_the_callers_child_with_its_id,
                a_purged_child_reads_as_gone,
                the_notice_is_an_ordinary_inbound_with_the_childs_id,
                a_run_continues_a_finished_run_from_a_start_only_front,
                continuing_checks_the_prior_run_and_creates_nothing_when_it_refuses,
                a_prior_state_that_does_not_decode_starts_the_run_fresh,
                an_agent_without_an_override_starts_fresh_when_asked_to_continue,
                start_continuing_delivers_to_an_open_run_and_otherwise_continues,
                a_session_round_carries_the_previous_rounds_conversation,
                a_round_is_refused_while_one_is_open_and_deliver_steers,
                a_repeated_session_start_returns_the_same_round,
                the_notice_kind_depends_on_the_childs_conversation,
                the_sessions_of_a_parent_are_listed_sorted_paged_and_scoped,
                a_lost_round_report_is_recovered_by_reading_the_round,
                a_prior_must_be_a_finished_round_of_this_session,
                a_repeat_is_only_a_repeat_of_the_same_round,
                a_session_keeps_one_agent,
                a_session_conversation_id_has_a_length_limit,
                session_listings_do_not_mix_awkward_parent_ids,
                a_session_listing_dedupes_agents_caps_the_page_and_reads_every_page,
                a_session_listing_says_how_the_round_ended,
                deleting_a_round_that_already_ended_writes_the_tombstone,
                a_session_idle_past_its_ttl_reads_closed,
                a_working_round_never_expires,
                a_report_that_lands_while_a_run_finishes_does_not_reopen_it,
                a_large_state_lands_unchanged,
                a_permanent_failure_keeps_the_agents_state,
                exhausted_retries_keep_the_agents_state,
                a_round_that_is_its_own_parent_is_listed_reads_as_started_outside_and_is_never_cancelled_with_a_parent,
                a_cancel_runs_the_agents_hook_once_with_its_last_state,
                a_finished_run_runs_no_hook,
                a_process_with_only_a_starter_runs_no_hook,
                a_parent_cascade_and_a_deadline_run_the_hook,
            );
        }
    };
    (@cases $make:path; $($case:ident),+ $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            async fn $case() {
                let Some(store) = $make().await else {
                    eprintln!("skipped: store not configured");
                    return;
                };
                super::cases::$case(store).await;
            }
        )+
    };
}

runtime_suite!(memory, super::memory_store);
runtime_suite!(postgres, super::postgres_store);
runtime_suite!(mongodb, super::mongodb_store);

// ---------------------------------------------------------------------------
// The shadow: the head and the body written beside the state
// ---------------------------------------------------------------------------

/// A state shaped like a conversation: the messages split from the counters, as
/// `adam_llm_agent::Conversation` splits them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Transcript {
    messages: Vec<String>,
    turns: u32,
}

/// An agent that splits [`Transcript`]; `wrong` drops the last row from the split, which the
/// runtime's reconstruction check must refuse.
#[derive(Clone)]
struct TranscriptAgent {
    name: String,
    steps: u32,
    /// Park once the state has this many turns (`None`: never).
    park_at: Option<u32>,
    /// Drop the last row: a split that does not reconstruct the state it was taken from.
    wrong: bool,
    /// Do not split at all: a v5 run whose agent stopped declaring a split.
    stop_splitting: bool,
    /// Fail the step at this turn, after emitting an artifact (`None`: never).
    fail_at: Option<u32>,
    /// A file artifact the failing step emits, for the carried head's upload gate.
    fail_file: Option<Artifact>,
    /// File artifacts to emit, by the state's turn count at the step that emits them.
    emit_files: Vec<(u32, Artifact)>,
    /// Replace the transcript on the second step: a compaction, not an append.
    compact: bool,
    /// Pad every step's message with this many bytes, so a full state is too large to pass a
    /// head-sized bound.
    padding: usize,
}

impl TranscriptAgent {
    fn new(name: &str, steps: u32) -> Self {
        Self {
            name: name.to_owned(),
            steps,
            park_at: None,
            wrong: false,
            stop_splitting: false,
            fail_at: None,
            fail_file: None,
            emit_files: Vec::new(),
            compact: false,
            padding: 0,
        }
    }

    fn with_file(mut self, file: Artifact) -> Self {
        self.emit_files.push((0, file));
        self
    }

    fn with_padding(mut self, bytes: usize) -> Self {
        self.padding = bytes;
        self
    }
}

#[async_trait]
impl Agent for TranscriptAgent {
    type State = Transcript;

    fn name(&self) -> &str {
        &self.name
    }

    fn init(&self, input: Inbound) -> Result<Transcript, AgentError> {
        Ok(Transcript {
            messages: vec![input.payload["text"].as_str().unwrap_or("start").to_owned()],
            turns: 0,
        })
    }

    fn split(&self, state: &Transcript) -> Option<(Transcript, Vec<Value>)> {
        if self.stop_splitting {
            return None;
        }
        let mut head = state.clone();
        let mut rows: Vec<Value> = std::mem::take(&mut head.messages)
            .into_iter()
            .map(|message| json!(message))
            .collect();
        if self.wrong {
            rows.pop();
        }
        Some((head, rows))
    }

    fn join(&self, head: Transcript, rows: Vec<Value>) -> Result<Transcript, AgentError> {
        let messages = rows
            .into_iter()
            .map(|row| {
                serde_json::from_value::<String>(row).map_err(|e| {
                    AgentError::permanent("a transcript row is not a message").with_source(e)
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Transcript { messages, ..head })
    }

    async fn step(
        &self,
        ctx: &mut Ctx,
        mut state: Transcript,
    ) -> Result<Transition<Transcript>, AgentError> {
        for (at, file) in &self.emit_files {
            if state.turns == *at {
                ctx.emit(RunEvent::from(file.clone())).await;
            }
        }
        if self.compact && state.turns == 1 {
            state.messages.clear();
            state.messages.push("compacted".into());
        }
        state.turns += 1;
        state
            .messages
            .push(format!("turn {}{}", state.turns, "x".repeat(self.padding)));
        if self.fail_at == Some(state.turns) {
            // A permanent error after an artifact: the transition commits the state it had (a
            // carried head for a v5 run), and the artifact must survive with it.
            ctx.emit(RunEvent::from(Artifact::new(
                "failure-note",
                None,
                json!({"at": state.turns}),
            )))
            .await;
            if let Some(file) = &self.fail_file {
                ctx.emit(RunEvent::from(file.clone())).await;
            }
            return Err(AgentError::permanent("boom"));
        }
        if self.park_at == Some(state.turns) {
            return Ok(Transition::Park {
                state,
                wake_at: None,
            });
        }
        if state.turns >= self.steps {
            Ok(Transition::Done {
                state,
                output: json!("done"),
            })
        } else {
            Ok(Transition::Continue(state))
        }
    }
}

fn transcript_runtime(store: &DynStore, agent: &TranscriptAgent) -> Runtime {
    Runtime::builder(store.clone())
        .agent(agent.clone())
        .worker_id(uniq("w"))
        .poll_interval(Duration::from_millis(20))
        .lease_ttl(Duration::from_secs(10))
        .build()
}

/// A correct split writes the head, the body rows and the tombstone, and the store serves the head
/// at the version it was written at.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_step_that_splits_writes_the_head_and_the_body_and_the_tombstone() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let agent = TranscriptAgent::new(&uniq("split"), 2);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let commits = recording.commits();
    assert_eq!(commits.len(), 2, "one commit per transition");
    let first = &commits[0];
    let head = first.head.as_ref().expect("the step commit writes a head");
    let body = first.body.as_ref().expect("and the rows the head names");
    assert_eq!(head["v"], 5);
    // The runtime leaves the generation null; the store resolves and patches it.
    assert_eq!(head["body"]["generation"], Value::Null);
    let generation = body
        .generation
        .expect("the first split starts a generation");
    assert_eq!(head["body"]["len"], 2);
    assert!(
        head["agent"]["messages"].as_array().unwrap().is_empty(),
        "the head keeps no message"
    );
    assert_eq!(
        body.rows.iter().map(|row| row.idx).collect::<Vec<_>>(),
        vec![0, 1]
    );
    assert_eq!(body.rows[0].message, json!("start"));
    // `state` is the tombstone: the head is the run (ADR 0055, the contract release).
    assert_eq!(first.state, Value::Null, "the state is the tombstone");

    // The done commit appends to the same generation: the head grows, the rows are not rewritten.
    let last = commits.last().expect("the done commit");
    let last_head = last.head.as_ref().expect("the done commit writes a head");
    let last_body = last.body.as_ref().expect("and a body");
    assert_eq!(
        last_body.generation, None,
        "an append does not start a generation"
    );
    assert_eq!(last_body.rows.len(), 3, "the final transcript is complete");
    assert_eq!(last_head["body"]["len"], 3);
    assert_eq!(last.state, Value::Null);
    let served = inner.load_head(run).await.expect("load").expect("the run");
    assert_eq!(
        served.state["body"]["generation"],
        json!(generation.to_string())
    );
    assert_eq!(served.state["body"]["len"], 3);
    assert_eq!(served.state["agent"], last_head["agent"]);
    // `load_run` answers the same document: the head is the run.
    let loaded = inner.load_run(run).await.expect("load").expect("the run");
    assert_eq!(loaded.state, served.state);
    assert_eq!(
        inner.body_list(run, generation).await.expect("body"),
        last_body.rows,
        "one generation holds the whole transcript, not one set per commit"
    );
}

/// A split whose `join` does not restore the state is refused: the commit writes the state only,
/// the run stays v4, and no head is served.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_split_that_does_not_reconstruct_the_state_writes_the_state_only() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let mut agent = TranscriptAgent::new(&uniq("wrong-split"), 1);
    agent.wrong = true;
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let commits = recording.commits();
    assert!(!commits.is_empty());
    assert!(
        commits
            .iter()
            .all(|update| update.head.is_none() && update.body.is_none()),
        "a split that does not join is never written"
    );
    // The run finished on its full state, in the v4 format, and has no head to serve.
    let record = inner.load_run(run).await.expect("load").expect("the run");
    assert_eq!(record.status, RunStatus::Done);
    assert_eq!(record.state["v"], 1);
    assert_eq!(
        record.state["agent"]["messages"].as_array().unwrap().len(),
        2
    );
    let served = inner.load_head(run).await.expect("load").expect("the run");
    assert_eq!(served.state["v"], 1, "there is no head to serve");
    for state in recording.states() {
        assert_eq!(state["v"], 1, "every state written stays v4");
    }
}

/// The contract release writes the tombstone, and a v5 head is not a v4 envelope: the fixture that
/// decoded every state in the expand release now rejects what the runtime writes. A pre-contract
/// run keeps its v4 state and still reads as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_contract_run_writes_the_tombstone_and_a_pre_contract_state_still_reads() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let mut agent = TranscriptAgent::new(&uniq("fixture"), 2);
    agent.park_at = Some(1);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    worker.stop().await;
    let parked_head = inner
        .load_head(run)
        .await
        .expect("load")
        .expect("the run")
        .state;
    let parked_generation = uuid::Uuid::parse_str(
        parked_head["body"]["generation"]
            .as_str()
            .expect("the park's generation"),
    )
    .expect("a uuid");

    // A delivery: a commit that carries the head it read, so the head stays current.
    rt.deliver(run, late()).await.expect("deliver");
    let delivered = recording.commits().last().cloned().expect("the delivery");
    assert!(
        delivered.head.is_some() && delivered.body.is_none(),
        "a delivery writes the head it read and no rows"
    );
    assert_eq!(delivered.state, Value::Null, "and the tombstone");
    let served = inner.load_head(run).await.expect("load").expect("the run");
    assert_eq!(
        served.state["v"], 5,
        "the head is current after the delivery"
    );

    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;
    let served = inner.load_head(run).await.expect("load").expect("the run");
    let done_generation = uuid::Uuid::parse_str(
        served.state["body"]["generation"]
            .as_str()
            .expect("the done generation"),
    )
    .expect("a uuid");
    assert_eq!(
        done_generation, parked_generation,
        "the delivery kept the head current, so the done commit appends instead of compacting"
    );
    assert_eq!(
        inner
            .body_list(run, done_generation)
            .await
            .expect("body")
            .len(),
        3,
        "one generation holds the whole transcript"
    );

    // The create wrote a v4 state (a new run starts v4 and splits on its first commit); every
    // commit wrote the tombstone.
    let written = recording.written();
    let states = recording.states();
    assert!(
        states.len() >= 4,
        "a create, the park, the delivery and the done commit: {}",
        states.len()
    );
    let created = match &written[0] {
        common::recording::Written::Created(state) => state,
        other => panic!("the first write is the create: {other:?}"),
    };
    assert_eq!(created["v"], 1, "a run starts in the v4 format");
    common::v4::V4Envelope::decode(created).expect("the create's state is a v4 envelope");
    for state in &states[1..] {
        assert_eq!(state, &Value::Null, "every commit writes the tombstone");
        let failed = common::v4::V4Envelope::decode(state)
            .expect_err("the v4 fixture rejects the tombstone");
        assert!(
            failed.contains("null") || failed.contains("v ="),
            "the documented failure: {failed}"
        );
    }
    // The head the park wrote is a v5 document, and the v4 fixture rejects it too.
    let head = recording
        .commits()
        .iter()
        .find_map(|update| update.head.clone())
        .expect("a step wrote a head");
    assert_eq!(head["v"], 5);
    assert!(
        common::v4::V4Envelope::decode(&head).is_err(),
        "a v5 head is not a v4 envelope"
    );

    // A run that never commits under the contract keeps its v4 state and reads as before: a
    // pre-contract run, seeded directly.
    let old = RunId::new();
    let state = json!({
        "v": 1,
        "agent": {"messages": ["old"], "turns": 1},
        "inbox": [], "seq": 0, "attempt": 0, "rev": 1,
        "output": null, "error": null,
    });
    inner
        .create_run(NewRun::new(&agent.name, state.clone()).with_id(old))
        .await
        .expect("seed a pre-contract run");
    let loaded = inner.load_run(old).await.expect("load").expect("the run");
    assert_eq!(loaded.state, state, "the whole v4 state is served");
    common::v4::V4Envelope::decode(&loaded.state).expect("a pre-contract run still decodes");
}

/// The read path of the expand release: a view reads the head, never the state and never a body;
/// `Runtime::state` is the one full-state read, one body set.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_view_reads_the_head_and_the_state_joins_the_body() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let counting = Arc::new(CountingStore::new(inner.clone()));
    let store: DynStore = counting.clone();
    // 49 turns after the start: a 50-message transcript, each turn 10 KB, so the whole state is
    // far larger than the head and a full-state read cannot pass the bound below.
    let agent = TranscriptAgent::new(&uniq("view"), 49).with_padding(10 * 1024);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    counting.reset();
    let view = rt.view(run).await.expect("view").expect("the run");
    assert_eq!(counting.calls(Method::LeaseUntil), 1);
    assert_eq!(counting.calls(Method::LoadHead), 1);
    assert_eq!(
        counting.calls(Method::LoadRun),
        0,
        "the view never reads the whole state"
    );
    assert_eq!(counting.calls(Method::BodyList), 0, "and never a body row");
    assert!(
        counting.state_bytes_read() < 2 * 1024,
        "the head is small: {} bytes",
        counting.state_bytes_read()
    );
    assert!(
        view.state["messages"].as_array().unwrap().is_empty(),
        "the head keeps no message: {:?}",
        view.state
    );
    assert_eq!(view.state["turns"], 49);

    // The one full-state read: the head and the generation it names, joined.
    counting.reset();
    let state = rt.state(run).await.expect("state").expect("the run");
    assert_eq!(counting.calls(Method::LoadHead), 1);
    assert_eq!(counting.calls(Method::BodyList), 1, "one body set");
    assert_eq!(counting.calls(Method::LoadRun), 0);
    assert_eq!(
        state["messages"].as_array().unwrap().len(),
        50,
        "every message is back"
    );
    assert_eq!(state["turns"], 49);
    assert_eq!(state["messages"][0], json!("start"));
    assert!(
        state["messages"][49]
            .as_str()
            .unwrap_or_default()
            .starts_with("turn 49"),
        "the last message is back"
    );
    let joined = serde_json::to_vec(&state).expect("the joined state is JSON");
    assert!(
        joined.len() > 400 * 1024,
        "the joined state is large ({} bytes), so the head's bound is not a small-state accident",
        joined.len()
    );
}

/// A head a v4 commit left stale (the expand release's mixed fleet) is not an error: `load_run`
/// and `load_head` serve the whole state, and the next step re-splits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stale_head_falls_back_to_the_whole_state() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let counting = Arc::new(CountingStore::new(inner.clone()));
    let store: DynStore = counting.clone();
    let mut agent = TranscriptAgent::new(&uniq("stale"), 2);
    agent.park_at = Some(1);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    worker.stop().await;

    // A v4 commit (what a v4 process writes in the expand release): the whole state, no head, at
    // the next version. The stored head is now stale.
    let rec = inner.load_run(run).await.expect("load").expect("the run");
    let state = json!({
        "v": 1,
        "agent": {"messages": ["start", "turn 1"], "turns": 1},
        "inbox": [], "seq": 0, "attempt": 0, "rev": 1,
        "output": null, "error": null,
    });
    inner
        .commit_run(
            run,
            rec.version,
            RunUpdate::new(RunStatus::Runnable, state.clone()),
        )
        .await
        .expect("a v4 commit");

    counting.reset();
    let view = rt.view(run).await.expect("view").expect("the run");
    assert_eq!(counting.calls(Method::LoadHead), 1);
    assert_eq!(counting.calls(Method::BodyList), 0, "no head is served");
    assert_eq!(
        view.state["messages"].as_array().unwrap().len(),
        2,
        "the whole state is served when the head is stale"
    );
    assert_eq!(view.state["turns"], 1);
    // And the one full-state read agrees, with no body read: the state is already whole.
    counting.reset();
    let state = rt.state(run).await.expect("state").expect("the run");
    assert_eq!(state, view.state);
    assert_eq!(counting.calls(Method::BodyList), 0);

    // The next step re-splits and rewrites the head.
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;
    let served = inner.load_head(run).await.expect("load").expect("the run");
    assert_eq!(served.state["v"], 5, "the step rewrote the head");
}

/// A cancel of a v5 run writes the head it read, with the reason, and the tombstone: the head stays
/// current, so the run's body set is not orphaned.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_writes_the_head_it_read_and_the_tombstone() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let mut agent = TranscriptAgent::new(&uniq("cancel-head"), 1);
    agent.park_at = Some(1);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    worker.stop().await;
    let parked = inner.load_head(run).await.expect("load").expect("the run");
    let generation = parked.state["body"]["generation"].clone();
    let len = parked.state["body"]["len"].clone();

    recording.reset();
    rt.cancel(run, "stop").await.expect("cancel");
    let commits = recording.commits();
    assert_eq!(commits.len(), 1, "one cancel commit");
    let cancelled = &commits[0];
    assert_eq!(cancelled.state, Value::Null, "the state is the tombstone");
    assert!(cancelled.body.is_none(), "a cancel writes no row");
    let head = cancelled
        .head
        .as_ref()
        .expect("a cancel writes the head it read");
    assert_eq!(head["v"], 5);
    assert_eq!(head["error"], "cancelled: stop");
    assert_eq!(
        head["body"]["generation"], generation,
        "the same generation"
    );
    assert_eq!(head["body"]["len"], len);
    // The served run is the head: `Runtime::state` still joins the whole transcript.
    let served = inner.load_run(run).await.expect("load").expect("the run");
    assert_eq!(served.state["error"], "cancelled: stop");
    let state = rt.state(run).await.expect("state").expect("the run");
    assert_eq!(state["messages"].as_array().unwrap().len(), 2);
}

/// A watched run looked at and parked again without stepping writes the head it read and the
/// tombstone: the head stays current, so the next step appends instead of compacting.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_park_again_writes_the_head_it_read_and_the_tombstone() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let (name, child_name) = (uniq("park-parent"), uniq("park-child"));
    let clock = ManualClock::new();
    let mut child_agent = TranscriptAgent::new(&child_name, 1);
    child_agent.park_at = Some(1);
    let rt = builder(&store, &uniq("w"), &child_parked(&name))
        .agent(child_agent)
        .clock(clock.clone())
        .build();
    let parent = rt.start(&name, inbound(), None).await.expect("start");
    let child = child_run_id(parent, "c");
    rt.start_child(parent, child, &child_name, inbound())
        .await
        .expect("start the child");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, child).await;
    // The recording store logs a commit after the inner store has taken it, and the run reads as
    // waiting from the inner store: wait for the step's own commit to be logged, or the reset
    // below can come first and the step's commit (which writes a row) be read as a park-again.
    tokio::time::timeout(Duration::from_secs(20), async {
        while recording.commits_of(child).is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the step's commit is logged");
    let parked = inner
        .load_head(child)
        .await
        .expect("load")
        .expect("the run");
    let generation = parked.state["body"]["generation"].clone();
    let len = parked.state["body"]["len"].clone();
    let version = parked.version;

    recording.reset();
    // The runtime's own wake (a watched run looks at its parent within a minute): the run parks
    // again without stepping the agent.
    clock.advance(Duration::from_secs(61));
    wait_for(&rt, child, "parked again", |v| v.version > version).await;
    worker.stop().await;

    // The runtime's wake and a commit can race a concurrent claim, so a CAS retry can commit the
    // same park-again twice: every attempt is the same document, and at least one landed. The
    // parent, woken by the same clock, commits beside it: only the child's are read.
    let commits = recording.commits_of(child);
    assert!(!commits.is_empty(), "the run was parked again");
    for again in &commits {
        assert_eq!(again.state, Value::Null, "the state is the tombstone");
        assert!(again.body.is_none(), "parking again writes no row");
        let head = again
            .head
            .as_ref()
            .expect("parking again writes the head it read");
        assert_eq!(head["v"], 5);
        assert_eq!(
            head["body"]["generation"], generation,
            "the same generation"
        );
        assert_eq!(head["body"]["len"], len);
    }
    let served = inner.load_run(child).await.unwrap().unwrap();
    assert_eq!(
        served.version,
        version + u64::try_from(commits.len()).unwrap(),
        "each commit advanced the version once"
    );
}

/// A v5 run whose split is refused writes the whole state and **no head**: a head must never carry
/// the transcript, so the run demotes to v4 and the next step tries again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_split_on_a_v5_run_writes_the_whole_state_and_no_head() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let mut agent = TranscriptAgent::new(&uniq("demote"), 2);
    agent.park_at = Some(1);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    worker.stop().await;
    let head = inner.load_head(run).await.unwrap().unwrap().state;
    assert_eq!(head["v"], 5, "the first step split");

    // The same agent name, a build whose split does not reconstruct the state: it steps the parked
    // run and the commit must demote it, not put the transcript back in the head.
    let mut broken = TranscriptAgent::new(&agent.name, 2);
    broken.wrong = true;
    let rt = transcript_runtime(&store, &broken);
    recording.reset();
    rt.deliver(run, late()).await.expect("deliver");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let commits = recording.commits();
    let refused = commits
        .iter()
        .find(|update| update.head.is_none() && update.body.is_none() && !update.state.is_null())
        .expect("the refused split writes the state only");
    assert_eq!(refused.state["v"], 1, "the whole state, in the v4 format");
    assert_eq!(
        refused.state["agent"]["messages"].as_array().unwrap().len(),
        3,
        "the transcript is in the state"
    );
    // The stored run serves that state: the head the first step wrote is stale.
    let loaded = inner.load_run(run).await.unwrap().unwrap();
    assert_eq!(loaded.state["v"], 1, "the head is not served");
}

/// A v5 run whose agent stops declaring a split (a successful step with `split() == None`) is a
/// **refused split**: the commit writes the whole state and no head, so the transcript is not
/// written into a head the next join would discard.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_v5_run_whose_split_is_none_demotes_to_the_whole_state() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let mut agent = TranscriptAgent::new(&uniq("no-split"), 2);
    agent.park_at = Some(1);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    worker.stop().await;
    assert_eq!(
        inner.load_head(run).await.unwrap().unwrap().state["v"],
        5,
        "the first step split"
    );

    // The same agent name, a build whose `split` returns None: its step must not write a head
    // whose `agent` is the whole state.
    let mut plain = TranscriptAgent::new(&agent.name, 2);
    plain.stop_splitting = true;
    let rt = transcript_runtime(&store, &plain);
    recording.reset();
    rt.deliver(run, late()).await.expect("deliver");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let commits = recording.commits();
    let demoted = commits
        .iter()
        .find(|update| update.head.is_none() && update.body.is_none())
        .expect("the step that did not split writes the state only");
    assert_eq!(demoted.state["v"], 1, "the whole state, in the v4 format");
    assert_eq!(
        demoted.state["agent"]["messages"].as_array().unwrap().len(),
        3,
        "the transcript, the step's message included, is in the state"
    );
    // And the run reads as v4: the head the first step wrote is stale, not served.
    let served = inner.load_run(run).await.unwrap().unwrap();
    assert_eq!(served.state["v"], 1);
    assert_eq!(
        served.state["agent"]["messages"].as_array().unwrap().len(),
        3
    );
}

/// A refused split on a v5 run that inherited a file keeps the file's **bytes** in the demoted v4
/// state: a head names a file by digest and size, and a v4 state must carry the bytes, so the
/// demotion re-reads them from the blob store rather than inlining zero bytes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_split_keeps_the_inherited_files_bytes() {
    use base64::Engine as _;

    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let file =
        Artifact::file("chart", "image/svg+xml", "chart.svg", SVG.to_vec()).expect("a small file");
    let mut agent = TranscriptAgent::new(&uniq("keep-file"), 2).with_file(file);
    agent.park_at = Some(1);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    worker.stop().await;
    let head = inner.load_head(run).await.unwrap().unwrap().state;
    assert_eq!(head["v"], 5);
    assert!(
        head["artifacts"][0]["file"]["digest"].is_string(),
        "the head names the file by digest: {:?}",
        head["artifacts"]
    );

    // A build whose split does not reconstruct the state: the step demotes the run, and the
    // demoted state must carry the file's bytes, not the empty bytes the head's reference implies.
    let mut broken = TranscriptAgent::new(&agent.name, 2);
    broken.wrong = true;
    let rt = transcript_runtime(&store, &broken);
    rt.deliver(run, late()).await.expect("deliver");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let record = inner.load_run(run).await.unwrap().unwrap();
    assert_eq!(record.state["v"], 1, "the run demoted to the whole state");
    let encoded = record.state["artifacts"][0]["file"]["bytes"]
        .as_str()
        .expect("the file's bytes are in the state");
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .expect("base64");
    assert_eq!(
        bytes, SVG,
        "the inherited file's bytes survived the demotion"
    );
}

/// A store that keeps no bodies is never handed a head or a row: the runtime writes the whole
/// state for it, whatever the agent's split declares.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_store_that_keeps_no_bodies_never_gets_a_head() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording =
        Arc::new(common::recording::RecordingStore::new(inner.clone()).without_bodies());
    let store: DynStore = recording.clone();
    let agent = TranscriptAgent::new(&uniq("no-bodies"), 2);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let commits = recording.commits();
    assert!(!commits.is_empty());
    for update in &commits {
        assert!(
            update.head.is_none() && update.body.is_none(),
            "a store that keeps no bodies gets no head and no row"
        );
        assert!(
            !update.state.is_null(),
            "and the whole state instead of the tombstone"
        );
        assert_eq!(update.state["v"], 1, "the v4 format");
    }
    let record = inner.load_run(run).await.unwrap().unwrap();
    assert_eq!(record.state["v"], 1);
    assert_eq!(
        record.state["agent"]["messages"].as_array().unwrap().len(),
        3
    );
}

/// A permanent failure on a v5 run keeps the transition's artifact: the carried head names it, so
/// the view shows it and the reference the commit records is one a head names.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_transition_keeps_its_artifact_in_the_head() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let mut agent = TranscriptAgent::new(&uniq("fail-artifact"), 2);
    agent.park_at = Some(1);
    agent.fail_at = Some(2);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    rt.deliver(run, late()).await.expect("deliver");
    let failed = wait_failed(&rt, run).await;
    worker.stop().await;

    assert!(
        failed
            .artifacts
            .iter()
            .any(|artifact| artifact.name == "failure-note"),
        "the view carries the failed transition's artifact: {:?}",
        failed.artifacts
    );
    let record = inner.load_run(run).await.unwrap().unwrap();
    assert_eq!(record.state["v"], 5, "the head stayed the run");
    assert!(
        record.state["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|artifact| artifact["name"] == "failure-note"),
        "and the head names it: {:?}",
        record.state["artifacts"]
    );
}

/// A carried head names only digests whose bytes are stored: a file the failing step emitted and
/// whose `put_blob` failed is left out of the head (the state is the tombstone, so the head is the
/// run's only copy), while the JSON artifact and the inherited file stay. No named digest is
/// missing, so `Runtime::artifact_bytes` never answers `None` for one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_carried_head_names_only_stored_file_digests() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let faulty = Arc::new(FaultyStore::new(inner.clone()));
    let recording = Arc::new(common::recording::RecordingStore::new(faulty.clone()));
    let store: DynStore = recording.clone();
    let stored =
        Artifact::file("chart", "image/svg+xml", "chart.svg", SVG.to_vec()).expect("a small file");
    let lost_bytes = b"the bytes that never land".to_vec();
    let lost = Artifact::file(
        "extra",
        "application/octet-stream",
        "extra.bin",
        lost_bytes.clone(),
    )
    .expect("a small file");
    let mut agent = TranscriptAgent::new(&uniq("carried-upload"), 2);
    agent.park_at = Some(1);
    agent.fail_at = Some(2);
    agent.emit_files = vec![(0, stored)];
    agent.fail_file = Some(lost);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    // The first split stored `chart.svg`; the failing step's `extra.bin` put fails once.
    faulty.fail(Method::PutBlob, 1);
    rt.deliver(run, late()).await.expect("deliver");
    let failed = wait_failed(&rt, run).await;
    worker.stop().await;

    let named: Vec<&str> = failed
        .artifacts
        .iter()
        .map(|artifact| artifact.name.as_str())
        .collect();
    assert!(named.contains(&"failure-note"), "{named:?}");
    assert!(named.contains(&"chart"), "{named:?}");
    assert!(
        !named.contains(&"extra"),
        "the file whose bytes are not stored is left out: {named:?}"
    );
    // Every file the view names can be read: a head never names a missing digest.
    for artifact in &failed.artifacts {
        if let Some(file) = &artifact.file {
            assert!(
                rt.artifact_bytes(file)
                    .await
                    .expect("read the blob")
                    .is_some(),
                "the head names {} with bytes that are not stored",
                artifact.name
            );
        }
    }
    let record = inner.load_run(run).await.unwrap().unwrap();
    assert_eq!(record.state["v"], 5, "the head stayed the run");
    let head: Vec<&str> = record.state["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|artifact| artifact["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        head,
        ["chart", "failure-note"],
        "the head names the stored ones"
    );
    assert_eq!(
        inner
            .get_blob(&adam_runtime::blob_id(&lost_bytes))
            .await
            .unwrap(),
        None,
        "the failed file's bytes were never stored"
    );
    let last = recording.commits().pop().expect("the failed commit");
    assert!(
        last.blobs.is_empty(),
        "no reference is recorded for a digest the head does not name: {:?}",
        last.blobs
    );
}

/// A correct split on a v5 run leaves an inherited file whose bytes are gone out of the head and
/// its references, and keeps the files that are there, the step's own included: an S2a
/// expand-release head can name a digest whose blob was never stored (its full state carried the
/// bytes), and S3's first commit tombstones that state. The commit lands and the run reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_split_drops_an_inherited_file_whose_bytes_are_gone() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let lost_bytes = SVG.to_vec();
    let kept_bytes = b"<svg><circle r='2'/></svg>".to_vec();
    let own_bytes = b"<svg><path d='M0 0'/></svg>".to_vec();
    let lost = Artifact::file("chart", "image/svg+xml", "chart.svg", lost_bytes.clone())
        .expect("a small file");
    let kept =
        Artifact::file("logo", "image/png", "logo.png", kept_bytes.clone()).expect("a small file");
    let own = Artifact::file(
        "sparkline",
        "image/svg+xml",
        "sparkline.svg",
        own_bytes.clone(),
    )
    .expect("a small file");
    let mut agent = TranscriptAgent::new(&uniq("lost-split"), 2);
    agent.emit_files = vec![(0, lost.clone()), (0, kept.clone()), (1, own.clone())];
    agent.park_at = Some(1);
    let rt = transcript_runtime(&inner, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    worker.stop().await;
    let parked = inner.load_head(run).await.unwrap().unwrap().state;
    assert_eq!(
        parked["artifacts"].as_array().unwrap().len(),
        2,
        "the park's head names both files"
    );
    // A delivery on the store that still holds the bytes wakes the run; the head keeps naming the
    // lost file until the next commit checks it.
    rt.deliver(run, late()).await.expect("deliver");

    // The blob is gone (a purged blob, or an S2a head that never stored it). The correct split
    // must not name it: its bytes cannot be stored again, so refusing would retry for ever.
    let lost_store: DynStore = Arc::new(common::lost::LostBlob::new(
        inner.clone(),
        adam_runtime::blob_id(&lost_bytes),
    ));
    let recording = Arc::new(common::recording::RecordingStore::new(lost_store));
    let store: DynStore = recording.clone();
    let rt = transcript_runtime(&store, &agent);
    let worker = spawn_worker(&rt);
    let done = wait_done(&rt, run).await;
    worker.stop().await;

    let names: Vec<&str> = done.artifacts.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        ["logo", "sparkline"],
        "the missing inherited file is gone; the present one and the step's own stay"
    );
    for artifact in &done.artifacts {
        let file = artifact.file.as_ref().expect("a file artifact");
        assert!(
            rt.artifact_bytes(file)
                .await
                .expect("read the blob")
                .is_some(),
            "the head names {} with bytes that are not stored",
            artifact.name
        );
    }
    let served = inner.load_head(run).await.unwrap().unwrap();
    assert_eq!(
        served.state["v"], 5,
        "the split wrote a head, not a demotion"
    );
    let digests: Vec<String> = served.state["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|artifact| {
            artifact["file"]["digest"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    assert_eq!(
        digests,
        [
            adam_runtime::blob_id(&kept_bytes).to_string(),
            adam_runtime::blob_id(&own_bytes).to_string(),
        ],
        "the head names the two files whose bytes are there"
    );
    let commit = recording.commits().pop().expect("the split's commit");
    assert!(
        !commit.blobs.contains(&adam_runtime::blob_id(&lost_bytes)),
        "the commit does not reference the missing digest: {:?}",
        commit.blobs
    );
    // The run is readable: the head joins the transcript it names.
    let state = rt.state(run).await.expect("state").expect("the run");
    assert_eq!(state["turns"], 2);
}

/// A failed transition carries the head it read and leaves an inherited file whose bytes are gone
/// out of it: the carried head is the run's only copy, so it must name only stored digests. The
/// transition's own artifact and the files that are there stay.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_transition_drops_an_inherited_file_whose_bytes_are_gone() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let lost_bytes = SVG.to_vec();
    let kept_bytes = b"<svg><circle r='2'/></svg>".to_vec();
    let lost = Artifact::file("chart", "image/svg+xml", "chart.svg", lost_bytes.clone())
        .expect("a small file");
    let kept =
        Artifact::file("logo", "image/png", "logo.png", kept_bytes.clone()).expect("a small file");
    let mut agent = TranscriptAgent::new(&uniq("lost-carried"), 2);
    agent.emit_files = vec![(0, lost), (0, kept.clone())];
    agent.park_at = Some(1);
    let rt = transcript_runtime(&inner, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    worker.stop().await;
    rt.deliver(run, late()).await.expect("deliver");

    let lost_store: DynStore = Arc::new(common::lost::LostBlob::new(
        inner.clone(),
        adam_runtime::blob_id(&lost_bytes),
    ));
    let recording = Arc::new(common::recording::RecordingStore::new(lost_store));
    let store: DynStore = recording.clone();
    let mut failing = agent.clone();
    failing.fail_at = Some(2);
    let rt = transcript_runtime(&store, &failing);
    let worker = spawn_worker(&rt);
    let failed = wait_failed(&rt, run).await;
    worker.stop().await;

    let names: Vec<&str> = failed.artifacts.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        ["logo", "failure-note"],
        "the missing inherited file is gone; the present one and the failure's note stay"
    );
    let served = inner.load_head(run).await.unwrap().unwrap();
    assert_eq!(served.state["v"], 5, "the carried head stayed the run");
    let digests: Vec<String> = served.state["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|artifact| artifact["file"]["digest"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(
        digests,
        [adam_runtime::blob_id(&kept_bytes).to_string()],
        "only the file whose bytes are there is named"
    );
    let commit = recording
        .commits()
        .pop()
        .expect("the failed transition's commit");
    assert!(
        !commit.blobs.contains(&adam_runtime::blob_id(&lost_bytes)),
        "the commit does not reference the missing digest: {:?}",
        commit.blobs
    );
}

/// A delivery writes the head it read **unchanged**, so a later refused split still sees an
/// inherited file whose bytes are gone and refuses (ADR 0055); a cancel is terminal and drops it,
/// so the head a front reads never keeps naming a digest nobody can serve.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_delivery_keeps_a_missing_inherited_file_and_a_cancel_drops_it() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let lost_bytes = SVG.to_vec();
    let kept_bytes = b"<svg><circle r='2'/></svg>".to_vec();
    let lost = Artifact::file("chart", "image/svg+xml", "chart.svg", lost_bytes.clone())
        .expect("a small file");
    let kept =
        Artifact::file("logo", "image/png", "logo.png", kept_bytes.clone()).expect("a small file");
    let mut agent = TranscriptAgent::new(&uniq("lost-delivery"), 2);
    agent.emit_files = vec![(0, lost), (0, kept)];
    agent.park_at = Some(1);
    let rt = transcript_runtime(&inner, &agent);
    let delivered = rt.start(&agent.name, inbound(), None).await.expect("start");
    let cancelled = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, delivered).await;
    wait_waiting(&rt, cancelled).await;
    worker.stop().await;

    let lost_store: DynStore = Arc::new(common::lost::LostBlob::new(
        inner.clone(),
        adam_runtime::blob_id(&lost_bytes),
    ));
    let rt = transcript_runtime(&lost_store, &agent);
    rt.deliver(delivered, late()).await.expect("deliver");
    let head = inner.load_head(delivered).await.unwrap().unwrap().state;
    let names: Vec<&str> = head["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|artifact| artifact["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        names,
        ["chart", "logo"],
        "the delivery writes the head it read: the demotion must still see the missing file"
    );
    assert_eq!(
        rt.view(delivered)
            .await
            .expect("view")
            .expect("the run")
            .status,
        RunStatus::Runnable
    );

    rt.cancel(cancelled, "stop").await.expect("cancel");
    let head = inner.load_head(cancelled).await.unwrap().unwrap().state;
    let names: Vec<&str> = head["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|artifact| artifact["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        names,
        ["logo"],
        "the cancel dropped the missing file and kept the present one"
    );
    let view = rt.view(cancelled).await.expect("view").expect("the run");
    assert_eq!(view.status, RunStatus::Failed);
    assert_eq!(view.error.as_deref(), Some("cancelled: stop"));
}

/// A refused split whose inherited file's bytes are gone commits **nothing**: the demotion cannot
/// write the state (a v4 state carries the bytes), so the run is left as it is and retried rather
/// than writing zero-byte files.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_split_with_a_missing_inherited_file_commits_nothing() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let file =
        Artifact::file("chart", "image/svg+xml", "chart.svg", SVG.to_vec()).expect("a small file");
    let mut agent = TranscriptAgent::new(&uniq("lost-file"), 2).with_file(file);
    agent.park_at = Some(1);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, run).await;
    worker.stop().await;
    let head = inner.load_head(run).await.unwrap().unwrap().state;
    assert_eq!(head["v"], 5, "the first step split and stored the file");

    // The inherited file's bytes are gone: the demotion must not write the state as zero-byte
    // files, so it refuses and the commit does not land.
    let lost: DynStore = Arc::new(common::lost::LostBlob::new(
        inner.clone(),
        adam_runtime::blob_id(SVG),
    ));
    let retried = Arc::new(common::recording::RecordingStore::new(lost));
    let store: DynStore = retried.clone();
    let mut broken = TranscriptAgent::new(&agent.name, 2);
    broken.wrong = true;
    let rt = transcript_runtime(&store, &broken);
    rt.deliver(run, late()).await.expect("deliver");
    retried.reset();
    let worker = spawn_worker(&rt);
    tokio::time::sleep(Duration::from_millis(300)).await;
    worker.stop().await;

    assert!(
        retried.commits().is_empty(),
        "the step's refused demotion commits nothing: {:?}",
        retried.commits()
    );
    let served = inner.load_run(run).await.unwrap().unwrap();
    assert_eq!(served.state["v"], 5, "the head is untouched");
    assert!(
        served.state["artifacts"][0]["file"]["digest"].is_string(),
        "and it still names the file's digest: {:?}",
        served.state["artifacts"]
    );
}

/// A store that keeps no bodies gets the head it read as its **state**, and no head or row, on the
/// paths that carry a document (a delivery and a cancel): `carried` is gated on `keeps_bodies`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_store_that_keeps_no_bodies_gets_the_head_as_its_state() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let mut agent = TranscriptAgent::new(&uniq("no-bodies-carried"), 1);
    agent.park_at = Some(1);
    let rt = transcript_runtime(&inner, &agent);
    let parked = rt.start(&agent.name, inbound(), None).await.expect("start");
    let second = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_waiting(&rt, parked).await;
    wait_waiting(&rt, second).await;
    worker.stop().await;
    let head = inner.load_head(parked).await.unwrap().unwrap().state;
    assert_eq!(head["v"], 5);

    // A wrapper that forwards the reads and the writes but reports it keeps no bodies.
    let recording =
        Arc::new(common::recording::RecordingStore::new(inner.clone()).without_bodies());
    let store: DynStore = recording.clone();
    let rt = transcript_runtime(&store, &agent);

    rt.deliver(parked, late()).await.expect("deliver");
    let delivered = recording.commits().pop().expect("a delivery commit");
    assert!(
        delivered.head.is_none() && delivered.body.is_none(),
        "a store that keeps no bodies gets no head and no row"
    );
    assert_eq!(delivered.state["v"], 5, "the head becomes the state");
    assert_eq!(
        delivered.state["inbox"].as_array().unwrap().len(),
        1,
        "with the delivered message"
    );
    assert_eq!(
        delivered.state["body"]["generation"], head["body"]["generation"],
        "and the transcript set it names"
    );

    rt.cancel(second, "stop").await.expect("cancel");
    let cancelled = recording.commits().pop().expect("a cancel commit");
    assert!(
        cancelled.head.is_none() && cancelled.body.is_none(),
        "and the same on a cancel"
    );
    assert_eq!(cancelled.state["v"], 5);
    assert_eq!(cancelled.state["error"], "cancelled: stop");
}

/// A run that never split is v4: its view is the whole agent state, and `Runtime::state` reads no
/// body because there is none to join.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_v4_runs_view_is_the_whole_state() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let counting = Arc::new(CountingStore::new(inner.clone()));
    let store: DynStore = counting.clone();
    // A split that does not reconstruct the state is refused, so the run stays v4.
    let mut agent = TranscriptAgent::new(&uniq("v4"), 2);
    agent.wrong = true;
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    counting.reset();
    let view = rt.view(run).await.expect("view").expect("the run");
    assert_eq!(counting.calls(Method::LoadHead), 1);
    assert_eq!(counting.calls(Method::BodyList), 0);
    assert_eq!(
        view.state["messages"].as_array().unwrap().len(),
        3,
        "a v4 view is the whole agent state"
    );
    counting.reset();
    let state = rt.state(run).await.expect("state").expect("the run");
    assert_eq!(state, view.state);
    assert_eq!(counting.calls(Method::BodyList), 0);
}

/// A head that moves between `load_head` and `body_list` is re-read once: the new head and its new
/// generation join to every message.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn state_re_reads_a_moved_head_and_joins_its_new_generation() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let agent = TranscriptAgent::new(&uniq("moving"), 3);
    let rt = transcript_runtime(&inner, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let first = inner.load_head(run).await.expect("load").expect("the run");
    let generation = common::moving::generation_of(&first);
    let moving = Arc::new(common::moving::MovingHead::new(
        inner.clone(),
        run,
        first,
        generation,
        true,
    ));
    let store: DynStore = moving.clone();
    let reader = transcript_runtime(&store, &agent);
    let state = reader.state(run).await.expect("state").expect("the run");
    assert_eq!(
        common::moving::messages(&state).len(),
        4,
        "the new generation joins every message"
    );
    assert_eq!(moving.loads(), 2, "the head was read twice");
    let current = inner.load_head(run).await.expect("load").expect("the run");
    let new_generation = common::moving::generation_of(&current);
    assert_ne!(new_generation, generation, "a compaction started a new one");
    assert_eq!(
        inner
            .body_list(run, new_generation)
            .await
            .expect("the new generation")
            .len(),
        4,
        "the new generation holds the whole transcript"
    );
}

/// A body set that is short on both reads is `Corrupt`, not data loss: the version did not move, so
/// the retry cannot help.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn state_is_corrupt_when_the_body_is_short_twice() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let agent = TranscriptAgent::new(&uniq("corrupt"), 3);
    let rt = transcript_runtime(&inner, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let first = inner.load_head(run).await.expect("load").expect("the run");
    let generation = common::moving::generation_of(&first);
    let moving = Arc::new(common::moving::MovingHead::new(
        inner.clone(),
        run,
        first,
        generation,
        false,
    ));
    let store: DynStore = moving.clone();
    let reader = transcript_runtime(&store, &agent);
    let error = reader.state(run).await.expect_err("the body is gone");
    assert!(matches!(error, RuntimeError::Corrupt { .. }), "{error:?}");
    assert_eq!(moving.loads(), 2, "one re-read, then the same short set");
}

/// A lost CAS leaves its extra rows in the current generation until its `delete_loser` runs (or
/// the orphan grace collects them), so the generation can be **longer** than the head's `len`. The
/// head names a prefix: `Runtime::state` joins it and ignores the rows past it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn state_ignores_a_lost_attempts_rows_past_the_heads_prefix() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let agent = TranscriptAgent::new(&uniq("lost"), 3);
    let rt = transcript_runtime(&inner, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let first = inner.load_head(run).await.expect("load").expect("the run");
    let generation = common::moving::generation_of(&first);
    let len = first.state["body"]["len"]
        .as_u64()
        .expect("the head names a length") as u32;
    let lost = Arc::new(common::lost::LostRows::new(
        inner.clone(),
        run,
        generation,
        len,
        json!("a lost attempt's extra message"),
    ));
    let store: DynStore = lost.clone();
    let reader = transcript_runtime(&store, &agent);
    let state = reader.state(run).await.expect("state").expect("the run");
    let messages = common::moving::messages(&state);
    assert_eq!(
        messages.len(),
        len as usize,
        "the state is the head's prefix"
    );
    assert!(
        !messages
            .iter()
            .any(|message| message == "a lost attempt's extra message"),
        "the extra row is not part of the head's state: {messages:?}"
    );
    assert_eq!(
        lost.lists(),
        1,
        "the prefix joined on the first read, with no re-read"
    );
}

/// A generation longer than the head does not excuse a hole in the prefix: a missing row is still
/// `Corrupt` after the one re-read, not a state with a gap.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn state_is_corrupt_when_a_row_is_missing_from_the_heads_prefix() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let agent = TranscriptAgent::new(&uniq("hole"), 3);
    let rt = transcript_runtime(&inner, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let first = inner.load_head(run).await.expect("load").expect("the run");
    let generation = common::moving::generation_of(&first);
    let len = first.state["body"]["len"]
        .as_u64()
        .expect("the head names a length") as u32;
    let lost = Arc::new(
        common::lost::LostRows::new(
            inner.clone(),
            run,
            generation,
            len,
            json!("a lost attempt's extra message"),
        )
        .with_missing(1),
    );
    let store: DynStore = lost.clone();
    let reader = transcript_runtime(&store, &agent);
    let error = reader.state(run).await.expect_err("the prefix has a hole");
    assert!(matches!(error, RuntimeError::Corrupt { .. }), "{error:?}");
    assert_eq!(
        lost.lists(),
        1,
        "one body read; the re-read head did not move, so the hole is not retried"
    );
}

/// `Runtime::artifact_bytes` answers an inline file's own bytes, a stored blob's bytes once, and
/// `None` for a blob that is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn artifact_bytes_serves_an_inline_file_and_a_blob() {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rt = Runtime::builder(store.clone()).build();

    let inline = adam_runtime::FileRef::inline("a.bin", vec![7_u8; 4]);
    assert_eq!(
        &rt.artifact_bytes(&inline)
            .await
            .expect("inline bytes")
            .expect("an inline file is always there")[..],
        &[7_u8; 4]
    );

    let digest = adam_runtime::blob_id(b"blob");
    store.put_blob(&digest, b"blob").await.expect("put");
    let blob = adam_runtime::FileRef::blob("b.bin", 4, digest);
    assert_eq!(
        &rt.artifact_bytes(&blob)
            .await
            .expect("blob bytes")
            .expect("the blob is there")[..],
        b"blob"
    );

    let gone = adam_runtime::FileRef::blob("c.bin", 4, adam_runtime::blob_id(b"gone"));
    assert!(
        rt.artifact_bytes(&gone).await.expect("the read").is_none(),
        "a missing blob is None, not an empty file"
    );
}

/// A run created with a file artifact in its state but no blob (a pre-E run; the runtime's start
/// paths do not copy artifacts, so this is a direct `create_run`) uploads it on its first commit,
/// before the head that names it: a head never names a digest that is not there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pre_e_file_artifact_is_uploaded_before_the_head_names_it() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let agent = TranscriptAgent::new(&uniq("seeded"), 1);
    let file =
        Artifact::file("chart", "image/svg+xml", "chart.svg", SVG.to_vec()).expect("a small file");
    let state = json!({
        "v": 1,
        "agent": {"messages": ["start"], "turns": 0},
        "inbox": [], "seq": 0, "attempt": 0, "rev": 0,
        "output": null, "error": null,
        "artifacts": [serde_json::to_value(&file).expect("an artifact is JSON")],
    });
    let run = store
        .create_run(NewRun::new(&agent.name, state))
        .await
        .expect("create");
    let rt = transcript_runtime(&store, &agent);
    let worker = spawn_worker(&rt);
    wait_done(&rt, run.id).await;
    worker.stop().await;

    let digest = adam_runtime::blob_id(SVG);
    let first = recording.commits().into_iter().next().expect("a commit");
    assert!(
        first.blobs.contains(&digest),
        "the seeded file's digest is referenced by the first commit"
    );
    let head = first.head.expect("a head");
    assert_eq!(
        head["artifacts"][0]["file"]["digest"],
        json!(digest.to_string()),
        "the head names the digest"
    );
    assert_eq!(
        inner.get_blob(&digest).await.expect("read the blob"),
        Some(SVG.to_vec()),
        "the bytes were uploaded before the head named them"
    );
}

/// A head never names a digest whose bytes are not stored: a failed upload refuses the split, and
/// the commit writes the state only.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_split_whose_file_is_not_stored_writes_the_state_only() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let faulty = Arc::new(FaultyStore::new(inner.clone()));
    faulty.fail_always(Method::PutBlob);
    let recording = Arc::new(common::recording::RecordingStore::new(faulty.clone()));
    let store: DynStore = recording.clone();
    let file =
        Artifact::file("chart", "image/svg+xml", "chart.svg", SVG.to_vec()).expect("a small file");
    let agent = TranscriptAgent::new(&uniq("no-blob"), 1).with_file(file);
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let commits = recording.commits();
    assert!(!commits.is_empty());
    assert!(
        commits
            .iter()
            .all(|update| update.head.is_none() && update.body.is_none()),
        "a head is not written when a file artifact's bytes are missing"
    );
    let record = inner.load_run(run).await.expect("load").expect("the run");
    assert_eq!(record.state["v"], 1);
    assert_eq!(
        inner
            .load_head(run)
            .await
            .expect("load")
            .expect("the run")
            .state["v"],
        1,
        "there is no head to serve"
    );
}

/// A transcript that no longer starts with the previous one is a compaction: the commit starts a
/// new generation with the whole transcript, and the old one stays readable.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_compaction_starts_a_new_generation() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let mut agent = TranscriptAgent::new(&uniq("compact"), 2);
    agent.compact = true;
    let rt = transcript_runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let commits = recording.commits();
    assert_eq!(commits.len(), 2);
    let first = commits[0]
        .body
        .as_ref()
        .expect("a body")
        .generation
        .expect("a generation");
    let second = commits[1]
        .body
        .as_ref()
        .expect("a body")
        .generation
        .expect("a generation");
    assert_ne!(first, second, "a compaction starts a new generation");
    let served = inner.load_head(run).await.expect("load").expect("the run");
    assert_eq!(
        served.state["body"]["generation"],
        json!(second.to_string()),
        "the head names the new generation"
    );
    assert_eq!(
        inner.body_list(run, first).await.expect("body").len(),
        2,
        "the old generation is still readable"
    );
    assert_eq!(
        inner.body_list(run, second).await.expect("body").len(),
        2,
        "the compaction wrote the whole transcript under the new generation"
    );
}

/// A CAS retry reuses the attempt's body writer and generation: a retry of one transition writes
/// the same rows, not a second set.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cas_retry_reuses_the_body_writer() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let agent = TranscriptAgent::new(&uniq("retry-writer"), 2);
    let rt = transcript_runtime(&store, &agent);
    recording.conflict_next_commit();
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let attempts = recording.attempts();
    assert!(attempts.len() >= 3, "the first commit was tried twice");
    let first = attempts[0].body.as_ref().expect("the first attempt's body");
    let retry = attempts[1].body.as_ref().expect("the retry's body");
    assert_eq!(
        first.writer, retry.writer,
        "a retry of one attempt reuses its writer"
    );
    assert_eq!(
        first.generation, retry.generation,
        "and the generation it resolved"
    );
    assert_eq!(
        first.rows, retry.rows,
        "the retry writes the same transcript"
    );
}

/// A file a split uploaded is not sent again by the next split: one `put_blob` for the run.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_is_uploaded_once_across_splits() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let counting = Arc::new(CountingStore::new(inner.clone()));
    let store: DynStore = counting.clone();
    let agent = TranscriptAgent::new(&uniq("upload-once"), 2);
    let file =
        Artifact::file("chart", "image/svg+xml", "chart.svg", SVG.to_vec()).expect("a small file");
    let state = json!({
        "v": 1,
        "agent": {"messages": ["start"], "turns": 0},
        "inbox": [], "seq": 0, "attempt": 0, "rev": 0,
        "output": null, "error": null,
        "artifacts": [serde_json::to_value(&file).expect("an artifact is JSON")],
    });
    let run = store
        .create_run(NewRun::new(&agent.name, state))
        .await
        .expect("create");
    let rt = transcript_runtime(&store, &agent);
    let worker = spawn_worker(&rt);
    wait_done(&rt, run.id).await;
    worker.stop().await;

    assert_eq!(
        counting.calls(Method::PutBlob),
        1,
        "the file's bytes are sent on the first split only"
    );
    // The second split inherits the file by reference: it re-sends no bytes, and one existence
    // check confirms the inherited digest is still stored before the new head names it.
    let served = inner
        .load_head(run.id)
        .await
        .expect("load")
        .expect("the run");
    assert_eq!(
        served.state["artifacts"][0]["file"]["digest"],
        json!(adam_runtime::blob_id(SVG).to_string()),
        "the head the second split wrote still names the digest"
    );
    assert_eq!(
        inner
            .get_blob(&adam_runtime::blob_id(SVG))
            .await
            .expect("read the blob"),
        Some(SVG.to_vec())
    );
}

/// A store that keeps no blobs cannot back a file reference: the split is refused, and the state
/// is written alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_store_without_blobs_clears_the_split() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()).without_blobs());
    let store: DynStore = recording.clone();
    let agent = TranscriptAgent::new(&uniq("no-blob-store"), 1);
    let file =
        Artifact::file("chart", "image/svg+xml", "chart.svg", SVG.to_vec()).expect("a small file");
    let state = json!({
        "v": 1,
        "agent": {"messages": ["start"], "turns": 0},
        "inbox": [], "seq": 0, "attempt": 0, "rev": 0,
        "output": null, "error": null,
        "artifacts": [serde_json::to_value(&file).expect("an artifact is JSON")],
    });
    let run = store
        .create_run(NewRun::new(&agent.name, state))
        .await
        .expect("create");
    let rt = transcript_runtime(&store, &agent);
    let worker = spawn_worker(&rt);
    wait_done(&rt, run.id).await;
    worker.stop().await;

    assert!(
        recording
            .commits()
            .iter()
            .all(|update| update.head.is_none() && update.body.is_none()),
        "a store that keeps no blobs never gets a head naming a file"
    );
    assert_eq!(
        inner
            .get_blob(&adam_runtime::blob_id(SVG))
            .await
            .expect("read the blob"),
        None
    );
}

/// A blob an agent stores from inside a step ([`Ctx::blob_writer`]) and names after it
/// ([`Ctx::reference_blobs`]) is recorded by the commit that keeps the state, so a purge keeps its
/// bytes; a blob stored and never named is collected.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_blob_an_agent_names_is_recorded_by_its_commit() {
    let inner: DynStore = Arc::new(MemoryStore::new());
    let recording = Arc::new(common::recording::RecordingStore::new(inner.clone()));
    let store: DynStore = recording.clone();
    let agent = fn_agent(
        &uniq("blobs"),
        step_fn(|ctx, state| {
            async move {
                let writer = ctx.blob_writer();
                assert!(writer.keeps_blobs());
                let id: Result<adam_core::BlobId, String> = ctx
                    .step("put", move || async move {
                        writer.put(b"named").await.map_err(|e| e.to_string())
                    })
                    .await?;
                let id = id.map_err(AgentError::permanent)?;
                let stray = ctx.blob_writer().put(b"stray").await.expect("put");
                assert_eq!(stray, adam_runtime::blob_id(b"stray"));
                ctx.reference_blobs([id.clone(), id]);
                Ok(Transition::Done {
                    state,
                    output: json!(null),
                })
            }
            .boxed()
        }),
    );
    let rt = runtime(&store, &agent);
    let run = rt.start(&agent.name, inbound(), None).await.expect("start");
    let worker = spawn_worker(&rt);
    wait_done(&rt, run).await;
    worker.stop().await;

    let named = adam_runtime::blob_id(b"named");
    let commit = recording.commits_of(run).pop().expect("a commit");
    assert_eq!(
        commit.blobs,
        vec![named.clone()],
        "named once, the stray not"
    );
    let far = adam_core::store::now() + jiff::SignedDuration::from_hours(1);
    assert_eq!(inner.purge_blobs(far).await.expect("purge"), 1, "the stray");
    assert_eq!(
        inner.get_blob(&named).await.expect("read"),
        Some(b"named".to_vec())
    );
}
