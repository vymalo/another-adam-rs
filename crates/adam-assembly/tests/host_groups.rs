//! Groups the host defines (`AgentDef::tool_group`): a host with tools of its own (a browser, a
//! file manager) has them behind a loader of its own, as the built-in groups are, and the first
//! request of a `searchable` agent holds the loader and none of the members.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_assembly::{AgentDef, Assembly, Error, FIND_TOOLS};
use adam_llm_agent::user_message;
use adam_model::{MockModel, ModelRequest, ToolCall};
use serde_json::{Value, json};

const OWN: [&str; 4] = ["notes", "page_open", "page_read", "page_click"];

fn call(id: &str, name: &str, args: Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: args,
        ..Default::default()
    }
}

fn definition(front: &str, body: &str) -> AgentDef {
    common::def(&[(
        "agent/instructions.md",
        &common::instructions(&format!("name: root\n{front}"), body),
    )])
}

fn browser(def: AgentDef) -> AgentDef {
    def.tool_group(
        "browser",
        "open, read and click a page in the person's browser",
        vec!["page_open".into(), "page_read".into(), "page_click".into()],
    )
}

fn names(request: &ModelRequest) -> Vec<String> {
    request.tools.iter().map(|t| t.name.clone()).collect()
}

async fn run(mock: &Arc<MockModel>, assembly: &Assembly) -> Vec<ModelRequest> {
    let runtime = common::runtime(assembly);
    let run = runtime
        .start("root", user_message("help me"), None)
        .await
        .unwrap();
    let worker = common::spawn_worker(&runtime);
    common::wait_done(&runtime, run).await;
    worker.stop().await;
    mock.requests()
}

fn bind(def: AgentDef, mock: &Arc<MockModel>) -> Assembly {
    def.bind(common::tools(&OWN))
        .unwrap()
        .model(mock.clone(), "m")
        .unwrap()
}

/// The group's tools are not in the first request, its loader is, and `find_tools` loads them at
/// the end of the array.
#[tokio::test]
async fn a_host_group_is_a_loader_and_a_find_loads_its_members_at_the_end() {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        FIND_TOOLS,
        json!({"query": "click a page in the browser", "limit": 3}),
    )])
    .push_text("done");
    let def = browser(definition("tools_loading: searchable", "You are root."));
    let requests = run(&mock, &bind(def, &mock)).await;
    let (before, after) = (names(&requests[0]), names(&requests[1]));
    for member in ["page_open", "page_read", "page_click"] {
        assert!(!before.iter().any(|n| n == member), "{before:?}");
    }
    assert!(before.iter().any(|n| n == "notes"), "{before:?}");
    assert!(
        before.iter().any(|n| n == "load__group__browser"),
        "{before:?}"
    );
    assert_eq!(
        &after[..before.len()],
        &before[..],
        "a suffix, never an insertion"
    );
    assert_eq!(
        after[before.len()..],
        ["page_open", "page_read", "page_click"],
        "{after:?}"
    );
}

/// The loader itself loads the group.
#[tokio::test]
async fn the_loader_of_a_host_group_loads_its_members() {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("c1", "load__group__browser", json!({}))])
        .push_text("done");
    let def = browser(definition("tools_loading: searchable", "You are root."));
    let requests = run(&mock, &bind(def, &mock)).await;
    let (before, after) = (names(&requests[0]), names(&requests[1]));
    assert_eq!(
        after[before.len()..],
        ["page_open", "page_read", "page_click"],
        "{after:?}"
    );
}

/// The host chose the group: a member the instructions name still waits for its load (a built-in
/// group's tool that the instructions name does not).
#[tokio::test]
async fn a_member_the_instructions_name_is_still_loaded_on_demand() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let def = browser(definition(
        "tools_loading: searchable",
        "You are root. Read pages with `page_read`.",
    ));
    let requests = run(&mock, &bind(def, &mock)).await;
    assert!(!names(&requests[0]).iter().any(|n| n == "page_read"));
}

/// A group whose members the agent does not have is not made: no loader, no empty group.
#[tokio::test]
async fn a_host_group_with_no_member_the_agent_has_makes_no_loader() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let def = definition("tools_loading: searchable", "You are root.").tool_group(
        "ghost",
        "tools nobody gave",
        vec!["nothing_here".into()],
    );
    let requests = run(&mock, &bind(def, &mock)).await;
    assert!(
        !names(&requests[0])
            .iter()
            .any(|n| n == "load__group__ghost"),
        "{:?}",
        names(&requests[0])
    );
}

/// A lazy agent does not group the host's tools: they are in every request, as before.
#[tokio::test]
async fn a_lazy_agent_offers_a_host_groups_tools_in_every_request() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let def = browser(definition("tools_loading: lazy", "You are root."));
    let requests = run(&mock, &bind(def, &mock)).await;
    let first = names(&requests[0]);
    assert!(first.iter().any(|n| n == "page_open"), "{first:?}");
    assert!(
        !first.iter().any(|n| n == "load__group__browser"),
        "{first:?}"
    );
}

/// A name a built-in group has, and a tool in two groups, are refused at bind.
#[test]
fn a_group_named_like_another_or_sharing_a_tool_is_refused() {
    let same = definition("tools_loading: searchable", "You are root.")
        .tool_group("plan", "again", vec!["page_open".into()])
        .bind(common::tools(&["plan_work", "page_open"]));
    assert!(matches!(same, Err(Error::GroupName { .. })), "{same:?}");
    let twice = browser(definition("tools_loading: searchable", "You are root."))
        .tool_group("more", "again", vec!["page_read".into()])
        .bind(common::tools(&OWN));
    assert!(
        matches!(twice, Err(Error::GroupOverlap { .. })),
        "{twice:?}"
    );
    let shady = definition("tools_loading: searchable", "You are root.")
        .tool_group("Bad Name", "x", vec!["page_open".into()])
        .bind(common::tools(&OWN));
    assert!(matches!(shady, Err(Error::GroupName { .. })), "{shady:?}");
}
