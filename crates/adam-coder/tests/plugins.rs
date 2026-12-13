//! The coder registers the `audit` plugin (ADR 0050, slices H6a and H6b; the proof of ADR 0050):
//! a folder that lists it in `plugins:` runs it, a folder that lists any other name is an invalid
//! configuration (exit 78), and what the plugin records is what a hook refused, in the process's log.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_cell::Cell;
use adam_coder::{AGENT_NAME, AgentFiles, Coder, CoderAgent, RuntimeOptions, coder_tools};
use adam_core::{MemoryStore, RunStatus};
use adam_error::{Classify, ErrorClass};
use adam_llm_agent::{HookSet, user_message};
use adam_model::{DynModel, MockModel, ToolCall};
use adam_plugin::Decision;
use adam_plugin_testkit::Answers;
use common::{Fixture, edit_instructions, plain_folder};
use serde_json::{Value, json};

/// The shipped folder with `plugins: <list>` added to the front matter of the root.
fn folder_naming(list: &str) -> tempfile::TempDir {
    let folder = plain_folder();
    edit_instructions(&folder, |text| {
        text.replacen(
            "name: coder\n",
            &format!("name: coder\nplugins: {list}\n"),
            1,
        )
    });
    folder
}

fn assemble(
    folder: &tempfile::TempDir,
    fx: &Fixture,
    mock: &Arc<MockModel>,
    hooks: HookSet,
) -> Result<CoderAgent, Box<adam::AssemblyError>> {
    let files = AgentFiles::load(Some(folder.path())).expect("the folder loads");
    let def = files
        .def()
        .expect("the files make a definition")
        .mcp_tools(AGENT_NAME, adam_llm_agent::ToolSet::new());
    let model: DynModel = mock.clone();
    CoderAgent::try_from_def_with_hooks(
        def,
        model,
        "test-model",
        adam_model::ModelProfiles::default(),
        fx.env.clone(),
        coder_tools(&fx.env),
        hooks,
    )
}

/// The records of the audit target: each is the JSON line the plugin wrote.
#[derive(Clone, Default)]
struct Lines(Arc<Cell<Vec<String>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Lines {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Line(Option<String>);
        impl tracing::field::Visit for Line {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "line" {
                    self.0 = Some(format!("{value:?}"));
                }
            }
        }
        if event.metadata().target() != adam_coder::audit::TARGET {
            return;
        }
        let mut line = Line(None);
        event.record(&mut line);
        if let Some(line) = line.0 {
            self.0.with(|lines| lines.push(line));
        }
    }
}

#[tokio::test]
async fn a_folder_may_list_the_audit_plugin() {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    let folder = folder_naming("[audit]");
    let agent = assemble(&folder, &fx, &mock, HookSet::new()).expect("audit is registered");
    assert_eq!(agent.assembly().info()[0].plugins, ["audit"]);
    // A subagent of the folder runs its parent's plugins.
    assert_eq!(agent.assembly().info()[1].plugins, ["audit"]);
}

#[tokio::test]
async fn a_folder_that_lists_no_plugin_runs_none() {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    let folder = plain_folder();
    let agent = assemble(&folder, &fx, &mock, HookSet::new()).unwrap();
    assert!(agent.assembly().info()[0].plugins.is_empty());
}

#[tokio::test]
async fn a_name_nobody_registered_is_an_invalid_configuration() {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    for list in ["[snapshot]", "[audit, snapshot]", "[audt]"] {
        let folder = folder_naming(list);
        let error = assemble(&folder, &fx, &mock, HookSet::new())
            .err()
            .unwrap_or_else(|| panic!("{list} was accepted"));
        assert!(
            matches!(*error, adam::AssemblyError::UnknownPlugin { .. }),
            "{list}: {error}"
        );
        assert_eq!(
            error.class(),
            ErrorClass::Invalid,
            "the hosts exit 78 on this"
        );
    }
}

/// The record of a refusal: a run whose `run_command` of `git push` is refused by a hook leaves a
/// `tool.denied` line with the hook's reason, and the call never ran (no `tool.completed`).
#[tokio::test]
async fn the_audit_line_of_a_refused_push_names_the_tool_and_the_reason() {
    use tracing_subscriber::layer::SubscriberExt as _;
    let lines = Lines::default();
    // Process-wide: the worker runs on other threads. This file's other tests log nothing to it.
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(lines.clone()))
        .expect("no other subscriber in this test binary");

    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![ToolCall {
        id: "push-1".into(),
        name: "run_command".into(),
        arguments: json!({"command": "git push origin HEAD"}),
        ..Default::default()
    }])
    .push_text("I cannot push here.");
    let folder = folder_naming("[audit]");
    let hooks = HookSet::new().with(Arc::new(Answers(Decision::Deny(
        "no push on this deployment".into(),
    ))));
    let agent = assemble(&folder, &fx, &mock, hooks).expect("the folder assembles");
    let coder = Coder::new(
        Arc::new(MemoryStore::new()),
        agent,
        &RuntimeOptions {
            poll_interval: Duration::from_millis(20),
            ..RuntimeOptions::default()
        },
    );
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let worker = {
        let runtime = coder.runtime.clone();
        tokio::spawn(async move {
            runtime
                .run_worker(async {
                    let _ = rx.await;
                })
                .await
        })
    };
    let run = coder
        .runtime
        .start(AGENT_NAME, user_message("push it"), None)
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let view = coder.runtime.view(run).await.unwrap().expect("run exists");
        match view.status {
            RunStatus::Done => break,
            RunStatus::Failed => panic!("the run failed: {view:#?}"),
            _ => {}
        }
        assert!(Instant::now() < deadline, "timed out: {view:#?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let _ = stop.send(());
    worker.await.unwrap().unwrap();

    let events: Vec<Value> = lines
        .0
        .with(|lines| lines.clone())
        .iter()
        .map(|line| serde_json::from_str(line).expect("a line is one JSON object"))
        .collect();
    let named =
        |name: &str| -> Vec<&Value> { events.iter().filter(|e| e["name"] == name).collect() };
    let denied = named("tool.denied");
    assert_eq!(denied.len(), 1, "{events:#?}");
    assert_eq!(denied[0]["fields"]["tool"], "run_command");
    assert_eq!(denied[0]["fields"]["call_id"], "push-1");
    assert_eq!(denied[0]["fields"]["reason"], "no push on this deployment");
    assert_eq!(denied[0]["agent"], "coder");
    assert!(
        named("tool.completed").is_empty(),
        "a refused call never completes: {events:#?}"
    );
    assert_eq!(
        named("tool.started").len(),
        1,
        "the call was seen to start, then refused: {events:#?}"
    );
}
