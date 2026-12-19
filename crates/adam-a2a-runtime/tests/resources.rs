//! The pools of an agent over A2A (`resources/v1`, ADR 0117): a report when a task starts to work and
//! then at most every 2 seconds, as a `working` status update with no message, to a caller that
//! activated the extension **and** is named by the deployment, and to no other; none to anyone when
//! the list is empty; and a source that fails never fails the task. Over a real `Runtime` on the
//! in-memory store running a real `LlmAgent` with a scripted model.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use a2a::{Message, Part, Role, TaskState};
use adam_a2a::{Caller, RESOURCES_EXTENSION, TaskBackend, TaskEvent};
use adam_a2a_runtime::{Resources, RuntimeTaskBackend};
use adam_budget::{Limit, Pool, PoolUsage, Usage};
use adam_core::MemoryStore;
use adam_llm_agent::{LlmAgent, Tool, ToolCtx, ToolError, ToolOutput};
use adam_model::{DynModel, MockModel, ModelResponse, ToolCall, ToolSpec};
use adam_runtime::{BroadcastSink, Runtime};
use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};

/// Waits until the test lets it go.
struct Held(Arc<Notify>);

#[async_trait]
impl Tool for Held {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "held".into(),
            description: "waits".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        self.0.notified().await;
        Ok(ToolOutput::text("let go"))
    }
}

struct Rig {
    runtime: Runtime,
    backend: RuntimeTaskBackend,
    release: Arc<Notify>,
}

fn rig(resources: Option<Resources>) -> Rig {
    let release = Arc::new(Notify::new());
    let model = Arc::new(MockModel::new());
    model
        .push_response(ModelResponse::tool_calls(vec![ToolCall {
            id: "c1".into(),
            name: "held".into(),
            arguments: json!({}),
            ..Default::default()
        }]))
        .push_response(ModelResponse::text("done"));
    let model: DynModel = model;
    let agent = LlmAgent::builder("llm", model, "m")
        .dyn_tool(Arc::new(Held(Arc::clone(&release))))
        .build();
    let events = BroadcastSink::default();
    let runtime = Runtime::builder(Arc::new(MemoryStore::new()))
        .agent(agent)
        .event_sink(events.clone())
        .poll_interval(Duration::from_millis(10))
        .build();
    let mut backend = RuntimeTaskBackend::new(runtime.clone(), events, "llm")
        .with_poll_interval(Duration::from_millis(10));
    if let Some(resources) = resources {
        backend = backend.with_resources(resources);
    }
    Rig {
        runtime,
        backend,
        release,
    }
}

/// A source whose `inUse` of the model-call pool is the number of times it was read.
fn counting() -> (Resources, Arc<AtomicU64>) {
    let reads = Arc::new(AtomicU64::new(0));
    let seen = Arc::clone(&reads);
    let source = Arc::new(move || {
        let n = seen.fetch_add(1, Ordering::SeqCst) + 1;
        Some(Usage::new(
            [PoolUsage::new(Pool::ModelCalls, Limit::AtMost(2), n, 0)],
            None,
        ))
    });
    (Resources::new(source, ["token-1".to_owned()]), reads)
}

fn caller(subject: &str, activated: bool) -> Caller {
    let caller = Caller::new(subject);
    if activated {
        caller.with_extensions([RESOURCES_EXTENSION])
    } else {
        caller
    }
}

fn reports(events: &[TaskEvent]) -> Vec<Value> {
    events
        .iter()
        .filter_map(|event| match event {
            TaskEvent::Status(update) => update
                .metadata
                .as_ref()
                .and_then(|m| m.get(RESOURCES_EXTENSION))
                .cloned(),
            _ => None,
        })
        .collect()
}

/// Runs one task of `caller` that holds for `hold`; the events `caller` read to the stream's end, and the
/// state the stream ended in.
async fn run(rig: &Rig, caller: &Caller, hold: Duration) -> (Vec<TaskEvent>, TaskState) {
    let task = rig
        .backend
        .submit(
            caller.clone(),
            Message::new(Role::User, vec![Part::text("go")]),
            None,
            None,
        )
        .await
        .expect("submit");
    let mut stream = rig.backend.subscribe(caller, &task.id);
    let reader = tokio::spawn(async move {
        let mut events = Vec::new();
        while let Ok(Some(item)) =
            tokio::time::timeout(Duration::from_secs(20), stream.next()).await
        {
            events.push(item.expect("not an error"));
        }
        events
    });
    let (stop, rx) = oneshot::channel::<()>();
    let runtime = rig.runtime.clone();
    let worker = tokio::spawn(async move {
        let _ = runtime
            .run_worker(async {
                let _ = rx.await;
            })
            .await;
    });
    tokio::time::sleep(hold).await;
    rig.release.notify_one();
    let events = reader.await.unwrap();
    let _ = stop.send(());
    worker.await.unwrap();
    let state = events
        .iter()
        .rev()
        .find_map(|e| match e {
            TaskEvent::Status(update) => Some(update.status.state.clone()),
            TaskEvent::Snapshot(task) => Some(task.status.state.clone()),
            TaskEvent::Artifact(_) => None,
        })
        .expect("a state");
    (events, state)
}

#[tokio::test]
async fn a_named_caller_that_activated_it_is_sent_the_pools() {
    let (resources, _) = counting();
    let rig = rig(Some(resources));
    let (events, state) = run(&rig, &caller("token-1", true), Duration::from_millis(300)).await;
    let told = reports(&events);
    assert!(!told.is_empty(), "{events:#?}");
    assert_eq!(
        told[0],
        json!({"pools": {"modelCalls": {"limit": 2, "inUse": 1, "waiting": 0}}})
    );
    for event in &events {
        if let TaskEvent::Status(update) = event
            && update
                .metadata
                .as_ref()
                .is_some_and(|m| m.contains_key(RESOURCES_EXTENSION))
        {
            assert_eq!(update.status.state, TaskState::Working);
            assert!(update.status.message.is_none());
        }
    }
    assert_eq!(state, TaskState::Completed);
}

#[tokio::test]
async fn a_caller_that_is_not_named_or_did_not_ask_gets_no_report_and_no_error() {
    for who in [caller("token-2", true), caller("token-1", false)] {
        let (resources, reads) = counting();
        let rig = rig(Some(resources));
        let (events, state) = run(&rig, &who, Duration::from_millis(300)).await;
        assert!(reports(&events).is_empty(), "{who:?}: {events:#?}");
        assert_eq!(state, TaskState::Completed);
        assert_eq!(
            reads.load(Ordering::SeqCst),
            0,
            "the pools were read for nobody"
        );
    }
}

#[tokio::test]
async fn an_idle_task_is_reported_again_every_two_seconds_and_not_oftener() {
    let (resources, reads) = counting();
    let rig = rig(Some(resources));
    let (events, _) = run(&rig, &caller("token-1", true), Duration::from_millis(4_500)).await;
    let told = reports(&events);
    // At the start, then at 2 s and 4 s: three, never one per poll of 10 ms.
    assert_eq!(told.len(), 3, "{told:#?}");
    assert_eq!(reads.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn an_empty_list_has_no_recipient_and_is_not_an_error() {
    let source = Arc::new(|| panic!("never read: nobody is named"));
    let rig = rig(Some(Resources::new(source, [])));
    let (events, state) = run(&rig, &caller("token-1", true), Duration::from_millis(200)).await;
    assert!(reports(&events).is_empty());
    assert_eq!(state, TaskState::Completed);
}

#[tokio::test]
async fn a_source_that_fails_or_panics_neither_fails_nor_delays_the_task() {
    for source in [
        Arc::new(|| None) as adam_a2a_runtime::UsageSource,
        Arc::new(|| panic!("the pools cannot be read")),
    ] {
        let rig = rig(Some(Resources::new(source, ["token-1".to_owned()])));
        let (events, state) = run(&rig, &caller("token-1", true), Duration::from_millis(200)).await;
        assert!(reports(&events).is_empty());
        assert_eq!(state, TaskState::Completed);
    }
}

#[tokio::test]
async fn a_backend_with_no_resources_says_nothing() {
    let rig = rig(None);
    let (events, state) = run(&rig, &caller("token-1", true), Duration::from_millis(100)).await;
    assert!(reports(&events).is_empty());
    assert_eq!(state, TaskState::Completed);
}
