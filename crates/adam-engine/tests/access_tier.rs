//! `access-tier/v1` in the embedded engine (ADR 0036, parity issue #275): a host's `Say::with_tier`
//! is the tier a message's run works under, the agent keeps to it, and `max_access_tier` caps it.
//!
//! "Keeps to it" is checked where the agent enforces it: the model calls every tool, a call to a tool
//! above the tier is refused with the reason as its result, and the tool never runs.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use adam_engine::adam_a2a::AccessTier;
use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::AgentDef;
use adam_engine::adam_core::MemoryStore;
use adam_engine::adam_llm_agent::{FnTool, ToolError, ToolOutput, ToolSet};
use adam_engine::adam_model::{DynModel, MockModel, ToolCall};
use adam_engine::{Engine, EngineBuilder, EngineEvent, Say};
use futures::StreamExt;
use serde_json::json;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(20);

/// Three host tools, one for each tier a folder agent's tools can need: `read_file` (`plan`),
/// `write_file` (`edits`) and `ship_it` (a name no one knows: `auto`).
const TOOLS: [&str; 3] = ["read_file", "write_file", "ship_it"];

fn agent() -> AgentDef {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("agent")).unwrap();
    std::fs::write(
        dir.path().join("agent/instructions.md"),
        "---\nname: chat\ndescription: Works.\ntools: [read_file, write_file, ship_it]\n---\nYou work.\n",
    )
    .unwrap();
    AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .unwrap()
        .remove(0)
}

/// What the host's tools did: how often each ran.
#[derive(Clone, Default)]
struct Runs {
    read: Arc<AtomicUsize>,
    write: Arc<AtomicUsize>,
    ship: Arc<AtomicUsize>,
}

fn tool(name: &'static str, runs: Arc<AtomicUsize>) -> FnTool {
    FnTool::raw(
        name,
        "A host tool.",
        json!({"type": "object", "properties": {}}),
        move |_ctx, _args| {
            let runs = runs.clone();
            async move {
                runs.fetch_add(1, SeqCst);
                Ok::<_, ToolError>(ToolOutput::text("done"))
            }
        },
    )
}

fn call(name: &str) -> ToolCall {
    ToolCall {
        id: format!("call-{name}"),
        name: name.into(),
        arguments: json!({}),
        ..Default::default()
    }
}

/// An engine whose model first calls every tool, then says it is done. `adjust` may set the cap.
async fn engine(
    runs: &Runs,
    adjust: impl FnOnce(EngineBuilder) -> EngineBuilder,
) -> (Engine, Arc<MockModel>) {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(TOOLS.iter().map(|name| call(name)).collect());
    mock.push_text("finished");
    let model: DynModel = mock.clone();
    let tools = ToolSet::new()
        .tool(tool("read_file", runs.read.clone()))
        .tool(tool("write_file", runs.write.clone()))
        .tool(tool("ship_it", runs.ship.clone()));
    let builder = Engine::builder(Arc::new(MemoryStore::new()), agent(), model, "m").tools(tools);
    let engine = adjust(builder).start().await.expect("the agent starts");
    (engine, mock)
}

async fn say_to_the_end(engine: &Engine, say: Say) {
    let turn = engine.send(None, say).await.unwrap();
    let mut events = engine.events(turn.run).await.unwrap();
    let mut last = None;
    while let Some(event) = timeout(WAIT, events.next()).await.expect("an event") {
        last = Some(event.unwrap());
    }
    assert!(
        matches!(last, Some(EngineEvent::Ended(_))),
        "the run ends: {last:?}"
    );
}

/// What each tool ran, as `(read, write, ship)`.
fn ran(runs: &Runs) -> (usize, usize, usize) {
    (
        runs.read.load(SeqCst),
        runs.write.load(SeqCst),
        runs.ship.load(SeqCst),
    )
}

/// The model's second request holds the answers to its three calls.
fn answers(mock: &MockModel) -> String {
    format!("{:?}", mock.requests()[1].messages)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_with_no_tier_runs_under_auto_and_keeps_every_tool() {
    let runs = Runs::default();
    let (engine, _mock) = engine(&runs, |b| b).await;
    say_to_the_end(&engine, Say::new("go")).await;
    assert_eq!(ran(&runs), (1, 1, 1));
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plan_message_refuses_a_call_to_a_tool_above_it() {
    let runs = Runs::default();
    let (engine, mock) = engine(&runs, |b| b).await;
    say_to_the_end(&engine, Say::new("go").with_tier(AccessTier::Plan)).await;
    // The model named all three: the read ran, the other two were refused and never ran.
    assert_eq!(ran(&runs), (1, 0, 0), "only the read ran");
    let answers = answers(&mock);
    assert!(
        answers.contains("`write_file` needs the edits access tier")
            && answers.contains("`ship_it` needs the auto access tier")
            && answers.contains("this message is under plan"),
        "{answers}"
    );
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_edits_message_keeps_the_tools_that_edit_and_loses_the_rest() {
    let runs = Runs::default();
    let (engine, mock) = engine(&runs, |b| b).await;
    say_to_the_end(&engine, Say::new("go").with_tier(AccessTier::Edits)).await;
    assert_eq!(ran(&runs), (1, 1, 0));
    assert!(answers(&mock).contains("`ship_it` needs the auto access tier"));
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_hosts_cap_is_the_highest_tier_a_message_can_work_under() {
    let runs = Runs::default();
    let (engine, mock) = engine(&runs, |b| b.max_access_tier(AccessTier::Edits)).await;
    // `bypass` asked, `edits` allowed; a message that names none works under `auto`, also capped.
    say_to_the_end(&engine, Say::new("go").with_tier(AccessTier::Bypass)).await;
    assert_eq!(ran(&runs), (1, 1, 0));
    assert!(answers(&mock).contains("this message is under edits"));
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}
