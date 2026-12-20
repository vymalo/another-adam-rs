//! The `resources/v1` scenarios (ADR 0117): an engine's pools, said as the served extension says them.
//!
//! The steps run the real engine over the real local admission, then the mapping of
//! `adam-a2a-runtime` that the served stream uses.

#![allow(clippy::expect_used)] // a step asserts, so it panics on what it cannot find

use std::sync::Arc;

use adam_a2a_runtime::{Resources, resources_report};
use adam_admission_local::LocalAdmission;
use adam_budget::{Ask, Budget, DynAdmission, Permit, Pool};
use adam_engine::Engine;
use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::AgentDef;
use adam_engine::adam_core::MemoryStore;
use adam_engine::adam_model::{DynModel, MockModel};
use cucumber::step::{Collection, Context};
use futures::future::LocalBoxFuture;
use regex::Regex;
use serde_json::Value;

use crate::world::ScenarioWorld;

/// The state of one `resources/v1` scenario.
#[derive(Default)]
pub struct Rig {
    engine: Option<Engine>,
    admission: Option<DynAdmission>,
    held: Vec<Permit>,
    report: Option<Value>,
    resources: Option<Resources>,
}

impl std::fmt::Debug for Rig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rig").finish_non_exhaustive()
    }
}

fn capture<'a>(ctx: &'a Context, name: &str) -> &'a str {
    ctx.matches
        .iter()
        .find(|(n, _)| n.as_deref() == Some(name))
        .map(|(_, v)| v.as_str())
        .unwrap_or_else(|| panic!("the step has no capture named {name:?}"))
}

fn number(ctx: &Context, name: &str) -> u64 {
    capture(ctx, name).parse().expect("a number")
}

fn agent() -> AgentDef {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("agent/instructions.md");
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
    std::fs::write(
        path,
        "---\nname: chat\ndescription: Works.\n---\nYou work.\n",
    )
    .expect("a file");
    AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .expect("the folder loads")
        .remove(0)
}

async fn start(admission: Option<DynAdmission>) -> Engine {
    let model: DynModel = Arc::new(MockModel::new());
    let mut builder = Engine::builder(Arc::new(MemoryStore::new()), agent(), model, "m");
    if let Some(admission) = admission {
        builder = builder.admission(admission);
    }
    builder.start().await.expect("the agent starts")
}

fn engine_with_limits<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let budget = Budget::builder()
            .model_calls(u32::try_from(number(&ctx, "models")).expect("a count"))
            .tool_calls(u32::try_from(number(&ctx, "tools")).expect("a count"))
            .build();
        let admission: DynAdmission = Arc::new(LocalAdmission::new(budget));
        world.resources.engine = Some(start(Some(Arc::clone(&admission))).await);
        world.resources.admission = Some(admission);
    })
}

fn engine_without_admission<'a>(
    world: &'a mut ScenarioWorld,
    _ctx: Context,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move { world.resources.engine = Some(start(None).await) })
}

fn a_tool_call_holds_a_seat<'a>(
    world: &'a mut ScenarioWorld,
    _ctx: Context,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let admission = world
            .resources
            .admission
            .as_ref()
            .expect("a Given step gave the engine an admission");
        let permit = admission
            .admit(Ask::new(Pool::ToolCalls, "one conversation"))
            .await
            .expect("a seat");
        world.resources.held.push(permit);
    })
}

fn read_report<'a>(world: &'a mut ScenarioWorld, _ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let engine = world.resources.engine.as_ref().expect("an engine");
        // The engine's own report, mapped by the function the served stream uses.
        world.resources.report = Some(resources_report(engine.resources().usage()));
    })
}

fn pool<'a>(rig: &'a Rig, name: &str) -> &'a Value {
    let report = rig.report.as_ref().expect("the report was read");
    report["pools"]
        .get(name)
        .unwrap_or_else(|| panic!("the report lists {name}: {report}"))
}

fn limit_and_holds<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let line = pool(&world.resources, capture(&ctx, "pool"));
        assert_eq!(line["limit"], number(&ctx, "limit"), "{line}");
        assert_eq!(line["inUse"], number(&ctx, "held"), "{line}");
        assert_eq!(line["waiting"], 0, "{line}");
    })
}

fn no_limit<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let line = pool(&world.resources, capture(&ctx, "pool"));
        assert!(line["limit"].is_null(), "null, never 0: {line}");
    })
}

fn no_device<'a>(world: &'a mut ScenarioWorld, _ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let report = world
            .resources
            .report
            .as_ref()
            .expect("the report was read");
        assert!(report.get("device").is_none(), "{report}");
    })
}

fn lists_pools<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let report = world
            .resources
            .report
            .as_ref()
            .expect("the report was read");
        let mut keys: Vec<&str> = report["pools"]
            .as_object()
            .expect("pools")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        let mut expected = [
            "commandMemory",
            "git",
            "mcpServers",
            "modelCalls",
            "processes",
            "runs",
            "toolCalls",
        ];
        expected.sort_unstable();
        assert_eq!(keys.len() as u64, number(&ctx, "n"));
        assert_eq!(keys, expected);
    })
}

fn names_callers<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let named = [capture(&ctx, "first"), capture(&ctx, "second")].map(str::to_owned);
        world.resources.resources = Some(Resources::new(Arc::new(|| None), named));
    })
}

fn names_nobody<'a>(world: &'a mut ScenarioWorld, _ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        world.resources.resources = Some(Resources::new(Arc::new(|| None), []));
    })
}

fn sent<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let resources = world.resources.resources.as_ref().expect("a deployment");
        assert!(resources.sends_to(capture(&ctx, "who")));
    })
}

fn not_sent<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let resources = world.resources.resources.as_ref().expect("a deployment");
        assert!(!resources.sends_to(capture(&ctx, "who")));
    })
}

/// The steps of the `resources` area.
pub fn register(collection: Collection<ScenarioWorld>) -> Collection<ScenarioWorld> {
    let re = |pattern: &str| {
        Regex::new(pattern).unwrap_or_else(|e| panic!("bad step pattern {pattern}: {e}"))
    };
    collection
        .given(
            None,
            re(r"^an engine whose process admits (?<models>\d+) model calls and (?<tools>\d+) tool calls$"),
            engine_with_limits,
        )
        .given(None, re(r"^an engine with no admission$"), engine_without_admission)
        .given(None, re(r"^a tool call holds a seat$"), a_tool_call_holds_a_seat)
        .when(None, re(r"^the served resource report is read$"), read_report)
        .then(
            None,
            re(r#"^the served report says "(?<pool>[A-Za-z]+)" has limit (?<limit>\d+) and holds (?<held>\d+)$"#),
            limit_and_holds,
        )
        .then(
            None,
            re(r#"^the served report says "(?<pool>[A-Za-z]+)" has no limit$"#),
            no_limit,
        )
        .then(None, re(r"^the served report names no device$"), no_device)
        .then(
            None,
            re(r"^the served report lists the (?<n>\d+) pools by their camel case names$"),
            lists_pools,
        )
        .given(
            None,
            re(r#"^a deployment that names the callers "(?<first>[a-z0-9-]+)" and "(?<second>[a-z0-9-]+)"$"#),
            names_callers,
        )
        .given(None, re(r"^a deployment that names no caller$"), names_nobody)
        .then(None, re(r#"^"(?<who>[a-z0-9-]+)" is sent the report$"#), sent)
        .then(None, re(r#"^"(?<who>[a-z0-9-]+)" is not sent the report$"#), not_sent)
}
