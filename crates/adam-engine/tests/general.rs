//! `general` in the embedded engine (ADR 0115): the agent of a folder that declares no subagent can
//! start a child session of itself, and the child is **never more** than the run that started it.
//!
//! The model of every case is one script that the parent and its child read in turn (the parent
//! waits for the child's first report, so the order is fixed). What is checked is where the engine
//! enforces it: a tool above the message's access tier is refused in the child, and a tool that waits
//! for the person's yes never runs without one, whatever the child's mode.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use adam_engine::adam_a2a::AccessTier;
use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::AgentDef;
use adam_engine::adam_core::MemoryStore;
use adam_engine::adam_llm_agent::{
    Decision as PluginDecision, FnTool, HookResult, HookedCall, Plugin, SESSION_TOOLS, ToolError,
    ToolOutput, ToolSet,
};
use adam_engine::adam_model::{
    DynModel, Message as ModelMessage, MockModel, ModelRequest, ToolCall,
};
use adam_engine::{Engine, EngineEvent, Say};
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(30);

const TOOLS: [&str; 3] = ["read_file", "write_file", "ship_it"];

/// The agent of a folder with an `instructions.md` and nothing else: no subagent declared.
fn agent(tools: &str) -> AgentDef {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("agent")).unwrap();
    std::fs::write(
        dir.path().join("agent/instructions.md"),
        format!("---\nname: chat\ndescription: Works.\ntools: [{tools}]\n---\nYou work.\n"),
    )
    .unwrap();
    AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .unwrap()
        .remove(0)
}

fn call(id: &str, name: &str, arguments: Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments,
        ..Default::default()
    }
}

/// The parent loads the group that holds the session tools: a root with only `general` has them
/// behind one loader, so its first request stays lean.
fn load_helpers() -> ToolCall {
    call("load", "load__group__helpers", json!({}))
}

/// The parent starts `general` and waits for its first report.
fn start_general(mode: &str) -> ToolCall {
    call(
        "start",
        "subagent_start",
        json!({
            "agent": "general",
            "description": "do it apart",
            "prompt": "Do the work.",
            "mode": mode,
            "wait": true,
        }),
    )
}

#[derive(Clone, Default)]
struct Runs {
    read: Arc<AtomicUsize>,
    write: Arc<AtomicUsize>,
    ship: Arc<AtomicUsize>,
}

fn counting(name: &'static str, runs: Arc<AtomicUsize>) -> FnTool {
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

fn names(request: &ModelRequest) -> Vec<&str> {
    request.tools.iter().map(|t| t.name.as_str()).collect()
}

/// The result the model was given for the call `id`, from `request`.
fn result_of(request: &ModelRequest, id: &str) -> (String, bool) {
    request
        .messages
        .iter()
        .find_map(|m| match m {
            ModelMessage::Tool {
                call_id,
                content,
                is_error,
                ..
            } if call_id == id => Some((content.clone(), *is_error)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no result for `{id}` in {:?}", request.messages))
}

async fn run_to_the_end(engine: &Engine, say: Say) {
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

/// The host tools and the script of the tier cases: the child calls all three, whatever the tier.
async fn tier_engine(runs: &Runs, mode: &str) -> (Engine, Arc<MockModel>) {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![load_helpers()])
        .push_tool_calls(vec![start_general(mode)])
        .push_tool_calls(
            TOOLS
                .iter()
                .map(|name| call(&format!("c-{name}"), name, json!({})))
                .collect(),
        )
        .push_text("child done")
        .push_text("parent done");
    let model: DynModel = mock.clone();
    let tools = ToolSet::new()
        .tool(counting("read_file", runs.read.clone()))
        .tool(counting("write_file", runs.write.clone()))
        .tool(counting("ship_it", runs.ship.clone()));
    let engine = Engine::builder(
        Arc::new(MemoryStore::new()),
        agent("read_file, write_file, ship_it"),
        model,
        "m",
    )
    .tools(tools)
    .start()
    .await
    .expect("the agent starts");
    (engine, mock)
}

fn ran(runs: &Runs) -> (usize, usize, usize) {
    (
        runs.read.load(SeqCst),
        runs.write.load(SeqCst),
        runs.ship.load(SeqCst),
    )
}

/// Invariants 1, 2 and 5: the root of a folder that declares no subagent is offered the session
/// tools; the child it starts is a copy of it, with the same instructions and the same host tools,
/// and with no session tool and no tool that belongs to the addressed agent only.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_folder_with_no_subagent_starts_a_copy_of_itself_that_cannot_start_one() {
    let runs = Runs::default();
    let (engine, mock) = tier_engine(&runs, "one_shot").await;
    run_to_the_end(&engine, Say::new("go")).await;
    let requests = mock.requests();
    assert_eq!(requests.len(), 5, "parent, parent, child, child, parent");
    // The first request has the loader and none of the six; the next, after the load, has them.
    assert!(names(&requests[0]).contains(&"load__group__helpers"));
    // The loader says in a line what it is for, so the model knows it can start a helper.
    let loader = requests[0]
        .tools
        .iter()
        .find(|tool| tool.name == "load__group__helpers")
        .unwrap();
    assert!(
        loader
            .description
            .contains("start a helper, a copy of yourself"),
        "{}",
        loader.description
    );
    for tool in SESSION_TOOLS {
        assert!(
            !names(&requests[0]).contains(&tool),
            "{:?}",
            names(&requests[0])
        );
    }
    let (parent, child) = (&requests[1], &requests[2]);
    for tool in SESSION_TOOLS {
        assert!(names(parent).contains(&tool), "{:?}", names(parent));
        assert!(!names(child).contains(&tool), "{:?}", names(child));
    }
    for tool in TOOLS {
        assert!(names(child).contains(&tool), "{:?}", names(child));
    }
    // The copy has the root's own tools, and nothing the root was not given.
    let own: Vec<&str> = names(parent)
        .into_iter()
        .filter(|name| !SESSION_TOOLS.contains(name) && *name != "load__group__helpers")
        .collect();
    assert_eq!(names(child), own);
    // The thread tools' `turn_output` ends the turn of the addressed agent and is a grant of that
    // message: neither the root of an embedded engine nor its child has it.
    assert!(!names(child).contains(&"turn_output"));
    let (instructions, guide) = (
        child.system.as_deref().unwrap_or_default(),
        parent.system.as_deref().unwrap_or_default(),
    );
    assert!(instructions.contains("You work."), "{instructions}");
    assert!(guide.contains("You work."), "{guide}");
    // The guide to the session tools is what the load says, not part of every request.
    assert!(!guide.contains("## Child sessions") && !instructions.contains("## Child sessions"));
    let (loaded, error) = result_of(parent, "load");
    assert!(
        !error && loaded.contains("`general`") && loaded.contains("subagent_start"),
        "{loaded}"
    );
    // The parent read the child's report.
    let (report, error) = result_of(&requests[4], "start");
    assert!(!error && report.contains("child done"), "{report}");
    // The helper list a host shows is the one target.
    let helpers: Vec<&str> = engine.helpers().iter().map(|h| h.name.as_str()).collect();
    assert_eq!(helpers, ["general"]);
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}

/// Invariant 3: the copy of a run under `plan` is refused the tools above it, as the run is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_copy_of_a_plan_run_is_refused_what_the_run_is_refused() {
    let runs = Runs::default();
    let (engine, mock) = tier_engine(&runs, "one_shot").await;
    run_to_the_end(&engine, Say::new("go").with_tier(AccessTier::Plan)).await;
    assert_eq!(ran(&runs), (1, 0, 0), "only the read ran");
    let child_answers = format!("{:?}", mock.requests()[3].messages);
    assert!(
        child_answers.contains("`write_file` needs the edits access tier")
            && child_answers.contains("`ship_it` needs the auto access tier")
            && child_answers.contains("this message is under plan"),
        "{child_answers}"
    );
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}

/// The same script under `auto` runs all three: the refusal above is the tier's, not the script's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_copy_of_an_auto_run_may_use_what_the_run_may() {
    let runs = Runs::default();
    let (engine, _mock) = tier_engine(&runs, "one_shot").await;
    run_to_the_end(&engine, Say::new("go").with_tier(AccessTier::Auto)).await;
    assert_eq!(ran(&runs), (1, 1, 1));
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}

/// The host's cap holds for the copy: a message that asks for `bypass` under a cap of `edits` is
/// under `edits`, and so is the child it starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_copy_keeps_to_the_hosts_cap() {
    let runs = Runs::default();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![load_helpers()])
        .push_tool_calls(vec![start_general("one_shot")])
        .push_tool_calls(
            TOOLS
                .iter()
                .map(|name| call(&format!("c-{name}"), name, json!({})))
                .collect(),
        )
        .push_text("child done")
        .push_text("parent done");
    let model: DynModel = mock.clone();
    let tools = ToolSet::new()
        .tool(counting("read_file", runs.read.clone()))
        .tool(counting("write_file", runs.write.clone()))
        .tool(counting("ship_it", runs.ship.clone()));
    let engine = Engine::builder(
        Arc::new(MemoryStore::new()),
        agent("read_file, write_file, ship_it"),
        model,
        "m",
    )
    .tools(tools)
    .max_access_tier(AccessTier::Edits)
    .start()
    .await
    .unwrap();
    run_to_the_end(&engine, Say::new("go").with_tier(AccessTier::Bypass)).await;
    assert_eq!(
        ran(&runs),
        (1, 1, 0),
        "the child is under the cap, as its parent"
    );
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}

// ---------------------------------------------------------------------------
// Invariant 4: a tool that waits for the person's yes
// ---------------------------------------------------------------------------

const QUESTION: &str = "may I write the file?";

/// The host's hook: asks the person before every call of `effect`.
struct AsksBeforeEffect(Arc<AtomicUsize>);

impl Plugin for AsksBeforeEffect {
    fn name(&self) -> &str {
        "asks"
    }

    fn before_tool(&self, call: &mut HookedCall<'_>) -> HookResult {
        if call.tool != "effect" {
            return Ok(PluginDecision::Continue);
        }
        self.0.fetch_add(1, SeqCst);
        Ok(PluginDecision::Ask(QUESTION.into()))
    }
}

struct Approvals {
    engine: Engine,
    mock: Arc<MockModel>,
    asked: Arc<AtomicUsize>,
    runs: Arc<AtomicUsize>,
}

/// An engine whose hook asks before `effect`; the child calls `effect` once, then answers.
async fn approvals(mode: &str) -> Approvals {
    let asked = Arc::new(AtomicUsize::new(0));
    let runs = Arc::new(AtomicUsize::new(0));
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![load_helpers()])
        .push_tool_calls(vec![start_general(mode)])
        .push_tool_calls(vec![call("c1", "effect", json!({"path": "notes.txt"}))])
        .push_text("child done")
        .push_text("parent done");
    let model: DynModel = mock.clone();
    let counted = runs.clone();
    let effect = FnTool::raw(
        "effect",
        "Write the file.",
        json!({"type": "object", "properties": {"path": {"type": "string"}}}),
        move |_ctx, _args| {
            let counted = counted.clone();
            async move {
                counted.fetch_add(1, SeqCst);
                Ok::<_, ToolError>(ToolOutput::text("written"))
            }
        },
    );
    let engine = Engine::builder(Arc::new(MemoryStore::new()), agent("effect"), model, "m")
        .tools(ToolSet::new().tool(effect))
        .plugin(AsksBeforeEffect(asked.clone()))
        .start()
        .await
        .unwrap();
    Approvals {
        engine,
        mock,
        asked,
        runs,
    }
}

/// The refusal the parent's model can act on: the helper says what it could not do.
const REFUSED: &str = "the main agent does this step";

/// A call that waits for the person's yes is refused **at once** in a copy, whatever its mode:
/// nothing shows a helper's question to the person, so a park would hold the parent for ever. The
/// run ends (`run_to_the_end` has a time limit, so a park fails the test), the call never ran, and
/// the child read why.
async fn refused_in_a_copy(mode: &str) {
    let rig = approvals(mode).await;
    run_to_the_end(&rig.engine, Say::new("write it")).await;
    assert_eq!(rig.runs.load(SeqCst), 0, "the call never ran ({mode})");
    assert_eq!(rig.asked.load(SeqCst), 1, "the hook was consulted ({mode})");
    let (answer, error) = result_of(&rig.mock.requests()[3], "c1");
    assert!(error && answer.contains(REFUSED), "{mode}: {answer}");
    assert!(!answer.contains("written"), "{mode}: {answer}");
    timeout(WAIT, rig.engine.shutdown()).await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_that_waits_for_a_yes_is_refused_at_once_in_a_one_shot_copy() {
    refused_in_a_copy("one_shot").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_that_waits_for_a_yes_is_refused_at_once_in_a_sealed_copy() {
    refused_in_a_copy("sealed").await;
}

/// The mode that lets the person write to a session does not make a helper's question visible.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_that_waits_for_a_yes_is_refused_at_once_in_an_open_copy_too() {
    refused_in_a_copy("open").await;
}

/// `questions` in a copy is refused the same way, and the parent goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_questions_tool_is_refused_in_a_copy() {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![load_helpers()])
        .push_tool_calls(vec![start_general("open")])
        .push_tool_calls(vec![call(
            "q1",
            "questions",
            json!({"questions": [{"kind": "text", "prompt": "Which colour?"}]}),
        )])
        .push_text("child done")
        .push_text("parent done");
    let model: DynModel = mock.clone();
    let engine = Engine::builder(Arc::new(MemoryStore::new()), agent("questions"), model, "m")
        .start()
        .await
        .unwrap();
    run_to_the_end(&engine, Say::new("ask")).await;
    let (answer, error) = result_of(&mock.requests()[3], "q1");
    assert!(error && answer.contains(REFUSED), "{answer}");
    timeout(WAIT, engine.shutdown()).await.unwrap().unwrap();
}
