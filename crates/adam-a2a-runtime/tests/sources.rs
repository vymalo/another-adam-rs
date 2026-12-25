//! The `sources` artifact of `steps/v1`: the links an answer cites that a tool gave the run, told to
//! a client that activated the extension, beside the answer they are for, live and in the task.
//!
//! A real `LlmAgent` on a real `Runtime` over `MemoryStore`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use a2a::{Artifact, Message, Part, PartContent, Role, Task, TaskState};
use adam_a2a::{Caller, STEPS_EXTENSION, TaskBackend as _, TaskEvent};
use adam_a2a_runtime::RuntimeTaskBackend;
use adam_core::MemoryStore;
use adam_llm_agent::{FnTool, LlmAgent, StepIo, ToolOutput};
use adam_model::{MockModel, ToolCall};
use adam_runtime::{BroadcastSink, Runtime};
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::sync::oneshot;

const ANSWER: &str = "It is [so](https://a.example/one), and maybe https://memory.example/x.";

/// What `caller` hears of one run that searches and answers `answer`: the `sources` artifacts of the
/// stream, the id of the completed message after them, and the task as it is read afterwards.
async fn read(caller: Caller, answer: &str, io: StepIo) -> (Vec<Artifact>, String, Task) {
    let model = Arc::new(MockModel::new());
    model.push_tool_calls(vec![ToolCall::new("c1", "search", json!({"q": "x"}))]);
    model.push_text(answer);
    let search = FnTool::raw(
        "search",
        "Search",
        json!({"type": "object", "properties": {"q": {"type": "string"}}}),
        |_ctx, _args| async {
            let found = json!([{"url": "https://a.example/one", "title": "One tok-123",
                                "snippet": "the words"},
                               {"url": "https://a.example/two", "title": "Two"}]);
            Ok::<_, adam_llm_agent::ToolError>(ToolOutput::text(found.to_string()))
        },
    );
    let agent = LlmAgent::builder("finder", model, "m")
        .tool(search)
        .step_io(io)
        .build();
    let events = BroadcastSink::default();
    let runtime = Runtime::builder(Arc::new(MemoryStore::new()))
        .agent(agent)
        .event_sink(events.clone())
        .poll_interval(Duration::from_millis(10))
        .build();
    let backend = RuntimeTaskBackend::new(runtime.clone(), events, "finder")
        .with_poll_interval(Duration::from_millis(10));
    let ask = Message::new(Role::User, vec![Part::text("is it so?")]);
    let task = backend
        .submit(caller.clone(), ask, None, None)
        .await
        .expect("submit");
    let mut stream = backend.subscribe(&caller, &task.id);
    let (stop, rx) = oneshot::channel::<()>();
    let worker = tokio::spawn(async move {
        let _ = runtime
            .run_worker(async {
                let _ = rx.await;
            })
            .await;
    });
    let (mut told, mut said) = (Vec::new(), None);
    while let Some(event) = tokio::time::timeout(Duration::from_secs(10), stream.next())
        .await
        .expect("timed out")
    {
        match event.expect("no error") {
            TaskEvent::Artifact(update) if update.artifact.name.as_deref() == Some("sources") => {
                assert!(said.is_none(), "the sources come before the end");
                told.push(update.artifact);
            }
            TaskEvent::Status(update) if update.status.state == TaskState::Completed => {
                said = update.status.message.map(|m| m.message_id);
            }
            _ => {}
        }
    }
    let _ = stop.send(());
    worker.await.unwrap();
    let task = backend.get(&caller, &task.id).await.unwrap().unwrap();
    (told, said.expect("an answer"), task)
}

fn steps() -> Caller {
    Caller::new("token-0").with_extensions([STEPS_EXTENSION])
}

fn data(artifact: &Artifact) -> &Value {
    match &artifact.parts[0].content {
        PartContent::Data(data) => data,
        other => panic!("not data: {other:?}"),
    }
}

#[tokio::test]
async fn an_answers_sources_are_told_once_with_the_id_of_the_answer() {
    let io = StepIo::default().redact(|text| text.replace("tok-123", "[hidden]"));
    let (told, answer, task) = read(steps(), ANSWER, io).await;
    assert_eq!(told.len(), 1);
    // The link from the model's memory is not there, nor the page the answer does not cite.
    assert_eq!(
        data(&told[0]),
        &json!({"messageId": answer, "sources": [
            {"url": "https://a.example/one", "title": "One [hidden]", "snippet": "the words"}
        ]})
    );
    assert_eq!(task.status.message.unwrap().message_id, answer);
    assert_eq!(task.artifacts.unwrap(), told, "the task says the same");
}

#[tokio::test]
async fn a_client_without_steps_hears_of_no_sources() {
    let (told, _, task) = read(Caller::new("token-0"), ANSWER, StepIo::default()).await;
    assert!(told.is_empty());
    assert!(task.artifacts.is_none());
}

#[tokio::test]
async fn an_answer_that_cites_no_page_of_a_tool_has_no_sources() {
    let answer = "Yes: https://memory.example/x";
    let (told, _, task) = read(steps(), answer, StepIo::default()).await;
    assert!(told.is_empty());
    assert!(task.artifacts.is_none());
}

#[tokio::test]
async fn an_agent_that_shows_no_output_names_the_link_alone() {
    let (told, _, _) = read(steps(), ANSWER, StepIo::off()).await;
    assert_eq!(
        data(&told[0])["sources"],
        json!([{"url": "https://a.example/one"}])
    );
}
