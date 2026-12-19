//! `agent-mode/v1` in the embedded engine (ADR 0039 decision 3, parity gap 33): a host's
//! `Say::with_mode` is the mode a message's run works in, as a served front's message is. The mode
//! narrows the tools the model may call and adds its words; the access tier still caps it; a mode
//! the folder does not declare is refused before anything is written.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_engine::adam_a2a::AccessTier;
use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::AgentDef;
use adam_engine::adam_core::MemoryStore;
use adam_engine::adam_llm_agent::{FnTool, ToolError, ToolOutput, ToolSet};
use adam_engine::adam_model::{DynModel, MockModel, ToolChoice};
use adam_engine::{Engine, EngineError, EngineEvent, Say};
use futures::StreamExt;
use serde_json::json;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(20);
const INSTRUCTIONS: &str = "---\nname: chat\ndescription: Works.\ntools: [read_file, list_files, write_file]\n---\nYou work.\n";
const BUILD: &str = "---\ndescription: Changes things.\ndefault: true\n---\n";
const PLAN: &str = "---\ndescription: Reads and proposes.\ntools: [read_file]\n---\nPlan mode: propose, change nothing.\n";

fn agent(modes: bool) -> AgentDef {
    let dir = tempfile::tempdir().unwrap();
    let mut files = vec![("agent/instructions.md", INSTRUCTIONS)];
    if modes {
        files.push(("agent/modes/build.md", BUILD));
        files.push(("agent/modes/plan.md", PLAN));
    }
    for (path, text) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .unwrap()
        .remove(0)
}

fn tool(name: &'static str) -> FnTool {
    FnTool::raw(
        name,
        "A host tool.",
        json!({"type": "object", "properties": {}}),
        |_ctx, _args| async { Ok::<_, ToolError>(ToolOutput::text("done")) },
    )
}

async fn engine(modes: bool) -> (Engine, Arc<MockModel>) {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let model: DynModel = mock.clone();
    let tools = ToolSet::new()
        .tool(tool("read_file"))
        .tool(tool("list_files"))
        .tool(tool("write_file"));
    let engine = Engine::builder(Arc::new(MemoryStore::new()), agent(modes), model, "m")
        .tools(tools)
        .start()
        .await
        .expect("the agent starts");
    (engine, mock)
}

/// Sends `say`, waits for the run to end, and returns what the model could call on its first request.
async fn offered(say: Say) -> (Vec<String>, String) {
    let (engine, mock) = engine(true).await;
    let turn = engine.send(None, say).await.unwrap();
    let mut events = engine.events(turn.run).await.unwrap();
    let mut last = None;
    while let Some(event) = timeout(WAIT, events.next()).await.expect("an event") {
        last = Some(event.unwrap());
    }
    assert!(matches!(last, Some(EngineEvent::Ended(_))), "{last:?}");
    let requests = mock.requests();
    let request = &requests[0];
    let names = match &request.tool_choice {
        ToolChoice::Auto => request.tools.iter().map(|t| t.name.clone()).collect(),
        ToolChoice::Allowed(names) => names.clone(),
        ToolChoice::None => Vec::new(),
        other => panic!("not a choice the loop makes: {other:?}"),
    };
    let system = request.system.clone().unwrap_or_default();
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
    (names, system)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_with_no_mode_runs_in_the_default_and_narrows_nothing() {
    let (names, system) = offered(Say::new("go")).await;
    assert!(names.iter().any(|n| n == "write_file"), "{names:?}");
    assert!(!system.contains("Mode:"), "{system}");
    // Naming the default changes nothing either.
    let (names, _) = offered(Say::new("go").with_mode("build")).await;
    assert!(names.iter().any(|n| n == "write_file"), "{names:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_declared_mode_narrows_the_tools_and_adds_its_words() {
    let (names, system) = offered(Say::new("go").with_mode("plan")).await;
    assert_eq!(
        names,
        ["read_file", "current_time"],
        "the clock is in every mode"
    );
    assert!(system.contains("propose, change nothing"), "{system}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_tier_still_caps_what_a_mode_allows() {
    let (names, _) = offered(
        Say::new("go")
            .with_mode("plan")
            .with_tier(AccessTier::Bypass),
    )
    .await;
    assert_eq!(
        names,
        ["read_file", "current_time"],
        "a wide tier does not widen a mode"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mode_the_folder_does_not_declare_is_refused_and_writes_nothing() {
    let (engine, mock) = engine(true).await;
    for name in ["ship", "Plan", " "] {
        let refused = engine
            .send(None, Say::new("go").with_mode(name))
            .await
            .expect_err("an undeclared mode");
        let EngineError::Invalid(why) = &refused else {
            panic!("expected Invalid, got {refused:?}");
        };
        assert!(why.starts_with("mode_not_offered"), "{why}");
        assert!(
            why.contains("build") && why.contains("plan"),
            "names the modes: {why}"
        );
    }
    assert!(mock.requests().is_empty(), "nothing reached the model");
    assert!(
        engine
            .list(Default::default())
            .await
            .unwrap()
            .items
            .is_empty(),
        "no run was written"
    );
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_with_no_modes_refuses_any_mode() {
    let (engine, mock) = engine(false).await;
    let refused = engine
        .send(None, Say::new("go").with_mode("plan"))
        .await
        .expect_err("no modes declared");
    assert!(
        matches!(&refused, EngineError::Invalid(why) if why.starts_with("mode_not_offered")),
        "{refused:?}"
    );
    assert!(mock.requests().is_empty());
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}
