//! `general` in the embedded engine (ADR 0115): the agent of a folder that declares no subagent can
//! start a child session of itself, and the child is **never more** than the run that started it.
//!
//! The model of every case is one script that the parent and its child read in turn (the parent
//! waits for the child's first report, so the order is fixed). What is checked is where the engine
//! enforces it: a tool above the message's access tier is refused in the child, and a tool that waits
//! for the person's yes never runs without one, whatever the child's mode.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use adam_engine::adam_a2a::AccessTier;
use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::AgentDef;
use adam_engine::adam_core::{MemoryStore, RunId};
use adam_engine::adam_llm_agent::{
    Decision as PluginDecision, FnTool, HookResult, HookedCall, Plugin, SESSION_TOOLS, ToolError,
    ToolOutput, ToolSet,
};
use adam_engine::adam_model::{
    DynModel, Message as ModelMessage, MockModel, ModelRequest, ToolCall,
};
use adam_engine::{Decision, Engine, EngineEvent, RunInfo, RunState, Say};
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
    mock.push_tool_calls(vec![start_general(mode)])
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
    assert_eq!(requests.len(), 4, "parent, child, child, parent");
    let (parent, child) = (&requests[0], &requests[1]);
    for tool in SESSION_TOOLS {
        assert!(names(parent).contains(&tool), "{:?}", names(parent));
        assert!(!names(child).contains(&tool), "{:?}", names(child));
    }
    for tool in TOOLS {
        assert!(names(child).contains(&tool), "{:?}", names(child));
    }
    // The engine's own tools of the screen are the root's, so the copy's.
    assert!(names(child).contains(&"questions") && names(parent).contains(&"questions"));
    // The thread tools' `turn_output` ends the turn of the addressed agent and is a grant of that
    // message: neither the root of an embedded engine nor its child has it.
    assert!(!names(child).contains(&"turn_output"));
    let (instructions, guide) = (
        child.system.as_deref().unwrap_or_default(),
        parent.system.as_deref().unwrap_or_default(),
    );
    assert!(instructions.contains("You work."), "{instructions}");
    assert!(guide.contains("You work."), "{guide}");
    assert!(guide.contains("`general`") && !instructions.contains("## Child sessions"));
    // The parent read the child's report.
    let (report, error) = result_of(&requests[3], "start");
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
    let child_answers = format!("{:?}", mock.requests()[2].messages);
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
    mock.push_tool_calls(vec![start_general("one_shot")])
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
    mock.push_tool_calls(vec![start_general(mode)])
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

/// A one-shot child cannot be answered, so the call that asks is refused and never runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_that_waits_for_a_yes_is_refused_in_a_one_shot_copy() {
    let rig = approvals("one_shot").await;
    run_to_the_end(&rig.engine, Say::new("write it")).await;
    assert_eq!(rig.runs.load(SeqCst), 0, "the call never ran");
    assert_eq!(rig.asked.load(SeqCst), 1, "the hook was consulted");
    let (answer, error) = result_of(&rig.mock.requests()[2], "c1");
    assert!(error && answer.contains(QUESTION), "{answer}");
    assert!(!answer.contains("written"), "{answer}");
    timeout(WAIT, rig.engine.shutdown()).await.unwrap().unwrap();
}

/// The same for a sealed one: the person cannot write to it, so nobody could answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_call_that_waits_for_a_yes_is_refused_in_a_sealed_copy() {
    let rig = approvals("sealed").await;
    run_to_the_end(&rig.engine, Say::new("write it")).await;
    assert_eq!(rig.runs.load(SeqCst), 0, "the call never ran");
    let (answer, error) = result_of(&rig.mock.requests()[2], "c1");
    assert!(error && answer.contains(QUESTION), "{answer}");
    timeout(WAIT, rig.engine.shutdown()).await.unwrap().unwrap();
}

/// An `open` copy is one the person sees and may write to, so its question reaches them: the
/// host's `approve` on the child's run is the yes, and the call runs once, after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_question_of_an_open_copy_reaches_the_person_and_a_yes_runs_the_call_once() {
    let rig = approvals("open").await;
    let turn = rig.engine.send(None, Say::new("write it")).await.unwrap();
    // The child run, once it asks.
    let child: RunInfo = timeout(WAIT, async {
        let seen = Cell::new(None);
        loop {
            let sessions = rig.engine.sessions(&turn.conversation).await.unwrap();
            if let Some(run) = sessions.iter().find_map(|s| s.latest) {
                let info = rig.engine.get(run).await.unwrap().expect("the run");
                if info.state == RunState::AwaitingApproval {
                    return info;
                }
                seen.set(Some(info));
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the child's call is waiting for the person");
    assert_eq!(rig.runs.load(SeqCst), 0, "nothing ran before the yes");
    assert_ne!(child.run, turn.run, "the question is the child's");
    rig.engine
        .approve(child.run, "c1", Decision::Approve)
        .await
        .unwrap();
    // The parent finishes when the child has reported.
    timeout(WAIT, async {
        loop {
            let info = rig.engine.get(turn.run).await.unwrap().expect("the run");
            if info.state == RunState::Done {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the parent is done");
    assert_eq!(rig.runs.load(SeqCst), 1, "the call ran once, after the yes");
    let _: RunId = child.run;
    timeout(WAIT, rig.engine.shutdown()).await.unwrap().unwrap();
}

/// A refusal of the person is the child's answer too: the call never runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_no_to_the_question_of_an_open_copy_leaves_the_call_unrun() {
    let rig = approvals("open").await;
    let turn = rig.engine.send(None, Say::new("write it")).await.unwrap();
    let child = timeout(WAIT, async {
        loop {
            let sessions = rig.engine.sessions(&turn.conversation).await.unwrap();
            if let Some(run) = sessions.iter().find_map(|s| s.latest)
                && rig
                    .engine
                    .get(run)
                    .await
                    .unwrap()
                    .is_some_and(|i| i.state == RunState::AwaitingApproval)
            {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the child's call is waiting for the person");
    rig.engine
        .approve(child, "c1", Decision::refuse_because("not that file"))
        .await
        .unwrap();
    timeout(WAIT, async {
        loop {
            let info = rig.engine.get(turn.run).await.unwrap().expect("the run");
            if info.state == RunState::Done {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the parent is done");
    assert_eq!(rig.runs.load(SeqCst), 0);
    timeout(WAIT, rig.engine.shutdown()).await.unwrap().unwrap();
}
