//! Remote (`a2a:`) subagents in the embedded engine (issue #278), with the feature `remote`: the
//! engine runs one round end to end against an in-process A2A server (the client and its auth are
//! `adam-assembly`'s, the one `adam-agent` runs), and fails closed: plain http to a host that is not
//! this machine without the host's allowance, and a bearer the engine's secret source does not give.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_a2a::{A2aServer, AgentCardConfig, AuthConfig, InMemoryBackend};
use adam_engine::adam_agent_fs::{Dir, Strictness};
use adam_engine::adam_assembly::{
    AgentDef, Error as AssemblyError, RemoteAuthProblem, RemoteUrlProblem,
};
use adam_engine::adam_core::{DynSecretSource, DynStore, MemoryStore, SecretError, SecretSource};
use adam_engine::adam_error::{Classify, ErrorClass};
use adam_engine::adam_model::{MockModel, ToolCall};
use adam_engine::{Engine, EngineError, RunState, Say};
use secrecy::SecretString;
use serde_json::json;
use tokio::net::TcpListener;

const TOKEN: &str = "tok-7f3a9c2e51d84b06";
const VAR: &str = "BILLING_AGENT_TOKEN";
const WAIT: Duration = Duration::from_secs(20);

fn agent(card_url: &str, auth: Option<&str>) -> AgentDef {
    let auth = auth.map_or_else(String::new, |var| format!("\nauth: bearer:{var}"));
    let dir = tempfile::tempdir().unwrap();
    let files = [
        (
            "agent/instructions.md".to_owned(),
            "---\nname: chat\ntools: []\n---\nYou chat.\n".to_owned(),
        ),
        (
            "agent/subagents/billing.md".to_owned(),
            format!("---\ndescription: Billing.\na2a: {card_url}{auth}\n---\n"),
        ),
    ];
    for (path, content) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    AgentDef::from_source(&Dir::new(dir.path()), Strictness::Lenient)
        .unwrap()
        .remove(0)
}

/// The host's secret source: one name and its value; any other is missing.
struct One(&'static str, String);

impl SecretSource for One {
    fn secret(&self, name: &str) -> Result<SecretString, SecretError> {
        if name == self.0 {
            Ok(SecretString::from(self.1.clone()))
        } else {
            Err(SecretError::Missing)
        }
    }
}

fn secrets(value: &str) -> DynSecretSource {
    Arc::new(One(VAR, value.to_owned()))
}

/// A mock A2A server on a local port, behind a bearer token. Returns the card URL.
async fn server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let card = AgentCardConfig::new(
        "billing",
        "Answers billing questions",
        format!("http://{addr}/").parse().unwrap(),
        "0.1.0",
    );
    let auth = AuthConfig::BearerTokens(vec![TOKEN.to_owned().into()]);
    let app = A2aServer::standard_router(card, Arc::new(InMemoryBackend::new()), auth);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}/.well-known/agent-card.json")
}

async fn refused(def: AgentDef, secrets: DynSecretSource) -> EngineError {
    let store: DynStore = Arc::new(MemoryStore::new());
    Engine::builder(store, def, MockModel::new().into_dyn(), "m")
        .secrets(secrets)
        .start()
        .await
        .expect_err("start refuses it")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remote_subagent_runs_a_round_with_the_bearer_of_the_engines_secrets() {
    let url = server().await;
    let model = Arc::new(MockModel::new());
    model
        .push_tool_calls(vec![ToolCall {
            id: "c1".into(),
            name: "subagent_start".into(),
            arguments: json!({
                "agent": "billing",
                "description": "the task",
                "prompt": "invoice 7",
                "mode": "one_shot",
                "wait": true,
            }),
            ..Default::default()
        }])
        .push_text("the invoice is settled");
    let store: DynStore = Arc::new(MemoryStore::new());
    let engine = Engine::builder(store, agent(&url, Some(VAR)), model.clone(), "m")
        .secrets(secrets(TOKEN))
        .start()
        .await
        .expect("a remote subagent starts with its feature");
    let turn = engine.send(None, Say::new("go")).await.unwrap();
    let done = tokio::time::timeout(WAIT, async {
        loop {
            let info = engine.get(turn.run).await.unwrap().unwrap();
            if info.state == RunState::Done {
                return info;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the run ends");
    assert_eq!(done.output.as_deref(), Some("the invoice is settled"));
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    let result = format!("{:?}", requests[1].messages.last().unwrap());
    assert!(result.contains("echo: invoice 7"), "{result}");
    assert!(
        !format!("{done:?}{result}").contains(TOKEN),
        "the token leaked"
    );
    engine.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_remote_over_plain_http_is_refused_unless_the_host_allows_it() {
    let url = "http://billing.example.com/.well-known/agent-card.json";
    let error = refused(agent(url, Some(VAR)), secrets(TOKEN)).await;
    assert!(
        matches!(&error, EngineError::Agent(e) if matches!(
            **e,
            AssemblyError::RemoteUrl { problem: RemoteUrlProblem::Insecure, .. }
        )),
        "{error:?}"
    );
    assert_eq!(error.class(), ErrorClass::Invalid, "{error}");

    // Allowed, it binds (nothing is dialled before a round needs it).
    let store: DynStore = Arc::new(MemoryStore::new());
    let engine = Engine::builder(
        store,
        agent(url, Some(VAR)),
        MockModel::new().into_dyn(),
        "m",
    )
    .secrets(secrets(TOKEN))
    .allow_insecure_remotes(true)
    .start()
    .await
    .expect("the host allowed plain http");
    engine.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_bearer_the_secret_source_does_not_give_refuses_start() {
    let url = "https://billing.example.com/.well-known/agent-card.json";
    // The default source refuses every name, the process's environment included.
    let store: DynStore = Arc::new(MemoryStore::new());
    let error = Engine::builder(
        store,
        agent(url, Some(VAR)),
        MockModel::new().into_dyn(),
        "m",
    )
    .start()
    .await
    .expect_err("no secret, no engine");
    assert!(
        matches!(&error, EngineError::Agent(e) if matches!(
            **e,
            AssemblyError::RemoteAuth { problem: RemoteAuthProblem::Refused, .. }
        )),
        "{error:?}"
    );
    // A source that has other names only: missing.
    let other: DynSecretSource = Arc::new(One("OTHER", "x".to_owned()));
    let error = refused(agent(url, Some(VAR)), other).await;
    assert!(
        matches!(&error, EngineError::Agent(e) if matches!(
            **e,
            AssemblyError::RemoteAuth { problem: RemoteAuthProblem::Missing, .. }
        )),
        "{error:?}"
    );
    assert!(!error.to_string().contains(TOKEN));
}
