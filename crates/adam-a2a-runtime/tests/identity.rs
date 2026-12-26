//! `identity/v1` on the A2A backend (ADR 0072): a message that carries a bad assertion, or none when
//! the agent needs one, is refused before anything is written; a good one puts the person's facts
//! into the run's context; a message with none takes them away; and a task never changes person.
//!
//! A real `LlmAgent` on a real `Runtime` over `MemoryStore`, as in `access_tier.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use a2a::{Message, Part, Role, Task};
use adam_a2a::{
    BackendError, Caller, IDENTITY_EXTENSION, STEER_EXTENSION, THREAD_TOOLS_EXTENSION, TaskBackend,
};
use adam_a2a_runtime::{CONTEXT_VERIFIED_PERSON, RuntimeTaskBackend, task_id_for, verified_person};
use adam_core::{DynStore, MemoryStore, RunId};
use adam_llm_agent::{LlmAgent, Tool, ToolCtx, ToolError, ToolOutput};
use adam_model::{DynModel, MockModel, ToolCall, ToolSpec};
use adam_person::testkit::{ManualClock, Minter, StaticKeys, claims};
use adam_person::{PersonGate, PersonMode, Project, ProjectMemory, ProjectRole};
use adam_runtime::{BroadcastSink, Runtime};
use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};

const ISS: &str = "https://orchestrator.example.test";
const AUD: &str = "https://coder.example.test/.well-known/agent-card.json";
const THR: &str = "4fbcd5b6-5c1e-4d57-9b1e-0a6f4a9d2c11";
const IAT: i64 = 1_800_000_000;
const ADA: &str = "ada-pseudonym";
const BOB: &str = "bob-pseudonym";

fn uniq(prefix: &str) -> String {
    format!("{prefix}-{}", RunId::new())
}

struct GateTool {
    reached: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl Tool for GateTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "gate".into(),
            description: "waits".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.reached.notify_one();
        self.release.notified().await;
        Ok(ToolOutput::text("released"))
    }
}

fn minter() -> Minter {
    Minter::new("k1", std::array::from_fn(|i| u8::try_from(i).unwrap()))
}

struct Rig {
    name: String,
    mock: Arc<MockModel>,
    reached: Arc<Notify>,
    release: Arc<Notify>,
    runtime: Runtime,
    backend: RuntimeTaskBackend,
    keys: Arc<StaticKeys>,
}

impl Rig {
    fn new(mode: Option<PersonMode>) -> Self {
        let name = uniq("identity");
        let store: DynStore = Arc::new(MemoryStore::new());
        let mock = Arc::new(MockModel::new());
        let model: DynModel = mock.clone();
        let (reached, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let agent = LlmAgent::builder(&name, model, "m")
            .tool(GateTool {
                reached: reached.clone(),
                release: release.clone(),
            })
            .build();
        let events = BroadcastSink::default();
        let runtime = Runtime::builder(store)
            .agent(agent)
            .event_sink(events.clone())
            .poll_interval(Duration::from_millis(10))
            .build();
        let keys = Arc::new(StaticKeys::new(minter().key_set()));
        let mut backend = RuntimeTaskBackend::new(runtime.clone(), events, name.clone())
            .with_poll_interval(Duration::from_millis(10));
        if let Some(mode) = mode {
            let clock = ManualClock::at(IAT + 10);
            backend = backend.with_person_gate(Arc::new(PersonGate::with_clock(
                mode,
                ISS,
                AUD,
                keys.clone(),
                clock,
            )));
        }
        Self {
            name,
            mock,
            reached,
            release,
            runtime,
            backend,
            keys,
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

    async fn context_of(&self, task: &Task) -> Value {
        let run = RunId(task.id.parse().unwrap());
        self.runtime.view(run).await.unwrap().unwrap().state["context"].clone()
    }

    async fn person_of(&self, task: &Task) -> Option<Value> {
        self.context_of(task)
            .await
            .get(CONTEXT_VERIFIED_PERSON)
            .cloned()
    }
}

fn activated(who: &str) -> Caller {
    Caller::new(format!("token-{who}")).with_extensions([IDENTITY_EXTENSION, STEER_EXTENSION])
}

fn plain(who: &str) -> Caller {
    Caller::new(format!("token-{who}"))
}

fn assertion(sub: &str, jti: &str) -> String {
    minter().mint(&claims(ISS, AUD, sub, THR, jti, IAT, 300))
}

/// As [`assertion`], for a message in a chat of `project` that every member reads.
fn in_project(sub: &str, jti: &str, project: &str) -> String {
    let mut claims = claims(ISS, AUD, sub, THR, jti, IAT, 300);
    claims.project = Some(Project {
        id: project.to_owned(),
        role: ProjectRole::Member,
        memory: Some(ProjectMemory::Write),
    });
    minter().mint(&claims)
}

fn with(text: &str, id: &str, token: Option<&str>) -> Message {
    let mut m = Message::new(Role::User, vec![Part::text(text)]);
    m.message_id = id.into();
    if let Some(token) = token {
        m.metadata = Some(HashMap::from([(
            IDENTITY_EXTENSION.to_owned(),
            json!({"assertion": token, "expiresAt": "2027-01-15T08:05:00Z"}),
        )]));
    }
    m
}

fn refused(error: &BackendError) -> bool {
    matches!(error, BackendError::InvalidParams(m) if m.contains("not verified")
        || m.contains("needs to know who you are")
        || m.contains("another person"))
}

#[tokio::test]
async fn a_valid_assertion_puts_the_persons_facts_into_the_run_and_never_the_assertion() {
    let rig = Rig::new(Some(PersonMode::Required));
    let who = uniq("a");
    let token = assertion(ADA, "m-0");
    let task = rig
        .backend
        .submit(activated(&who), with("hi", "m-0", Some(&token)), None, None)
        .await
        .unwrap();
    assert_eq!(rig.person_of(&task).await, Some(json!({"sub": ADA})));
    let context = rig.context_of(&task).await;
    let person = verified_person(context.as_object().unwrap()).unwrap();
    assert_eq!(person.sub, ADA);
    // The assertion is nowhere in the run's state, the task or its history.
    let run = RunId(task.id.parse().unwrap());
    let state = rig
        .runtime
        .view(run)
        .await
        .unwrap()
        .unwrap()
        .state
        .to_string();
    assert!(!state.contains(&token) && !state.contains(token.split('.').nth(2).unwrap()));
    let got = rig
        .backend
        .get(&activated(&who), &task.id)
        .await
        .unwrap()
        .unwrap();
    assert!(!format!("{got:?}").contains(token.split('.').nth(2).unwrap()));
}

#[tokio::test]
async fn a_bad_assertion_is_refused_before_anything_is_written_in_every_mode_that_reads() {
    for mode in [PersonMode::Optional, PersonMode::Required] {
        let rig = Rig::new(Some(mode));
        let who = uniq("b");
        let good = assertion(ADA, "m-x");
        let mut forged = good.clone();
        forged.pop();
        forged.push(if good.ends_with('A') { 'B' } else { 'A' });
        let wrong_audience = minter().mint(&claims(
            ISS,
            "https://other.example/c",
            ADA,
            THR,
            "m-x",
            IAT,
            300,
        ));
        let expired = minter().mint(&claims(ISS, AUD, ADA, THR, "m-x", IAT - 1000, 300));
        for (why, token) in [
            ("forged", forged),
            ("audience", wrong_audience),
            ("expired", expired),
            ("not a token", "x.y.z".to_owned()),
            // `jti` is another message's.
            ("replayed on another message", assertion(ADA, "m-other")),
        ] {
            let err = rig
                .backend
                .submit(activated(&who), with("hi", "m-x", Some(&token)), None, None)
                .await
                .unwrap_err();
            assert!(refused(&err), "{mode:?} {why}: {err:?}");
            let run = task_id_for(&rig.name, &format!("token-{who}"), None, "m-x");
            assert!(rig.runtime.view(run).await.unwrap().is_none(), "{why}");
        }
    }
}

#[tokio::test]
async fn the_assertion_must_be_for_the_thread_of_the_grant_the_message_carries() {
    let rig = Rig::new(Some(PersonMode::Required));
    let who = uniq("t");
    let token = assertion(ADA, "m-g");
    let grant = |thread: &str| {
        json!({"url": format!("https://orchestrator.example.test/thread-tools/{thread}/mcp"),
               "token": "a.b.c", "expiresAt": "2027-01-15T10:00:00Z"})
    };
    let mut other = with("hi", "m-g", Some(&token));
    other
        .metadata
        .as_mut()
        .unwrap()
        .insert(THREAD_TOOLS_EXTENSION.to_owned(), grant("another-thread"));
    let err = rig
        .backend
        .submit(activated(&who), other, None, None)
        .await
        .unwrap_err();
    assert!(refused(&err), "{err:?}");
    let mut same = with("hi", "m-g", Some(&token));
    same.metadata
        .as_mut()
        .unwrap()
        .insert(THREAD_TOOLS_EXTENSION.to_owned(), grant(THR));
    let task = rig
        .backend
        .submit(activated(&who), same, None, None)
        .await
        .unwrap();
    assert_eq!(rig.person_of(&task).await, Some(json!({"sub": ADA})));
}

#[tokio::test]
async fn required_refuses_a_message_with_no_assertion_and_one_that_did_not_activate_the_extension()
{
    let rig = Rig::new(Some(PersonMode::Required));
    let who = uniq("r");
    let token = assertion(ADA, "m-0");
    let err = rig
        .backend
        .submit(activated(&who), with("hi", "m-0", None), None, None)
        .await
        .unwrap_err();
    assert!(refused(&err), "{err:?}");
    // The assertion is in the metadata, and the request did not activate the extension.
    let err = rig
        .backend
        .submit(plain(&who), with("hi", "m-1", Some(&token)), None, None)
        .await
        .unwrap_err();
    assert!(refused(&err), "{err:?}");
    for id in ["m-0", "m-1"] {
        let run = task_id_for(&rig.name, &format!("token-{who}"), None, id);
        assert!(rig.runtime.view(run).await.unwrap().is_none());
    }
}

#[tokio::test]
async fn optional_serves_a_message_with_no_assertion_as_no_person() {
    let rig = Rig::new(Some(PersonMode::Optional));
    let who = uniq("o");
    let task = rig
        .backend
        .submit(activated(&who), with("hi", "m-0", None), None, None)
        .await
        .unwrap();
    assert_eq!(rig.person_of(&task).await, None);
    let token = assertion(ADA, "m-1");
    let task = rig
        .backend
        .submit(plain(&who), with("hi", "m-1", Some(&token)), None, None)
        .await
        .unwrap();
    assert_eq!(rig.person_of(&task).await, None, "not activated: not read");
}

#[tokio::test]
async fn off_and_no_gate_change_nothing() {
    for mode in [None, Some(PersonMode::Off)] {
        let rig = Rig::new(mode);
        let who = uniq("n");
        // Even a message that names garbage is served as it always was.
        let task = rig
            .backend
            .submit(
                activated(&who),
                with("hi", "m-0", Some("garbage")),
                None,
                None,
            )
            .await
            .unwrap();
        let context = rig.context_of(&task).await;
        assert!(context.get(CONTEXT_VERIFIED_PERSON).is_none(), "{mode:?}");
        assert_eq!(rig.keys.fetches(), 0);
    }
}

#[tokio::test]
async fn keys_that_cannot_be_had_make_the_message_fail_retryably_and_write_nothing() {
    let rig = Rig::new(Some(PersonMode::Required));
    rig.keys.set_down(true);
    let who = uniq("k");
    let token = assertion(ADA, "m-0");
    let err = rig
        .backend
        .submit(activated(&who), with("hi", "m-0", Some(&token)), None, None)
        .await
        .unwrap_err();
    assert!(matches!(err, BackendError::Unavailable { .. }), "{err:?}");
    let run = task_id_for(&rig.name, &format!("token-{who}"), None, "m-0");
    assert!(rig.runtime.view(run).await.unwrap().is_none());
}

async fn wait_done(rig: &Rig, who: &Caller, id: &str) {
    for _ in 0..2000 {
        let task = rig.backend.get(who, id).await.unwrap().unwrap();
        if task.status.state == a2a::TaskState::Completed {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("task {id} never completed");
}

fn script_a_gated_run(rig: &Rig) {
    rig.mock
        .push_tool_calls(vec![ToolCall {
            id: "c1".into(),
            name: "gate".into(),
            arguments: json!({}),
            ..Default::default()
        }])
        .push_text("done");
}

/// A task never leaves its project: the same person's message from outside it, or from another one, is
/// refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_task_never_changes_project() {
    let rig = Rig::new(Some(PersonMode::Required));
    let who = uniq("s");
    let first = in_project(ADA, "m-0", "p-1");
    let task = rig
        .backend
        .submit(activated(&who), with("go", "m-0", Some(&first)), None, None)
        .await
        .unwrap();
    let held = json!({"sub": ADA, "project": {"id": "p-1", "role": "member", "memory": "write"}});
    assert_eq!(rig.person_of(&task).await, Some(held.clone()));
    for (id, token) in [
        ("m-1", assertion(ADA, "m-1")),
        ("m-2", in_project(ADA, "m-2", "p-2")),
        ("m-3", in_project(BOB, "m-3", "p-1")),
    ] {
        let message = with("more", id, Some(&token));
        let (task_id, context) = (Some(task.id.clone()), Some(task.context_id.clone()));
        let sent = rig
            .backend
            .submit(activated(&who), message, task_id, context);
        let err = sent.await.unwrap_err();
        assert!(refused(&err), "{err:?}");
    }
    assert_eq!(rig.person_of(&task).await, Some(held));
}

/// The people of a project share its chats: what one asked is there for the next, whose run is their
/// own. Nobody else goes on from it, and it goes on from nobody's own chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_finished_task_of_a_project_is_the_past_of_its_people_alone() {
    let rig = Rig::new(Some(PersonMode::Required));
    let who = uniq("s");
    let (stop, handle) = rig.worker();
    let mut sent = 0;
    let mut send =
        async |token: &dyn Fn(&str) -> String, context: Option<&str>, past: Option<&str>| {
            rig.mock.push_text("done");
            let id = format!("m-{sent}");
            sent += 1;
            let mut message = with(&format!("ask {id}"), &id, Some(&token(&id)));
            message.reference_task_ids = past.map(|past| vec![past.to_owned()]);
            let context = context.map(str::to_owned);
            let sent = rig.backend.submit(activated(&who), message, None, context);
            let task = sent.await.unwrap();
            wait_done(&rig, &activated(&who), &task.id).await;
            // What the model was shown last says whether the past came along.
            let shown = format!("{:?}", rig.mock.requests().last().unwrap());
            (task, shown.contains("ask m-0"))
        };
    let adas = |id: &str| in_project(ADA, id, "p-1");
    let bobs = |id: &str| in_project(BOB, id, "p-1");
    let (first, _) = send(&adas, None, None).await;
    let context = Some(first.context_id.as_str());
    let past = Some(first.id.as_str());
    let (second, continued) = send(&bobs, context, past).await;
    assert!(continued, "bob reads the chat, so his run knows it");
    let person = rig.person_of(&second).await.unwrap();
    assert_eq!(person["sub"], BOB);
    for token in [
        &(|id: &str| assertion(ADA, id)) as &dyn Fn(&str) -> String,
        &|id: &str| in_project(ADA, id, "p-2"),
    ] {
        let (_, continued) = send(token, context, past).await;
        assert!(!continued);
    }
    let _ = stop.send(());
    handle.await.unwrap();
}

/// A message for another person's task is refused and delivers nothing; the same person's is taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_task_never_changes_person() {
    let rig = Rig::new(Some(PersonMode::Optional));
    script_a_gated_run(&rig);
    let who = uniq("s");
    let (stop, handle) = rig.worker();
    let first = assertion(ADA, "m-0");
    let task = rig
        .backend
        .submit(activated(&who), with("go", "m-0", Some(&first)), None, None)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(20), rig.reached.notified())
        .await
        .expect("the tool is reached");

    let bobs = assertion(BOB, "m-1");
    let err = rig
        .backend
        .submit(
            activated(&who),
            with("mine now", "m-1", Some(&bobs)),
            Some(task.id.clone()),
            Some(task.context_id.clone()),
        )
        .await
        .unwrap_err();
    assert!(refused(&err), "{err:?}");
    let again = assertion(ADA, "m-2");
    rig.backend
        .submit(
            activated(&who),
            with("more", "m-2", Some(&again)),
            Some(task.id.clone()),
            Some(task.context_id.clone()),
        )
        .await
        .unwrap();
    rig.release.notify_one();
    wait_done(&rig, &activated(&who), &task.id).await;
    assert_eq!(
        rig.person_of(&task).await,
        Some(json!({"sub": ADA})),
        "Bob's message was never delivered"
    );
    let _ = stop.send(());
    handle.await.unwrap();
}

/// The newest message decides: one with no assertion takes the person away, and a run that goes on
/// does not act as the person of an earlier message.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_with_no_assertion_clears_the_person() {
    let rig = Rig::new(Some(PersonMode::Optional));
    script_a_gated_run(&rig);
    let who = uniq("c");
    let (stop, handle) = rig.worker();
    let first = assertion(ADA, "m-0");
    let task = rig
        .backend
        .submit(activated(&who), with("go", "m-0", Some(&first)), None, None)
        .await
        .unwrap();
    assert_eq!(rig.person_of(&task).await, Some(json!({"sub": ADA})));
    tokio::time::timeout(Duration::from_secs(20), rig.reached.notified())
        .await
        .expect("the tool is reached");
    rig.backend
        .submit(
            activated(&who),
            with("anonymous", "m-1", None),
            Some(task.id.clone()),
            Some(task.context_id.clone()),
        )
        .await
        .unwrap();
    rig.release.notify_one();
    wait_done(&rig, &activated(&who), &task.id).await;
    assert_eq!(rig.person_of(&task).await, None);
    let _ = stop.send(());
    handle.await.unwrap();
}
