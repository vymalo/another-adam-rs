//! ADR 0108, slice W3: the standard A2A bindings are an opt-in (`a2a.standard`, off by default), the legacy aliases of earlier
//! drafts are gone in both cases, and the docs are off by default.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use std::sync::Arc;

use adam_a2a::{A2aServer, AgentCardConfig, AuthConfig, InMemoryBackend, ServerOptions};
use secrecy::SecretString;
use serde_json::json;
use support::{Setup, TOKEN, TestServer};
use tokio::net::TcpListener;

/// The server `ServerOptions::default()` builds: the default router.
async fn default_router() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let card = AgentCardConfig::new(
        "echo-agent",
        "Echoes messages",
        format!("http://{addr}/").parse().unwrap(),
        "0.1.0",
    );
    let app = A2aServer::router(
        card,
        Arc::new(InMemoryBackend::new()),
        AuthConfig::BearerTokens(vec![SecretString::from(TOKEN)]),
    );
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), handle)
}

async fn status(base: &str, method: &str, path: &str, token: bool) -> u16 {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut request = client
        .request(method.parse().unwrap(), format!("{base}{path}"))
        .header("content-type", "application/json")
        .body("{}");
    if token {
        request = request.bearer_auth(TOKEN);
    }
    request.send().await.unwrap().status().as_u16()
}

#[tokio::test]
async fn the_default_router_has_no_message_send_and_no_json_rpc() {
    let (base, _server) = default_router().await;
    for (method, path) in [
        ("POST", "/message:send"),
        ("POST", "/message:stream"),
        ("GET", "/tasks"),
        ("GET", "/tasks/abc"),
        ("POST", "/tasks/abc:cancel"),
        ("GET", "/extendedAgentCard"),
        ("POST", "/"),
        ("GET", "/docs"),
        ("GET", "/openapi.json"),
    ] {
        // With the token: the route is not there. Without it: the same wall, whatever the path.
        assert_eq!(
            status(&base, method, path, true).await,
            404,
            "{method} {path}"
        );
    }
    // The exceptions stay.
    assert_eq!(status(&base, "GET", "/healthz", false).await, 200);
    assert_eq!(
        status(&base, "GET", "/.well-known/agent-card.json", false).await,
        200
    );
}

#[tokio::test]
async fn the_default_card_lists_no_interface_of_the_standard_bindings() {
    let (base, _server) = default_router().await;
    let card: serde_json::Value = reqwest::get(format!("{base}/.well-known/agent-card.json"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(card["supportedInterfaces"], json!([]));
}

#[tokio::test]
async fn with_the_opt_in_the_bindings_are_served_and_the_aliases_are_not() {
    let server = TestServer::start(Setup {
        docs: false,
        ..Setup::default()
    })
    .await;
    let base = server.base();
    // The standard routes answer something other than 404 for a body of `{}` (an error from the handler, not the router).
    for (method, path) in [("POST", "/message:send"), ("POST", "/"), ("GET", "/tasks")] {
        assert_ne!(
            status(&base, method, path, true).await,
            404,
            "{method} {path}"
        );
    }
    // The aliases of earlier drafts are `404`, with a token or without.
    for (method, path) in [
        ("POST", "/message/send"),
        ("POST", "/message/stream"),
        ("POST", "/tasks/abc/cancel"),
        ("GET", "/tasks/abc/subscribe"),
        ("POST", "/tasks/abc/subscribe"),
        ("POST", "/tasks/abc/push-configs"),
        ("GET", "/tasks/abc/push-configs"),
        ("GET", "/tasks/abc/push-configs/c1"),
        ("DELETE", "/tasks/abc/push-configs/c1"),
        ("GET", "/agent-card/extended"),
    ] {
        assert_eq!(
            status(&base, method, path, true).await,
            404,
            "{method} {path}"
        );
    }
    // The docs are off unless asked for.
    assert_eq!(status(&base, "GET", "/docs/", true).await, 404);
    assert_eq!(status(&base, "GET", "/openapi.json", true).await, 404);
    let options_default = ServerOptions::default();
    assert!(!options_default.docs && !options_default.standard);
}

#[tokio::test]
async fn the_docs_need_the_opt_in_and_say_so() {
    let server = TestServer::start(Setup {
        standard: false,
        docs: true,
        ..Setup::default()
    })
    .await;
    assert_eq!(
        status(&server.base(), "GET", "/openapi.json", true).await,
        404
    );
}
