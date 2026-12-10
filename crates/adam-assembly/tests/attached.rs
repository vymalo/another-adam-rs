//! The conversation's attached tools (`BoundDef::attached_tools`): a lean agent has them behind
//! the searchable loader `load__group__mine`, except the ones the source marks eager; an eager agent
//! has them all, as `tool_source` gives them (ADR 0066, slice S2).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_assembly::{ATTACHED_LOADER, Assembly, Error};
use adam_llm_agent::{
    Conversation, Listing, SourceCtx, ToolCtx, ToolError, ToolOutput, ToolSet, ToolSource,
    user_message,
};
use adam_model::{MockModel, ModelRequest, ToolCall, ToolSpec};
use adam_runtime::RunView;
use async_trait::async_trait;
use serde_json::{Value, json};

/// What a thread-tools endpoint would list: the answer tool and a web search the deployment
/// attaches by default (both eager), and two tools of a server a person attached.
struct Attached;

fn spec(name: &str, description: &str) -> ToolSpec {
    ToolSpec {
        name: name.to_owned(),
        description: description.to_owned(),
        parameters: json!({"type": "object", "properties": {}}),
    }
}

#[async_trait]
impl ToolSource for Attached {
    async fn specs(&self, ctx: &SourceCtx) -> Vec<ToolSpec> {
        self.listing(ctx).await.specs
    }
    async fn listing(&self, _ctx: &SourceCtx) -> Listing {
        Listing::new(vec![
            spec("turn_output", "Send the answer."),
            spec("websearch__search", "Search the web."),
            spec("linear__create_issue", "Create an issue in Linear."),
            spec(
                "linear__list_issues",
                "List the issues of a Linear project.",
            ),
        ])
        .with_eager("turn_output")
        .with_eager("websearch__search")
    }
    async fn call(
        &self,
        _ctx: &ToolCtx,
        name: &str,
        _args: Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        Some(Ok(ToolOutput::text(format!("{name}-out"))))
    }
}

fn call(id: &str, name: &str, arguments: Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments,
        ..Default::default()
    }
}

fn assembly(mock: &Arc<MockModel>, front: &str) -> Result<Assembly, Error> {
    common::def(&[(
        "agent/instructions.md",
        &common::instructions(&format!("name: root\n{front}"), "You are root."),
    )])
    .bind(ToolSet::new())?
    .attached_tools(Attached)
    .model(mock.clone(), "default")
}

fn names(request: &ModelRequest) -> Vec<String> {
    let mut names: Vec<String> = request.tools.iter().map(|t| t.name.clone()).collect();
    names.sort();
    names
}

async fn run_task(mock: &Arc<MockModel>, assembly: &Assembly) -> (Vec<ModelRequest>, RunView) {
    let runtime = common::runtime(assembly);
    let run = runtime
        .start("root", user_message("make a ticket"), None)
        .await
        .unwrap();
    let worker = common::spawn_worker(&runtime);
    let view = common::wait_done(&runtime, run).await;
    worker.stop().await;
    (mock.requests(), view)
}

#[tokio::test]
async fn a_lean_agent_starts_with_the_eager_tools_and_the_loader_and_loads_what_it_searches() {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        ATTACHED_LOADER,
        json!({"query": "create issue", "limit": 1}),
    )])
    .push_tool_calls(vec![call("c2", "linear__create_issue", json!({}))])
    .push_text("done");
    let (requests, view) = run_task(&mock, &assembly(&mock, "").unwrap()).await;
    assert_eq!(requests.len(), 3, "the load, the call and the answer");
    assert_eq!(
        names(&requests[0]),
        [
            "current_time",
            ATTACHED_LOADER,
            "turn_output",
            "websearch__search"
        ],
        "no tool of a person's server before the run loads it"
    );
    let all: Vec<String> = names(&requests[1]);
    assert!(
        all.iter().any(|n| n == "linear__create_issue")
            || format!("{:?}", requests[1].messages).contains("linear__create_issue"),
        "the loaded tool is offered from the next call: {all:?}"
    );
    assert!(
        !all.iter().any(|n| n == "linear__list_issues"),
        "only the page the load found: {all:?}"
    );
    let state: Conversation = serde_json::from_value(view.state.clone()).unwrap();
    let mine: Vec<&str> = state
        .loaded
        .iter()
        .filter(|one| one.loader == ATTACHED_LOADER)
        .flat_map(|one| one.tools.iter().map(String::as_str))
        .collect();
    assert_eq!(
        mine,
        ["linear__create_issue"],
        "the names are journaled, not the query"
    );
    assert!(state.removed_tools.is_empty(), "{:?}", state.removed_tools);
    let text = format!("{:?}", requests[2].messages);
    assert!(
        text.contains("linear__create_issue-out"),
        "the loaded tool ran: {text}"
    );
}

#[tokio::test]
async fn a_call_to_a_tool_the_run_did_not_load_is_refused_with_the_loader_named() {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("c1", "linear__list_issues", json!({}))])
        .push_text("done");
    let (requests, _) = run_task(&mock, &assembly(&mock, "").unwrap()).await;
    let refused = requests[1].messages.last().expect("the refusal").text();
    assert!(refused.contains(ATTACHED_LOADER), "{refused}");
    assert!(!refused.contains("linear__list_issues-out"), "{refused}");
}

#[tokio::test]
async fn an_eager_agent_has_every_attached_tool_and_no_loader() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let (requests, _) = run_task(&mock, &assembly(&mock, "tools_loading: eager").unwrap()).await;
    assert_eq!(
        names(&requests[0]),
        [
            "current_time",
            "linear__create_issue",
            "linear__list_issues",
            "turn_output",
            "websearch__search"
        ]
    );
}

#[tokio::test]
async fn a_searchable_agent_is_lean_like_a_lazy_one() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let (requests, _) = run_task(
        &mock,
        &assembly(&mock, "tools_loading: searchable").unwrap(),
    )
    .await;
    assert_eq!(
        names(&requests[0]),
        [
            "current_time",
            ATTACHED_LOADER,
            "turn_output",
            "websearch__search"
        ]
    );
}

#[test]
fn a_lean_agent_whose_own_loader_takes_the_name_is_refused() {
    let mock = Arc::new(MockModel::new());
    let mcp = r#"{"mcpServers": {
      "mine": {"type": "http", "url": "https://mcp.example/mine", "tools": ["search"],
               "when": {"keywords": ["mine"]}}
    }}"#;
    let refused = common::def(&[
        (
            "agent/instructions.md",
            &common::instructions("name: root\ntools: ['mine__*']", "You are root."),
        ),
        ("agent/mcp.json", mcp),
    ])
    .mcp_tools("root", common::tools(&["mine__search"]))
    .bind(ToolSet::new())
    .unwrap()
    .attached_tools(Attached)
    .model(mock, "default");
    match refused {
        Err(Error::ReservedLoaderName { tool, .. }) => assert_eq!(tool, ATTACHED_LOADER),
        other => panic!("expected the clash to be refused, got {:?}", other.err()),
    }
}
