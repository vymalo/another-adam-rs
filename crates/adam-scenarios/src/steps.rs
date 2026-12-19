//! Step definitions. Steps use real crates; a step that asserts only what it just set is a tautology
//! and does not belong here.
//!
//! They are registered by hand, with a regex and a function, not with `#[given]`: those attributes
//! expand to `std::sync::LazyLock`, which ADR 0101 bans. Name a capture group `(?<name>..)` and read
//! it with `capture`.

#![allow(clippy::expect_used)] // a step asserts, so it panics on what it cannot find

use std::sync::Arc;
use std::time::Duration;

use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::AgentDef;
use adam_engine::adam_core::MemoryStore;
use adam_engine::adam_llm_agent::{FnTool, ToolError, ToolOutput, ToolSet};
use adam_engine::adam_model::{DynModel, MockModel, ToolChoice};
use adam_engine::{Engine, EngineError, EngineEvent, Say};
use adam_error::ErrorClass;
use cucumber::step::{Collection, Context};
use futures::StreamExt;
use futures::future::LocalBoxFuture;
use regex::Regex;
use serde_json::json;

use crate::world::{EngineRun, ScenarioWorld};

/// How long a scenario waits for a run to end. A hang fails.
const WAIT: Duration = Duration::from_secs(20);

fn class_named(name: &str) -> ErrorClass {
    match name {
        "Transient" => ErrorClass::Transient,
        "RateLimited" => ErrorClass::RateLimited,
        "Conflict" => ErrorClass::Conflict,
        "Invalid" => ErrorClass::Invalid,
        "NotFound" => ErrorClass::NotFound,
        "Rejected" => ErrorClass::Rejected,
        "Unauthenticated" => ErrorClass::Unauthenticated,
        "Unsupported" => ErrorClass::Unsupported,
        "Corrupt" => ErrorClass::Corrupt,
        "Internal" => ErrorClass::Internal,
        other => panic!("no error class named {other:?}"),
    }
}

fn yes_no(word: &str) -> bool {
    match word {
        "yes" => true,
        "no" => false,
        other => panic!("expected \"yes\" or \"no\", got {other:?}"),
    }
}

fn capture<'a>(ctx: &'a Context, name: &str) -> &'a str {
    ctx.matches
        .iter()
        .find(|(n, _)| n.as_deref() == Some(name))
        .map(|(_, v)| v.as_str())
        .unwrap_or_else(|| panic!("the step has no capture named {name:?}"))
}

fn class(world: &ScenarioWorld) -> ErrorClass {
    world
        .class
        .unwrap_or_else(|| panic!("a Given step sets the class first"))
}

fn an_error_of_class<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move { world.class = Some(class_named(capture(&ctx, "class"))) })
}

fn retrying_is<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(
        async move { assert_eq!(class(world).is_retryable(), yes_no(capture(&ctx, "answer"))) },
    )
}

fn alerting_is<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(
        async move { assert_eq!(class(world).should_alert(), yes_no(capture(&ctx, "answer"))) },
    )
}

fn is_permanent<'a>(world: &'a mut ScenarioWorld, _ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move { assert!(class(world).is_permanent()) })
}

/// A folder with the modes `build` (the default, inert) and `plan` (reads, with words).
fn folder_with_modes() -> AgentDef {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let files = [
        (
            "agent/instructions.md",
            "---\nname: chat\ndescription: Works.\ntools: [read_file, write_file]\n---\nYou work.\n",
        ),
        (
            "agent/modes/build.md",
            "---\ndescription: Changes things.\ndefault: true\n---\n",
        ),
        (
            "agent/modes/plan.md",
            "---\ndescription: Reads and proposes.\ntools: [read_file]\n---\nPlan mode: propose, change nothing.\n",
        ),
    ];
    for (path, text) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
        std::fs::write(path, text).expect("a file");
    }
    AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .expect("the folder loads")
        .remove(0)
}

fn host_tool(name: &'static str) -> FnTool {
    FnTool::raw(
        name,
        "A host tool.",
        json!({"type": "object", "properties": {}}),
        |_ctx, _args| async { Ok::<_, ToolError>(ToolOutput::text("done")) },
    )
}

fn engine_with_modes<'a>(world: &'a mut ScenarioWorld, _ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let model = Arc::new(MockModel::new());
        model.push_text("done");
        let dyn_model: DynModel = model.clone();
        let tools = ToolSet::new()
            .tool(host_tool("read_file"))
            .tool(host_tool("write_file"));
        let engine = Engine::builder(
            Arc::new(MemoryStore::new()),
            folder_with_modes(),
            dyn_model,
            "m",
        )
        .tools(tools)
        .start()
        .await
        .expect("the agent starts");
        world.engine = Some(EngineRun {
            engine,
            model,
            sent: None,
        });
    })
}

/// The message for `text`, with `mode` when the scenario names one.
fn say(text: &str, mode: Option<&str>) -> Say {
    let say = Say::new(text);
    match mode {
        Some(mode) => say.with_mode(mode),
        None => say,
    }
}

/// Sends `say` and, when the engine takes it, waits for the run to end.
async fn send(run: &mut EngineRun, say: Say) {
    run.sent = Some(match run.engine.send(None, say).await {
        Err(refused) => Err(refused),
        Ok(turn) => {
            let mut events = run.engine.events(turn.run).await.expect("the run's events");
            let mut ended = false;
            while let Ok(Some(event)) = tokio::time::timeout(WAIT, events.next()).await {
                ended = matches!(event.expect("an event"), EngineEvent::Ended(_));
            }
            assert!(ended, "the run ends");
            Ok(())
        }
    });
}

fn the_engine(world: &mut ScenarioWorld) -> &mut EngineRun {
    world
        .engine
        .as_mut()
        .unwrap_or_else(|| panic!("a Given step starts the engine first"))
}

fn says_with_mode<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let message = say(capture(&ctx, "text"), Some(capture(&ctx, "mode")));
        send(the_engine(world), message).await;
    })
}

fn says_with_no_mode<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let message = say(capture(&ctx, "text"), None);
        send(the_engine(world), message).await;
    })
}

/// The tools the model may call in its first request: the whole array unless the run narrowed it.
fn offered(run: &EngineRun) -> Vec<String> {
    let requests = run.model.requests();
    let request = requests.first().expect("the model got a request");
    match &request.tool_choice {
        ToolChoice::Auto => request.tools.iter().map(|t| t.name.clone()).collect(),
        ToolChoice::Allowed(names) => names.clone(),
        ToolChoice::None => Vec::new(),
        other => panic!("not a choice the loop makes: {other:?}"),
    }
}

fn is_offered<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let tool = capture(&ctx, "tool");
        let names = offered(the_engine(world));
        assert!(
            names.iter().any(|n| n == tool),
            "{tool} is offered: {names:?}"
        );
    })
}

fn is_not_offered<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let tool = capture(&ctx, "tool");
        let names = offered(the_engine(world));
        assert!(
            !names.iter().any(|n| n == tool),
            "{tool} is withheld: {names:?}"
        );
    })
}

fn prompt_holds<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let words = capture(&ctx, "words");
        let requests = the_engine(world).model.requests();
        let system = requests
            .first()
            .and_then(|r| r.system.clone())
            .unwrap_or_default();
        assert!(
            system.contains(words),
            "the prompt holds {words:?}: {system}"
        );
    })
}

fn engine_refuses<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let code = capture(&ctx, "code");
        match &the_engine(world).sent {
            Some(Err(EngineError::Invalid(why))) => {
                assert!(why.starts_with(code), "the sentence begins {code:?}: {why}");
            }
            other => panic!("expected an Invalid refusal naming {code:?}, got {other:?}"),
        }
    })
}

fn no_request<'a>(world: &'a mut ScenarioWorld, _ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let requests = the_engine(world).model.requests();
        assert!(
            requests.is_empty(),
            "nothing reached the model: {requests:?}"
        );
    })
}

/// Every step of every feature.
pub fn collection() -> Collection<ScenarioWorld> {
    let re = |pattern: &str| {
        Regex::new(pattern).unwrap_or_else(|e| panic!("bad step pattern {pattern}: {e}"))
    };
    let collection = Collection::new()
        .given(
            None,
            re(r#"^an error of class "(?<class>[A-Za-z]+)"$"#),
            an_error_of_class,
        )
        .then(
            None,
            re(r#"^retrying is "(?<answer>[a-z]+)"$"#),
            retrying_is,
        )
        .then(
            None,
            re(r#"^alerting an operator is "(?<answer>[a-z]+)"$"#),
            alerting_is,
        )
        .then(None, re(r"^the error is permanent$"), is_permanent)
        .given(
            None,
            re(r#"^an engine whose agent folder declares the modes "build" and "plan"$"#),
            engine_with_modes,
        )
        .when(
            None,
            re(r#"^the person says "(?<text>[^"]*)" with the mode "(?<mode>[^"]*)"$"#),
            says_with_mode,
        )
        .when(
            None,
            re(r#"^the person says "(?<text>[^"]*)" with no mode$"#),
            says_with_no_mode,
        )
        .then(
            None,
            re(r#"^the model is offered "(?<tool>[a-z_]+)"$"#),
            is_offered,
        )
        .then(
            None,
            re(r#"^the model is not offered "(?<tool>[a-z_]+)"$"#),
            is_not_offered,
        )
        .then(
            None,
            re(r#"^the prompt holds "(?<words>[^"]+)"$"#),
            prompt_holds,
        )
        .then(
            None,
            re(r#"^the engine refuses with "(?<code>[a-z_]+)"$"#),
            engine_refuses,
        )
        .then(None, re(r"^the model got no request$"), no_request);
    #[cfg(windows)]
    let collection = crate::confine::register(collection);
    crate::resources::register(crate::uploads::register(collection))
}
