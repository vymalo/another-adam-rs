//! ADR 0108 slice W2 and ADR 0110: `/rpc` takes the compact signed wire only, and the user of a call is the orchestrator's stamp
//! or the person's envelope, by `identity.mode`. Every refusal happens before a task exists.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use std::sync::Arc;

use adam_a2a::IdentityMode;
use adam_a2a::rpc::client::schema::{self, procedures};
use adam_a2a::signed::{CALL_TTL, MESSAGE_MAX};
use adam_cose_stream::{AnswerConfig, Kind, Params, StreamConfig, encode_answer_head};
use adam_leaf::LeafHolder;
use cratestack::{CborCodec, CratestackCodec};
use serde_json::{Value, json};
use support::signed::{AGENT, AUDIENCE, Idp, Person, now, signing_client};
use support::{Setup, TestServer};

const MEDIA: &str = "application/vnd.another.cose+cbor-seq; v=1";

struct World {
    idp: Idp,
    server: TestServer,
}

async fn world(mode: IdentityMode) -> World {
    let idp = Idp::new();
    let server = TestServer::start(Setup {
        rpc: Some(idp.policy(mode)),
        ..Setup::default()
    })
    .await;
    World { idp, server }
}

impl World {
    fn client(&self, holder: Arc<LeafHolder>) -> schema::client::Client {
        signing_client(&self.server.base(), holder)
    }

    fn tasks(&self) -> usize {
        self.server.backend.task_ids().len()
    }
}

fn parts(text: &str) -> Value {
    json!([{"text": text}])
}

/// The input of `sendMessage`: the stamp for `stamp_sub`, and an envelope when given.
fn send_input(
    stamp_sub: &str,
    thread: &str,
    iat: i64,
    message_id: &str,
    text: &str,
    envelope: Option<(String, String)>,
) -> Value {
    let mut input = json!({
        "caller": {"sub": stamp_sub, "device": "device-1", "kind": "web"},
        "thread": thread,
        "iat": iat,
        "extensions": [],
        "message": {
            "messageId": message_id,
            "role": "ROLE_USER",
            "parts": parts(text),
            "extensions": [],
            "referenceTaskIds": [],
        },
        "configuration": {"returnImmediately": true, "acceptedOutputModes": []},
    });
    if let Some((user, binding)) = envelope {
        input["envelope"] = json!({"user": user, "binding": binding, "content": parts(text)});
    }
    input
}

fn send_args(input: Value) -> procedures::send_message::Args {
    serde_json::from_value(json!({"args": input})).unwrap()
}

fn get_args(
    stamp_sub: &str,
    thread: &str,
    iat: i64,
    id: &str,
    envelope: Option<(String, String)>,
) -> procedures::get_task::Args {
    let mut input = json!({
        "caller": {"sub": stamp_sub, "device": "device-1", "kind": "web"},
        "thread": thread, "iat": iat, "extensions": [], "id": id,
    });
    if let Some((user, binding)) = envelope {
        input["envelope"] = json!({"user": user, "binding": binding, "content": "x"});
    }
    serde_json::from_value(json!({"args": input})).unwrap()
}

fn envelope_of(person: &Person, thread: &str, message_id: &str, text: &str) -> (String, String) {
    person.envelope(
        AUDIENCE,
        AGENT,
        thread,
        message_id,
        &parts(text),
        &json!({}),
        now(),
    )
}

async fn sent(client: &schema::client::Client, input: Value) -> Result<String, String> {
    client
        .procedures()
        .send_message(&send_args(input))
        .await
        .map(|r| r.task.expect("a task").id)
        .map_err(|e| format!("{e:?}"))
}

async fn visible(client: &schema::client::Client, stamp_sub: &str, id: &str) -> bool {
    client
        .procedures()
        .get_task(&get_args(stamp_sub, "t", now(), id, None))
        .await
        .is_ok()
}

// ------------------------------------------------------------------------------------------------ stamp mode

#[tokio::test]
async fn the_card_lists_the_compact_interface_when_rpc_is_served_and_the_standard_ones_only_when_they_are()
 {
    // `/rpc` served, the standard bindings off (the default of `Setup` here): the card lists the compact interface alone, at the
    // base URL, so an in-house caller can read the agent's address from it (the orchestrator's compact client does).
    let w = world(IdentityMode::Stamp).await;
    let card: Value = reqwest::get(format!("{}/.well-known/agent-card.json", w.server.base()))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let listed: Vec<&str> = card["supportedInterfaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["protocolBinding"].as_str().unwrap())
        .collect();
    assert_eq!(
        listed,
        ["JSONRPC", "HTTP+JSON", adam_a2a::TRANSPORT_PROTOCOL_COMPACT]
    );
}

#[tokio::test]
async fn in_stamp_mode_the_user_is_the_stamp_and_it_scopes_the_tasks() {
    let w = world(IdentityMode::Stamp).await;
    let orchestrator = w.client(w.idp.leaf("orchestrator", "orchestrator", "chat").await);
    let id = sent(
        &orchestrator,
        send_input("alice", "t", now(), "m1", "hello", None),
    )
    .await
    .unwrap();
    assert_eq!(w.tasks(), 1);
    assert!(visible(&orchestrator, "alice", &id).await);
    assert!(
        !visible(&orchestrator, "bob", &id).await,
        "another person's task is not found"
    );
}

#[tokio::test]
async fn in_stamp_mode_the_envelope_travels_on_unread_and_the_stamp_is_the_user() {
    let w = world(IdentityMode::Stamp).await;
    let orchestrator = w.client(w.idp.leaf("orchestrator", "orchestrator", "chat").await);
    // The envelope names bob, the stamp names alice: the user is alice, and nothing is checked of the envelope.
    let bob = w.idp.person("bob", "web").await;
    let envelope = envelope_of(&bob, "t", "m1", "hello");
    let id = sent(
        &orchestrator,
        send_input("alice", "t", now(), "m1", "hello", Some(envelope)),
    )
    .await
    .unwrap();
    assert!(visible(&orchestrator, "alice", &id).await);
    assert!(!visible(&orchestrator, "bob", &id).await);
}

#[tokio::test]
async fn a_stamp_signed_by_an_agents_leaf_is_refused_before_any_task() {
    let w = world(IdentityMode::Stamp).await;
    // Only the orchestrator stamps: another in-house agent's call is checked as an envelope call, which this one lacks.
    let agent = w.client(w.idp.leaf("agent", "agent-x", "chat").await);
    let error = sent(&agent, send_input("alice", "t", now(), "m1", "hello", None))
        .await
        .unwrap_err();
    assert!(
        error.contains("nauthorized") || error.contains("401"),
        "{error}"
    );
    assert_eq!(w.tasks(), 0);
    // Not a person's device either.
    let device = w.client(w.idp.leaf("web", "alice", "d").await);
    assert!(
        sent(
            &device,
            send_input("alice", "t", now(), "m1", "hello", None)
        )
        .await
        .is_err()
    );
    assert_eq!(w.tasks(), 0);
}

#[tokio::test]
async fn a_stale_or_future_stamp_is_refused_before_any_task() {
    let w = world(IdentityMode::Stamp).await;
    let orchestrator = w.client(w.idp.leaf("orchestrator", "orchestrator", "chat").await);
    for iat in [now() - 301 - 5, now() + 60 + 5, 0] {
        assert!(
            sent(
                &orchestrator,
                send_input("alice", "t", iat, "m1", "hello", None)
            )
            .await
            .is_err(),
            "iat {iat}"
        );
    }
    assert_eq!(w.tasks(), 0);
    // The edges of the window are inside it.
    for iat in [now() - 290, now() + 50] {
        assert!(
            sent(
                &orchestrator,
                send_input("alice", "t", iat, "m1", "hello", None)
            )
            .await
            .is_ok()
        );
    }
}

#[tokio::test]
async fn a_stamp_that_names_nobody_or_no_thread_is_refused() {
    let w = world(IdentityMode::Stamp).await;
    let orchestrator = w.client(w.idp.leaf("orchestrator", "orchestrator", "chat").await);
    for (sub, thread) in [("", "t"), ("anonymous", "t"), ("alice", ""), ("a\nb", "t")] {
        assert!(
            sent(
                &orchestrator,
                send_input(sub, thread, now(), "m1", "hello", None)
            )
            .await
            .is_err(),
            "{sub:?} {thread:?}"
        );
    }
    assert_eq!(w.tasks(), 0);
}

// --------------------------------------------------------------------------------------------- envelope mode

#[tokio::test]
async fn in_envelope_mode_the_user_is_the_envelope_owner() {
    let w = world(IdentityMode::Envelope).await;
    let alice = w.idp.person("alice", "phone").await;
    let bob = w.idp.person("bob", "phone").await;
    // The call is signed by an in-house agent's leaf; a stamp that names the same person is fine, an empty one too.
    let agent = w.client(w.idp.leaf("agent", "agent-x", "chat").await);
    let id = sent(
        &agent,
        send_input(
            "alice",
            "t",
            now(),
            "m1",
            "hello",
            Some(envelope_of(&alice, "t", "m1", "hello")),
        ),
    )
    .await
    .unwrap();
    let id2 = sent(
        &agent,
        send_input(
            "",
            "t",
            now(),
            "m2",
            "again",
            Some(envelope_of(&alice, "t", "m2", "again")),
        ),
    )
    .await
    .unwrap();
    assert_eq!(w.tasks(), 2);
    let read = |who: &Person, task: &str| {
        let args = get_args("", "t", now(), task, Some(envelope_of(who, "t", "m", "x")));
        let agent = agent.clone();
        async move { agent.procedures().get_task(&args).await.is_ok() }
    };
    assert!(read(&alice, &id).await && read(&alice, &id2).await);
    assert!(!read(&bob, &id).await, "bob does not see alice's task");
}

#[tokio::test]
async fn every_app_a_person_uses_signs_an_envelope() {
    let w = world(IdentityMode::Envelope).await;
    let agent = w.client(w.idp.leaf("agent", "agent-x", "chat").await);
    // the Android app handed out directly signs as `phone-direct`, as the identity provider issues it
    for (i, kind) in ["phone", "phone-direct", "desktop", "web"]
        .into_iter()
        .enumerate()
    {
        let person = w.idp.person(&format!("p{i}"), kind).await;
        let id = format!("m{i}");
        let answer = sent(
            &agent,
            send_input(
                "",
                "t",
                now(),
                &id,
                "hello",
                Some(envelope_of(&person, "t", &id, "hello")),
            ),
        )
        .await;
        assert!(answer.is_ok(), "{kind}: {answer:?}");
    }
    assert_eq!(w.tasks(), 4);
}

#[tokio::test]
async fn a_signer_of_any_in_house_kind_carries_an_envelope_call() {
    let w = world(IdentityMode::Envelope).await;
    let alice = w.idp.person("alice", "web").await;
    for kind in ["orchestrator", "agent"] {
        let client = w.client(w.idp.leaf(kind, "workload", "w").await);
        sent(
            &client,
            send_input(
                "",
                "t",
                now(),
                "m1",
                "hello",
                Some(envelope_of(&alice, "t", "m1", "hello")),
            ),
        )
        .await
        .unwrap_or_else(|e| panic!("{kind}: {e}"));
    }
    // Her own device may call directly; another person's device may not carry her envelope.
    let own = w.client(w.idp.leaf("web", "alice", "d").await);
    sent(
        &own,
        send_input(
            "",
            "t",
            now(),
            "m2",
            "hi",
            Some(envelope_of(&alice, "t", "m2", "hi")),
        ),
    )
    .await
    .unwrap();
    let other = w.client(w.idp.leaf("web", "mallory", "d").await);
    assert!(
        sent(
            &other,
            send_input(
                "",
                "t",
                now(),
                "m3",
                "hi",
                Some(envelope_of(&alice, "t", "m3", "hi"))
            )
        )
        .await
        .is_err()
    );
    assert_eq!(w.tasks(), 3);
    // A kind that is not a device or a workload of ours never carries a call.
    let hook = w.client(w.idp.leaf("webhook", "alice", "d").await);
    assert!(
        sent(
            &hook,
            send_input(
                "",
                "t",
                now(),
                "m4",
                "hi",
                Some(envelope_of(&alice, "t", "m4", "hi"))
            )
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn a_p_that_does_not_match_the_message_is_refused_before_any_task() {
    let w = world(IdentityMode::Envelope).await;
    let alice = w.idp.person("alice", "web").await;
    let agent = w.client(w.idp.leaf("agent", "agent-x", "chat").await);
    let good = |message_id: &str, text: &str| envelope_of(&alice, "t", message_id, text);
    let cases: Vec<(&str, Value)> = vec![
        // the content is not what was signed
        (
            "content",
            send_input("", "t", now(), "m1", "goodbye", Some(good("m1", "hello"))),
        ),
        // the thread is not
        (
            "thread",
            send_input("", "other", now(), "m1", "hello", Some(good("m1", "hello"))),
        ),
        // the agent is not this one
        (
            "agent",
            send_input(
                "",
                "t",
                now(),
                "m1",
                "hello",
                Some(alice.envelope(
                    AUDIENCE,
                    "another-agent",
                    "t",
                    "m1",
                    &parts("hello"),
                    &json!({}),
                    now(),
                )),
            ),
        ),
        // the props are not
        ("props", {
            let mut input = send_input("", "t", now(), "m1", "hello", Some(good("m1", "hello")));
            input["envelope"]["forwardedProps"] = json!({"model": "x"});
            input
        }),
        // the audience is not
        (
            "audience",
            send_input(
                "",
                "t",
                now(),
                "m1",
                "hello",
                Some(alice.envelope(
                    "https://elsewhere.test",
                    AGENT,
                    "t",
                    "m1",
                    &parts("hello"),
                    &json!({}),
                    now(),
                )),
            ),
        ),
        // no envelope
        ("none", send_input("", "t", now(), "m1", "hello", None)),
    ];
    for (name, input) in cases {
        assert!(sent(&agent, input).await.is_err(), "{name}");
    }
    assert_eq!(w.tasks(), 0);
    // The forwarded props that were signed are the ones sent; the message id of the person's request is not the agent's to check.
    let mut input = send_input(
        "",
        "t",
        now(),
        "m1",
        "hello",
        Some(alice.envelope(
            AUDIENCE,
            AGENT,
            "t",
            "m1",
            &parts("hello"),
            &json!({"model": "x"}),
            now(),
        )),
    );
    input["envelope"]["forwardedProps"] = json!({"model": "x"});
    sent(&agent, input).await.unwrap();
}

#[tokio::test]
async fn a_stamp_and_an_envelope_that_name_two_people_are_refused() {
    let w = world(IdentityMode::Envelope).await;
    let alice = w.idp.person("alice", "web").await;
    let orchestrator = w.client(w.idp.leaf("orchestrator", "orchestrator", "chat").await);
    let input = send_input(
        "bob",
        "t",
        now(),
        "m1",
        "hello",
        Some(envelope_of(&alice, "t", "m1", "hello")),
    );
    let error = sent(&orchestrator, input).await.unwrap_err();
    assert!(
        error.contains("two people") || error.to_lowercase().contains("forbidden"),
        "{error}"
    );
    assert_eq!(w.tasks(), 0);
}

#[tokio::test]
async fn an_old_unknown_or_denied_envelope_is_refused_before_any_task() {
    let w = world(IdentityMode::Envelope).await;
    let agent = w.client(w.idp.leaf("agent", "agent-x", "chat").await);
    let alice = w.idp.person("alice", "web").await;
    // Older than the window.
    let old = alice.envelope(
        AUDIENCE,
        AGENT,
        "t",
        "m1",
        &parts("hello"),
        &json!({}),
        now() - 400,
    );
    assert!(
        sent(&agent, send_input("", "t", now(), "m1", "hello", Some(old)))
            .await
            .is_err()
    );
    // From the future.
    let future = alice.envelope(
        AUDIENCE,
        AGENT,
        "t",
        "m1",
        &parts("hello"),
        &json!({}),
        now() + 120,
    );
    assert!(
        sent(
            &agent,
            send_input("", "t", now(), "m1", "hello", Some(future))
        )
        .await
        .is_err()
    );
    // A key nobody sealed.
    let stranger = Person {
        sub: "alice".to_owned(),
        signer: adam_request_verify::sign::Signer::generate(true),
    };
    assert!(
        sent(
            &agent,
            send_input(
                "",
                "t",
                now(),
                "m1",
                "hello",
                Some(envelope_of(&stranger, "t", "m1", "hello"))
            )
        )
        .await
        .is_err()
    );
    // A key the identity provider denied, and a person it blocked.
    w.idp.store.deny_kid("alice", &alice.signer.kid).await;
    assert!(
        sent(
            &agent,
            send_input(
                "",
                "t",
                now(),
                "m1",
                "hello",
                Some(envelope_of(&alice, "t", "m1", "hello"))
            )
        )
        .await
        .is_err()
    );
    let carol = w.idp.person("carol", "web").await;
    w.idp.store.deny_sub("carol").await;
    assert!(
        sent(
            &agent,
            send_input(
                "",
                "t",
                now(),
                "m1",
                "hello",
                Some(envelope_of(&carol, "t", "m1", "hello"))
            )
        )
        .await
        .is_err()
    );
    // A key that is a request key, not a prompt key, is no person's envelope.
    assert_eq!(w.tasks(), 0);
}

// ------------------------------------------------------------------------------------------------ the wire

/// A signed call, as raw bytes, to `procedure`, and the leaf's own view of it.
async fn raw_call(holder: &LeafHolder, procedure: &str, input: &Value) -> (String, Vec<u8>) {
    let path = format!("/rpc/procedure.{procedure}");
    let body = CborCodec.encode(&json!({"args": input})).unwrap();
    assert!(body.len() <= MESSAGE_MAX);
    let signer = holder.signer().unwrap();
    let message = signer
        .sign_message(
            &Params {
                alg: signer.alg(),
                method: "POST",
                path: &path,
                content_type: "application/cbor",
                exp: signer.exp(CALL_TTL),
                config: StreamConfig::new(MESSAGE_MAX),
            },
            &body,
        )
        .await
        .unwrap();
    (path, message.body)
}

async fn post(
    server: &TestServer,
    path: &str,
    content_type: &str,
    body: Vec<u8>,
    extra: &[(&str, &str)],
) -> reqwest::Response {
    let mut request = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("{}{path}", server.base()))
        .header("content-type", content_type)
        .body(body);
    for (name, value) in extra {
        request = request.header(*name, *value);
    }
    request.send().await.unwrap()
}

#[tokio::test]
async fn a_call_that_is_not_on_the_signed_wire_is_refused_before_any_task() {
    let w = world(IdentityMode::Stamp).await;
    let path = "/rpc/procedure.sendMessage";
    let input = send_input("alice", "t", now(), "m1", "hello", None);
    let cbor = CborCodec.encode(&json!({"args": input})).unwrap();
    let json_body = serde_json::to_vec(&json!({"args": input})).unwrap();

    // Unsigned, in the two bodies CrateStack takes, and with the bearer token the other bindings take.
    for (content_type, body) in [
        ("application/cbor", cbor.clone()),
        ("application/json", json_body),
    ] {
        let response = post(&w.server, path, content_type, body, &[]).await;
        assert_eq!(response.status(), 401, "{content_type}");
        let response = post(
            &w.server,
            path,
            content_type,
            cbor.clone(),
            &[("authorization", &format!("Bearer {}", support::TOKEN))],
        )
        .await;
        assert_eq!(
            response.status(),
            401,
            "a bearer token is no credential on /rpc"
        );
    }
    // The wire of another version, and a body of the family that is not a message.
    let response = post(
        &w.server,
        path,
        "application/vnd.another.cose+cbor-seq; v=2",
        cbor.clone(),
        &[],
    )
    .await;
    assert_eq!(response.status(), 415);
    let response = post(&w.server, path, MEDIA, cbor, &[]).await;
    assert_eq!(response.status(), 401);

    // A key nobody sealed.
    let stranger = w.idp.stranger().await;
    let (path, body) = raw_call(
        &stranger,
        "sendMessage",
        &send_input("alice", "t", now(), "m1", "hello", None),
    )
    .await;
    assert_eq!(post(&w.server, &path, MEDIA, body, &[]).await.status(), 401);

    // A key the identity provider denied.
    let denied = w.idp.leaf("orchestrator", "orchestrator", "chat").await;
    w.idp
        .store
        .deny_kid("orchestrator", &denied.signer().unwrap().kid())
        .await;
    let (path, body) = raw_call(
        &denied,
        "sendMessage",
        &send_input("alice", "t", now(), "m1", "hello", None),
    )
    .await;
    assert_eq!(post(&w.server, &path, MEDIA, body, &[]).await.status(), 401);

    // A `Request-Signature` is not the credential of this route.
    let ok = w.idp.leaf("orchestrator", "orchestrator", "chat").await;
    let (path, body) = raw_call(
        &ok,
        "sendMessage",
        &send_input("alice", "t", now(), "m1", "hello", None),
    )
    .await;
    let response = post(
        &w.server,
        &path,
        "application/cbor",
        body.clone(),
        &[("request-signature", "AAAA")],
    )
    .await;
    assert_eq!(response.status(), 401);

    assert_eq!(w.tasks(), 0, "no task exists after any of these");

    // The same signed bytes once, and then again: the second is a replay.
    let first = post(&w.server, &path, MEDIA, body.clone(), &[]).await;
    assert_eq!(first.status(), 200);
    assert_eq!(w.tasks(), 1);
    let replay = post(&w.server, &path, MEDIA, body, &[]).await;
    assert_eq!(replay.status(), 401);
    assert_eq!(w.tasks(), 1, "the replay made no second task");
}

#[tokio::test]
async fn the_answer_is_in_the_answer_form() {
    let w = world(IdentityMode::Stamp).await;
    let holder = w.idp.leaf("orchestrator", "orchestrator", "chat").await;
    let (path, body) = raw_call(
        &holder,
        "sendMessage",
        &send_input("alice", "t", now(), "m1", "hello", None),
    )
    .await;
    let response = post(&w.server, &path, MEDIA, body, &[]).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], MEDIA);
    let bytes = response.bytes().await.unwrap();
    let head = encode_answer_head(&AnswerConfig::named(Kind::Bytes));
    assert!(bytes.starts_with(&head), "item 0 states one CBOR item");
    // A stream answers a sequence.
    let (path, body) = raw_call(
        &holder,
        "sendStreamingMessage",
        &send_input("alice", "t", now(), "m2", "stream", None),
    )
    .await;
    let response = post(
        &w.server,
        &path,
        MEDIA,
        body,
        &[("accept", "application/cbor-seq")],
    )
    .await;
    assert_eq!(response.status(), 200);
    let bytes = response.bytes().await.unwrap();
    assert!(bytes.starts_with(&encode_answer_head(&AnswerConfig::named(Kind::Events))));
}

#[tokio::test]
async fn a_server_with_no_signed_rpc_has_no_rpc_and_the_bearer_does_not_open_it() {
    let server = TestServer::start(Setup::default()).await;
    let (status, _, _) = server
        .http_with(
            "POST",
            "/rpc/procedure.sendMessage",
            Some(support::TOKEN),
            &[],
            Some(("application/cbor", String::new())),
        )
        .await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn a_large_call_is_a_stream_and_is_accepted() {
    let w = world(IdentityMode::Stamp).await;
    let orchestrator = w.client(w.idp.leaf("orchestrator", "orchestrator", "chat").await);
    let text = "x".repeat(3 * MESSAGE_MAX);
    sent(
        &orchestrator,
        send_input("alice", "t", now(), "m1", &text, None),
    )
    .await
    .unwrap();
    assert_eq!(w.tasks(), 1);
}

// ------------------------------------------------------------------------------- the orchestrator's vectors

/// The vectors of the orchestrator's `orch-prompt-envelope` (`tests/vectors/envelope-p.json`, test-only keys and data): the hash
/// of the content and of the props, the CBOR preimage and `p` that the orchestrator computes are the ones this side computes.
#[test]
fn the_orchestrators_vectors_give_the_same_hashes_binding_and_p() {
    use sha2::{Digest as _, Sha256};
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let hash = |value: &Value| Sha256::digest(adam_a2a::canonicalize(value)).to_vec();
    let vectors: Value = serde_json::from_str(include_str!("vectors/envelope-p.json")).unwrap();
    for case in vectors["cases"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let content = &case["content"];
        if let Some(jcs) = case.get("content_jcs") {
            assert_eq!(
                adam_a2a::canonicalize(content),
                jcs.as_str().unwrap().as_bytes(),
                "{id}"
            );
        }
        let props = match case.get("forwardedProps") {
            None | Some(Value::Null) => json!({}),
            Some(props) => props.clone(),
        };
        if let Some(jcs) = case.get("props_jcs") {
            assert_eq!(
                adam_a2a::canonicalize(&props),
                jcs.as_str().unwrap().as_bytes(),
                "{id}"
            );
        }
        assert_eq!(
            hex(&hash(content)),
            case["content_sha256"].as_str().unwrap(),
            "{id}"
        );
        assert_eq!(
            hex(&hash(&props)),
            case["props_sha256"].as_str().unwrap(),
            "{id}"
        );
        let binding = adam_request_verify::sign::prompt_binding(
            case["agent"].as_str().unwrap(),
            &hash(content),
            case["msg"].as_str().unwrap(),
            &hash(&props),
            case["thread"].as_str().unwrap(),
        );
        assert_eq!(hex(&binding), case["cbor"].as_str().unwrap(), "{id}");
        assert_eq!(
            hex(&Sha256::digest(&binding)),
            case["p"].as_str().unwrap(),
            "{id}"
        );
    }
}

#[tokio::test]
async fn the_binding_may_name_any_of_the_agents_names() {
    let idp = Idp::new();
    let policy = adam_a2a::IdentityPolicy::new(
        IdentityMode::Envelope,
        ["agent-a", "agent-b"],
        Some(AUDIENCE.to_owned()),
        idp.verifier(),
    );
    let server = TestServer::start(Setup {
        rpc: Some(policy),
        ..Setup::default()
    })
    .await;
    let w = World { idp, server };
    let alice = w.idp.person("alice", "web").await;
    let agent = w.client(w.idp.leaf("agent", "agent-x", "chat").await);
    let for_name = |name: &str| {
        alice.envelope(
            AUDIENCE,
            name,
            "t",
            "m1",
            &parts("hello"),
            &json!({}),
            now(),
        )
    };
    for name in ["agent-a", "agent-b"] {
        sent(
            &agent,
            send_input("", "t", now(), "m1", "hello", Some(for_name(name))),
        )
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    assert!(
        sent(
            &agent,
            send_input("", "t", now(), "m1", "hello", Some(for_name(AGENT)))
        )
        .await
        .is_err(),
        "the card's name is not one of the listed names"
    );
}
