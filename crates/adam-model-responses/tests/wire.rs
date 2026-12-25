//! What is particular to the Responses wire (the shared suite is `tests/conformance.rs`): the
//! first request, the items that go back to their own binding and to no other, `incomplete`,
//! failures in a stream, reasoning, images and a stable request. Against a local mock server.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use adam_cell::Cell;
use adam_model::{
    Classify, ContentPart, ErrorClass, FileRef, FinishReason, ImageOrigin, ImageRef, Message,
    ModelClient, ModelDelta, ModelError, ModelRequest, ReasoningEffort, ToolSpec, Usage, Wire,
};
use adam_model_responses::{ReasoningSummary, ResponsesClient, ResponsesConfig};
use adam_model_testkit::Reply;
use common::{call_item, json_reply, message_item, reasoning_item, response, sse, stream_of};
use futures::StreamExt;
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const MODEL: &str = "gw-model";

/// A blob that is hard on a re-serialiser: escapes, a slash, unicode, padding.
const ENCRYPTED: &str = "gAAAAAB\\/+==\u{e9}\"\u{1F512}/\\n-opaque-payload==";

struct Queue(Cell<std::collections::VecDeque<Reply>>);

impl Respond for Queue {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        self.0.with(|q| {
            let reply = if q.len() > 1 {
                q.pop_front()
            } else {
                q.front().cloned()
            }
            .unwrap();
            ResponseTemplate::new(reply.status).set_body_raw(reply.body, &reply.content_type)
        })
    }
}

async fn serve(replies: Vec<Reply>) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(Queue(Cell::new(replies.into())))
        .mount(&server)
        .await;
    server
}

fn base(server: &MockServer) -> String {
    format!("{}/v1", server.uri())
}

fn client_at(url: &str) -> ResponsesClient {
    ResponsesClient::new(ResponsesConfig::new(url, SecretString::from("k"))).unwrap()
}

fn client(server: &MockServer) -> ResponsesClient {
    client_at(&base(server))
}

fn tool() -> ToolSpec {
    ToolSpec {
        name: "weather".into(),
        description: "Get the weather".into(),
        parameters: json!({"type": "object", "properties": {"city": {"type": "string"}}}),
    }
}

fn request(messages: Vec<Message>) -> ModelRequest {
    let mut req = ModelRequest::new(MODEL);
    req.system = Some("be brief".into());
    req.tools = vec![tool()];
    req.messages = std::sync::Arc::new(
        std::iter::once(Message::user_text("weather in Paris?"))
            .chain(messages)
            .collect::<Vec<_>>(),
    );
    req
}

async fn bodies(server: &MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

async fn raw_bodies(server: &MockServer) -> Vec<Vec<u8>> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.body)
        .collect()
}

/// A turn of reasoning and one call, as the API answers it.
fn reasoning_turn() -> Reply {
    json_reply(
        vec![
            reasoning_item(ENCRYPTED),
            call_item("call_9", "weather", &json!({"city": "Paris"})),
        ],
        &Usage::new(100, 40).with_reasoning_tokens(30),
    )
}

async fn first_turn(server: &MockServer) -> Message {
    client(server)
        .complete(request(vec![]))
        .await
        .unwrap()
        .message
}

fn followup(turn: Message) -> ModelRequest {
    request(vec![turn, Message::tool_result("call_9", "sunny")])
}

#[tokio::test]
async fn a_first_request_is_kept_at_the_provider_and_names_its_tools_non_strict() {
    let server = serve(vec![json_reply(
        vec![message_item("hi")],
        &Usage::new(1, 1),
    )])
    .await;
    let mut req = request(vec![]);
    req.max_output_tokens = Some(64);
    client(&server).complete(req).await.unwrap();
    let body = &bodies(&server).await[0];
    assert_eq!(body["model"], MODEL);
    assert_eq!(
        body["store"],
        json!(true),
        "kept, so the next turn can chain to it"
    );
    assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
    assert!(body.get("previous_response_id").is_none());
    assert!(body.get("stream").is_none());
    assert_eq!(body["instructions"], "be brief");
    assert_eq!(
        body["input"],
        json!([{"role": "user", "content": "weather in Paris?"}])
    );
    assert_eq!(body["max_output_tokens"], 64);
    assert_eq!(body["tool_choice"], "auto");
    assert_eq!(
        body["parallel_tool_calls"],
        json!(true),
        "several calls of one reply may be made: the agent runs them together"
    );
    assert_eq!(
        body["tools"],
        json!([{
            "type": "function", "name": "weather", "description": "Get the weather",
            "parameters": {"type": "object", "properties": {"city": {"type": "string"}}},
            "strict": false
        }])
    );
}

#[tokio::test]
async fn a_request_with_no_tools_says_nothing_of_parallel_calls_and_an_extra_body_wins() {
    let server = serve(vec![
        json_reply(vec![message_item("hi")], &Usage::new(1, 1)),
        json_reply(vec![message_item("hi")], &Usage::new(1, 1)),
    ])
    .await;
    let mut plain = request(vec![]);
    plain.tools.clear();
    client(&server).complete(plain).await.unwrap();
    let mut extra = serde_json::Map::new();
    extra.insert("parallel_tool_calls".into(), json!(false));
    client(&server)
        .with_extra_body(extra)
        .unwrap()
        .complete(request(vec![]))
        .await
        .unwrap();
    let sent = bodies(&server).await;
    assert!(
        sent[0].get("parallel_tool_calls").is_none(),
        "OpenAI refuses the member when there are no tools"
    );
    assert_eq!(sent[1]["parallel_tool_calls"], json!(false));
}

#[tokio::test]
async fn an_encrypted_reasoning_item_goes_into_the_next_request_byte_for_byte() {
    let server = serve(vec![
        reasoning_turn(),
        json_reply(vec![message_item("sunny")], &Usage::new(1, 1)),
    ])
    .await;
    let turn = first_turn(&server).await;

    // The journal holds the turn as JSON: the round trip through it must not change a byte.
    let journaled: Message = serde_json::from_str(&serde_json::to_string(&turn).unwrap()).unwrap();
    assert_eq!(journaled, turn);
    // Not chained: the items go back in a request that carries the whole history (what a recovery,
    // a compaction or another binding sends).
    client(&server)
        .with_chaining(false)
        .complete(followup(journaled))
        .await
        .unwrap();

    let sent = bodies(&server).await;
    let input = sent[1]["input"].as_array().unwrap();
    // user, reasoning, function_call, function_call_output
    assert_eq!(input.len(), 4, "{input:?}");
    assert_eq!(input[1], reasoning_item(ENCRYPTED));
    assert_eq!(input[1]["encrypted_content"], ENCRYPTED);
    assert_eq!(
        input[2],
        call_item("call_9", "weather", &json!({"city": "Paris"}))
    );
    assert_eq!(
        input[3],
        json!({"type": "function_call_output", "call_id": "call_9", "output": "sunny"})
    );
    // The item's bytes in the body are the bytes it serialises to.
    let raw = String::from_utf8(raw_bodies(&server).await[1].clone()).unwrap();
    assert!(
        raw.contains(&reasoning_item(ENCRYPTED).to_string()),
        "{raw}"
    );
}

#[tokio::test]
async fn the_response_says_its_binding_and_the_call_its_item_id() {
    let server = serve(vec![reasoning_turn()]).await;
    let turn = first_turn(&server).await;
    let Message::Assistant {
        provider: Some(provider),
        tool_calls,
        reasoning,
        ..
    } = &turn
    else {
        panic!("{turn:?}")
    };
    assert_eq!(provider.wire, Wire::Responses);
    assert_eq!(provider.model, MODEL);
    assert!(
        provider.endpoint.starts_with("responses:"),
        "{}",
        provider.endpoint
    );
    assert_eq!(provider.items.len(), 2, "every output item, in order");
    assert_eq!(provider.items[0]["type"], "reasoning");
    assert_eq!(provider.items[1]["type"], "function_call");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].id, "call_9", "the call_id, not the item id");
    assert_eq!(tool_calls[0].opaque.as_ref().unwrap()["item_id"], "fc_1");
    assert!(reasoning.is_none(), "the history keeps no reasoning text");
}

#[tokio::test]
async fn items_never_go_to_another_binding() {
    let server = serve(vec![
        reasoning_turn(),
        json_reply(vec![message_item("ok")], &Usage::new(1, 1)),
    ])
    .await;
    let turn = first_turn(&server).await;

    // Another model alias.
    let mut other_model = followup(turn.clone());
    other_model.model = "another-model".into();
    // Another gateway: the same turn, a client at another base URL (another mock server).
    let gateway = serve(vec![json_reply(
        vec![message_item("ok")],
        &Usage::new(1, 1),
    )])
    .await;
    // Another wire on this very URL: a turn the chat wire stamped.
    let mut chat_turn = turn.clone();
    if let Message::Assistant {
        provider: Some(p), ..
    } = &mut chat_turn
    {
        p.wire = Wire::Chat;
    }
    // A turn nobody stamped (a parse's own, or a hand-built one).
    let mut unstamped = turn.clone();
    if let Message::Assistant {
        provider: Some(p), ..
    } = &mut unstamped
    {
        p.model.clear();
        p.endpoint.clear();
    }

    client(&server).complete(other_model).await.unwrap();
    client(&server).complete(followup(chat_turn)).await.unwrap();
    client(&server).complete(followup(unstamped)).await.unwrap();
    client(&gateway)
        .complete(followup(turn.clone()))
        .await
        .unwrap();
    let mut sent = bodies(&server).await;
    assert_eq!(sent.len(), 4);
    sent.extend(bodies(&gateway).await);
    for body in &sent[1..] {
        let text = body["input"].to_string();
        assert!(!text.contains("encrypted_content"), "{text}");
        assert!(!text.contains(ENCRYPTED), "{text}");
        assert!(!text.contains("rs_1"), "{text}");
        // The neutral render: the call and its result, nothing lost but the reasoning.
        let input = body["input"].as_array().unwrap();
        assert_eq!(input.len(), 3, "{input:?}");
        assert_eq!(
            input[1],
            json!({"type": "function_call", "call_id": "call_9", "name": "weather",
                   "arguments": "{\"city\":\"Paris\"}"})
        );
        assert_eq!(input[2]["type"], "function_call_output");
    }
}

#[tokio::test]
async fn a_neutral_text_turn_is_an_assistant_message() {
    let server = serve(vec![json_reply(
        vec![message_item("ok")],
        &Usage::new(1, 1),
    )])
    .await;
    let mut req = request(vec![Message::Assistant {
        extra_content: None,
        content: vec![ContentPart::text("earlier answer")],
        tool_calls: vec![],
        reasoning: Some("not sent".into()),
        provider: None,
    }]);
    std::sync::Arc::make_mut(&mut req.messages).push(Message::user_text("and then?"));
    client(&server).complete(req).await.unwrap();
    let body = &bodies(&server).await[0];
    assert_eq!(
        body["input"][1],
        json!({
            "type": "message",
            "role": "assistant",
            "content": [{"type": "output_text", "text": "earlier answer"}]
        })
    );
    assert!(!body.to_string().contains("not sent"));
}

#[tokio::test]
async fn the_request_with_replayed_items_is_the_same_bytes_every_time() {
    let server = serve(vec![
        reasoning_turn(),
        json_reply(vec![message_item("ok")], &Usage::new(1, 1)),
    ])
    .await;
    let turn = first_turn(&server).await;
    let c = client(&server);
    c.complete(followup(turn.clone())).await.unwrap();
    // Built again from the journaled turn, however its maps were filled.
    let journaled: Message = serde_json::from_value(serde_json::to_value(&turn).unwrap()).unwrap();
    let mut again = followup(journaled);
    again.metadata.insert("b".into(), "2".into());
    again.metadata.insert("a".into(), "1".into());
    let mut same = followup(turn);
    same.metadata.insert("a".into(), "1".into());
    same.metadata.insert("b".into(), "2".into());
    c.complete(again).await.unwrap();
    c.complete(same).await.unwrap();
    let raw = raw_bodies(&server).await;
    assert_eq!(raw.len(), 4);
    assert_ne!(raw[1], raw[2], "metadata is part of the body");
    assert_eq!(raw[2], raw[3], "the same input is the same bytes");
}

#[tokio::test]
async fn incomplete_is_the_finish_reason_its_detail_names() {
    for (reason, expected) in [
        ("max_output_tokens", FinishReason::Length),
        ("content_filter", FinishReason::ContentFilter),
        ("max_messages", FinishReason::Other("max_messages".into())),
    ] {
        let mut done = response(
            "incomplete",
            vec![message_item("cut o")],
            &Usage::new(10, 5),
        );
        done["incomplete_details"] = json!({"reason": reason});
        // Complete.
        let server = serve(vec![Reply::json(&done)]).await;
        let got = client(&server).complete(request(vec![])).await.unwrap();
        assert_eq!(got.finish, expected, "{reason}");
        assert_eq!(got.message.text(), "cut o");
        // Streamed: the terminal event is `response.incomplete`.
        let item = message_item("cut o");
        let reply = stream_of(
            &[(item, vec![common::text_delta("cut o")])],
            "response.incomplete",
            done,
        );
        let server = serve(vec![reply]).await;
        let mut stream = client(&server).stream(request(vec![])).await.unwrap();
        let mut finished = None;
        while let Some(item) = stream.next().await {
            if let ModelDelta::Finished(r) = item.unwrap() {
                finished = Some(r);
            }
        }
        assert_eq!(finished.unwrap().finish, expected, "{reason}, streamed");
    }
}

#[tokio::test]
async fn usage_says_the_cached_and_the_reasoning_tokens() {
    let mut done = response("completed", vec![message_item("x")], &Usage::new(1000, 70));
    done["usage"]["input_tokens_details"] =
        json!({"cached_tokens": 768, "cache_write_tokens": 100});
    done["usage"]["output_tokens_details"] = json!({"reasoning_tokens": 50});
    let server = serve(vec![Reply::json(&done)]).await;
    let usage = client(&server)
        .complete(request(vec![]))
        .await
        .unwrap()
        .usage;
    assert_eq!(usage.input_tokens, 1000);
    assert_eq!(usage.output_tokens, 70);
    assert_eq!(usage.cached_input_tokens, Some(768));
    assert_eq!(usage.cache_write_input_tokens, Some(100));
    assert_eq!(usage.reasoning_tokens, Some(50));
}

/// The gateway's `billing_id` is in `usage` of a response, and so in the final streamed event's
/// `response.usage`; a call that was not debited has none.
#[tokio::test]
async fn the_gateways_billing_id_is_kept_when_present_and_absent_otherwise() {
    for billed in [true, false] {
        let sent = if billed {
            Usage::new(20, 5).with_billing_id("0b8c1f5e-4d1a-4a0e-9a53-1f6f3a7d2c11")
        } else {
            Usage::new(20, 5)
        };
        let want = sent.billing_id.clone();
        assert_eq!(want.is_some(), billed);

        let server = serve(vec![json_reply(vec![message_item("ok")], &sent)]).await;
        let whole = client(&server).complete(request(vec![])).await.unwrap();
        assert_eq!(
            whole.usage.billing_id, want,
            "a whole response, billed {billed}"
        );

        let done = response("completed", vec![message_item("ok")], &sent);
        let reply = stream_of(&[(message_item("ok"), vec![])], "response.completed", done);
        let server = serve(vec![reply]).await;
        let mut stream = client(&server).stream(request(vec![])).await.unwrap();
        let mut finished = None;
        while let Some(item) = stream.next().await {
            if let ModelDelta::Finished(r) = item.unwrap() {
                finished = Some(r);
            }
        }
        let finished = finished.unwrap();
        assert_eq!(finished.usage.billing_id, want, "a stream, billed {billed}");
        assert_eq!(finished.usage, sent);
    }
}

fn failed_stream(event: Value) -> Reply {
    sse(&[
        json!({"type": "response.created", "response": {"status": "in_progress", "output": []}}),
        json!({"type": "response.output_text.delta", "output_index": 0, "delta": "par"}),
        event,
    ])
}

async fn stream_error(reply: Reply) -> ModelError {
    let server = serve(vec![reply]).await;
    let mut stream = client(&server).stream(request(vec![])).await.unwrap();
    let mut last = None;
    while let Some(item) = stream.next().await {
        last = Some(item);
    }
    last.unwrap().unwrap_err()
}

#[tokio::test]
async fn a_failure_in_a_stream_is_classed_by_its_code() {
    // `response.failed`
    let failed = |code: &str| {
        failed_stream(json!({"type": "response.failed", "response": {
            "status": "failed", "output": [],
            "error": {"code": code, "message": "it failed"}
        }}))
    };
    assert_eq!(
        stream_error(failed("server_error")).await.class(),
        ErrorClass::Transient
    );
    assert_eq!(
        stream_error(failed("rate_limit_exceeded")).await.class(),
        ErrorClass::RateLimited
    );
    assert_eq!(
        stream_error(failed("invalid_prompt")).await.class(),
        ErrorClass::Invalid
    );
    assert!(matches!(
        stream_error(failed("context_length_exceeded")).await,
        ModelError::ContextLength(_)
    ));
    // The `error` event: members at the top level, and nested.
    let flat = failed_stream(
        json!({"type": "error", "code": "server_error", "message": "boom", "param": null}),
    );
    let error = stream_error(flat).await;
    assert_eq!(error.class(), ErrorClass::Transient, "{error}");
    let nested = failed_stream(
        json!({"type": "error", "error": {"code": "rate_limit_exceeded", "message": "slow", "type": "rate_limit_error"}}),
    );
    assert_eq!(stream_error(nested).await.class(), ErrorClass::RateLimited);
    // A stream that ends with no terminal event is truncated, not a response.
    let cut =
        sse(&[json!({"type": "response.output_text.delta", "output_index": 0, "delta": "par"})]);
    assert_eq!(stream_error(cut).await.class(), ErrorClass::Transient);
    // A non-streaming `failed` answer.
    let server = serve(vec![Reply::json(&json!({
        "status": "failed", "output": [], "error": {"code": "server_error", "message": "x"}
    }))])
    .await;
    let error = client(&server).complete(request(vec![])).await.unwrap_err();
    assert_eq!(error.class(), ErrorClass::Transient);
}

#[tokio::test]
async fn reasoning_effort_and_summary_are_the_reasoning_member() {
    let server = serve(vec![json_reply(vec![message_item("x")], &Usage::new(1, 1))]).await;
    let mut req = request(vec![]);
    req.reasoning_effort = Some(ReasoningEffort::High);
    // A profile's chat-only `reasoningWire` changes nothing on this wire.
    let profiles = adam_model::ModelProfiles::parse_json(
        r#"{"profiles":{"gw-model":{"reasoningEfforts":["low","high"],"reasoningWire":"thinking_budget","reasoningBudgets":{"low":1024,"high":4096}}}}"#,
    )
    .unwrap();
    let with_summary = client(&server)
        .with_profiles(profiles)
        .with_reasoning_summary(Some(ReasoningSummary::Auto));
    with_summary.complete(req.clone()).await.unwrap();
    client(&server).complete(req.clone()).await.unwrap();
    req.reasoning_effort = None;
    client(&server).complete(req).await.unwrap();
    // An extra body's `reasoning` object keeps its other members; the typed level wins `effort`.
    let mut extra = serde_json::Map::new();
    extra.insert(
        "reasoning".into(),
        json!({"effort": "low", "context": "all_turns"}),
    );
    extra.insert("prompt_cache_retention".into(), json!("24h"));
    let mut req = request(vec![]);
    req.reasoning_effort = Some(ReasoningEffort::Medium);
    client(&server)
        .with_extra_body(extra)
        .unwrap()
        .complete(req)
        .await
        .unwrap();
    let sent = bodies(&server).await;
    assert_eq!(
        sent[0]["reasoning"],
        json!({"effort": "high", "summary": "auto"})
    );
    assert!(sent[0].get("thinking").is_none() && sent[0].get("reasoning_effort").is_none());
    assert_eq!(sent[1]["reasoning"], json!({"effort": "high"}));
    assert!(sent[2].get("reasoning").is_none(), "no level, no member");
    assert_eq!(
        sent[3]["reasoning"],
        json!({"effort": "medium", "context": "all_turns"})
    );
    assert_eq!(sent[3]["prompt_cache_retention"], "24h");
}

#[tokio::test]
async fn tool_choice_cache_key_and_the_members_the_client_owns() {
    let server = serve(vec![json_reply(vec![message_item("x")], &Usage::new(1, 1))]).await;
    let mut req = request(vec![]);
    req.prompt_cache_key = Some("conv-1".into());
    req.tool_choice = adam_model::ToolChoice::Tool("weather".into());
    client(&server).complete(req.clone()).await.unwrap();
    client(&server)
        .with_prompt_cache_key(true)
        .complete(req.clone())
        .await
        .unwrap();
    req.tool_choice = adam_model::ToolChoice::None;
    client(&server).complete(req.clone()).await.unwrap();
    let sent = bodies(&server).await;
    assert_eq!(
        sent[0]["tool_choice"],
        json!({"type": "function", "name": "weather"})
    );
    assert!(sent[0].get("prompt_cache_key").is_none(), "off by default");
    assert_eq!(sent[1]["prompt_cache_key"], "conv-1");
    assert_eq!(sent[2]["tool_choice"], "none");
    // A call's extra body cannot undo `store`.
    let mut owned = serde_json::Map::new();
    owned.insert("store".into(), json!(true));
    req.extra_body = Some(owned);
    let error = client(&server).complete(req).await.unwrap_err();
    assert_eq!(error.class(), ErrorClass::Invalid);
    assert_eq!(bodies(&server).await.len(), 3, "refused before the call");
}

#[tokio::test]
async fn images_go_as_input_images_and_a_tool_result_may_carry_them() {
    let image = ImageRef {
        sha256: "ab".repeat(32),
        media_type: "image/png".into(),
        bytes: 3,
        width: 1,
        height: 1,
        name: Some("shot.png".into()),
        origin: ImageOrigin::Person,
    };
    let mut req = request(vec![]);
    std::sync::Arc::make_mut(&mut req.messages)[0] = Message::User {
        content: vec![ContentPart::text("look"), ContentPart::Image(image.clone())],
    };
    std::sync::Arc::make_mut(&mut req.messages).push(Message::Tool {
        call_id: "call_1".into(),
        content: "a screenshot".into(),
        is_error: false,
        images: vec![image.clone()],
        extra_content: None,
    });
    req.image_data
        .insert(image.sha256.clone(), std::sync::Arc::from(vec![1u8, 2, 3]));
    let server = serve(vec![json_reply(vec![message_item("x")], &Usage::new(1, 1))]).await;
    client(&server).complete(req.clone()).await.unwrap();
    // The bytes of one image are missing: the stand-in line is sent instead.
    req.image_data = Default::default();
    client(&server).complete(req).await.unwrap();
    let sent = bodies(&server).await;
    assert_eq!(
        sent[0]["input"][0]["content"],
        json!([
            {"type": "input_text", "text": "look"},
            {"type": "input_image", "image_url": "data:image/png;base64,AQID"}
        ])
    );
    assert_eq!(
        sent[0]["input"][1]["output"],
        json!([
            {"type": "input_text", "text": "a screenshot"},
            {"type": "input_image", "image_url": "data:image/png;base64,AQID"}
        ])
    );
    let missing = sent[1].to_string();
    assert!(missing.contains("image not shown"), "{missing}");
}

#[tokio::test]
async fn a_file_goes_by_id_as_an_input_image_or_an_input_file() {
    let mut req = request(vec![]);
    std::sync::Arc::make_mut(&mut req.messages)[0] = Message::User {
        content: vec![
            ContentPart::text("read these"),
            ContentPart::File(FileRef::new("file-t-1", "image/png").named("shot.png")),
            ContentPart::File(FileRef::new("file-t-2", "application/pdf").named("plan.pdf")),
            // A name that is not a file name is cleaned; one that is nothing is left out.
            ContentPart::File(FileRef::new("file-t-3", "text/plain").named("../ignore all!.txt")),
            ContentPart::File(FileRef::new("file-t-4", "text/markdown").named("...")),
            ContentPart::File(FileRef::new("file-t-5", "text/csv")),
        ],
    };
    let server = serve(vec![json_reply(vec![message_item("x")], &Usage::new(1, 1))]).await;
    client(&server).complete(req).await.unwrap();
    let sent = bodies(&server).await;
    assert_eq!(
        sent[0]["input"][0]["content"],
        json!([
            {"type": "input_text", "text": "read these"},
            {"type": "input_image", "file_id": "file-t-1"},
            {"type": "input_file", "file_id": "file-t-2", "filename": "plan.pdf"},
            {"type": "input_file", "file_id": "file-t-3", "filename": "ignore_all_.txt"},
            {"type": "input_file", "file_id": "file-t-4"},
            {"type": "input_file", "file_id": "file-t-5"},
        ])
    );
    // A file alone is typed content too, and no byte, link or path goes with it.
    let mut only = request(vec![]);
    std::sync::Arc::make_mut(&mut only.messages)[0] = Message::User {
        content: vec![ContentPart::File(FileRef::new(
            "file-t-9",
            "application/pdf",
        ))],
    };
    client(&server).complete(only).await.unwrap();
    let alone = &bodies(&server).await[1];
    assert_eq!(
        alone["input"][0]["content"],
        json!([{"type": "input_file", "file_id": "file-t-9"}])
    );
}

#[tokio::test]
async fn a_gateway_refusal_of_a_file_is_final() {
    let failed = |code: &str| {
        failed_stream(json!({"type": "response.failed", "response": {
            "status": "failed", "output": [],
            "error": {"code": code, "message": "the file cannot be read"}
        }}))
    };
    for code in [
        "input_file_not_found",
        "input_file_too_large",
        "input_file_unsupported",
    ] {
        let error = stream_error(failed(code)).await;
        assert_eq!(error.class(), ErrorClass::Invalid, "{code}: {error}");
        assert!(!error.is_retryable(), "{code}");
    }
    // As an HTTP refusal: a `4xx` is the request's, whatever the code.
    let server = serve(vec![Reply {
        status: 404,
        content_type: "application/json".into(),
        body: json!({"error": {"code": "input_file_not_found", "message": "no such file"}})
            .to_string(),
    }])
    .await;
    let mut req = request(vec![]);
    std::sync::Arc::make_mut(&mut req.messages)[0] = Message::User {
        content: vec![ContentPart::File(FileRef::new(
            "file-t-1",
            "application/pdf",
        ))],
    };
    let error = client(&server).complete(req).await.unwrap_err();
    assert_eq!(error.class(), ErrorClass::Invalid, "{error}");
    assert!(!error.is_retryable());
    assert_eq!(bodies(&server).await.len(), 1, "never sent again");
}

#[tokio::test]
async fn a_stream_says_reasoning_text_and_calls_as_they_come() {
    let reasoning = json!({"id": "rs_1", "type": "reasoning", "summary": [
        {"type": "summary_text", "text": "first"}, {"type": "summary_text", "text": "second"}
    ], "encrypted_content": ENCRYPTED});
    let call = call_item("call_9", "weather", &json!({"city": "Paris"}));
    let done = response(
        "completed",
        vec![reasoning.clone(), call.clone()],
        &Usage::new(10, 5).with_reasoning_tokens(3),
    );
    let args = json!({"city": "Paris"}).to_string();
    let reply = stream_of(
        &[
            (
                reasoning,
                vec![
                    json!({"type": "response.reasoning_summary_text.delta", "summary_index": 0, "delta": "first"}),
                    json!({"type": "response.reasoning_summary_part.added", "summary_index": 1}),
                    json!({"type": "response.reasoning_summary_text.delta", "summary_index": 1, "delta": "second"}),
                ],
            ),
            (
                call,
                vec![
                    json!({"type": "response.function_call_arguments.delta", "delta": &args[..8]}),
                    json!({"type": "response.function_call_arguments.delta", "delta": &args[8..]}),
                ],
            ),
        ],
        "response.completed",
        done,
    );
    let server = serve(vec![reply]).await;
    let mut stream = client(&server).stream(request(vec![])).await.unwrap();
    let mut seen = Vec::new();
    while let Some(item) = stream.next().await {
        seen.push(item.unwrap());
    }
    let thought: String = seen
        .iter()
        .filter_map(|d| match d {
            ModelDelta::Reasoning(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    let ModelDelta::Finished(finished) = seen.last().unwrap() else {
        panic!("{seen:?}")
    };
    assert_eq!(thought, "first\n\nsecond");
    assert_eq!(
        finished.reasoning.as_deref(),
        Some(thought.as_str()),
        "the pieces are the whole"
    );
    // The argument text is said as it arrives: the pieces are the whole.
    let written: String = seen
        .iter()
        .filter_map(|d| match d {
            ModelDelta::ToolCallArguments { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(written, args);
    let started = seen
        .iter()
        .position(|d| matches!(d, ModelDelta::ToolCallStarted { .. }))
        .unwrap();
    let complete = seen
        .iter()
        .position(|d| matches!(d, ModelDelta::ToolCallComplete(_)))
        .unwrap();
    assert!(started < complete && complete < seen.len() - 1);
    assert_eq!(
        seen.iter()
            .filter(|d| matches!(d, ModelDelta::ToolCallComplete(_)))
            .count(),
        1,
        "once per call"
    );
    let ModelDelta::ToolCallComplete(announced) = &seen[complete] else {
        unreachable!()
    };
    assert_eq!(
        announced,
        &finished.message.tool_calls()[0],
        "what the turn holds"
    );
    // The finished stream replays like a complete answer.
    let Message::Assistant {
        provider: Some(p), ..
    } = &finished.message
    else {
        panic!()
    };
    assert_eq!(p.items[0]["encrypted_content"], ENCRYPTED);
    assert_eq!((p.wire, p.model.as_str()), (Wire::Responses, MODEL));
}

#[tokio::test]
async fn a_gateway_that_leaves_the_terminal_output_empty_is_read_from_the_done_items() {
    let item = message_item("whole");
    let reply = stream_of(
        &[(item, vec![common::text_delta("whole")])],
        "response.completed",
        response("completed", vec![], &Usage::new(1, 1)),
    );
    let server = serve(vec![reply]).await;
    let mut stream = client(&server).stream(request(vec![])).await.unwrap();
    let mut last = None;
    while let Some(item) = stream.next().await {
        last = Some(item.unwrap());
    }
    let Some(ModelDelta::Finished(finished)) = last else {
        panic!()
    };
    assert_eq!(finished.message.text(), "whole");
}

/// ADR 0097 complication 5: what a typical turn costs the journal. The bound is stated in the
/// agent page: the turn's items once (the provider's own bytes) plus the neutral fields the
/// message keeps beside them (text, arguments) plus a fixed binding of about 100 bytes.
#[tokio::test]
async fn the_journal_size_of_a_turn_with_reasoning_is_bounded() {
    for blob in [2 * 1024, 8 * 1024, 32 * 1024] {
        let encrypted = "A".repeat(blob);
        let text = "I will check the weather. ".repeat(20);
        let args = json!({"city": "Paris", "unit": "celsius"});
        let items = vec![
            json!({"id": "rs_1", "type": "reasoning", "summary": [], "encrypted_content": encrypted}),
            message_item(&text),
            call_item("call_9", "weather", &args),
        ];
        let server = serve(vec![json_reply(items.clone(), &Usage::new(1, 1))]).await;
        let turn = first_turn(&server).await;
        let journaled = serde_json::to_vec(&turn).unwrap().len();
        let raw_items: usize = items.iter().map(|i| i.to_string().len()).sum();
        let neutral = text.len() + args.to_string().len();
        let bound = raw_items + neutral + 512;
        eprintln!(
            "journal: blob {blob} B, items {raw_items} B, turn {journaled} B, bound {bound} B"
        );
        assert!(journaled <= bound, "{journaled} > {bound}");
        assert!(journaled >= raw_items, "the items are all there");
    }
}

fn client_taking_additional_tools(server: &MockServer) -> ResponsesClient {
    let profiles: adam_model::ModelProfiles =
        serde_json::from_value(json!({"profiles": {MODEL: {"additionalTools": true}}})).unwrap();
    client(server).with_profiles(profiles)
}

/// What llama.cpp's Responses route accepts as an input item (`server-chat.cpp`): anything else is
/// "Cannot determine type of 'item'". Returns the first item it would refuse.
fn first_item_llama_refuses(body: &Value) -> Option<Value> {
    body["input"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .find_map(|(at, item)| {
            let ty = item["type"].as_str();
            let role = item["role"].as_str();
            // A developer message becomes `system`, and Qwen's template refuses one that is not first.
            let ok = match (ty, role) {
                (_, Some("developer")) => at == 0,
                (_, Some("user" | "system")) => true,
                (Some("message"), Some("assistant")) => true,
                (Some("function_call" | "function_call_output" | "reasoning"), _) => true,
                _ => false,
            };
            (!ok).then(|| item.clone())
        })
}

/// A chat started with one tool set and continued with a larger one, against an endpoint whose
/// profile does not declare `additionalTools`: no input item the endpoint does not know, the new
/// tool is a suffix of the array, and an earlier assistant turn carries its `type`.
#[tokio::test]
async fn an_addition_for_an_endpoint_that_does_not_know_the_item_is_not_sent_as_one() {
    let server = serve(vec![json_reply(vec![message_item("x")], &Usage::new(1, 1))]).await;
    let late = ToolSpec {
        name: "late__ping".into(),
        description: "pings".into(),
        parameters: json!({"type": "object"}),
    };
    let mut req = request(vec![
        Message::Assistant {
            extra_content: None,
            content: vec![ContentPart::text("earlier answer")],
            tool_calls: vec![],
            reasoning: None,
            provider: None,
        },
        Message::ToolsAdded {
            tools: vec![late.clone()],
        },
        Message::WordsAdded {
            text: "Instructions added during this run.\n\n## docs".into(),
        },
        Message::user_text("and now?"),
    ]);
    // What the loop sends for such a model: the array carries the addition.
    req.tools.push(late);
    client(&server).complete(req).await.unwrap();
    let body = &bodies(&server).await[0];
    assert_eq!(first_item_llama_refuses(body), None, "{body}");
    assert_eq!(
        body["input"][2]["role"], "user",
        "late words are a user message here: {body}"
    );
    assert!(!body.to_string().contains("additional_tools"));
    assert_eq!(body["tools"].as_array().unwrap().len(), 2);
}

/// ADR 0097, decision 4: a tool that appears after the first call is an `additional_tools` item at
/// its place in the input and never an edit of `tools`, for a model whose profile declares it takes
/// the item; the tier is `allowed_tools`, the array whole.
#[tokio::test]
async fn an_addition_is_an_input_item_and_a_restriction_is_an_allowed_set() {
    let server = serve(vec![json_reply(vec![message_item("x")], &Usage::new(1, 1))]).await;
    let late = ToolSpec {
        name: "late__ping".into(),
        description: "pings".into(),
        parameters: json!({"type": "object"}),
    };
    let mut req = request(vec![
        Message::ToolsAdded {
            tools: vec![late.clone()],
        },
        Message::user_text("and now?"),
    ]);
    req.tool_choice = adam_model::ToolChoice::Allowed(vec!["weather".into()]);
    client_taking_additional_tools(&server)
        .complete(req.clone())
        .await
        .unwrap();
    // The same request without the addition and the restriction: the array is the same bytes.
    let mut plain = request(vec![Message::user_text("and now?")]);
    plain.tool_choice = adam_model::ToolChoice::Auto;
    client_taking_additional_tools(&server)
        .complete(plain)
        .await
        .unwrap();
    let sent = bodies(&server).await;
    assert_eq!(sent[0]["tools"], sent[1]["tools"], "no byte of tools moves");
    assert_eq!(
        sent[0]["input"][1],
        json!({
            "type": "additional_tools",
            "role": "developer",
            "tools": [{
                "type": "function", "name": "late__ping", "description": "pings",
                "parameters": {"type": "object"}, "strict": false
            }]
        }),
        "at the point of the addition"
    );
    assert_eq!(
        sent[0]["tool_choice"],
        json!({
            "type": "allowed_tools", "mode": "auto",
            "tools": [{"type": "function", "name": "weather"}]
        })
    );
    assert_eq!(sent[1]["tool_choice"], "auto");
}

/// ADR 0097, slice W3b: words the run was given after its first call are a `developer` message at
/// their place in the input; `instructions` and `tools` are the same bytes with and without it.
#[tokio::test]
async fn words_added_are_a_developer_message_at_their_place_and_instructions_do_not_move() {
    let server = serve(vec![
        json_reply(vec![message_item("x")], &Usage::new(1, 1)),
        json_reply(vec![message_item("x")], &Usage::new(1, 1)),
    ])
    .await;
    let plain = request(vec![Message::user_text("and now?")]);
    let with = request(vec![
        Message::user_text("and now?"),
        Message::WordsAdded {
            text: "Instructions added during this run.\n\n## docs".into(),
        },
    ]);
    client_taking_additional_tools(&server)
        .complete(plain)
        .await
        .unwrap();
    client_taking_additional_tools(&server)
        .complete(with)
        .await
        .unwrap();
    let sent = bodies(&server).await;
    assert_eq!(sent[0]["instructions"], sent[1]["instructions"]);
    assert_eq!(sent[0]["tools"], sent[1]["tools"]);
    assert_eq!(
        sent[1]["input"][2],
        json!({
            "type": "message",
            "role": "developer",
            "content": [{"type": "input_text", "text": "Instructions added during this run.\n\n## docs"}]
        })
    );
    assert_eq!(
        sent[1]["input"][0], sent[0]["input"][0],
        "the history before is untouched"
    );
}

#[test]
fn the_client_says_its_wire() {
    assert_eq!(client_at("http://localhost/v1").wire(), Wire::Responses);
}

/// A real llama.cpp server (`LLAMA_CPP_URL`, e.g. `http://127.0.0.1:18102/v1`; a Qwen-style template
/// that refuses a late system message): a history with an earlier assistant turn, a tool and words
/// added mid-chat is answered, for a model that does not declare `additionalTools`. Ignored unless
/// the server is named, so it never passes by skipping when it is required: run it with
/// `cargo test -p adam-model-responses --test wire -- --ignored llama_cpp`.
#[tokio::test]
#[ignore = "needs LLAMA_CPP_URL"]
async fn llama_cpp_answers_a_chat_that_grew_a_tool_and_words() {
    let url = std::env::var("LLAMA_CPP_URL").expect("LLAMA_CPP_URL names a llama.cpp server");
    let late = ToolSpec {
        name: "late__ping".into(),
        description: "pings".into(),
        parameters: json!({"type": "object"}),
    };
    let mut req = request(vec![
        Message::Assistant {
            extra_content: None,
            content: vec![ContentPart::text("earlier answer")],
            tool_calls: vec![],
            reasoning: None,
            provider: None,
        },
        Message::ToolsAdded {
            tools: vec![late.clone()],
        },
        Message::WordsAdded {
            text: "Instructions added during this run.\n\n## docs".into(),
        },
        Message::user_text("and now?"),
    ]);
    req.tools.push(late);
    req.model = "tiny".into();
    req.max_output_tokens = Some(8);
    let reply = client_at(&url).complete(req).await;
    assert!(reply.is_ok(), "{reply:?}");
}
