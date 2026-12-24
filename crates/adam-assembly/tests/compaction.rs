//! `subagents/compaction.md` (ADR 0039, decision 5) from the folder to the model: the agent's own
//! words ask for the summary, nobody can start it as a subagent, and it takes the agent's vars.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_assembly::{AgentDef, Error};
use adam_llm_agent::{ToolSet, user_message};
use adam_model::{MockModel, ToolCall, ToolChoice};
use common::{instructions, manifests, runtime, spawn_worker, tools, wait_done};

fn folder(root: &str, compaction: &str) -> AgentDef {
    let (_dir, mut agents) = manifests(&[
        (
            "agent/instructions.md",
            &instructions(root, "You are the root."),
        ),
        (
            "agent/subagents/compaction.md",
            &instructions("description: d", compaction),
        ),
    ]);
    AgentDef::from_manifest(agents.remove(0)).unwrap()
}

/// The prompt is part of what an agent is, so a reload that changes only it is a change; the copy
/// of the root summarises as the root does; and a folder that declares nothing else still has
/// `general`.
#[test]
fn it_is_in_the_info_of_the_root_and_its_copy_and_is_no_agent() {
    let assembly = folder("name: coder", "Keep the invoices.")
        .bind(ToolSet::new())
        .unwrap()
        .model(Arc::new(MockModel::new()), "default")
        .unwrap();
    let info: Vec<_> = assembly
        .info()
        .iter()
        .map(|i| (i.name.as_str(), i.compaction_prompt.as_deref()))
        .collect();
    assert_eq!(
        info,
        [
            ("coder", Some("Keep the invoices.")),
            ("coder/general", Some("Keep the invoices.")),
        ]
    );
}

#[test]
fn it_takes_the_agents_vars() {
    let bound = folder("name: coder\nvars: {what: invoices}", "Keep the {{what}}.")
        .bind(ToolSet::new())
        .unwrap()
        .model(Arc::new(MockModel::new()), "default")
        .unwrap();
    assert_eq!(
        bound.info()[0].compaction_prompt.as_deref(),
        Some("Keep the invoices.")
    );
    let Err(Error::UnknownVar { origin, var, .. }) =
        folder("name: coder", "Keep the {{nope}}.").bind(ToolSet::new())
    else {
        panic!("an undeclared var is refused");
    };
    assert_eq!(var, "nope");
    assert!(
        origin.to_string().contains("subagents/compaction.md"),
        "{origin}"
    );
}

#[tokio::test]
async fn a_long_run_is_summarised_with_the_folders_prompt() {
    // Three calls of about 1,500 tokens each reach the 4,000 the folder allows.
    let mock = Arc::new(MockModel::new());
    for n in 0..3 {
        mock.push_tool_calls(vec![ToolCall {
            id: format!("c{n}"),
            name: "fetch".into(),
            arguments: serde_json::json!({"text": "x".repeat(6000)}),
            ..Default::default()
        }]);
    }
    mock.push_text("SUMMARY").push_text("done");
    let assembly = folder(
        "name: coder\ntools: [fetch]\nlimits: {max_history_tokens: 4000}",
        "Keep the invoices.",
    )
    // The six session tools `general` brings would fill most of so small a budget.
    .without_general()
    .bind(tools(&["fetch"]))
    .unwrap()
    .model(mock.clone(), "default")
    .unwrap();
    let rt = runtime(&assembly);
    let worker = spawn_worker(&rt);
    let run = rt.start("coder", user_message("go"), None).await.unwrap();
    wait_done(&rt, run).await;
    worker.stop().await;
    let asked: Vec<String> = mock
        .requests()
        .iter()
        .filter(|r| r.tool_choice == ToolChoice::None)
        .map(|r| r.messages.last().unwrap().text())
        .collect();
    assert_eq!(asked, ["Keep the invoices."]);
}
