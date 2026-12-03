//! Model-call signing, from the variable to the wire, in a build with the `signing` feature: `ModelConfig::parse` on
//! `TURN_SIGNING_KEY_FILE`, then `client()`, then a request to a local server that keeps the head it was sent.
#![cfg(feature = "signing")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::collections::HashMap;
use std::sync::Arc;

use adam_model::{Message, ModelClient, ModelRequest};
use adam_service::ModelConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// RFC 8032 section 7.1, test 1's seed, as `openssl genpkey -algorithm ed25519` writes it.
const PEM: &str = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g\n-----END PRIVATE KEY-----\n";

/// A server that answers one completion and gives the request's head, lower case.
async fn serve_once() -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut received = Vec::new();
        let mut chunk = [0u8; 4096];
        let (head, head_end, length) = loop {
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0, "the client closed before it finished the request");
            received.extend_from_slice(&chunk[..n]);
            if let Some(end) = received.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&received[..end]).to_ascii_lowercase();
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .map(|v| v.trim().parse::<usize>().unwrap())
                    .unwrap_or(0);
                break (head, end + 4, length);
            }
        };
        while received.len() < head_end + length {
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0, "the client closed before it finished the body");
            received.extend_from_slice(&chunk[..n]);
        }
        let body = r#"{"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"hi"}]}],"usage":{"input_tokens":1,"output_tokens":1}}"#;
        let reply = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(reply.as_bytes()).await.unwrap();
        socket.shutdown().await.ok();
        head
    });
    (url, handle)
}

fn request(run: Option<&str>) -> ModelRequest {
    let mut request = ModelRequest::new("m");
    Arc::make_mut(&mut request.messages).push(Message::user_text("hi"));
    request.run = run.map(Into::into);
    request
}

#[tokio::test]
async fn a_turn_key_signs_every_call_and_names_its_run() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("turn.pem");
    std::fs::write(&key, PEM).unwrap();
    let (url, head) = serve_once().await;
    let vars: HashMap<&str, String> = HashMap::from([
        ("MODEL_BASE_URL", url),
        ("MODEL", "m".to_owned()),
        ("MODEL_API_KEY", "sk-test".to_owned()),
        ("TURN_SIGNING_KEY_FILE", key.display().to_string()),
        ("TURN_SIGNING_KEY_ID", "vault:turn-key#v1".to_owned()),
    ]);
    let mut problems = Vec::new();
    let config = ModelConfig::parse(&|name| vars.get(name).cloned(), &mut problems);
    assert!(problems.is_empty(), "{problems:?}");
    let client = config.client().unwrap();

    // A call that names no run is not sent: a signature binds the run.
    assert!(client.complete(request(None)).await.is_err());

    client.complete(request(Some("run-root-1"))).await.unwrap();
    let head = head.await.unwrap();
    assert!(head.contains("\r\nturn-signature: "), "{head}");
    assert!(head.contains("\r\nx-run-id: run-root-1"), "{head}");
    assert!(head.contains("authorization: bearer sk-test"), "{head}");
}

#[test]
fn a_signed_worker_with_no_source_does_not_start() {
    let vars: HashMap<&str, String> = HashMap::from([
        ("MODEL_BASE_URL", "http://127.0.0.1:9/v1".to_owned()),
        ("MODEL", "m".to_owned()),
        ("MODEL_API_KEY", "sk-test".to_owned()),
    ]);
    let mut problems = Vec::new();
    let _ = ModelConfig::parse(&|name| vars.get(name).cloned(), &mut problems);
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with("no signing source is configured")),
        "{problems:?}"
    );
}
