//! A chat made with one tool set and continued with a larger one, over the real Responses client,
//! against a fake that refuses what llama.cpp's Responses route refuses: an input item whose type
//! it does not know (`additional_tools`) and an assistant item without a `type` ("Cannot determine
//! type of 'item'"). The fake follows `tools/server/server-chat.cpp`.
//!
//! The model's profile decides: without `additionalTools` a tool that appears after the first call
//! is a suffix of the array, so the chat works, including a chat whose history already holds an
//! addition record from before; with it the item is sent, to an endpoint that takes it.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_llm_agent::{
    LlmAgent, SourceCtx, ToolCtx, ToolError, ToolOutput, ToolSource, user_message,
};
use adam_model::{DynModel, ModelProfiles, ToolSpec};
use adam_model_responses::{ResponsesClient, ResponsesConfig};
use adam_runtime::{CollectingSink, ManualClock, RetryPolicy, Runtime};
use async_trait::async_trait;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// The first item the fake refuses, if any. Its judgement is `server-chat.cpp`'s: a message of a
/// user, system or developer; an assistant message that has `type: "message"`; a function call; its
/// output; reasoning. Anything else is "Cannot determine type of 'item'".
fn refused_item(body: &Value) -> Option<Value> {
    body["input"]
        .as_array()?
        .iter()
        .enumerate()
        .find_map(|(at, item)| {
            let ty = item["type"].as_str();
            let role = item["role"].as_str();
            // A developer message becomes `system`; Qwen's template refuses one that is not first.
            let known = matches!(role, Some("user" | "system"))
                || (role == Some("developer") && at == 0)
                || matches!((ty, role), (Some("message"), Some("assistant")))
                || matches!(
                    ty,
                    Some("function_call" | "function_call_output" | "reasoning")
                );
            (!known).then(|| item.clone())
        })
}

/// A tool a person turns on in the middle of the chat.
struct Late(Arc<AtomicBool>);

#[async_trait]
impl ToolSource for Late {
    async fn specs(&self, _ctx: &SourceCtx) -> Vec<ToolSpec> {
        if !self.0.load(SeqCst) {
            return Vec::new();
        }
        vec![ToolSpec {
            name: "late__ping".into(),
            description: "pings".into(),
            parameters: json!({"type": "object"}),
        }]
    }

    async fn call(
        &self,
        _ctx: &ToolCtx,
        name: &str,
        _args: Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        (name == "late__ping").then(|| Ok(ToolOutput::text("pong")))
    }
}

fn response(output: Vec<Value>) -> Value {
    json!({
        "id": "resp_1", "object": "response", "status": "completed", "error": null,
        "incomplete_details": null, "output": output,
        "usage": {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2},
    })
}

fn text(words: &str) -> Value {
    json!({
        "id": "msg_1", "type": "message", "status": "completed", "role": "assistant",
        "content": [{"type": "output_text", "text": words, "annotations": []}]
    })
}

fn call(id: &str, name: &str) -> Value {
    json!({
        "id": "fc_1", "type": "function_call", "status": "completed",
        "call_id": id, "name": name, "arguments": "{}"
    })
}

/// The fake endpoint. It records every body it was sent. A request with an item it does not know
/// is a 400 with llama.cpp's words when `strict`. Its answers follow the script: a call of
/// `current_time` (which turns `late` on), then the call of the tool that appeared, then words;
/// afterwards words.
struct Endpoint {
    strict: bool,
    late: Arc<AtomicBool>,
    seen: Arc<std::sync::Mutex<Vec<Value>>>,
    calls: AtomicUsize,
    script: bool,
}

impl Respond for Endpoint {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        self.seen.lock().unwrap().push(body.clone());
        if self.strict && refused_item(&body).is_some() {
            return ResponseTemplate::new(400).set_body_json(json!({
                "error": {
                    "code": 400, "type": "invalid_request_error",
                    "message": "Cannot determine type of 'item'"
                }
            }));
        }
        let n = self.calls.fetch_add(1, SeqCst);
        let output = match (self.script, n) {
            (true, 0) => {
                self.late.store(true, SeqCst);
                vec![call("call_1", "current_time")]
            }
            (true, 1) => vec![call("call_2", "late__ping")],
            _ => vec![text("done")],
        };
        ResponseTemplate::new(200).set_body_json(response(output))
    }
}

struct Rig {
    rt: Runtime,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    worker: Option<tokio::task::JoinHandle<()>>,
}

impl Rig {
    fn new(store: DynStore, url: &str, declared: bool, late: Arc<AtomicBool>) -> Self {
        let profiles: ModelProfiles = serde_json::from_value(
            json!({"profiles": {"test-model": {"additionalTools": declared}}}),
        )
        .unwrap();
        let client = ResponsesClient::new(ResponsesConfig::new(
            format!("{url}/v1"),
            secrecy::SecretString::from("k"),
        ))
        .unwrap()
        .with_profiles(profiles);
        let model: DynModel = Arc::new(client);
        let agent = LlmAgent::builder("llm", model, "test-model")
            .instructions("be brief")
            .stream_text(false)
            .tool_source(Late(late))
            .build();
        let rt = Runtime::builder(store)
            .agent(agent)
            .clock(ManualClock::new())
            .event_sink(CollectingSink::new())
            .worker_id("w")
            .poll_interval(Duration::from_millis(10))
            .lease_ttl(Duration::from_secs(10))
            .retry(RetryPolicy::new(1).with_backoff(Duration::ZERO, Duration::ZERO))
            .build();
        let (stop, rx) = tokio::sync::oneshot::channel::<()>();
        let worker_rt = rt.clone();
        let worker = tokio::spawn(async move {
            worker_rt
                .run_worker(async {
                    let _ = rx.await;
                })
                .await
                .expect("worker result");
        });
        Self {
            rt,
            stop: Some(stop),
            worker: Some(worker),
        }
    }

    async fn say(&self, words: &str, conversation: &str) -> (RunStatus, Option<String>) {
        let run: RunId = self
            .rt
            .start("llm", user_message(words), Some(conversation))
            .await
            .expect("start");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let view = self.rt.view(run).await.unwrap().unwrap();
            if matches!(view.status, RunStatus::Done | RunStatus::Failed) {
                return (view.status, view.error);
            }
            assert!(Instant::now() < deadline, "timed out: {view:#?}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        self.worker.take().unwrap().await.unwrap();
    }
}

async fn endpoint(
    strict: bool,
    script: bool,
) -> (
    MockServer,
    Arc<std::sync::Mutex<Vec<Value>>>,
    Arc<AtomicBool>,
) {
    let server = MockServer::start().await;
    let late = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(Endpoint {
            strict,
            late: late.clone(),
            seen: seen.clone(),
            calls: AtomicUsize::new(0),
            script,
        })
        .mount(&server)
        .await;
    (server, seen, late)
}

fn names(body: &Value) -> Vec<String> {
    body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect()
}

/// The chat of the report: the first call has one tool set, a tool appears, the chat goes on. On an
/// endpoint that does not know `additional_tools` and a model that does not declare it, every
/// request is one the endpoint accepts, and the new tool is in the array.
#[tokio::test]
async fn a_tool_that_appears_mid_chat_does_not_reach_an_endpoint_as_an_unknown_item() {
    let (server, seen, late) = endpoint(true, true).await;
    let rig = Rig::new(Arc::new(MemoryStore::new()), &server.uri(), false, late);
    let (status, error) = rig.say("what time is it?", "chat").await;
    assert_eq!(status, RunStatus::Done, "{error:?}");
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 3);
    assert!(!names(&seen[0]).contains(&"late__ping".to_owned()));
    assert!(names(&seen[1]).contains(&"late__ping".to_owned()));
    assert!(seen.iter().all(|b| refused_item(b).is_none()));
    rig.stop().await;
}

/// A chat that is already stuck: its history holds the addition record a declaring model wrote. The
/// next message, on a model that does not declare, is answered.
#[tokio::test]
async fn a_chat_whose_history_holds_an_addition_goes_on_on_the_next_message() {
    let store: DynStore = Arc::new(MemoryStore::new());
    // The chat as it was made: an endpoint that takes the item, a model that sends it.
    let (open, open_seen, open_late) = endpoint(false, true).await;
    let first = Rig::new(store.clone(), &open.uri(), true, open_late);
    let (status, error) = first.say("what time is it?", "chat").await;
    assert_eq!(status, RunStatus::Done, "{error:?}");
    assert!(
        open_seen
            .lock()
            .unwrap()
            .iter()
            .any(|b| b.to_string().contains("additional_tools")),
        "the first chat did write the record"
    );
    first.stop().await;
    // The same chat, on the endpoint that refuses it, with the model undeclared.
    let (strict, seen, late) = endpoint(true, false).await;
    late.store(true, SeqCst);
    let second = Rig::new(store, &strict.uri(), false, late);
    let (status, error) = second.say("and now?", "chat").await;
    assert_eq!(status, RunStatus::Done, "{error:?}");
    let seen = seen.lock().unwrap().clone();
    assert!(!seen.is_empty());
    assert!(
        seen[0].to_string().contains("what time is it?"),
        "the chat's history is sent: {}",
        seen[0]
    );
    assert!(seen.iter().all(|b| refused_item(b).is_none()), "{seen:?}");
    assert!(names(&seen[0]).contains(&"late__ping".to_owned()));
    second.stop().await;
}

/// The declaration is the way to the item: a model that declares it gets it.
#[tokio::test]
async fn a_model_that_declares_it_gets_the_additional_tools_item() {
    let (server, seen, late) = endpoint(false, true).await;
    let rig = Rig::new(Arc::new(MemoryStore::new()), &server.uri(), true, late);
    let (status, error) = rig.say("what time is it?", "chat").await;
    assert_eq!(status, RunStatus::Done, "{error:?}");
    let seen = seen.lock().unwrap().clone();
    assert!(seen[1].to_string().contains("additional_tools"));
    assert!(!names(&seen[1]).contains(&"late__ping".to_owned()));
    rig.stop().await;
}
