//! `prompt-statement/v1` from the A2A message to the wire (ADR 0104): a real `LlmAgent` on a real
//! `Runtime`, its model calls made by `adam-model-responses` with `InjectedRun` (what
//! `MODEL_AUTH=injector` gives) to a WireMock server, which keeps the head of every call.
//!
//! * A message that activated the extension: every model call of its run carries
//!   `Prompt-User-Signature` and `Prompt-Binding`, the root's, a local subagent's and a session
//!   round's, beside `X-Run-Id`, and never `Prompt-Statement`.
//! * A steer that brings a new pair replaces it for every later call (the session opened after it
//!   included); one that brings none keeps it; a malformed entry, or one of the old shape (a
//!   `statement` member, no `binding`), is refused and writes nothing.
//! * A message whose request did not activate it, or that forges the payload key, sends neither.
//! * The pledge of a project's owner goes with its pair as `Project-Pledge` on the same calls, and a
//!   steer whose pair has none ends it: no later call is charged to that owner.
//! * Neither value is in any log line of the run, at any level, nor in an error's text.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::Cell;
use adam_cell::OnceCell;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use a2a::{Message, Part, Role, Task, TaskState};
use adam_a2a::{
    BackendError, Caller, PROMPT_STATEMENT_EXTENSION, STEER_EXTENSION, TaskBackend as _,
};
use adam_a2a_runtime::{RuntimeTaskBackend, task_id_for};
use adam_core::{DynStore, MemoryStore, RunId};
use adam_llm_agent::{
    Conversation, LlmAgent, SessionAgent, SessionTools, Tool, ToolCtx, ToolError, ToolOutput,
};
use adam_model::{DynModel, InjectedRun, ToolSpec};
use adam_model_responses::{ResponsesClient, ResponsesConfig};
use adam_runtime::{BroadcastSink, Runtime, child_run_id};
use async_trait::async_trait;
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// A pair: an envelope-shaped value (not signed) whose nonce is `n`, and a binding.
fn pair(n: u8) -> (String, String) {
    use base64::Engine as _;
    let user = adam_core::turn::testkit::prompt_signature([n; 8], Some(b"p"));
    let binding = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([n; 12]);
    (user, binding)
}

/// The pair of the first message, and the pair a steer brings.
fn pair_a() -> (String, String) {
    pair(0xa1)
}

fn pair_b() -> (String, String) {
    pair(0xb2)
}

// ---------------------------------------------------------------------------
// Logs: one global subscriber for this binary, so no callsite caches "nobody listens".
// ---------------------------------------------------------------------------

fn logs() -> &'static Arc<Cell<Vec<u8>>> {
    static LOGS: OnceCell<Arc<Cell<Vec<u8>>>> = OnceCell::const_new();
    adam_cell::get_or_init(&LOGS, || {
        let buffer = Arc::new(Cell::new(Vec::new()));
        let writer = Logs(buffer.clone());
        tracing::subscriber::set_global_default(
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .with_writer(writer)
                .finish(),
        )
        .expect("one subscriber for the binary");
        buffer
    })
}

#[derive(Clone)]
struct Logs(Arc<Cell<Vec<u8>>>);

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.with(|state| state.extend_from_slice(buf));
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Logs;
    fn make_writer(&'a self) -> Logs {
        self.clone()
    }
}

fn assert_no_value_logged() {
    let text = String::from_utf8_lossy(&logs().get()).into_owned();
    assert!(!text.is_empty(), "the capture saw the run");
    for (user, binding) in [pair_a(), pair_b()] {
        assert!(!text.contains(&user), "an envelope is in the logs");
        assert!(!text.contains(&binding), "a binding is in the logs");
    }
    assert!(!text.contains(&pledge()), "a pledge is in the logs");
}

// ---------------------------------------------------------------------------
// The model: one scripted answer queue per agent, each agent at its own path.
// ---------------------------------------------------------------------------

struct Script(Cell<VecDeque<Value>>);

impl Respond for Script {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        // A gateway that keeps the chain echoes the `previous_response_id` of the request.
        let previous = serde_json::from_slice::<Value>(&request.body)
            .ok()
            .and_then(|body| body.get("previous_response_id").cloned());
        match self.0.with(|q| q.pop_front()) {
            Some(output) => ResponseTemplate::new(200).set_body_json(json!({
                "id": "resp_1", "object": "response", "status": "completed", "model": "m",
                "output": [output], "previous_response_id": previous,
                "usage": {"input_tokens": 3, "output_tokens": 1, "total_tokens": 4}
            })),
            None => ResponseTemplate::new(500).set_body_string("the script is over"),
        }
    }
}

/// An output item of a Responses answer: a message of text.
fn text(words: &str) -> Value {
    json!({"type": "message", "id": "msg_1", "status": "completed", "role": "assistant",
        "content": [{"type": "output_text", "text": words, "annotations": []}]})
}

/// An output item of a Responses answer: a call of a function.
fn calls(id: &str, name: &str, args: Value) -> Value {
    json!({"type": "function_call", "id": format!("fc_{id}"), "call_id": id, "name": name,
        "arguments": args.to_string(), "status": "completed"})
}

/// The statement of a project's owner.
fn pledge() -> String {
    adam_core::turn::testkit::prompt_signature([0xc3; 8], Some(b"pledge"))
}

/// The `Project-Pledge` of each call to `prefix`, in order.
async fn pledges(server: &MockServer, prefix: &str) -> Vec<Option<String>> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().starts_with(&format!("/{prefix}/")))
        .map(|r| {
            r.headers
                .get("project-pledge")
                .map(|v| v.to_str().unwrap().to_owned())
        })
        .collect()
}

async fn script(server: &MockServer, prefix: &str, answers: Vec<Value>) {
    Mock::given(method("POST"))
        .and(path(format!("/{prefix}/v1/responses")))
        .respond_with(Script(Cell::new(answers.into())))
        .mount(server)
        .await;
}

fn model(server: &MockServer, prefix: &str) -> DynModel {
    let mut config = ResponsesConfig::new(
        format!("{}/{prefix}/v1", server.uri()),
        SecretString::from(""),
    );
    config.timeout = Duration::from_secs(20);
    let credentials: adam_model::DynCredentials = Arc::new(InjectedRun::new());
    Arc::new(
        ResponsesClient::new(config)
            .expect("client")
            .with_credentials(credentials),
    )
}

/// `(Prompt-User-Signature, Prompt-Binding, X-Run-Id)` of each call to `prefix`, in order.
async fn heads(
    server: &MockServer,
    prefix: &str,
) -> Vec<(Option<String>, Option<String>, Option<String>)> {
    let header =
        |r: &Request, name: &str| r.headers.get(name).map(|v| v.to_str().unwrap().to_owned());
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path().starts_with(&format!("/{prefix}/")))
        .map(|r| {
            assert!(
                r.headers.get("prompt-statement").is_none(),
                "no Prompt-Statement is sent"
            );
            assert!(
                r.headers.get("turn-signature").is_none(),
                "adam signs no model call"
            );
            (
                header(r, "prompt-user-signature"),
                header(r, "prompt-binding"),
                header(r, "x-run-id"),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The agents
// ---------------------------------------------------------------------------

fn spec(name: &str) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: format!("the {name} tool"),
        parameters: json!({"type": "object", "properties": {}}),
    }
}

/// Starts the local subagent and waits for it.
struct Spawn {
    target: String,
}

#[async_trait]
impl Tool for Spawn {
    fn spec(&self) -> ToolSpec {
        spec("spawn")
    }
    async fn call(&self, ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        let run = ctx.start_child(&self.target, "do the child's part").await?;
        Err(ToolError::AwaitRun { run })
    }
}

#[derive(Default)]
struct Gate {
    reached: Notify,
    release: Notify,
}

/// Waits at its gate while the test steers the task.
struct GateTool(Arc<Gate>);

#[async_trait]
impl Tool for GateTool {
    fn spec(&self) -> ToolSpec {
        spec("gate")
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.0.reached.notify_one();
        self.0.release.notified().await;
        Ok(ToolOutput::text("released"))
    }
}

struct Rig {
    server: MockServer,
    root: String,
    runtime: Runtime,
    backend: RuntimeTaskBackend,
    gate: Arc<Gate>,
}

impl Rig {
    async fn new() -> Self {
        let _ = logs();
        let server = MockServer::start().await;
        let root = format!("root-{}", RunId::new());
        let child = format!("child-{}", RunId::new());
        let helper = format!("helper-{}", RunId::new());
        let gate = Arc::new(Gate::default());
        let sessions = SessionTools::new([SessionAgent {
            name: "helper".into(),
            agent: helper.clone(),
            description: "Does a piece of work.".into(),
            within: None,
            remote: false,
            bounds: adam_runtime::SessionBounds::default(),
            session: adam_llm_agent::SessionDefaults::default(),
        }]);
        let mut builder = LlmAgent::builder(&root, model(&server, "root"), "m")
            .stream_text(false)
            .session_agents([helper.clone()])
            .tool(Spawn {
                target: child.clone(),
            })
            .tool(GateTool(gate.clone()));
        for tool in sessions.tools() {
            builder = builder.dyn_tool(tool);
        }
        let agent = |name: &str, prefix: &str| {
            LlmAgent::builder(name, model(&server, prefix), "m")
                .stream_text(false)
                .build()
        };
        let store: DynStore = Arc::new(MemoryStore::new());
        let events = BroadcastSink::default();
        let runtime = Runtime::builder(store)
            .agent(builder.build())
            .agent(agent(&child, "child"))
            .agent(agent(&helper, "helper"))
            .event_sink(events.clone())
            .poll_interval(Duration::from_millis(10))
            .build();
        let backend = RuntimeTaskBackend::new(runtime.clone(), events, root.clone())
            .with_poll_interval(Duration::from_millis(10));
        Self {
            server,
            root,
            runtime,
            backend,
            gate,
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

    async fn wait(&self, who: &Caller, id: &str, state: TaskState) -> Task {
        for _ in 0..3000 {
            let task = self.backend.get(who, id).await.unwrap().unwrap();
            if task.status.state == state {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("task {id} never reached {state:?}");
    }

    async fn state(&self, run: RunId) -> Conversation {
        serde_json::from_value(self.runtime.state(run).await.unwrap().unwrap()).unwrap()
    }
}

fn signing(token: &str) -> Caller {
    Caller::new(token).with_extensions([PROMPT_STATEMENT_EXTENSION, STEER_EXTENSION])
}

fn message(words: &str, id: &str, entry: Option<Value>) -> Message {
    let mut m = Message::new(Role::User, vec![Part::text(words)]);
    m.message_id = id.into();
    if let Some(entry) = entry {
        m.metadata = Some(HashMap::from([(
            PROMPT_STATEMENT_EXTENSION.to_owned(),
            entry,
        )]));
    }
    m
}

fn a() -> Option<Value> {
    let (user, binding) = pair_a();
    Some(json!({"user": user, "binding": binding}))
}

/// The first pair in a project whose owner pays.
fn a_paid() -> Option<Value> {
    a().map(|mut entry| {
        entry["pledge"] = json!(pledge());
        entry
    })
}

fn b() -> Option<Value> {
    let (user, binding) = pair_b();
    Some(json!({"user": user, "binding": binding}))
}

// ---------------------------------------------------------------------------
// Cases
// ---------------------------------------------------------------------------

/// The root's calls, the local subagent's and the session round's all carry the values; the steer
/// replaces them for the calls after it, the session opened after it included.
#[tokio::test]
async fn every_model_call_of_the_run_carries_the_values_and_a_steer_replaces_them() {
    let rig = Rig::new().await;
    let token = format!("token-{}", RunId::new());
    let root_run = task_id_for(&rig.root, &token, None, "m-1");
    let session = child_run_id(root_run, "c1");
    script(
        &rig.server,
        "root",
        vec![
            calls("p1", "spawn", json!({})),
            calls("g1", "gate", json!({})),
            calls(
                "c1",
                "subagent_start",
                json!({"agent": "helper", "description": "look", "prompt": "do the work",
                       "keep_open": true}),
            ),
            calls(
                "r1",
                "subagent_read",
                json!({"session": session.to_string(), "wait": true}),
            ),
            text("root done"),
        ],
    )
    .await;
    script(&rig.server, "child", vec![text("child done")]).await;
    script(&rig.server, "helper", vec![text("helper done")]).await;

    let who = signing(&token);
    let task = rig
        .backend
        .submit(who.clone(), message("go", "m-1", a_paid()), None, None)
        .await
        .unwrap();
    assert_eq!(task.id, root_run.to_string());
    let (stop, worker) = rig.worker();

    // The root waits at the gate: steer it with new values.
    tokio::time::timeout(Duration::from_secs(20), rig.gate.reached.notified())
        .await
        .expect("the gate is reached");
    rig.backend
        .submit(
            who.clone(),
            message("and sign this", "m-2", b()),
            Some(task.id.clone()),
            None,
        )
        .await
        .expect("the steer is accepted");
    rig.gate.release.notify_one();
    rig.wait(&who, &task.id, TaskState::Completed).await;
    stop.send(()).ok();
    worker.await.ok();

    let run = Some(root_run.to_string());
    let (user_a, binding_a) = pair_a();
    let (user_b, binding_b) = pair_b();
    let with_a = (Some(user_a.clone()), Some(binding_a.clone()), run.clone());
    let with_b = (Some(user_b.clone()), Some(binding_b.clone()), run.clone());
    assert_eq!(
        heads(&rig.server, "root").await,
        vec![
            with_a.clone(),
            with_a.clone(),
            with_b.clone(),
            with_b.clone(),
            with_b.clone()
        ],
        "the root: two calls before the steer, three after"
    );
    assert_eq!(
        heads(&rig.server, "child").await,
        vec![with_a],
        "the local subagent, started before the steer"
    );
    assert_eq!(
        heads(&rig.server, "helper").await,
        vec![with_b],
        "the session's round, opened after the steer"
    );
    // The owner pays for the calls of the pair that brought the pledge, the subagent's included, and for
    // none after a pair without one.
    let paid = Some(pledge());
    assert_eq!(
        pledges(&rig.server, "root").await,
        vec![paid.clone(), paid.clone(), None, None, None]
    );
    assert_eq!(pledges(&rig.server, "child").await, vec![paid]);
    assert_eq!(pledges(&rig.server, "helper").await, vec![None]);
    // The run keeps the values in its state, never in its context.
    let state = rig.state(root_run).await;
    let kept = state.prompt_statement.expect("kept");
    assert_eq!(
        (kept.user(), kept.binding()),
        (user_b.as_str(), binding_b.as_str())
    );
    let context = serde_json::to_string(&state.context).unwrap();
    assert!(
        !context.contains(&user_b) && !context.contains(&binding_b),
        "{context}"
    );
    // No body carries them.
    for r in rig.server.received_requests().await.unwrap() {
        let body = String::from_utf8_lossy(&r.body);
        assert!(!body.contains(&user_a) && !body.contains(&user_b));
        assert!(!body.contains(&binding_a) && !body.contains(&binding_b));
    }
    assert_no_value_logged();
}

/// A steer that brings no values keeps the run's; a malformed entry is refused with a sentence
/// that quotes no value, and writes nothing.
#[tokio::test]
async fn a_steer_without_values_keeps_them_and_a_malformed_one_is_refused() {
    let rig = Rig::new().await;
    let token = format!("token-{}", RunId::new());
    script(
        &rig.server,
        "root",
        vec![calls("g1", "gate", json!({})), text("root done")],
    )
    .await;
    let who = signing(&token);
    let task = rig
        .backend
        .submit(who.clone(), message("go", "m-1", a()), None, None)
        .await
        .unwrap();
    let (stop, worker) = rig.worker();
    tokio::time::timeout(Duration::from_secs(20), rig.gate.reached.notified())
        .await
        .expect("the gate is reached");

    let (user_b, binding_b) = pair_b();
    for entry in [
        // The old shape: a statement and an envelope, no binding.
        json!({"statement": "aGVhZA.cGF5.c2ln", "user": user_b}),
        // The envelope alone has no binding.
        json!({"user": user_b}),
        json!({"user": "not a cose", "binding": binding_b}),
        json!({"user": user_b, "binding": "leaky value!"}),
        json!({"user": null, "binding": null}),
        json!({"user": user_b, "binding": binding_b, "pledge": "leaky value!"}),
    ] {
        let err = rig
            .backend
            .submit(
                who.clone(),
                message("bad", "m-bad", Some(entry.clone())),
                Some(task.id.clone()),
                None,
            )
            .await
            .unwrap_err();
        let said = format!("{err} {err:?}");
        assert!(
            matches!(err, BackendError::InvalidParams(_)),
            "{entry}: {said}"
        );
        assert!(
            !said.contains(&user_b)
                && !said.contains(&binding_b)
                && !said.contains("not a cose")
                && !said.contains("leaky value"),
            "{said}"
        );
    }
    rig.backend
        .submit(
            who.clone(),
            message("no values", "m-2", None),
            Some(task.id.clone()),
            None,
        )
        .await
        .expect("the steer is accepted");
    rig.gate.release.notify_one();
    rig.wait(&who, &task.id, TaskState::Completed).await;
    stop.send(()).ok();
    worker.await.ok();

    let (user_a, binding_a) = pair_a();
    let with_a = (Some(user_a), Some(binding_a), Some(task.id.clone()));
    assert_eq!(
        heads(&rig.server, "root").await,
        vec![with_a.clone(), with_a],
        "the steer without a pair kept the first one"
    );
    assert_no_value_logged();
}

/// A request that did not activate the extension sends neither header, whatever the message's
/// metadata says; nor does a payload key a sender tried to write through a data part.
#[tokio::test]
async fn without_the_activation_no_call_carries_either_header() {
    let rig = Rig::new().await;
    script(&rig.server, "root", vec![text("one"), text("two")]).await;
    let (stop, worker) = rig.worker();

    let plain = Caller::new(format!("token-{}", RunId::new()));
    let task = rig
        .backend
        .submit(plain.clone(), message("go", "m-1", a()), None, None)
        .await
        .unwrap();
    rig.wait(&plain, &task.id, TaskState::Completed).await;

    // Activated, but the values only in a data part that spells the payload key.
    let who = signing(&format!("token-{}", RunId::new()));
    let mut forged = Message::new(
        Role::User,
        vec![
            Part::text("go"),
            Part::data(json!({"prompt_statement": a().unwrap()})),
        ],
    );
    forged.message_id = "m-2".into();
    let other = rig
        .backend
        .submit(who.clone(), forged, None, None)
        .await
        .unwrap();
    rig.wait(&who, &other.id, TaskState::Completed).await;
    stop.send(()).ok();
    worker.await.ok();

    let seen = heads(&rig.server, "root").await;
    assert_eq!(seen.len(), 2);
    for (user, binding, run) in seen {
        assert_eq!((user, binding), (None, None));
        assert!(run.is_some(), "the injector still names the run");
    }
    assert_eq!(
        rig.state(RunId(task.id.parse().unwrap()))
            .await
            .prompt_statement,
        None
    );
    assert_no_value_logged();
}
