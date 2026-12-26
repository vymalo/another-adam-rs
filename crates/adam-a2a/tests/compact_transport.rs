//! ADR 0108 decision 5 and ADR 0110 (W4): `CompactTransport` is the SDK client's `Transport` over the compact signed wire. A caller that
//! holds the SDK's client (a remote subagent, the promotion delegate) swaps its transport and keeps the rest: the call is signed with
//! the caller's leaf and carries the stamp, and a transport with no valid leaf sends nothing.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use std::sync::Arc;

use a2a::{GetTaskRequest, SendMessageRequest, SendMessageResponse};
use a2a_client::{ServiceParams, Transport};
use adam_a2a::IdentityMode;
use adam_a2a::compact::{Caller, CompactTransport};
use adam_leaf::LeafHolder;
use serde_json::json;
use support::signed::Idp;
use support::{Setup, TestServer};

fn caller(sub: &str) -> Caller {
    Caller {
        sub: sub.to_owned(),
        device: Some("device-1".to_owned()),
        kind: Some("web".to_owned()),
    }
}

fn message(id: &str) -> SendMessageRequest {
    serde_json::from_value(json!({"message": {
        "messageId": id, "role": "ROLE_USER", "parts": [{"text": "hello"}]
    }}))
    .unwrap()
}

async fn rig() -> (Idp, TestServer) {
    let idp = Idp::new();
    let server = TestServer::start(Setup {
        rpc: Some(idp.policy(IdentityMode::Stamp)),
        ..Setup::default()
    })
    .await;
    (idp, server)
}

fn transport(server: &TestServer, holder: Arc<LeafHolder>, sub: &str) -> CompactTransport {
    CompactTransport::new(
        &server.base(),
        holder,
        reqwest::Client::new(),
        "thread-1",
        caller(sub),
        None,
    )
    .unwrap()
}

#[tokio::test]
async fn a_message_and_a_task_read_go_over_the_signed_wire_for_the_caller() {
    let (idp, server) = rig().await;
    // In stamp mode an orchestrator's leaf is the one that names a user (ADR 0110, decision 1).
    let t = transport(
        &server,
        idp.leaf("orchestrator", "orchestrator", "chat").await,
        "alice",
    );
    let params = ServiceParams::default();
    let SendMessageResponse::Task(task) = t.send_message(&params, &message("m1")).await.unwrap()
    else {
        panic!("the backend answers a task");
    };
    assert_eq!(server.backend.task_ids().len(), 1);
    // The same person reads it back; another person's transport does not find it.
    let read = GetTaskRequest {
        id: task.id.clone(),
        history_length: None,
        tenant: None,
    };
    assert_eq!(t.get_task(&params, &read).await.unwrap().id, task.id);
    let other = transport(
        &server,
        idp.leaf("orchestrator", "orchestrator", "chat").await,
        "bob",
    );
    assert!(other.get_task(&params, &read).await.is_err());
}

/// The orchestrator sends the answer to a question set (`questions/v1`) as a data part of its own media type: the compact wire
/// carries a message's parts as A2A JSON, so the agent gets the part whole, media type and data.
#[tokio::test]
async fn a_data_part_goes_over_the_signed_wire_whole() {
    let (idp, server) = rig().await;
    let t = transport(
        &server,
        idp.leaf("orchestrator", "orchestrator", "chat").await,
        "alice",
    );
    let answer = json!({"askId": "ask-c1", "answers": [
        {"id": "q3", "value": "-42"},
        {"id": "q4", "choices": ["o1", "o2"], "other": "Even rust"}
    ]});
    let request: SendMessageRequest = serde_json::from_value(json!({"message": {
        "messageId": "m1", "role": "ROLE_USER", "parts": [
            {"text": "my answers"},
            {"data": answer, "mediaType": "application/vnd.vymalo.questions-answer+json"}
        ]
    }}))
    .unwrap();
    let params = ServiceParams::default();
    let SendMessageResponse::Task(task) = t.send_message(&params, &request).await.unwrap() else {
        panic!("the backend answers a task");
    };
    let read = GetTaskRequest {
        id: task.id.clone(),
        history_length: None,
        tenant: None,
    };
    let history = t.get_task(&params, &read).await.unwrap().history.unwrap();
    let parts = serde_json::to_value(&history[0].parts).unwrap();
    assert_eq!(
        parts,
        json!([
            {"text": "my answers"},
            {"data": answer, "mediaType": "application/vnd.vymalo.questions-answer+json"}
        ])
    );
}

#[tokio::test]
async fn a_leaf_nobody_sealed_is_refused_and_a_holder_with_no_leaf_sends_nothing() {
    let (idp, server) = rig().await;
    let params = ServiceParams::default();
    let stranger = transport(&server, idp.stranger().await, "alice");
    assert!(
        stranger
            .send_message(&params, &message("m1"))
            .await
            .is_err()
    );
    assert_eq!(
        server.backend.task_ids().len(),
        0,
        "refused before a task exists"
    );
    let none = transport(&server, LeafHolder::new(), "alice");
    assert!(none.send_message(&params, &message("m2")).await.is_err());
    assert_eq!(server.backend.task_ids().len(), 0);
}

#[tokio::test]
async fn what_the_wire_does_not_carry_is_said_so() {
    let (idp, server) = rig().await;
    let t = transport(
        &server,
        idp.leaf("orchestrator", "orchestrator", "chat").await,
        "alice",
    );
    let params = ServiceParams::default();
    let req: a2a::GetExtendedAgentCardRequest = serde_json::from_value(json!({})).unwrap();
    let e = t.get_extended_agent_card(&params, &req).await.unwrap_err();
    assert!(
        e.message.contains("not served on the compact wire"),
        "{e:?}"
    );
}

/// ADR 0110, decision 3 (W4): an agent that calls another agent passes the person's envelope on whole, and the receiver recomputes `p` from
/// the `content` and `forwardedProps` it is given: what the person signed is accepted, and a changed word, an added prop or another thread
/// is refused before a task exists.
#[tokio::test]
async fn a_forwarded_envelope_is_accepted_whole_and_refused_when_anything_in_it_changed() {
    use adam_a2a::compact::Envelope;
    use support::signed::{AGENT, AUDIENCE, now};

    let idp = Idp::new();
    let server = TestServer::start(Setup {
        rpc: Some(idp.policy(IdentityMode::Stamp)),
        ..Setup::default()
    })
    .await;
    let alice = idp.person("alice", "web").await;
    let content = json!([{"text": "hello"}]);
    let (user, binding) = alice.envelope(
        AUDIENCE,
        AGENT,
        "thread-7",
        "m1",
        &content,
        &json!({}),
        now(),
    );
    let holder = idp.leaf("agent", "agent-a", "pod-1").await;
    let pledge = adam_core::turn::testkit::prompt_signature([9; 8], Some(b"pledge"));
    let via = |thread: &str, content: serde_json::Value, props: Option<serde_json::Value>| {
        CompactTransport::new(
            &server.base(),
            holder.clone(),
            reqwest::Client::new(),
            thread,
            Caller {
                sub: String::new(),
                device: None,
                kind: None,
            },
            Some(Envelope {
                user: user.clone(),
                binding: binding.clone(),
                content,
                forwarded_props: props,
                pledge: Some(pledge.clone()),
            }),
        )
        .unwrap()
    };
    let params = ServiceParams::default();

    let whole = via("thread-7", content.clone(), None);
    let SendMessageResponse::Task(task) =
        whole.send_message(&params, &message("m1")).await.unwrap()
    else {
        panic!("the backend answers a task");
    };
    // The pledge of the project's owner arrives beside the pair, which is the input's envelope.
    let history = task.history.expect("the message is in the history");
    let entry =
        &history[0].metadata.as_ref().expect("metadata")[adam_a2a::PROMPT_STATEMENT_EXTENSION];
    assert_eq!(entry["pledge"], pledge.as_str());
    assert_eq!(entry["user"], user.as_str());
    assert_eq!(server.backend.task_ids().len(), 1);

    for (what, transport) in [
        (
            "a changed word",
            via("thread-7", json!([{"text": "hullo"}]), None),
        ),
        (
            "an added prop",
            via("thread-7", content.clone(), Some(json!({"model": "x"}))),
        ),
        ("another thread", via("thread-8", content.clone(), None)),
    ] {
        assert!(
            transport
                .send_message(&params, &message("m2"))
                .await
                .is_err(),
            "{what} is refused"
        );
    }
    assert_eq!(server.backend.task_ids().len(), 1, "no task for a refusal");
}
