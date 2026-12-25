//! The outcome observer of the self-improvement memory (ADR 0081 decision 7), through the loop: a
//! run records an attempt with `si_record`, a check tool reports its result, and the observer the
//! handle builds stamps the attempt from that result and from nothing the model said.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{
    HookSet, LlmAgent, SiMemoryHandle, Tool, ToolCtx, ToolError, ToolOutput, emit_check_outcome,
    user_message,
};
use adam_memory::{InProcessSiMemory, Outcome, Scope, Scrubber, Settings, SiMemory};
use adam_model::{MockModel, ToolCall, ToolSpec};
use adam_runtime::{Runtime, session_conversation_id};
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

/// A check tool: reports `passed` the way `run_checks` does.
struct Check {
    passed: bool,
}

#[async_trait]
impl Tool for Check {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "run_checks".into(),
            description: "run the checks".into(),
            parameters: json!({"type": "object"}),
        }
    }

    async fn call(&self, ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        emit_check_outcome(ctx, self.passed, false);
        Ok(if self.passed {
            ToolOutput::text("checks passed")
        } else {
            ToolOutput::error("checks failed")
        })
    }
}

fn scope() -> Scope {
    Scope::agent("dep", "-", "adam-coder").with_caller("caller")
}

async fn run_to_done(store: DynStore, agent: LlmAgent) -> RunId {
    run_in(store, agent, None).await
}

async fn run_in(store: DynStore, agent: LlmAgent, conversation: Option<&str>) -> RunId {
    let rt = Runtime::builder(store)
        .agent(agent)
        .worker_id("w")
        .poll_interval(Duration::from_millis(20))
        .lease_ttl(Duration::from_secs(10))
        .build();
    let run = rt
        .start("llm", user_message("go"), conversation)
        .await
        .unwrap();
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let worker = {
        let rt = rt.clone();
        tokio::spawn(async move {
            rt.run_worker(async {
                let _ = rx.await;
            })
            .await
        })
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let view = rt.view(run).await.unwrap().unwrap();
        if view.status == RunStatus::Done {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "timed out: {view:#?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let _ = stop.send(());
    worker.await.unwrap().unwrap();
    run
}

/// The turns the model takes, then its closing words.
fn agent(
    handle: &SiMemoryHandle,
    check: Option<bool>,
    turns: Vec<Vec<ToolCall>>,
) -> (LlmAgent, Arc<MockModel>) {
    let mock = Arc::new(MockModel::new());
    for calls in turns {
        mock.push_tool_calls(calls);
    }
    mock.push_text("I fixed it, all tests pass");
    let mut builder = LlmAgent::builder("llm", mock.clone(), "test-model").tools(handle.tools());
    if let Some(passed) = check {
        builder = builder.tool(Check { passed });
    }
    if let Some(observer) = handle.outcome_observer() {
        // What the assembly does: the observer in the hooks, its event declared on the agent.
        builder = builder
            .hooks(HookSet::new().with(observer))
            .event(adam_llm_agent::si_check_event());
    }
    (builder.try_build().expect("a valid agent"), mock)
}

fn memory() -> Arc<InProcessSiMemory> {
    Arc::new(InProcessSiMemory::new(Settings::new(Scrubber::new(
        |text: &str| text.to_owned(),
    ))))
}

fn record_args() -> Value {
    json!({"root_cause": "the lockfile was stale", "remedy": "regenerate it", "predicted": "build passes"})
}

/// The stamped outcome of the only attempt, waiting for the spawned write.
async fn outcome_of(memory: &InProcessSiMemory) -> Option<Outcome> {
    for _ in 0..100 {
        let problems = memory.recall(&scope()).await.unwrap();
        if let Some(observed) = problems
            .iter()
            .flat_map(|p| &p.attempts)
            .find_map(|a| a.observed.as_ref())
        {
            return Some(observed.outcome);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    None
}

fn handle(memory: Arc<InProcessSiMemory>) -> SiMemoryHandle {
    SiMemoryHandle::one_caller(memory, Scope::agent("dep", "-", "adam-coder"), "caller")
        .with_outcomes()
}

#[tokio::test]
async fn a_run_that_passes_its_check_stamps_the_attempt_a_success() {
    let memory = memory();
    let handle = handle(memory.clone());
    let (agent, _) = agent(
        &handle,
        Some(true),
        vec![
            vec![call("c1", "si_record", record_args())],
            vec![call("c2", "run_checks", json!({}))],
        ],
    );
    run_to_done(Arc::new(MemoryStore::new()), agent).await;
    assert_eq!(outcome_of(&memory).await, Some(Outcome::Success));
}

#[tokio::test]
async fn a_run_that_fails_its_check_stamps_the_attempt_a_failure() {
    let memory = memory();
    let handle = handle(memory.clone());
    let (agent, _) = agent(
        &handle,
        Some(false),
        vec![
            vec![call("c1", "si_record", record_args())],
            vec![call("c2", "run_checks", json!({}))],
        ],
    );
    run_to_done(Arc::new(MemoryStore::new()), agent).await;
    assert_eq!(outcome_of(&memory).await, Some(Outcome::Failure));
}

/// The model's closing words claim success; with no check run nothing is stamped.
#[tokio::test]
async fn a_claim_with_no_check_stamps_nothing() {
    let memory = memory();
    let handle = handle(memory.clone());
    let (agent, _) = agent(
        &handle,
        Some(true),
        vec![vec![call("c1", "si_record", record_args())]],
    );
    run_to_done(Arc::new(MemoryStore::new()), agent).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let problems = memory.recall(&scope()).await.unwrap();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].attempts[0].observed.is_none());
}

/// A handle that asks for no observer tracks nothing and the check's event is refused, unseen.
#[tokio::test]
async fn without_the_observer_nothing_is_stamped_and_the_check_still_runs() {
    let memory = memory();
    let handle = SiMemoryHandle::one_caller(
        memory.clone(),
        Scope::agent("dep", "-", "adam-coder"),
        "caller",
    );
    assert!(handle.outcome_observer().is_none());
    let (agent, _) = agent(
        &handle,
        Some(true),
        vec![
            vec![call("c1", "si_record", record_args())],
            vec![call("c2", "run_checks", json!({}))],
        ],
    );
    run_to_done(Arc::new(MemoryStore::new()), agent).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let problems = memory.recall(&scope()).await.unwrap();
    assert!(problems[0].attempts[0].observed.is_none());
}

/// A helper's attempt names the chat it helps in, so its rounds are no second proof.
#[tokio::test]
async fn a_helpers_attempt_names_the_chat_it_helps_in() {
    let memory = memory();
    let handle = handle(memory.clone());
    let (agent, _) = agent(
        &handle,
        None,
        vec![vec![call("c1", "si_record", record_args())]],
    );
    let helper = session_conversation_id("ada:chat-1", RunId::new());
    run_in(Arc::new(MemoryStore::new()), agent, Some(&helper)).await;
    let problems = memory.recall(&scope()).await.unwrap();
    assert_eq!(
        problems[0].attempts[0].provenance.conversation,
        "ada:chat-1"
    );
}
