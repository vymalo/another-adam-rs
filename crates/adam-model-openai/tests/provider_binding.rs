//! ADR 0097, slice W1: the chat client sends a provider's members back to its own binding (model,
//! wire, endpoint) as before, a journal written before the wire existed still binds, and what
//! another wire produced never reaches a chat request. Against a local mock server.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_model::{Message, ModelClient, ModelRequest};
use adam_model_openai::{OpenAiCompatible, OpenAiConfig};
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MODEL: &str = "gw-model";

async fn server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "on it",
                    "extra_content": {"google": {"thought_signature": "msg-sig"}}
                },
                "finish_reason": "stop"
            }],
            "usage": {"prompt_tokens": 5, "completion_tokens": 2}
        })))
        .mount(&server)
        .await;
    server
}

fn client(server: &MockServer) -> OpenAiCompatible {
    OpenAiCompatible::new(OpenAiConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("k"),
    ))
    .unwrap()
}

fn request(history: Vec<Message>) -> ModelRequest {
    let mut req = ModelRequest::new(MODEL);
    std::sync::Arc::make_mut(&mut req.messages).push(Message::user_text("hello"));
    std::sync::Arc::make_mut(&mut req.messages).extend(history);
    std::sync::Arc::make_mut(&mut req.messages).push(Message::user_text("and then?"));
    req
}

async fn last_body(server: &MockServer) -> String {
    let requests = server.received_requests().await.unwrap();
    String::from_utf8(requests.last().unwrap().body.clone()).unwrap()
}

/// The assistant message of a first call, as the journal stores it.
async fn recorded_turn(server: &MockServer) -> Value {
    let first = client(server).complete(request(Vec::new())).await.unwrap();
    serde_json::to_value(&first.message).unwrap()
}

#[tokio::test]
async fn a_chat_turn_is_written_as_before_and_bound_to_its_own_wire() {
    let server = server().await;
    let turn = recorded_turn(&server).await;
    // The same bytes a journal of the release before the wire held: no `wire`, no `items`.
    let provider = &turn["provider"];
    assert!(provider.get("wire").is_none(), "{provider}");
    assert!(provider.get("items").is_none(), "{provider}");
    assert!(
        provider["endpoint"]
            .as_str()
            .unwrap()
            .starts_with("openai:"),
        "chat completions keep the `openai:` id journals already bind to: {provider}"
    );

    // Read back from the journal, it is replayed to the same binding.
    let message: Message = serde_json::from_value(turn).unwrap();
    client(&server)
        .complete(request(vec![message]))
        .await
        .unwrap();
    assert!(last_body(&server).await.contains("msg-sig"));
}

#[tokio::test]
async fn what_another_wire_produced_never_reaches_a_chat_request() {
    let server = server().await;
    let mut turn = recorded_turn(&server).await;
    // The same model and the same endpoint id, but the turn says it came from the Responses wire
    // and holds its items: a chat request renders the neutral fields and sends none of it.
    turn["provider"]["wire"] = json!("responses");
    turn["provider"]["items"] = json!([
        {"type": "reasoning", "id": "rs_1", "encrypted_content": "ENCRYPTED-BLOB"}
    ]);
    let message: Message = serde_json::from_value(turn).unwrap();
    client(&server)
        .complete(request(vec![message]))
        .await
        .unwrap();
    let body = last_body(&server).await;
    assert!(
        body.contains("on it"),
        "the neutral text still goes: {body}"
    );
    assert!(!body.contains("msg-sig"), "{body}");
    assert!(!body.contains("ENCRYPTED-BLOB"), "{body}");
    assert!(!body.contains("rs_1"), "{body}");
}

#[tokio::test]
async fn a_turn_from_another_endpoint_is_rendered_neutral_as_before() {
    let server = server().await;
    let mut turn = recorded_turn(&server).await;
    turn["provider"]["endpoint"] = json!("openai:ffffffffffffffff");
    let message: Message = serde_json::from_value(turn).unwrap();
    client(&server)
        .complete(request(vec![message]))
        .await
        .unwrap();
    assert!(!last_body(&server).await.contains("msg-sig"));
}
