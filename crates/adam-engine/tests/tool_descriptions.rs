//! What the model reads of the local agent's tools: its description of each tool talks about the
//! run it is in, never about the code behind it, and it names another tool only when that tool is
//! offered in the same run. A model told to use `share_file` that is not offered it apologises to
//! the person for not having it.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::AgentDef;
use adam_engine::adam_core::MemoryStore;
use adam_engine::adam_model::{DynModel, MockModel, ToolSpec};
use adam_engine::{Engine, EngineEvent, Say};
use futures::StreamExt;
use tokio::time::timeout;

/// The first request of a local agent: the tools it offers, as the model reads them.
async fn offered() -> Vec<ToolSpec> {
    offered_with(|builder| builder).await
}

/// [`offered`], with the engine's builder changed by `change`.
async fn offered_with(
    change: impl FnOnce(adam_engine::EngineBuilder) -> adam_engine::EngineBuilder,
) -> Vec<ToolSpec> {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("agent")).unwrap();
    std::fs::write(
        dir.path().join("agent/instructions.md"),
        "---\nname: local\n---\nYou work in a folder.\n",
    )
    .unwrap();
    let def = AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .unwrap()
        .remove(0);
    let work = tempfile::tempdir().unwrap();
    let mock = Arc::new(MockModel::new());
    mock.push_text("hello");
    let model: DynModel = mock.clone();
    let engine = change(
        Engine::builder(Arc::new(MemoryStore::new()), def, model, "m").local_agent(work.path()),
    )
    .start()
    .await
    .unwrap();
    let turn = engine.send(None, Say::new("hi")).await.unwrap();
    let mut events = engine.events(turn.run).await.unwrap();
    let mut last = None;
    while let Some(event) = timeout(Duration::from_secs(30), events.next())
        .await
        .expect("an event")
    {
        last = Some(event.unwrap());
    }
    assert!(matches!(last, Some(EngineEvent::Ended(_))));
    let tools = mock.requests()[0].tools.clone();
    engine.shutdown().await.unwrap();
    tools
}

/// The words between backticks, one by one.
fn backticked(text: &str) -> Vec<&str> {
    text.split('`').skip(1).step_by(2).collect()
}

/// Whether `word` is spelled like a tool's name: lower case words joined by `_`.
fn tool_like(word: &str) -> bool {
    word.contains('_')
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !word.starts_with('_')
        && !word.ends_with('_')
}

/// Every backticked name of a tool in an offered description is itself offered. The words that are
/// an argument's value or name (`on_error`, `replace_all`) are in the tool's own schema.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_description_names_only_tools_that_are_offered() {
    let tools = offered().await;
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert!(
        names.contains(&"run_command") && names.contains(&"read_output"),
        "{names:?}"
    );
    for tool in &tools {
        let own = tool.parameters.to_string();
        for word in backticked(&tool.description) {
            if tool_like(word) && !own.contains(word) {
                assert!(
                    names.contains(&word),
                    "`{}` tells the model to use `{word}`, which this run is not offered ({names:?})",
                    tool.name
                );
            }
        }
    }
}

/// No description carries a developer's words: a type of the code, a hook, a decision number, or a
/// note on what an argument of another program is not.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_description_carries_developer_text() {
    for tool in offered().await {
        for word in backticked(&tool.description) {
            let camel = word.chars().next().is_some_and(char::is_uppercase)
                && word.chars().skip(1).any(char::is_uppercase)
                && word.chars().all(char::is_alphanumeric);
            assert!(!camel, "`{}` shows the model `{word}`", tool.name);
        }
        for banned in [
            "PersonDir",
            "The coder's",
            "ADR ",
            "LocalSession",
            "/approve",
            "/deny",
        ] {
            assert!(
                !tool.description.contains(banned),
                "`{}` shows the model {banned:?}: {}",
                tool.name,
                tool.description
            );
        }
    }
}

/// The model reads the time a command gets, so it does not guess: the default and the most, in the
/// descriptions of both command tools; and nothing of the kind in a run that set none... which says the
/// limit it has.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_command_tools_say_how_long_a_command_may_run() {
    let long = offered_with(|builder| {
        builder.local_agent_command_time(Duration::from_secs(30), Duration::from_secs(600))
    })
    .await;
    for name in ["run_command", "run"] {
        let spec = long.iter().find(|t| t.name == name).expect("offered");
        assert!(
            spec.description.contains("stopped after 30 s")
                && spec.description.contains("at most 600 s"),
            "{name}: {}",
            spec.description
        );
    }
    let plain = offered().await;
    let spec = plain.iter().find(|t| t.name == "run").expect("offered");
    assert!(
        spec.description.contains("stopped after 30 s")
            && spec.description.contains("cannot ask for more"),
        "{}",
        spec.description
    );
}

/// A screen that offered no catalog is not told `show` and `ui_catalog` exist.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn show_and_ui_catalog_are_not_offered_to_a_screen_with_no_catalog() {
    let tools = offered().await;
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert!(
        !names.contains(&"show") && !names.contains(&"ui_catalog"),
        "{names:?}"
    );
    assert!(
        names.contains(&"questions"),
        "the screen's questions stay: {names:?}"
    );
}
