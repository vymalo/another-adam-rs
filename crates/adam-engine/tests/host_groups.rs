//! Groups the host defines on the engine (`EngineBuilder::tool_group`, `tool_group_of`): the host's
//! own tools, and the local agent's file tools, wait behind a loader in a `searchable` agent's
//! first request, and one load adds them at the end of the tools array.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::AgentDef;
use adam_engine::adam_core::{DynStore, MemoryStore, RunId};
use adam_engine::adam_llm_agent::{FnTool, ToolError, ToolOutput, ToolSet};
use adam_engine::adam_model::{DynModel, MockModel, ToolCall};
use adam_engine::{Engine, RunState, Say};
use serde_json::json;
use tokio::time::timeout;

fn agent() -> AgentDef {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("agent")).unwrap();
    std::fs::write(
        dir.path().join("agent/instructions.md"),
        "---\nname: grouped\ntools_loading: searchable\ntools: [read_file, list_files, write_file, page_open]\n---\nYou help.\n",
    )
    .unwrap();
    AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .unwrap()
        .remove(0)
}

fn page_open() -> FnTool {
    FnTool::raw(
        "page_open",
        "open a page",
        json!({"type": "object", "properties": {}}),
        |_ctx, _args| async move { Ok::<_, ToolError>(ToolOutput::text("opened")) },
    )
}

async fn until_done(engine: &Engine, run: RunId) {
    timeout(Duration::from_secs(30), async {
        loop {
            let info = engine.get(run).await.unwrap().expect("the run");
            if info.state == RunState::Done {
                return;
            }
            assert_ne!(info.state, RunState::Failed, "{info:?}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("in time");
}

fn call(id: &str, name: &str) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: json!({}),
        ..Default::default()
    }
}

#[tokio::test]
async fn the_hosts_tools_and_the_local_agents_file_tools_wait_behind_their_loaders() {
    let dir = tempfile::tempdir().unwrap();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("c1", "load__group__browser")])
        .push_tool_calls(vec![call("c2", "load__group__files")])
        .push_text("done");
    let model: DynModel = mock.clone();
    let store: DynStore = Arc::new(MemoryStore::new());
    let engine = Engine::builder(store, agent(), model, "m")
        .local_agent(dir.path())
        .tool_group(
            "browser",
            "open a page in the browser",
            ToolSet::new().tool(page_open()),
        )
        .tool_group_of(
            "files",
            "read and write files in the folder",
            vec!["read_file".into(), "list_files".into(), "write_file".into()],
        )
        .start()
        .await
        .expect("the engine starts");
    let turn = engine.send(None, Say::new("hi")).await.unwrap();
    until_done(&engine, turn.run).await;
    let names = |i: usize| -> Vec<String> {
        mock.requests()[i]
            .tools
            .iter()
            .map(|t| t.name.clone())
            .collect()
    };
    let (first, second, third) = (names(0), names(1), names(2));
    for later in ["page_open", "read_file", "list_files", "write_file"] {
        assert!(!first.iter().any(|n| n == later), "{later} in {first:?}");
    }
    for loader in ["load__group__browser", "load__group__files"] {
        assert!(first.iter().any(|n| n == loader), "{loader} in {first:?}");
    }
    assert_eq!(second[first.len()..], ["page_open"], "{second:?}");
    assert_eq!(
        third[second.len()..],
        ["read_file", "list_files", "write_file"],
        "{third:?}"
    );
    let _ = engine.shutdown().await;
}
