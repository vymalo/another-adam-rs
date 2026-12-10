//! A whole agent behind A2A, as the screen's orchestrator drives it: a message with the
//! `ui-catalog/v2` and `thread-tools/v1` metadata, a scripted model that asks three questions at once,
//! the person's answer as an A2UI action, and the thread tools of a fake endpoint offered to the model
//! at every turn. A real `Runtime`, `LlmAgent`, `RuntimeTaskBackend` with `vymalo_inbound`, and the
//! fake endpoint of `adam-mcp-testkit`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use a2a::{Message, Part, PartContent, Role, Task, TaskState};
use adam_a2a::{Caller, THREAD_TOOLS_EXTENSION, TaskBackend, UI_CATALOG_EXTENSION};
use adam_a2a_runtime::{RuntimeTaskBackend, vymalo_inbound};
use adam_core::{DynStore, MemoryStore};
use adam_llm_agent::LlmAgent;
use adam_mcp::McpPolicy;
use adam_mcp_testkit::ThreadToolsServer;
use adam_model::{MockModel, ModelRequest, ToolCall};
use adam_runtime::{BroadcastSink, Runtime};
use adam_ui::{Claimed, Ui, catalog_digest};
use serde_json::{Value, json};
use tokio::sync::oneshot;

const CATALOG_ID: &str = "https://agents.vymalo.com/a2ui/catalogs/chat";
const FIXTURE: &str = include_str!("fixtures/catalog-v2.json");
const LOCK: &str = include_str!("fixtures/catalog-v2.lock.json");
const SECRET: &str = "sekret-token-4f1c9a";

/// The catalog as the web published it, with no `protocolVersion` (versions 2 to 8).
fn published() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}

/// The catalog as a screen sends it now: a `ui-catalog/v2` document.
fn document() -> Value {
    let mut document = published();
    document["protocolVersion"] = json!("1.0");
    document
}

fn claimed() -> Claimed {
    let lock: Value = serde_json::from_str(LOCK).unwrap();
    Claimed {
        catalog_id: CATALOG_ID.to_owned(),
        version: u32::try_from(lock["version"].as_u64().unwrap()).unwrap(),
        digest: catalog_digest(&document()).unwrap(),
    }
}

fn as_doubles(value: &Value) -> Value {
    match value {
        Value::Number(n) if n.is_i64() || n.is_u64() => json!(n.as_f64().unwrap()),
        Value::Array(items) => Value::Array(items.iter().map(as_doubles).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), as_doubles(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

struct Rig {
    runtime: Runtime,
    backend: RuntimeTaskBackend,
    model: Arc<MockModel>,
    ui: Ui,
}

impl Rig {
    fn new() -> Self {
        let store: DynStore = Arc::new(MemoryStore::new());
        let model = Arc::new(MockModel::new());
        let ui = Ui::new(McpPolicy::default());
        let agent = LlmAgent::builder("asker", model.clone(), "m")
            .instructions("You are a test agent.")
            .tools(ui.tools())
            .tool_source(ui.source())
            .build();
        let events = BroadcastSink::default();
        let runtime = Runtime::builder(store)
            .agent(agent)
            .event_sink(events.clone())
            .poll_interval(Duration::from_millis(10))
            .build();
        let backend = RuntimeTaskBackend::new(runtime.clone(), events, "asker")
            .with_poll_interval(Duration::from_millis(10))
            .with_inbound(vymalo_inbound);
        Self {
            runtime,
            backend,
            model,
            ui,
        }
    }

    fn worker(&self) -> (oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
        let (stop, rx) = oneshot::channel::<()>();
        let rt = self.runtime.clone();
        let handle = tokio::spawn(async move {
            let _ = rt
                .run_worker(async {
                    let _ = rx.await;
                })
                .await;
        });
        (stop, handle)
    }

    async fn wait(&self, task: &Task, state: TaskState) -> Task {
        for _ in 0..1000 {
            let got = self.backend.get(&alice(), &task.id).await.unwrap().unwrap();
            if got.status.state == state {
                return got;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("task {} never reached {state:?}", task.id);
    }
}

fn alice() -> Caller {
    Caller::new("token-0")
}

/// The message the orchestrator sends: the text, the extensions' metadata (numbers as doubles, as an
/// A2A server hands them over), and, when `inline`, the catalog in the renderer's capabilities.
fn from_the_screen(text: &str, grant: Value, inline: bool) -> Message {
    let c = claimed();
    let mut metadata = json!({
        UI_CATALOG_EXTENSION: {
            "catalogId": c.catalog_id, "version": f64::from(c.version), "digest": c.digest,
            "inline": inline},
        "a2uiRendererCapabilities": {"1.0": {"supportedCatalogIds": [CATALOG_ID]}},
        THREAD_TOOLS_EXTENSION: grant,
    });
    if inline {
        metadata["a2uiRendererCapabilities"]["1.0"]["inlineCatalogs"] =
            json!([as_doubles(&document())]);
    }
    let mut message = Message::new(Role::User, vec![Part::text(text)]);
    message.metadata = Some(
        metadata
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    message
}

fn grant(server: &ThreadToolsServer, expires_at: &str) -> Value {
    json!({"url": server.url("thread-1"), "token": SECRET, "expiresAt": expires_at})
}

fn answer_message(answer: Value) -> Message {
    Message::new(
        Role::User,
        vec![
            Part::text("Database: Postgres"),
            Part::data(answer).with_media_type(adam_a2a::QUESTIONS_ANSWER_MEDIA_TYPE),
        ],
    )
}

fn three_questions_call() -> ToolCall {
    ToolCall {
        id: "choices-call-1".into(),
        name: "questions".into(),
        arguments: json!({
            "title": "Before I start",
            "questions": [
                {"id": "db", "kind": "single", "prompt": "Which database?",
                 "options": [{"id": "pg", "label": "Postgres", "recommended": true}, {"id": "sqlite", "label": "SQLite"}]},
                {"id": "auth", "kind": "single", "prompt": "Which login?",
                 "options": [{"id": "keycloak", "label": "Keycloak"}, {"id": "none", "label": "No login"}]},
                {"id": "deploy", "kind": "single", "prompt": "Where does it run?",
                 "options": [{"id": "k8s", "label": "Kubernetes"}, {"id": "compose", "label": "Docker Compose"}]}
            ]
        }),
        ..Default::default()
    }
}

fn names(request: &ModelRequest) -> Vec<&str> {
    request.tools.iter().map(|t| t.name.as_str()).collect()
}

fn future() -> &'static str {
    "2999-01-01T00:00:00Z"
}

#[tokio::test]
async fn the_agent_asks_three_questions_as_one_form_the_person_answers_and_it_goes_on() {
    let server = ThreadToolsServer::start(&[SECRET]).await;
    let rig = Rig::new();
    rig.model
        .push_tool_calls(vec![three_questions_call()])
        .push_text("Going with Postgres, Keycloak and Compose.");
    let (stop, handle) = rig.worker();

    let task = rig
        .backend
        .submit(
            alice(),
            from_the_screen("set up the project", grant(&server, future()), true),
            None,
            Some("ctx".into()),
        )
        .await
        .unwrap();
    let asked = rig.wait(&task, TaskState::InputRequired).await;

    // The question is text and a set: the readable lines, and a data part of the set.
    let status = asked.status.message.as_ref().expect("a status message");
    let text = status.text().unwrap();
    assert!(
        text.starts_with("Before I start\n1. Which database?"),
        "{text}"
    );
    assert_eq!(status.parts.len(), 2);
    let PartContent::Data(set) = &status.parts[1].content else {
        panic!("the second part is the set: {status:?}");
    };
    assert_eq!(
        status.parts[1].media_type.as_deref(),
        Some(adam_a2a::QUESTIONS_MEDIA_TYPE)
    );
    assert_eq!(set["v"], 1);
    assert_eq!(set["askId"], "ask-choices-call-1");
    assert_eq!(set["questions"].as_array().unwrap().len(), 3);
    assert_eq!(set["questions"][0]["options"][0]["recommended"], true);

    // The person answers all three at once.
    rig.backend
        .submit(
            alice(),
            answer_message(json!({"askId": "ask-choices-call-1", "answers": [
                {"id": "db", "choices": ["pg"], "description": "Already in use."},
                {"id": "auth", "choices": ["keycloak"]},
                {"id": "deploy", "choices": ["compose"]}
            ]})),
            Some(task.id.clone()),
            Some("ctx".into()),
        )
        .await
        .unwrap();
    let done = rig.wait(&task, TaskState::Completed).await;
    stop.send(()).unwrap();
    handle.await.unwrap();

    assert_eq!(
        done.status.message.as_ref().and_then(Message::text),
        Some("Going with Postgres, Keycloak and Compose.")
    );
    let requests = rig.model.requests();
    assert_eq!(requests.len(), 2);
    // What the model was offered: the screen's tools, the plan's and the built-in clock, nothing else. The endpoint lists
    // `get_ui_catalog` too, but the model has `ui_catalog` for that: two tools for one thing.
    assert_eq!(
        names(&requests[0]),
        [
            "questions",
            "show",
            "ui_catalog",
            "plan_work",
            "plan_check",
            "plan_add",
            "current_time"
        ]
    );
    // What it read as the person's answer.
    assert_eq!(
        requests[1].messages.last(),
        Some(&adam_model::Message::tool_result(
            "choices-call-1",
            "The person answered your questions (ask-choices-call-1):\n\
             - db \"Which database?\"\n  chose pg \"Postgres\"\n  note \"Already in use.\"\n\
             - auth \"Which login?\"\n  chose keycloak \"Keycloak\"\n\
             - deploy \"Where does it run?\"\n  chose compose \"Docker Compose\""
        ))
    );
    // The catalog came inline, so the endpoint was listed once for the two turns (the listing of a
    // grant is reused) and never asked for it.
    assert_eq!(server.lists(), 1);
    assert!(server.catalog_requests().is_empty());
    assert_eq!(rig.ui.cache().len(), 1);
}

#[tokio::test]
async fn a_tool_the_endpoint_lists_is_offered_under_its_name_and_called_through_the_endpoint() {
    let server = ThreadToolsServer::start(&[SECRET]).await;
    server.add_tool(
        "relay__search",
        "Search the web.",
        json!({"type": "object", "properties": {"query": {"type": "string"}}}),
        "found it",
    );
    let rig = Rig::new();
    rig.model
        .push_tool_calls(vec![ToolCall {
            id: "c1".into(),
            name: "relay__search".into(),
            arguments: json!({"query": "rust"}),
            ..Default::default()
        }])
        .push_text("It says: found it.");
    let (stop, handle) = rig.worker();
    let task = rig
        .backend
        .submit(
            alice(),
            from_the_screen("look it up", grant(&server, future()), false),
            None,
            None,
        )
        .await
        .unwrap();
    let done = rig.wait(&task, TaskState::Completed).await;
    stop.send(()).unwrap();
    handle.await.unwrap();

    let requests = rig.model.requests();
    assert_eq!(
        names(&requests[0]),
        [
            "questions",
            "show",
            "ui_catalog",
            "plan_work",
            "plan_check",
            "plan_add",
            "current_time",
            "relay__search"
        ]
    );
    assert_eq!(
        requests[1].messages.last(),
        Some(&adam_model::Message::tool_result(
            "c1",
            r#"found it {"query":"rust"}"#
        ))
    );
    assert_eq!(
        done.status.message.as_ref().and_then(Message::text),
        Some("It says: found it.")
    );
    // A tool the orchestrator attaches later is on the next turn: nothing here changed.
    assert_eq!(
        server.calls(),
        [("relay__search".to_owned(), json!({"query": "rust"}))]
    );
}

#[tokio::test]
async fn a_question_set_needs_no_catalog_and_no_grant() {
    let server = ThreadToolsServer::start(&[SECRET]).await;
    let rig = Rig::new();
    rig.model.push_tool_calls(vec![three_questions_call()]);
    let (stop, handle) = rig.worker();
    let task = rig
        .backend
        .submit(
            alice(),
            // The catalog is only referenced, the grant is old: nothing can be read again.
            from_the_screen("set up", grant(&server, "2020-01-01T00:00:00Z"), false),
            None,
            None,
        )
        .await
        .unwrap();
    let asked = rig.wait(&task, TaskState::InputRequired).await;
    stop.send(()).unwrap();
    handle.await.unwrap();

    assert_eq!(
        names(&rig.model.requests()[0]),
        [
            "questions",
            "show",
            "ui_catalog",
            "plan_work",
            "plan_check",
            "plan_add",
            "current_time"
        ]
    );
    let status = asked.status.message.as_ref().unwrap();
    assert_eq!(status.parts.len(), 2, "text and the set");
    assert_eq!(server.lists(), 0);
    assert!(
        server.authorizations().is_empty(),
        "the endpoint was never called with it"
    );
}

#[tokio::test]
async fn the_token_never_reaches_the_model_or_the_person() {
    let server = ThreadToolsServer::start(&[SECRET]).await;
    server.add_tool(
        "relay__search",
        "Search.",
        json!({"type": "object"}),
        "found",
    );
    let rig = Rig::new();
    rig.model
        .push_tool_calls(vec![ToolCall {
            id: "c1".into(),
            name: "relay__search".into(),
            arguments: json!({}),
            ..Default::default()
        }])
        .push_tool_calls(vec![three_questions_call()]);
    let (stop, handle) = rig.worker();
    let task = rig
        .backend
        .submit(
            alice(),
            from_the_screen("go", grant(&server, future()), true),
            None,
            None,
        )
        .await
        .unwrap();
    let asked = rig.wait(&task, TaskState::InputRequired).await;
    stop.send(()).unwrap();
    handle.await.unwrap();

    for request in rig.model.requests() {
        let seen = serde_json::to_string(&request.messages).unwrap()
            + &serde_json::to_string(&request.tools).unwrap()
            + request.system.as_deref().unwrap_or_default();
        assert!(!seen.contains(SECRET), "the model was shown the token");
    }
    assert!(
        !serde_json::to_string(&asked.status)
            .unwrap()
            .contains(SECRET)
    );
    // It is in the run's durable state until it expires (the agent's own decision, ADR 0006).
    let run = adam_core::RunId(task.id.parse().unwrap());
    let state = rig.runtime.view(run).await.unwrap().unwrap().state;
    assert_eq!(state["context"]["vymalo.threadTools"]["token"], SECRET);
}
