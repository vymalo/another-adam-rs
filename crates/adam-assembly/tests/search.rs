//! `find_tools` (ADR 0066 amended, ADR 0115): an agent with `tools_loading: searchable` has one tool
//! that searches every group of its tools and loads the best matches, so the first request holds the
//! always-on tools and the loaders, and the model still knows what else it can have.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_assembly::{AgentDef, Assembly, FIND_TOOLS};
use adam_llm_agent::{Conversation, ToolSet, user_message};
use adam_model::{MockModel, ModelRequest, ToolCall};
use adam_runtime::RunView;
use serde_json::{Value, json};

const OWN: [&str; 6] = [
    "fetch",
    "show",
    "ui_catalog",
    "plan_work",
    "plan_check",
    "plan_add",
];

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

fn assembly(def: AgentDef, mock: &Arc<MockModel>) -> Assembly {
    def.bind(common::tools(&OWN))
        .unwrap()
        .model(mock.clone(), "m")
        .unwrap()
}

fn names(request: &ModelRequest) -> Vec<String> {
    request.tools.iter().map(|t| t.name.clone()).collect()
}

async fn run(mock: &Arc<MockModel>, assembly: &Assembly) -> (Vec<ModelRequest>, RunView) {
    let runtime = common::runtime(assembly);
    let run = runtime
        .start("root", user_message("help me"), None)
        .await
        .unwrap();
    let worker = common::spawn_worker(&runtime);
    let view = common::wait_done(&runtime, run).await;
    worker.stop().await;
    (mock.requests(), view)
}

fn searchable(mock: &Arc<MockModel>) -> Assembly {
    assembly(
        definition("tools_loading: searchable", "You are root."),
        mock,
    )
}

/// The first request of a searchable agent holds its always-on tool, the loaders of the groups and
/// `find_tools`: none of the screen's or the plan's tools.
#[tokio::test]
async fn a_searchable_agent_starts_with_the_always_on_tools_the_loaders_and_the_search() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let (requests, _) = run(&mock, &searchable(&mock)).await;
    let mut first = names(&requests[0]);
    first.sort();
    assert_eq!(
        first,
        [
            "current_time",
            "fetch",
            FIND_TOOLS,
            "load__group__plan",
            "load__group__screen",
        ]
    );
}

/// The description names the groups and what each is for, and never a tool of one or a count.
#[tokio::test]
async fn the_search_says_which_groups_it_can_find_and_none_of_their_tools() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let (requests, _) = run(&mock, &searchable(&mock)).await;
    let tool = requests[0]
        .tools
        .iter()
        .find(|tool| tool.name == FIND_TOOLS)
        .unwrap();
    for group in ["`plan`", "`screen`"] {
        assert!(tool.description.contains(group), "{}", tool.description);
    }
    for member in ["ui_catalog", "plan_work", "plan_check", "plan_add"] {
        assert!(!tool.description.contains(member), "{}", tool.description);
    }
}

/// A find loads the group, the next request is the one before it plus the group's tools at the end
/// (ADR 0044), and the result says what was added.
#[tokio::test]
async fn a_find_loads_the_matching_group_and_the_tools_array_only_grows_at_its_end() {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        FIND_TOOLS,
        json!({"query": "draw a table"}),
    )])
    .push_tool_calls(vec![call("c2", "show", json!({}))])
    .push_text("done");
    let (requests, view) = run(&mock, &searchable(&mock)).await;
    let (before, after) = (&requests[0], &requests[1]);
    assert_eq!(
        &after.tools[..before.tools.len()],
        &before.tools[..],
        "a suffix, never an insertion"
    );
    let added: Vec<String> = names(after)[before.tools.len()..].to_vec();
    assert_eq!(added, ["show", "ui_catalog"], "only the screen's tools");
    let text = format!("{:?}", requests[1].messages);
    assert!(
        text.contains("Loaded the groups below") && text.contains("`screen`"),
        "{text}"
    );
    let state: Conversation = serde_json::from_value(view.state).unwrap();
    assert_eq!(state.loaded.len(), 1, "{:?}", state.loaded);
    assert_eq!(state.loaded[0].loader, "load__group__screen");
}

/// A host that gives its agent a page reader beside the search (the desktop app's `web_fetch`) has both behind the `web`
/// group: neither is in the first request, one find loads both, at the end of the tools array.
#[tokio::test]
async fn the_web_group_holds_the_search_and_the_page_reader() {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        FIND_TOOLS,
        json!({"query": "read a web page", "limit": 1}),
    )])
    .push_text("done");
    let assembly = definition("tools_loading: searchable", "You are root.")
        .bind(common::tools(&["web_search", "web_fetch"]))
        .unwrap()
        .model(mock.clone(), "m")
        .unwrap();
    let (requests, _) = run(&mock, &assembly).await;
    let (before, after) = (names(&requests[0]), names(&requests[1]));
    for tool in ["web_search", "web_fetch"] {
        assert!(!before.iter().any(|name| name == tool), "{before:?}");
    }
    assert!(
        before.iter().any(|name| name == "load__group__web"),
        "{before:?}"
    );
    assert_eq!(
        after[before.len()..],
        ["web_search", "web_fetch"],
        "{after:?}"
    );
}

/// A query that matches nothing loads nothing and says which groups exist.
#[tokio::test]
async fn a_find_that_matches_nothing_says_which_groups_exist() {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("c1", FIND_TOOLS, json!({"query": "xyzzy"}))])
        .push_text("done");
    let (requests, view) = run(&mock, &searchable(&mock)).await;
    let text = format!("{:?}", requests[1].messages);
    assert!(
        text.contains("No group of tools matches")
            && text.contains("`plan`")
            && text.contains("`screen`"),
        "{text}"
    );
    assert_eq!(requests[1].tools, requests[0].tools, "nothing was loaded");
    let state: Conversation = serde_json::from_value(view.state).unwrap();
    assert!(state.loaded.is_empty());
}

/// One call loads at most the `limit` it is given, and never more than three groups.
#[tokio::test]
async fn a_find_loads_at_most_its_limit_of_groups() {
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call(
        "c1",
        FIND_TOOLS,
        json!({"query": "plan show table steps", "limit": 1}),
    )])
    .push_text("done");
    let (requests, view) = run(&mock, &searchable(&mock)).await;
    let state: Conversation = serde_json::from_value(view.state).unwrap();
    assert_eq!(state.loaded.len(), 1, "{:?}", state.loaded);
    assert_eq!(
        names(&requests[1]).len(),
        requests[0].tools.len() + state.loaded[0].tools.len()
    );
}

/// A built-in tool the agent's own instructions name stays in every request: the model is told to
/// call it, so it must be there.
#[tokio::test]
async fn a_tool_the_instructions_name_stays_on() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let assembly = assembly(
        definition(
            "tools_loading: searchable",
            "You are root. Call `show` to draw tables.",
        ),
        &mock,
    );
    let (requests, _) = run(&mock, &assembly).await;
    let first = names(&requests[0]);
    assert!(first.contains(&"show".to_owned()), "{first:?}");
    assert!(!first.contains(&"plan_work".to_owned()), "{first:?}");
}

/// A lazy agent (the default) has no search: nothing changes for a folder that does not ask.
#[tokio::test]
async fn a_lazy_agent_has_no_search() {
    let mock = Arc::new(MockModel::new());
    mock.push_text("done");
    let assembly = assembly(definition("", "You are root."), &mock);
    let (requests, _) = run(&mock, &assembly).await;
    assert!(!names(&requests[0]).contains(&FIND_TOOLS.to_owned()));
}

/// A tool of the folder called `find_tools` stops the load: the model would read one name for two.
#[test]
fn a_tool_called_find_tools_is_refused_on_a_searchable_agent() {
    let mock = Arc::new(MockModel::new());
    let result = definition("tools_loading: searchable", "You are root.").bind(
        ToolSet::new()
            .tool(common::stub(FIND_TOOLS))
            .tool(common::stub("show")),
    );
    let _ = mock;
    assert!(result.is_err());
}

/// The root's copy (`general`) searches the groups it has: not the helper tools.
#[test]
fn the_copy_of_a_searchable_root_has_the_search_but_not_the_helper_group() {
    let mock = Arc::new(MockModel::new());
    let (_dir, mut agents) = common::manifests(&[(
        "agent/instructions.md",
        &common::instructions("name: root\ntools_loading: searchable", "You are root."),
    )]);
    let assembly = AgentDef::from_manifest(agents.remove(0))
        .unwrap()
        .bind(common::tools(&OWN))
        .unwrap()
        .model(mock, "m")
        .unwrap();
    let root = assembly.info().iter().find(|i| i.name == "root").unwrap();
    assert!(
        root.tools.contains(&"load__group__helpers".to_owned()),
        "{:?}",
        root.tools
    );
    assert!(root.tools.contains(&FIND_TOOLS.to_owned()));
    let copy = assembly
        .info()
        .iter()
        .find(|i| i.name == "root/general")
        .unwrap();
    assert!(
        copy.tools.contains(&FIND_TOOLS.to_owned()),
        "{:?}",
        copy.tools
    );
    assert!(!copy.tools.contains(&"load__group__helpers".to_owned()));
}

/// A group whose only tools the person's access tier does not allow is not listed and not loaded:
/// at `plan`, a server whose one tool creates something does not exist for the model; at the
/// default tier it is found.
#[cfg(feature = "sessions")]
#[tokio::test]
async fn a_group_the_access_tier_does_not_allow_is_not_listed_or_loaded() {
    for (tier, found) in [(None, true), (Some("plan"), false)] {
        let mock = Arc::new(MockModel::new());
        mock.push_tool_calls(vec![call(
            "c1",
            FIND_TOOLS,
            json!({"query": "create a linear issue"}),
        )])
        .push_text("done");
        let assembly = common::def(&[
            (
                "agent/instructions.md",
                &common::instructions(
                    "name: root\ntools_loading: searchable\ntools: ['linear__*']",
                    "You are root.",
                ),
            ),
            (
                "agent/mcp.json",
                r#"{"mcpServers": {"linear": {"type": "http", "url": "https://mcp.example/linear", "tools": ["create_issue"]}}}"#,
            ),
        ])
        .mcp_tools("root", common::tools(&["linear__create_issue"]))
        .bind(ToolSet::new())
        .unwrap()
        .model(mock.clone(), "m")
        .unwrap();
        let runtime = common::runtime(&assembly);
        let mut first = user_message("help me");
        if let Some(tier) = tier {
            first.payload["context"] = json!({"vymalo.accessTier": {"tier": tier}});
        }
        let run = runtime.start("root", first, None).await.unwrap();
        let worker = common::spawn_worker(&runtime);
        let view = common::wait_done(&runtime, run).await;
        worker.stop().await;
        let state: Conversation = serde_json::from_value(view.state).unwrap();
        assert_eq!(
            !state.loaded.is_empty(),
            found,
            "tier {tier:?}: {:?}",
            state.loaded
        );
        let text = format!("{:?}", mock.requests()[1].messages);
        if !found {
            assert!(text.contains("No group of tools matches"), "{text}");
            assert!(
                !text.contains("`linear`"),
                "the group is not named at plan: {text}"
            );
        }
    }
}
