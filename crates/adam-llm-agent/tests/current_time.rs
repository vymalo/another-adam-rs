//! Every agent has the built-in `current_time` tool: its first request lists it, after the agent's
//! own tools, and a tool the agent registered under that name wins.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_core::{DynStore, MemoryStore, RunStatus};
use adam_llm_agent::{
    CURRENT_TIME_TOOL, LlmAgent, Tool, ToolCtx, ToolError, ToolOutput, user_message,
};
use adam_model::{DynModel, Message, MockModel, ToolCall, ToolSpec};
use adam_runtime::Runtime;
use async_trait::async_trait;
use serde_json::{Value, json};

/// A host's own `current_time`, which answers a fixed text.
struct OwnTime;

#[async_trait]
impl Tool for OwnTime {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "current_time".into(),
            description: "the host's own clock".into(),
            parameters: json!({"type": "object"}),
        }
    }
    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text("host time"))
    }
}

/// Run one message through `agent` (scripted by `mock`) and return when the run is done.
async fn run_to_done(agent: LlmAgent) {
    let store: DynStore = Arc::new(MemoryStore::new());
    let rt = Runtime::builder(store)
        .agent(agent)
        .worker_id("w")
        .poll_interval(Duration::from_millis(20))
        .lease_ttl(Duration::from_secs(10))
        .build();
    let run = rt
        .start("llm", user_message("what time is it?"), None)
        .await
        .expect("start");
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
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let view = rt.view(run).await.expect("view").expect("run exists");
        if view.status == RunStatus::Done {
            break;
        }
        assert!(Instant::now() < deadline, "timed out; last view: {view:#?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let _ = stop.send(());
    worker.await.expect("worker task").expect("worker result");
}

fn call_time() -> ToolCall {
    ToolCall {
        id: "c1".into(),
        name: CURRENT_TIME_TOOL.into(),
        arguments: json!({}),
        ..Default::default()
    }
}

#[tokio::test]
async fn the_first_request_lists_current_time_and_a_call_answers_the_clock() {
    let mock = Arc::new(MockModel::new());
    let model: DynModel = mock.clone();
    let agent = LlmAgent::builder("llm", model, "m")
        .try_build()
        .expect("builds");
    mock.push_tool_calls(vec![call_time()]).push_text("done");
    let before = jiff::Timestamp::now().as_millisecond();
    run_to_done(agent).await;

    let requests = mock.requests();
    let names: Vec<&str> = requests[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert!(names.contains(&"current_time"), "{names:?}");
    let result = requests[1]
        .messages
        .iter()
        .find_map(|m| match m {
            Message::Tool { content, .. } => Some(content.clone()),
            _ => None,
        })
        .expect("a tool result");
    let value: Value = serde_json::from_str(&result).expect("json answer");
    let ms = value["epoch_ms"].as_i64().expect("epoch_ms");
    assert!((ms - before).abs() <= 5_000, "{ms} vs {before}");
    let utc: jiff::Timestamp = value["utc"]
        .as_str()
        .expect("utc")
        .parse()
        .expect("rfc3339");
    assert_eq!(utc.as_millisecond(), ms);
}

#[tokio::test]
async fn an_agent_that_registers_its_own_current_time_keeps_it() {
    let mock = Arc::new(MockModel::new());
    let model: DynModel = mock.clone();
    let agent = LlmAgent::builder("llm", model, "m")
        .tool(OwnTime)
        .try_build()
        .expect("an own current_time is not a duplicate");
    mock.push_tool_calls(vec![call_time()]).push_text("done");
    run_to_done(agent).await;

    let requests = mock.requests();
    let count = requests[0]
        .tools
        .iter()
        .filter(|t| t.name == "current_time")
        .count();
    assert_eq!(count, 1);
    assert_eq!(requests[0].tools[0].description, "the host's own clock");
    let answered = requests[1]
        .messages
        .iter()
        .any(|m| matches!(m, Message::Tool { content, .. } if content == "host time"));
    assert!(answered, "the host's tool ran");
}
