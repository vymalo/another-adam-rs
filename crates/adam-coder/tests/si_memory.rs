//! The coder's L1 self-improvement memory (ADR 0081): `SI_MEMORY_DIR` gives the agent's definition a
//! handle, so `si_recall` and `si_record` load as the lazy `memory` group; `SI_MEMORY=off`, no
//! folder, or a folder that cannot be opened leaves the tool list exactly as it was.
//!
//! The first-request golden (`first_request.rs`) builds the coder without a handle, so it does not
//! move; the one loader line the memory adds is proved here.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam::SiMemoryCeiling;
use adam_coder::{AGENT_NAME, AgentFiles, CoderAgent, Redactor, coder_tools, with_si_memory};
use adam_core::{DynStore, MemoryStore, RunStatus};
use adam_llm_agent::user_message;
use adam_model::{DynModel, MockModel, ModelRequest, ToolCall};
use adam_runtime::Runtime;
use common::Fixture;
use serde_json::json;

const LOADER: &str = "load__group__memory";

/// Run one greeting (or `script`ed turns) and answer the model's requests.
async fn run(
    fx: &Fixture,
    mock: &Arc<MockModel>,
    ceiling: SiMemoryCeiling,
    dir: Option<&std::path::Path>,
) -> Vec<ModelRequest> {
    let model: DynModel = mock.clone();
    let def = AgentFiles::load(None)
        .expect("the embedded files load")
        .def()
        .expect("the files make a definition")
        .mcp_tools(AGENT_NAME, adam_llm_agent::ToolSet::new());
    let scopes = adam_service::memory_scopes_of(false, AGENT_NAME);
    let redactor = Redactor::new(["hunter2"]);
    let def =
        with_si_memory(def, ceiling, dir, &redactor, &scopes, None).expect("the folder opens");
    let agent = CoderAgent::try_from_def(
        def,
        model,
        "test-model",
        fx.env.clone(),
        coder_tools(&fx.env),
    )
    .expect("the coder assembles");
    let store: DynStore = Arc::new(MemoryStore::new());
    let rt = Runtime::builder(store)
        .agent(agent)
        .poll_interval(Duration::from_millis(20))
        .build();
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let worker = {
        let rt = rt.clone();
        tokio::spawn(async move {
            rt.run_worker(async {
                let _ = rx.await;
            })
            .await
        })
    };
    let run = rt
        .start(AGENT_NAME, user_message("Hi"), None)
        .await
        .expect("the run starts");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let view = rt.view(run).await.unwrap().expect("run exists");
        match view.status {
            RunStatus::Done | RunStatus::Parked => break,
            RunStatus::Failed => panic!("the run failed: {view:#?}"),
            _ => {}
        }
        assert!(Instant::now() < deadline, "timed out: {view:#?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let _ = stop.send(());
    worker.await.unwrap().unwrap();
    mock.requests()
}

fn names(request: &ModelRequest) -> Vec<String> {
    request.tools.iter().map(|t| t.name.clone()).collect()
}

fn greeting() -> Arc<MockModel> {
    let mock = Arc::new(MockModel::new());
    mock.push_text("Hello.");
    mock
}

fn call(id: &str, name: &str, arguments: serde_json::Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments,
        ..Default::default()
    }
}

/// With a folder the first request gains the one loader line and not the two tools; off, no folder
/// and a folder that cannot be opened leave the request's tools and prompt byte for byte what they
/// are with no memory at all.
#[tokio::test]
async fn the_memory_adds_one_loader_line_and_off_adds_nothing() {
    let fx = Fixture::new().await;
    let tmp = tempfile::tempdir().unwrap();

    let none = run(&fx, &greeting(), SiMemoryCeiling::On, None).await;
    let baseline = &none[0];
    assert!(!names(baseline).iter().any(|n| n == LOADER), "no folder");

    let on = run(&fx, &greeting(), SiMemoryCeiling::On, Some(tmp.path())).await;
    let mut want = names(baseline);
    want.push(LOADER.to_owned());
    want.sort();
    let mut got = names(&on[0]);
    got.sort();
    assert_eq!(got, want, "exactly the loader is added");
    assert!(
        !names(&on[0])
            .iter()
            .any(|n| n == "si_recall" || n == "si_record"),
        "the two tools wait for the loader"
    );

    let off = run(&fx, &greeting(), SiMemoryCeiling::Off, Some(tmp.path())).await;
    assert_eq!(
        serde_json::to_string(&off[0].tools).unwrap(),
        serde_json::to_string(&baseline.tools).unwrap(),
        "SI_MEMORY=off: the tool list is what it was"
    );
    assert_eq!(off[0].system, baseline.system);

    // A path that is a file cannot be opened as a folder: a warning, and the run goes on without.
    let file = tmp.path().join("not-a-folder");
    std::fs::write(&file, "x").unwrap();
    let broken = run(&fx, &greeting(), SiMemoryCeiling::On, Some(&file)).await;
    assert_eq!(
        serde_json::to_string(&broken[0].tools).unwrap(),
        serde_json::to_string(&baseline.tools).unwrap(),
    );
}

/// One run: load the group, record a problem, recall it. The recall shows what was recorded, and the
/// folder holds it for the next run.
#[tokio::test]
async fn a_run_records_a_problem_and_recalls_it() {
    let fx = Fixture::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("c1", LOADER, json!({}))]);
    mock.push_tool_calls(vec![call(
        "c2",
        "si_record",
        json!({
            "root_cause": "the lockfile was stale",
            "remedy": "regenerate it with cargo update",
            "predicted": "the check passes"
        }),
    )]);
    mock.push_tool_calls(vec![call("c3", "si_recall", json!({}))]);
    mock.push_text("Done.");
    let requests = run(&fx, &mock, SiMemoryCeiling::On, Some(tmp.path())).await;
    let last = serde_json::to_string(requests.last().unwrap()).unwrap();
    assert!(
        names(requests.last().unwrap())
            .iter()
            .any(|n| n == "si_recall"),
        "loaded"
    );
    assert!(last.contains("recorded: the lockfile was stale"), "{last}");
    assert!(last.contains("1 problem(s) in this scope"), "{last}");
    assert!(last.contains("regenerate it with cargo update"), "{last}");
    assert!(
        std::fs::read_dir(tmp.path()).unwrap().next().is_some(),
        "the folder holds what was recorded"
    );
}

/// L1 is on by default: with `SI_MEMORY_DIR` unset, `serve` hands `with_si_memory` the default
/// state directory's folder. A run records into it (it is created), and a later run, which is a
/// restart as far as the folder goes, recalls the entry. Switched off, no folder is made.
#[tokio::test]
async fn l1_in_the_default_folder_survives_a_restart_and_off_makes_none() {
    let fx = Fixture::new().await;
    let state = tempfile::tempdir().unwrap();
    let state_dir = state.path().join("state").display().to_string();
    let default = adam_service::default_si_memory_dir(
        &|name| (name == "STATE_DIRECTORY").then(|| state_dir.clone()),
        None,
    );
    assert!(!default.exists(), "nothing exists before the first run");

    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("c1", LOADER, json!({}))]);
    mock.push_tool_calls(vec![call(
        "c2",
        "si_record",
        json!({
            "root_cause": "the default folder is the state directory's",
            "remedy": "leave SI_MEMORY_DIR unset",
            "predicted": "the entry is there after a restart"
        }),
    )]);
    mock.push_text("Done.");
    run(&fx, &mock, SiMemoryCeiling::On, Some(&default)).await;
    assert!(default.is_dir(), "created by the first run");

    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![call("c1", LOADER, json!({}))]);
    mock.push_tool_calls(vec![call("c2", "si_recall", json!({}))]);
    mock.push_text("Done.");
    let requests = run(&fx, &mock, SiMemoryCeiling::On, Some(&default)).await;
    let last = serde_json::to_string(requests.last().unwrap()).unwrap();
    assert!(
        last.contains("the default folder is the state directory"),
        "recalled after the restart: {last}"
    );

    let off = state.path().join("off");
    run(&fx, &greeting(), SiMemoryCeiling::Off, Some(&off)).await;
    assert!(!off.exists(), "SI_MEMORY=off creates no folder");
}
