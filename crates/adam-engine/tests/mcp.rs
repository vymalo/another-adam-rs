//! The engine's MCP servers (feature `mcp`, issue #277): what the host allows
//! (`EngineBuilder::mcp_policy`) decides what runs, the agent's files never do. A tool call over
//! the scripted HTTP server of `adam-mcp-testkit`, a kind the host did not allow refused at
//! `start`, a server's secret from the host's source, and a `when` server loaded on demand.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::AgentDef;
use adam_engine::adam_core::{DynSecretSource, MemoryStore, SecretError, SecretSource};
use adam_engine::adam_error::{Classify, ErrorClass};
use adam_engine::adam_mcp::McpPolicy;
use adam_engine::adam_model::{DynModel, MockModel, ToolCall};
use adam_engine::{Engine, EngineError, RunState, Say};
use adam_mcp_testkit::TestHttpServer;
use secrecy::SecretString;
use serde_json::json;

const TOKEN: &str = "s3cret-token";

/// A host's secrets: one name, one value.
struct OneSecret;

impl SecretSource for OneSecret {
    fn secret(&self, name: &str) -> Result<SecretString, SecretError> {
        match name {
            "LINEAR_TOKEN" => Ok(SecretString::from(TOKEN.to_owned())),
            _ => Err(SecretError::Refused),
        }
    }
}

fn secrets() -> DynSecretSource {
    Arc::new(OneSecret)
}

fn agent(mcp_json: &str, instructions_tools: &str) -> AgentDef {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("agent");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("instructions.md"),
        format!("---\nname: chat\ndescription: Talks.\n{instructions_tools}---\nYou chat.\n"),
    )
    .unwrap();
    std::fs::write(root.join("mcp.json"), mcp_json).unwrap();
    AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .unwrap()
        .remove(0)
}

fn http_server(url: &str) -> String {
    format!(
        r#"{{"mcpServers": {{"linear": {{"type": "http", "url": "{url}",
            "headers": {{"Authorization": "Bearer ${{LINEAR_TOKEN}}"}}, "tools": ["echo"]}}}}}}"#
    )
}

fn engine(
    agent: AgentDef,
    model: &Arc<MockModel>,
    policy: Option<McpPolicy>,
) -> adam_engine::EngineBuilder {
    let model: DynModel = model.clone();
    let builder =
        Engine::builder(Arc::new(MemoryStore::new()), agent, model, "m").secrets(secrets());
    match policy {
        Some(policy) => builder.mcp_policy(policy),
        None => builder,
    }
}

fn call(id: &str, name: &str, arguments: serde_json::Value) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: name.into(),
        arguments,
        ..Default::default()
    }
}

async fn done(engine: &Engine, run: adam_engine::adam_core::RunId) -> adam_engine::RunInfo {
    for _ in 0..400 {
        let info = engine.get(run).await.unwrap().unwrap();
        if info.state == RunState::Done {
            return info;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the run did not end");
}

/// (a) A tool call through an MCP server works from the engine, and the server's token came from
/// the host's secret source, not from a file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tool_call_reaches_the_mcp_server_with_the_hosts_secret() {
    let mut server = TestHttpServer::start(Some(TOKEN)).await;
    let model = Arc::new(MockModel::new());
    model
        .push_tool_calls(vec![call("c1", "linear__echo", json!({"text": "ping"}))])
        .push_text("done");
    let def = agent(&http_server(&server.url()), "tools: ['linear__echo']\n");
    let engine = engine(def, &model, Some(McpPolicy::default().allow_insecure(true)))
        .start()
        .await
        .unwrap();
    let turn = engine.send(None, Say::new("echo ping")).await.unwrap();
    let info = done(&engine, turn.run).await;
    assert_eq!(info.output.as_deref(), Some("done"));
    let requests = model.requests();
    let result = format!("{:?}", requests[1].messages);
    assert!(
        result.contains("ping"),
        "the tool result reached the model: {result}"
    );
    assert!(
        !result.contains(TOKEN),
        "the token is never in what the model reads"
    );
    assert!(
        server.authorizations().contains(&format!("Bearer {TOKEN}")),
        "the host's secret was the server's bearer"
    );
    engine.shutdown().await.unwrap();
    server.stop().await;
}

/// (b) With no allowance the agent's files do not get one: naming a server is refused at `start`;
/// and a kind the host did not allow (a local process) is refused even with a policy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_the_host_did_not_allow_is_refused_at_start() {
    let model = Arc::new(MockModel::new());
    let http = agent(&http_server("http://127.0.0.1:9/mcp"), "");
    let refused = engine(http, &model, None).start().await.unwrap_err();
    assert!(
        matches!(&refused, EngineError::Invalid(why) if why.contains("runs no MCP server")),
        "{refused:?}"
    );

    let stdio = agent(
        r#"{"mcpServers": {"local": {"type": "stdio", "command": "/bin/true"}}}"#,
        "",
    );
    let refused = engine(stdio, &model, Some(McpPolicy::default()))
        .start()
        .await
        .unwrap_err();
    assert!(matches!(refused, EngineError::Agent(_)), "{refused:?}");
    assert_eq!(refused.class(), ErrorClass::Invalid, "{refused}");
    let chain = format!("{refused:?}");
    assert!(chain.contains("StdioNotAllowed"), "{chain}");
}

/// (c) A server with a `when` is loaded on demand: its tools are not in the first request, the
/// group's loader is, and after the model calls it the server's tool is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_when_server_loads_on_demand() {
    let mut server = TestHttpServer::start(Some(TOKEN)).await;
    let mcp = format!(
        r#"{{"mcpServers": {{"linear": {{"type": "http", "url": "{}",
            "headers": {{"Authorization": "Bearer ${{LINEAR_TOKEN}}"}}, "tools": ["echo"],
            "when": {{"keywords": ["tickets"]}}}}}}}}"#,
        server.url()
    );
    let model = Arc::new(MockModel::new());
    model
        .push_tool_calls(vec![call("l1", "load__group__linear", json!({}))])
        .push_tool_calls(vec![call("c1", "linear__echo", json!({"text": "hi"}))])
        .push_text("done");
    let def = agent(&mcp, "tools: ['linear__echo']\n");
    let engine = engine(def, &model, Some(McpPolicy::default().allow_insecure(true)))
        .start()
        .await
        .unwrap();
    let turn = engine.send(None, Say::new("say hi")).await.unwrap();
    let info = done(&engine, turn.run).await;
    assert_eq!(info.output.as_deref(), Some("done"));
    let names = |i: usize| -> Vec<String> {
        model.requests()[i]
            .tools
            .iter()
            .map(|t| t.name.clone())
            .collect()
    };
    assert!(
        !names(0).contains(&"linear__echo".to_owned()),
        "{:?}",
        names(0)
    );
    assert!(
        names(0).contains(&"load__group__linear".to_owned()),
        "{:?}",
        names(0)
    );
    assert!(
        names(2).contains(&"linear__echo".to_owned()),
        "{:?}",
        names(2)
    );
    engine.shutdown().await.unwrap();
    server.stop().await;
}
