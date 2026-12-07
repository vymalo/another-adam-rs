//! ADR 0108, slice W1: the signing transport of the generated client. A call is signed with the caller's leaf on the compact
//! signed wire (a single message up to 4 KiB, a stream above), the answer form is read back, and with no valid leaf nothing
//! is sent.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use std::sync::Arc;

use adam_a2a::rpc::client::schema::{self, procedures};
use adam_a2a::signed::{MESSAGE_MAX, SigningTransport, client};
use adam_cose_stream::{
    AnswerConfig, Expect, Incoming, Kind, StreamBody, Verified, encode_answer_head,
};
use adam_leaf::{Files, LeafHolder};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use cratestack::{CborCodec, CratestackCodec};
use serde_json::json;
use support::leaf::TestLeaf;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const MEDIA: &str = "application/vnd.another.cose+cbor-seq; v=1";
const PATH: &str = "/rpc/procedure.deletePushConfig";

async fn holder(leaf: &TestLeaf, from_now: i64, to_now: i64) -> Arc<LeafHolder> {
    let dir = tempfile::tempdir().unwrap();
    let (chain, key) = leaf.write(dir.path(), from_now, to_now);
    let holder = LeafHolder::new();
    // The files are read once: a leaf that has ended is held and never signs.
    let _ = holder.refresh(&Files::new(chain, key)).await;
    holder
}

/// A server that answers a delete in the answer form: item 0, then the service's own item.
async fn server() -> MockServer {
    let server = MockServer::start().await;
    let mut body = encode_answer_head(&AnswerConfig::named(Kind::Bytes));
    body.extend(
        CborCodec
            .encode(&schema::Deleted { deleted: true })
            .unwrap(),
    );
    Mock::given(method("POST"))
        .and(path(PATH))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", MEDIA)
                .set_body_bytes(body),
        )
        .mount(&server)
        .await;
    server
}

fn args(token: &str) -> procedures::delete_push_config::Args {
    // The task id carries the size: a large one makes the body a stream.
    serde_json::from_value(json!({"args": {
        "caller": {"sub": "p", "device": "d", "kind": "web"},
        "thread": "t", "iat": 1, "extensions": [],
        "taskId": token, "id": "c"
    }}))
    .unwrap()
}

fn expect<'a>() -> Expect<'a> {
    Expect {
        media_type: MEDIA,
        method: "POST",
        path: PATH,
        now: jiff::Timestamp::now().as_second(),
        max_lifetime: 900,
        max_total: 1 << 20,
    }
}

fn header(request: &Request, name: &str) -> Option<String> {
    request
        .headers
        .get(name)
        .map(|v| v.to_str().unwrap().to_owned())
}

fn transport_to(server: &MockServer, holder: Arc<LeafHolder>) -> schema::client::Client {
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    client(
        format!("{}/", server.uri()).parse().unwrap(),
        SigningTransport::new(holder, http),
    )
}

#[tokio::test]
async fn a_small_call_is_a_signed_message_and_the_answer_form_is_read() {
    let leaf = TestLeaf::new();
    let holder = holder(&leaf, -60, 3600).await;
    let server = server().await;
    let client = transport_to(&server, holder.clone());

    let deleted = client
        .procedures()
        .delete_push_config(&args("task-1"))
        .await
        .unwrap();
    assert!(deleted.deleted);

    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), 1);
    let sent = &received[0];
    assert_eq!(header(sent, "content-type").as_deref(), Some(MEDIA));
    assert!(
        header(sent, "stream-header").is_none(),
        "a single message has no header"
    );
    assert!(header(sent, "authorization").is_none(), "no bearer is sent");
    let incoming = Incoming::parse(&sent.body).unwrap();
    assert_eq!(incoming.kid(), holder.signer().unwrap().kid());
    let Verified::Message(message) = incoming.verify(&leaf.verifying(), &expect()).unwrap() else {
        panic!("a single message");
    };
    assert_eq!(message.content_type, "application/cbor");
    assert!(message.body.len() <= MESSAGE_MAX);
    // Another path or method does not verify.
    let wrong = Expect {
        path: "/rpc/procedure.getTask",
        ..expect()
    };
    assert!(incoming.verify(&leaf.verifying(), &wrong).is_err());
    let wrong = Expect {
        method: "GET",
        ..expect()
    };
    assert!(incoming.verify(&leaf.verifying(), &wrong).is_err());
}

#[tokio::test]
async fn a_large_call_is_a_signed_stream_with_its_header() {
    let leaf = TestLeaf::new();
    let holder = holder(&leaf, -60, 3600).await;
    let server = server().await;
    let client = transport_to(&server, holder);

    let big = "x".repeat(3 * MESSAGE_MAX);
    client
        .procedures()
        .delete_push_config(&args(&big))
        .await
        .unwrap();

    let received = server.received_requests().await.unwrap();
    let sent = &received[0];
    assert_eq!(header(sent, "content-type").as_deref(), Some(MEDIA));
    let head = URL_SAFE_NO_PAD
        .decode(header(sent, "stream-header").expect("a stream has its header"))
        .unwrap();
    assert!(sent.body.starts_with(&head));
    let incoming = Incoming::parse(&head).unwrap();
    let Verified::Stream(stream_header) = incoming.verify(&leaf.verifying(), &expect()).unwrap()
    else {
        panic!("a stream");
    };
    assert_eq!(stream_header.content_type, "application/cbor");
    let mut stream = StreamBody::new(stream_header, leaf.verifying(), 1 << 20);
    let chunks = stream.push(&sent.body).unwrap();
    stream.finish().unwrap();
    let body: Vec<u8> = chunks.concat();
    assert!(body.windows(big.len()).any(|w| w == big.as_bytes()));
}

#[tokio::test]
async fn each_attempt_is_signed_again_with_a_new_nonce() {
    let leaf = TestLeaf::new();
    let server = server().await;
    let client = transport_to(&server, holder(&leaf, -60, 3600).await);
    for _ in 0..2 {
        client
            .procedures()
            .delete_push_config(&args("t"))
            .await
            .unwrap();
    }
    let received = server.received_requests().await.unwrap();
    assert_eq!(received.len(), 2);
    assert_ne!(received[0].body, received[1].body);
    let nonces: Vec<Vec<u8>> = received
        .iter()
        .map(|r| {
            let Verified::Message(m) = Incoming::parse(&r.body)
                .unwrap()
                .verify(&leaf.verifying(), &expect())
                .unwrap()
            else {
                panic!("a single message")
            };
            m.nonce
        })
        .collect();
    assert_ne!(nonces[0], nonces[1]);
}

#[tokio::test]
async fn with_no_valid_leaf_the_call_fails_and_nothing_is_sent() {
    let server = server().await;
    // No leaf yet.
    let client = transport_to(&server, LeafHolder::new());
    assert!(
        client
            .procedures()
            .delete_push_config(&args("t"))
            .await
            .is_err()
    );
    // A leaf that ended a second ago.
    let leaf = TestLeaf::new();
    let client = transport_to(&server, holder(&leaf, -3600, -1).await);
    assert!(
        client
            .procedures()
            .delete_push_config(&args("t"))
            .await
            .is_err()
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_refusal_that_is_not_in_the_answer_form_passes_unchanged() {
    let leaf = TestLeaf::new();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(401)
                .insert_header("content-type", "application/json")
                .set_body_string(r#"{"error":"unauthorized"}"#),
        )
        .mount(&server)
        .await;
    let client = transport_to(&server, holder(&leaf, -60, 3600).await);
    let error = client
        .procedures()
        .delete_push_config(&args("t"))
        .await
        .unwrap_err();
    assert!(
        format!("{error:?}").contains("401")
            || format!("{error:?}").to_lowercase().contains("unauthor"),
        "{error:?}"
    );
}
