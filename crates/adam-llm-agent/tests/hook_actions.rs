//! Hooks that ask for actions (ADR 0050, decision 11, slice H1d):
//!
//! 1. **A requested compaction is the next `compact:` step**: a hook answers `Act(Compact)` at
//!    `before_tool`; the journal has a `compact:<n>:<turn>` step immediately after, with reason
//!    `requested`.
//! 2. **A declared action runs once across a crash**: a plugin declares an action whose
//!    `perform` increments a counter (a file, like `crates/adam-coder/tests/binary.rs`'s
//!    `launches.log`); the commit of the transition that journaled the asking step and ran the
//!    action is lost (`FaultyStore`, the crash idiom of `tests/recorded_request.rs`), the
//!    transition runs again from the journal, and the counter is 1.
//! 3. **A replay never asks again**: the hook's counter stays at 1 across that same replay — the
//!    action is recorded in the step that asked, and the replay applies it from the record.
//! 4. **Red proof**: with the loop reading `Act(_)` as `Continue` again, test 1 fails (no
//!    `compact:` step); with the action removed from the step's record, test 3 fails (its
//!    compaction is re-applied from the record across the lost commit).
//! 5. **A read-only hook is unchanged**: no `action:` step, no extra `compact:` step.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{
    CompactionReason, Decision, HookAction, HookResult, HookSet, HookedCall, LlmAgent, Plugin,
    user_message,
};
use adam_model::{MockModel, ToolCall, ToolSpec};
use adam_plugin as plugin;
use adam_runtime::{RetryPolicy, RunView, Runtime, RuntimeBuilder};
use adam_store_testkit::fault::{FaultyStore, Method};
use async_trait::async_trait;
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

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

struct Harness {
    store: DynStore,
    mock: Arc<MockModel>,
}

impl Harness {
    fn new() -> Self {
        Self {
            store: Arc::new(MemoryStore::new()),
            mock: Arc::new(MockModel::new()),
        }
    }

    fn agent(&self) -> adam_llm_agent::LlmAgentBuilder {
        LlmAgent::builder("llm", self.mock.clone(), "test-model")
    }

    fn runtime_with(
        &self,
        agent: &LlmAgent,
        worker: &str,
        f: impl FnOnce(RuntimeBuilder) -> RuntimeBuilder,
    ) -> Runtime {
        f(Runtime::builder(self.store.clone())
            .agent(agent.clone())
            .worker_id(worker)
            .poll_interval(Duration::from_millis(20))
            .lease_ttl(Duration::from_secs(10)))
        .build()
    }

    fn runtime(&self, agent: &LlmAgent) -> Runtime {
        self.runtime_with(agent, "w", |b| b)
    }
}

/// The retry of a lost commit (as `tests/recorded_request.rs`'s rig): the store error is
/// transient and the transition is tried again from the journal at once. A short lease lets a
/// worker that lost it claim the run again soon.
fn retrying(builder: RuntimeBuilder) -> RuntimeBuilder {
    builder.lease_ttl(Duration::from_secs(1)).retry(
        RetryPolicy::new(3)
            .with_backoff(Duration::from_millis(10), Duration::from_millis(10))
            .with_multiplier(1.0),
    )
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

/// The names of the journal's steps, in seq order.
async fn steps(store: &DynStore, run: RunId) -> Vec<String> {
    store
        .journal_list(run)
        .await
        .expect("journal")
        .into_iter()
        .map(|entry| entry.name)
        .collect()
}

// ---------------------------------------------------------------------------
// Doubles
// ---------------------------------------------------------------------------

/// A plugin that asks for `Act(Compact)` at every `before_tool`, and counts how often it was
/// asked: the counter a replay must not move.
#[derive(Default)]
struct AsksCompaction {
    asked: AtomicUsize,
}

impl Plugin for AsksCompaction {
    fn name(&self) -> &str {
        "asks-compact"
    }

    fn before_tool(&self, _call: &mut HookedCall<'_>) -> HookResult {
        self.asked.fetch_add(1, SeqCst);
        Ok(Decision::Act(HookAction::Compact))
    }
}

/// A plugin that asks for `Act(HookAction::Compact)` only at the first call, then is quiet.
struct AsksCompactionOnce {
    asked: AtomicUsize,
}

impl Default for AsksCompactionOnce {
    fn default() -> Self {
        Self {
            asked: AtomicUsize::new(0),
        }
    }
}

impl Plugin for AsksCompactionOnce {
    fn name(&self) -> &str {
        "asks-compact-once"
    }

    fn before_tool(&self, _call: &mut HookedCall<'_>) -> HookResult {
        if self.asked.fetch_add(1, SeqCst) == 0 {
            Ok(Decision::Act(HookAction::Compact))
        } else {
            Ok(Decision::Continue)
        }
    }
}

/// A plugin that asks for the declared action `demo.refresh` at every `before_tool`, and counts
/// how often it was asked. `CountsInFile` declares the action; this one only asks for it (decision
/// 11: a hook asks, the loop performs).
#[derive(Default)]
struct AsksDeclared {
    asked: AtomicUsize,
}

impl Plugin for AsksDeclared {
    fn name(&self) -> &str {
        "asks-declared"
    }

    fn before_tool(&self, _call: &mut HookedCall<'_>) -> HookResult {
        self.asked.fetch_add(1, SeqCst);
        Ok(Decision::Act(HookAction::Declared {
            name: "demo.refresh".into(),
            version: 1,
        }))
    }
}

/// A read-only plugin: it counts how often `before_tool` ran, but never decides.
#[derive(Default)]
struct Counts {
    before: AtomicUsize,
}

impl Plugin for Counts {
    fn name(&self) -> &str {
        "counts"
    }

    fn before_tool(&self, _call: &mut HookedCall<'_>) -> HookResult {
        self.before.fetch_add(1, SeqCst);
        Ok(Decision::Continue)
    }
}

/// A plugin that declares an action whose `perform` writes a "ran" line to a file (the count is
/// the number of lines). The path comes from the test, the action is named `demo.refresh`, and
/// `perform` is async so it stays in step with `Plugin::perform`'s `BoxFuture` return.
struct CountsInFile {
    name: &'static str,
    version: u32,
    counter_path: std::path::PathBuf,
    perform_calls: AtomicUsize,
}

impl Plugin for CountsInFile {
    fn name(&self) -> &str {
        "counter-in-file"
    }

    fn actions(&self) -> Vec<plugin::ActionSpec> {
        vec![plugin::ActionSpec::new(self.name).with_version(self.version)]
    }

    fn perform(
        &self,
        _cx: &plugin::HookCtx,
        _action: &HookAction,
    ) -> futures::future::BoxFuture<'_, Result<Value, plugin::HookError>> {
        let path = self.counter_path.clone();
        Box::pin(async move {
            self.perform_calls.fetch_add(1, SeqCst);
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|e| {
                    plugin::HookError::new(
                        "counter-in-file",
                        adam_error::ErrorClass::Invalid,
                        format!("could not open counter file: {e}"),
                    )
                })?;
            writeln!(file, "ran").map_err(|e| {
                plugin::HookError::new(
                    "counter-in-file",
                    adam_error::ErrorClass::Invalid,
                    format!("could not write to counter file: {e}"),
                )
            })?;
            Ok(json!({"ran": true}))
        })
    }
}

/// A tool that records each call. Used by test 1 to confirm the call ran even when the hook
/// asked for compaction.
#[derive(Clone)]
struct RecordsTool {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl adam_llm_agent::Tool for RecordsTool {
    fn spec(&self) -> ToolSpec {
        spec("note")
    }

    async fn call(
        &self,
        _ctx: &adam_llm_agent::ToolCtx,
        _args: Value,
    ) -> Result<adam_llm_agent::ToolOutput, adam_llm_agent::ToolError> {
        self.calls.fetch_add(1, SeqCst);
        Ok(adam_llm_agent::ToolOutput::text("ok"))
    }
}

// ---------------------------------------------------------------------------
// 1. A requested compaction is the next `compact:` step
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_requested_compaction_is_the_next_compact_step() {
    let h = Harness::new();
    let tool = RecordsTool {
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let asks = Arc::new(AsksCompactionOnce::default());
    let agent = h
        .agent()
        .tool(tool.clone())
        .hooks(HookSet::new().with(asks.clone()))
        .build();
    h.mock
        .push_tool_calls(vec![call("c1", "note", json!({}))])
        // The `compact:` step's summary is the model's (decision 11, ADR 0044 slice 9): one
        // response the summary call takes, one the closing answer takes.
        .push_text("SUMMARY: the run so far")
        .push_text("done");
    let rt = h.runtime(&agent);
    let run = rt
        .start("llm", user_message("go"), None)
        .await
        .expect("start");
    let worker = spawn_worker(&rt);
    let view = wait_done(&rt, run).await;
    worker.stop().await;

    assert_eq!(tool.calls.load(SeqCst), 1, "the tool call ran");
    assert_eq!(
        asks.asked.load(SeqCst),
        1,
        "the hook was asked once (the run only made one tool call)"
    );
    // The journal has `tool:c1` and then a `compact:<n>:<turn>` step with reason `requested`.
    let names = steps(&h.store, run).await;
    let tool_idx = names
        .iter()
        .position(|n| n == "tool:c1")
        .expect("the tool step is journaled");
    let compact_step = names
        .iter()
        .find(|n| n.starts_with("compact:"))
        .expect("a compact step is journaled after the tool step")
        .clone();
    let compact_pos = names.iter().position(|n| n == &compact_step).unwrap();
    assert!(
        compact_pos > tool_idx,
        "the compact step comes after the tool step: {names:?}"
    );
    let entry = h
        .store
        .journal_list(run)
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.name == compact_step)
        .unwrap();
    let payload = entry.payload.get("summary").cloned().unwrap_or(Value::Null);
    let _ = payload; // The record shape is `Summarised { summary, cut, usage, call, vetoed, action }`.
    assert_eq!(
        entry.payload.get("action"),
        Some(&Value::Null),
        "the compaction step has no action (the action it performed)"
    );
    // The run state holds a compaction with reason `Requested`.
    let state: adam_llm_agent::Conversation =
        serde_json::from_value(rt.state(run).await.unwrap().unwrap()).unwrap();
    assert_eq!(state.compactions.len(), 1, "the run compacted once");
    assert_eq!(
        state.compactions[0].reason,
        CompactionReason::Requested,
        "the compaction's reason is `requested`"
    );
    assert!(view.status == RunStatus::Done);
}

// ---------------------------------------------------------------------------
// 2. A declared action runs once across a crash
// ---------------------------------------------------------------------------

/// The commit of the transition that journaled the asking step and ran the action is lost (the
/// crash idiom of `tests/recorded_request.rs`): the transition runs again from the journal, the
/// recorded action is applied from the step that asked it, and `perform` runs **once** — the
/// action step's own record is what the replay reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_declared_action_runs_once_across_a_crash() {
    let tmp = tempfile::tempdir().unwrap();
    let counter_path = tmp.path().join("counter.log");

    let faulty = Arc::new(FaultyStore::new(Arc::new(MemoryStore::new())));
    let store: DynStore = faulty.clone();
    let h = Harness {
        store,
        mock: Arc::new(MockModel::new()),
    };

    // The hook asks for `demo.refresh` at the call's `before_tool`; `CountsInFile` declares that
    // action and its `perform` counts in a file (a counter that survives the process, like
    // `crates/adam-coder/tests/binary.rs`'s `launches.log`).
    let asks = Arc::new(AsksDeclared::default());
    let counter = Arc::new(CountsInFile {
        name: "demo.refresh",
        version: 1,
        counter_path: counter_path.clone(),
        perform_calls: AtomicUsize::new(0),
    });
    let tool = RecordsTool {
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let agent = h
        .agent()
        .tool(tool)
        .hooks(HookSet::new().with(asks.clone()).with(counter.clone()))
        .build();
    h.mock
        .push_tool_calls(vec![call("c1", "note", json!({}))])
        .push_text("done");

    let rt = h.runtime_with(&agent, "w", retrying);
    let run = rt
        .start("llm", user_message("go"), None)
        .await
        .expect("start");
    faulty.fail_run(Method::CommitRun, run, 1);
    let worker = spawn_worker(&rt);
    let view = wait_done(&rt, run).await;
    worker.stop().await;

    assert_eq!(
        faulty.injected(Method::CommitRun),
        1,
        "the first commit was lost: the transition ran again from the journal"
    );
    let _ = view;
    // The action step ran exactly once: the counter file has one line.
    let contents = std::fs::read_to_string(&counter_path).unwrap_or_default();
    let lines = contents.lines().filter(|l| !l.is_empty()).count();
    assert_eq!(
        lines, 1,
        "the declared action's perform runs once across the crash; counter file had {lines} lines"
    );
    assert_eq!(
        counter.perform_calls.load(SeqCst),
        1,
        "the action's perform ran once across the crash"
    );
    assert_eq!(
        asks.asked.load(SeqCst),
        1,
        "the replay asked no hook again: the action is recorded in the step that asked"
    );
}

// ---------------------------------------------------------------------------
// 3. A replay never asks again
// ---------------------------------------------------------------------------

/// The commit of the transition that journaled the asking step is lost: the transition runs again
/// from the journal and applies the recorded action — the compaction is made because the record
/// carries it — while the hook that asked is **not** asked again (`AsksCompaction`'s counter
/// stays at 1 across the replay).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_replay_never_asks_again() {
    let faulty = Arc::new(FaultyStore::new(Arc::new(MemoryStore::new())));
    let store: DynStore = faulty.clone();
    let h = Harness {
        store,
        mock: Arc::new(MockModel::new()),
    };
    let tool = RecordsTool {
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let asks = Arc::new(AsksCompaction::default());
    let agent = h
        .agent()
        .tool(tool.clone())
        .hooks(HookSet::new().with(asks.clone()))
        .build();
    h.mock
        .push_tool_calls(vec![call("c1", "note", json!({}))])
        .push_text("SUMMARY: the run so far")
        .push_text("done");

    let rt = h.runtime_with(&agent, "w", retrying);
    let run = rt
        .start("llm", user_message("go"), None)
        .await
        .expect("start");
    faulty.fail_run(Method::CommitRun, run, 1);
    let worker = spawn_worker(&rt);
    let view = wait_done(&rt, run).await;
    worker.stop().await;

    assert_eq!(
        faulty.injected(Method::CommitRun),
        1,
        "the first commit was lost: the transition ran again from the journal"
    );
    assert_eq!(
        asks.asked.load(SeqCst),
        1,
        "the counter stays at 1 across the replay: the hook is asked once, and the record is applied after"
    );
    assert_eq!(tool.calls.load(SeqCst), 1, "the tool ran once");
    // The compaction the hook asked for survived the lost commit: it is made from the recorded
    // action, as the next `compact:` step.
    let state: adam_llm_agent::Conversation =
        serde_json::from_value(rt.state(run).await.unwrap().unwrap()).unwrap();
    assert_eq!(state.compactions.len(), 1, "the run compacted once");
    assert_eq!(
        state.compactions[0].reason,
        CompactionReason::Requested,
        "the compaction's reason is `requested`"
    );
    assert!(view.status == RunStatus::Done);
}

// ---------------------------------------------------------------------------
// 5. A read-only hook is unchanged
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_read_only_hook_journal_does_not_have_an_action_step_or_extra_compaction() {
    let h = Harness::new();
    let tool = RecordsTool {
        calls: Arc::new(AtomicUsize::new(0)),
    };
    let counts = Arc::new(Counts::default());
    let agent = h
        .agent()
        .tool(tool.clone())
        .hooks(HookSet::new().with(counts.clone()))
        .build();
    h.mock
        .push_tool_calls(vec![call("c1", "note", json!({}))])
        .push_text("done");
    let rt = h.runtime(&agent);
    let run = rt
        .start("llm", user_message("go"), None)
        .await
        .expect("start");
    let worker = spawn_worker(&rt);
    let _view = wait_done(&rt, run).await;
    worker.stop().await;

    assert_eq!(tool.calls.load(SeqCst), 1);
    assert_eq!(counts.before.load(SeqCst), 1);
    let names = steps(&h.store, run).await;
    assert!(
        !names.iter().any(|n| n.starts_with("compact:")),
        "no compaction step is recorded for a read-only hook: {names:?}"
    );
    assert!(
        !names.iter().any(|n| n.starts_with("action:")),
        "no action step is recorded for a read-only hook: {names:?}"
    );
}
