//! `Endpoint::with_signer`: every request of the connection carries a `Request-Signature` that a verifier of the orchestration layer's
//! kind accepts, for the request as sent (audience, method, path, query, body hash), and an endpoint with no signer sends none.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_mcp::{Endpoint, McpPolicy, RequestSigner, SignError, SigningInput};
use adam_mcp_testkit::ThreadToolsServer;
use adam_request_verify::cose::Key;
use adam_request_verify::sign::{Signer, seal};
use adam_request_verify::testkit::{FixedClock, MemoryStore};
use adam_request_verify::verify::{Limits, Plan, Policy, ReqView, Verifier};
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use secrecy::SecretString;

const NOW: i64 = 1_800_000_000;

/// A signer over a key the identity provider "sealed": what the leaf of an agent does.
struct Leaf(Signer);

impl RequestSigner for Leaf {
    fn sign(&self, input: &SigningInput<'_>) -> Result<String, SignError> {
        Ok(self.0.request_signature(
            input.audience,
            input.method,
            input.path,
            input.query,
            input.body,
            NOW,
        ))
    }
}

struct Down;

impl RequestSigner for Down {
    fn sign(&self, _: &SigningInput<'_>) -> Result<String, SignError> {
        Err(SignError("no leaf".into()))
    }
}

async fn rig() -> (Signer, Verifier) {
    let idp = Ed25519KeyPair::from_pkcs8(
        Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
            .unwrap()
            .as_ref(),
    )
    .unwrap();
    let signer = Signer::generate(true);
    let store = MemoryStore::new();
    let record = signer.record(
        "agent:another-agents/chat",
        "another-agents/chat",
        "agent",
        NOW - 100,
        NOW + 10_000,
    );
    store
        .put(&signer.kid, &seal(&idp, &signer.kid, &record))
        .await;
    let verifier = Verifier::new(
        store.clone(),
        store.clone(),
        store,
        FixedClock::at(NOW),
        Key {
            ed25519: true,
            public: idp.public_key().as_ref().to_vec(),
        },
        Limits::default(),
    );
    (signer, verifier)
}

fn endpoint(server: &ThreadToolsServer) -> Endpoint {
    Endpoint::new(
        &server.url("thread-1"),
        &SecretString::from("good-token".to_owned()),
        &McpPolicy::default(),
    )
    .unwrap()
}

#[tokio::test]
async fn every_request_of_a_signed_endpoint_verifies_for_the_request_as_sent() {
    let server = ThreadToolsServer::start(&["good-token"]).await;
    let (signer, verifier) = rig().await;
    let endpoint = endpoint(&server).with_signer(Arc::new(Leaf(signer)));
    assert!(!endpoint.list_tools().await.unwrap().is_empty());
    let seen = server.signed_requests();
    // initialize, the initialized notification, tools/list and the close: each one signed.
    assert!(seen.len() >= 3, "{seen:?}");
    let origin = server.url("thread-1");
    let origin = origin.split("/thread-tools").next().unwrap();
    for request in &seen {
        let view = ReqView {
            method: &request.method,
            addr: None,
            path: &request.path,
            query: request.query.as_deref(),
            request_signature: Some(&request.signature),
            stream_header: None,
            content_type: None,
            has_body: true,
            content_length: None,
        };
        let policy = Policy {
            audience: origin,
            max_body: 1 << 20,
            max_stream: 1 << 20,
        };
        let identity = match verifier.admit(&view, &policy).await.unwrap() {
            Plan::Buffer(pending) => pending.finish(&verifier, &request.body).await.unwrap(),
            Plan::Done(identity) => {
                assert!(request.body.is_empty());
                identity
            }
            _ => panic!("a Request-Signature is decided by its body"),
        };
        assert_eq!(identity.kind, "agent");
        assert_eq!(identity.device, "another-agents/chat");
    }
    // Every signature is its own: one nonce each.
    let mut signatures: Vec<_> = seen.iter().map(|r| r.signature.clone()).collect();
    signatures.sort();
    signatures.dedup();
    assert_eq!(signatures.len(), seen.len());
}

#[tokio::test]
async fn a_signature_does_not_verify_for_another_body() {
    let server = ThreadToolsServer::start(&["good-token"]).await;
    let (signer, verifier) = rig().await;
    endpoint(&server)
        .with_signer(Arc::new(Leaf(signer)))
        .list_tools()
        .await
        .unwrap();
    let post = server
        .signed_requests()
        .into_iter()
        .find(|r| r.method == "POST" && !r.body.is_empty())
        .unwrap();
    let origin = server.url("thread-1");
    let origin = origin.split("/thread-tools").next().unwrap();
    let view = ReqView {
        method: "POST",
        addr: None,
        path: &post.path,
        query: post.query.as_deref(),
        request_signature: Some(&post.signature),
        stream_header: None,
        content_type: None,
        has_body: true,
        content_length: None,
    };
    let policy = Policy {
        audience: origin,
        max_body: 1 << 20,
        max_stream: 1 << 20,
    };
    let Plan::Buffer(pending) = verifier.admit(&view, &policy).await.unwrap() else {
        panic!("a body is buffered");
    };
    assert!(pending.finish(&verifier, b"{}").await.is_err());
}

#[tokio::test]
async fn an_endpoint_with_no_signer_sends_no_signature_and_one_that_cannot_sign_sends_nothing() {
    let server = ThreadToolsServer::start(&["good-token"]).await;
    endpoint(&server).list_tools().await.unwrap();
    assert!(server.signed_requests().is_empty());
    let down = ThreadToolsServer::start(&["good-token"]).await;
    let result = endpoint(&down)
        .with_signer(Arc::new(Down))
        .list_tools()
        .await;
    assert!(result.is_err());
    assert_eq!(down.initializations(), 0);
    assert!(down.signed_requests().is_empty());
}
