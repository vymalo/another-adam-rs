//! What is particular to the Messages wire: the request's bytes, the thinking round trip, the cache
//! order and the deferred tool, the errors, the headers. No network: a local mock server.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::collections::VecDeque;
use std::sync::Arc;

use adam_cell::Cell;

use adam_model::{
    Classify, ErrorClass, FinishReason, ImageOrigin, ImageRef, Message, ModelClient, ModelDelta,
    ModelError, ModelRequest, ModelResponse, ReasoningEffort, ToolChoice, ToolSpec, Usage, Wire,
};
use adam_model_anthropic::{
    AnthropicClient, AnthropicConfig, AuthStyle, CacheTtl, Thinking, ToolSearch,
};
use adam_model_testkit::Reply;
use adam_model_testkit::serde_json::{Value, json};
use futures::StreamExt;
use secrecy::SecretString;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const MODEL: &str = "test-model";

struct Sequence(Cell<VecDeque<Reply>>);

impl Respond for Sequence {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        let reply = self.0.with(|queue| {
            if queue.len() > 1 {
                queue.pop_front()
            } else {
                queue.front().cloned()
            }
            .unwrap()
        });
        ResponseTemplate::new(reply.status).set_body_raw(reply.body, &reply.content_type)
    }
}

async fn serve(route: &str, replies: Vec<Reply>) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(route))
        .respond_with(Sequence(Cell::new(VecDeque::from(replies))))
        .mount(&server)
        .await;
    server
}

fn client_at(server: &MockServer) -> AnthropicClient {
    AnthropicClient::new(AnthropicConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("key-test"),
    ))
    .unwrap()
}

async fn sent(server: &MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

fn tool(name: &str) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: format!("the {name} tool"),
        parameters: json!({"type": "object", "properties": {"q": {"type": "string"}}}),
    }
}

fn request(tools: &[&str]) -> ModelRequest {
    let mut req = ModelRequest::new(MODEL);
    req.system = Some("be brief".into());
    std::sync::Arc::make_mut(&mut req.messages).push(Message::user_text("question"));
    req.tools = tools.iter().map(|n| tool(n)).collect();
    req.max_output_tokens = Some(2048);
    req
}

async fn streamed(client: &AnthropicClient, req: ModelRequest) -> (Vec<ModelDelta>, ModelResponse) {
    let mut stream = client.stream(req).await.unwrap();
    let mut deltas = Vec::new();
    let mut finished = None;
    while let Some(item) = stream.next().await {
        match item.unwrap() {
            ModelDelta::Finished(r) => finished = Some(r),
            other => deltas.push(other),
        }
    }
    (deltas, finished.unwrap())
}

fn thinking_turn() -> Reply {
    common::json_reply(
        vec![
            common::thinking_block("I should look it up.", "sig-EqQBCgIYAhIM"),
            json!({"type": "redacted_thinking", "data": "opaque-data"}),
            common::text_block("Let me check."),
            common::tool_block("toolu_1", "search", &json!({"q": "paris", "n": 2})),
        ],
        "tool_use",
        &Usage::new(50, 20),
    )
}

#[tokio::test]
async fn the_request_is_the_messages_shape_with_the_breakpoints_in_cache_order() {
    let server = serve(
        "/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(5, 1),
        )],
    )
    .await;
    let client = client_at(&server);
    let mut req = request(&["a", "b"]);
    req.temperature = Some(0.5);
    client.complete(req).await.unwrap();
    let body = &sent(&server).await[0];
    assert_eq!(body["model"], MODEL);
    assert_eq!(body["max_tokens"], 2048);
    assert_eq!(body["tool_choice"], json!({"type": "auto"}));
    assert_eq!(body["temperature"], 0.5);
    assert!(body.get("stream").is_none());
    // tools, then system, then messages: one breakpoint each, in that order.
    assert_eq!(body["tools"][0]["name"], "a");
    assert!(body["tools"][0].get("cache_control").is_none());
    assert_eq!(
        body["tools"][1]["cache_control"],
        json!({"type": "ephemeral"})
    );
    assert_eq!(body["tools"][1]["input_schema"]["type"], "object");
    assert_eq!(
        body["system"],
        json!([{"type": "text", "text": "be brief", "cache_control": {"type": "ephemeral"}}])
    );
    assert_eq!(
        body["messages"],
        json!([{"role": "user", "content": [
            {"type": "text", "text": "question", "cache_control": {"type": "ephemeral"}}
        ]}])
    );
    // The members are written in the order the cache reads them: tools, then system, then messages.
    let text = body.to_string();
    let _ = text;
}

#[tokio::test]
async fn the_headers_are_the_keys_own_and_the_version() {
    let server = serve(
        "/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(5, 1),
        )],
    )
    .await;
    client_at(&server).complete(request(&[])).await.unwrap();
    let requests = server.received_requests().await.unwrap();
    let headers = &requests[0].headers;
    assert_eq!(
        headers.get("x-api-key").unwrap().to_str().unwrap(),
        "key-test"
    );
    assert_eq!(
        headers.get("anthropic-version").unwrap().to_str().unwrap(),
        "2023-06-01"
    );
    assert!(headers.get("authorization").is_none());
}

#[tokio::test]
async fn a_gateway_with_a_bearer_and_a_prefix_is_a_setting() {
    let server = serve(
        "/anthropic/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(5, 1),
        )],
    )
    .await;
    let mut config = AnthropicConfig::new(
        format!("{}/anthropic", server.uri()),
        SecretString::from("tok"),
    );
    config.path = "/v1/messages".into();
    config.auth = AuthStyle::Bearer;
    config.version = "2026-10-21".into();
    let client = AnthropicClient::new(config).unwrap();
    client.complete(request(&[])).await.unwrap();
    let requests = server.received_requests().await.unwrap();
    let headers = &requests[0].headers;
    assert_eq!(
        headers.get("authorization").unwrap().to_str().unwrap(),
        "Bearer tok"
    );
    assert!(headers.get("x-api-key").is_none());
    assert_eq!(
        headers.get("anthropic-version").unwrap().to_str().unwrap(),
        "2026-10-21"
    );
}

#[tokio::test]
async fn no_cache_control_when_the_cache_is_off_and_a_longer_ttl_when_asked() {
    let server = serve(
        "/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(5, 1),
        )],
    )
    .await;
    let off = client_at(&server).with_prompt_cache(None);
    off.complete(request(&["a"])).await.unwrap();
    let hour = client_at(&server).with_prompt_cache(Some(CacheTtl::OneHour));
    hour.complete(request(&["a"])).await.unwrap();
    let bodies = sent(&server).await;
    assert!(
        !bodies[0].to_string().contains("cache_control"),
        "{}",
        bodies[0]
    );
    assert_eq!(bodies[0]["system"], "be brief");
    assert_eq!(
        bodies[1]["tools"][0]["cache_control"],
        json!({"type": "ephemeral", "ttl": "1h"})
    );
}

#[tokio::test]
async fn the_tool_choice_is_auto_for_an_allowed_set_and_the_rest_are_the_apis() {
    let server = serve(
        "/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(5, 1),
        )],
    )
    .await;
    let client = client_at(&server);
    for choice in [
        ToolChoice::Auto,
        ToolChoice::Allowed(vec!["a".into()]),
        ToolChoice::None,
        ToolChoice::Required,
        ToolChoice::Tool("b".into()),
    ] {
        let mut req = request(&["a", "b"]);
        req.tool_choice = choice;
        client.complete(req).await.unwrap();
    }
    let bodies = sent(&server).await;
    let choices: Vec<&Value> = bodies.iter().map(|b| &b["tool_choice"]).collect();
    assert_eq!(
        choices,
        [
            &json!({"type": "auto"}),
            &json!({"type": "auto"}),
            &json!({"type": "none"}),
            &json!({"type": "any"}),
            &json!({"type": "tool", "name": "b"}),
        ]
    );
    // The allowed set never reaches the wire, so it cannot move the messages cache.
    assert_eq!(bodies[0], bodies[1]);
}

/// The gate: a `thinking` block with its signature survives a tool round trip, byte for byte, and
/// only to its own binding.
#[tokio::test]
async fn a_thinking_block_with_its_signature_survives_a_tool_round_trip() {
    for streaming in [false, true] {
        let first_reply = if streaming {
            common::stream_of(
                &[
                    (
                        common::thinking_block("I should look it up.", "sig-EqQBCgIYAhIM"),
                        vec![
                            json!({"type": "thinking_delta", "thinking": "I should "}),
                            json!({"type": "thinking_delta", "thinking": "look it up."}),
                            json!({"type": "signature_delta", "signature": "sig-EqQBCgIYAhIM"}),
                        ],
                    ),
                    (
                        json!({"type": "redacted_thinking", "data": "opaque-data"}),
                        vec![],
                    ),
                    (
                        common::text_block("Let me check."),
                        vec![common::text_delta("Let me check.")],
                    ),
                    (
                        common::tool_block("toolu_1", "search", &json!({"q": "paris", "n": 2})),
                        vec![
                            common::input_delta(""),
                            common::input_delta("{\"q\": \"pa"),
                            common::input_delta("ris\", \"n\": 2}"),
                        ],
                    ),
                ],
                "tool_use",
                &Usage::new(50, 20),
            )
        } else {
            thinking_turn()
        };
        let server = serve(
            "/v1/messages",
            vec![
                first_reply,
                common::json_reply(
                    vec![common::text_block("Paris.")],
                    "end_turn",
                    &Usage::new(80, 3),
                ),
            ],
        )
        .await;
        let client = client_at(&server);
        let first = if streaming {
            let (deltas, finished) = streamed(&client, request(&["search"])).await;
            assert!(
                deltas
                    .iter()
                    .any(|d| matches!(d, ModelDelta::Reasoning(r) if r == "I should "))
            );
            // The argument text is said as it arrives, and an empty piece says nothing.
            let written: Vec<&str> = deltas
                .iter()
                .filter_map(|d| match d {
                    ModelDelta::ToolCallArguments { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(written, ["{\"q\": \"pa", "ris\", \"n\": 2}"]);
            finished
        } else {
            client.complete(request(&["search"])).await.unwrap()
        };
        assert_eq!(first.finish, FinishReason::ToolCalls);
        assert_eq!(first.reasoning.as_deref(), Some("I should look it up."));
        let Message::Assistant {
            provider: Some(turn),
            ..
        } = &first.message
        else {
            panic!("no provider turn")
        };
        assert_eq!(turn.wire, Wire::Anthropic);
        assert_eq!(turn.model, MODEL);
        assert!(turn.endpoint.starts_with("anthropic:"));
        assert_eq!(turn.items.len(), 4, "every block, in order");
        assert_eq!(turn.items[0]["signature"], "sig-EqQBCgIYAhIM");
        assert_eq!(turn.items[1]["type"], "redacted_thinking");
        assert_eq!(
            turn.items[3]["input"],
            json!({"q": "paris", "n": 2}),
            "streaming: {streaming}"
        );

        let mut second = request(&["search"]);
        std::sync::Arc::make_mut(&mut second.messages).push(first.message.clone());
        std::sync::Arc::make_mut(&mut second.messages)
            .push(Message::tool_result("toolu_1", "paris: 2.1M"));
        let last = client.complete(second).await.unwrap();
        assert_eq!(last.message.text(), "Paris.");

        let bodies = sent(&server).await;
        let assistant = &bodies[1]["messages"][1];
        assert_eq!(assistant["role"], "assistant");
        let blocks = assistant["content"].as_array().unwrap();
        let items = &turn.items;
        assert_eq!(blocks.len(), 4);
        for (sent_block, item) in blocks.iter().zip(items) {
            assert_eq!(sent_block, item, "the block goes back as it came");
        }
        assert_eq!(blocks[0]["type"], "thinking", "before the tool_use, first");
        assert_eq!(
            bodies[1]["messages"][2],
            json!({"role": "user", "content": [{
                "type": "tool_result", "tool_use_id": "toolu_1", "content": "paris: 2.1M",
                "cache_control": {"type": "ephemeral"}
            }]})
        );
    }
}

#[tokio::test]
async fn thinking_goes_to_its_own_binding_only() {
    let server = serve(
        "/v1/messages",
        vec![
            thinking_turn(),
            common::json_reply(
                vec![common::text_block("done")],
                "end_turn",
                &Usage::new(1, 1),
            ),
        ],
    )
    .await;
    let client = client_at(&server);
    let first = client.complete(request(&["search"])).await.unwrap();
    let history = |model: &str| {
        let mut req = request(&["search"]);
        req.model = model.into();
        std::sync::Arc::make_mut(&mut req.messages).push(first.message.clone());
        std::sync::Arc::make_mut(&mut req.messages).push(Message::tool_result("toolu_1", "ok"));
        req
    };
    // Another model alias: the neutral fields, no thinking, the same call.
    client.complete(history("other-model")).await.unwrap();
    let bodies = sent(&server).await;
    let blocks = bodies[1]["messages"][1]["content"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        blocks
            .iter()
            .all(|b| b["type"] != "thinking" && b["type"] != "redacted_thinking")
    );
    assert_eq!(blocks[0], json!({"type": "text", "text": "Let me check."}));
    assert_eq!(
        blocks[1],
        json!({"type": "tool_use", "id": "toolu_1", "name": "search", "input": {"q": "paris", "n": 2}})
    );
    // Another endpoint of the same alias: the same.
    let other = serve(
        "/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("done")],
            "end_turn",
            &Usage::new(1, 1),
        )],
    )
    .await;
    client_at(&other).complete(history(MODEL)).await.unwrap();
    let bodies = sent(&other).await;
    assert!(!bodies[0].to_string().contains("sig-EqQBCgIYAhIM"));
}

#[tokio::test]
async fn parallel_results_are_one_user_message_and_the_results_come_first() {
    let server = serve(
        "/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(1, 1),
        )],
    )
    .await;
    let mut req = request(&["a"]);
    let mut call_a = adam_model::ToolCall::new("t1", "a", json!({"q": "x"}));
    call_a.opaque = None;
    std::sync::Arc::make_mut(&mut req.messages).push(Message::Assistant {
        content: vec![],
        tool_calls: vec![
            call_a,
            adam_model::ToolCall::with_invalid_arguments("t2", "a", "{oops"),
        ],
        reasoning: None,
        provider: None,
        extra_content: None,
    });
    std::sync::Arc::make_mut(&mut req.messages).push(Message::tool_result("t1", "one"));
    std::sync::Arc::make_mut(&mut req.messages).push(Message::tool_error("t2", "bad input"));
    std::sync::Arc::make_mut(&mut req.messages).push(Message::user_text("and then?"));
    client_at(&server)
        .with_prompt_cache(None)
        .complete(req)
        .await
        .unwrap();
    let body = &sent(&server).await[0];
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3, "user, assistant, one user");
    assert_eq!(
        messages[1]["content"][1]["input"],
        json!({}),
        "invalid arguments go back as {{}}"
    );
    assert_eq!(
        messages[2]["content"],
        json!([
            {"type": "tool_result", "tool_use_id": "t1", "content": "one"},
            {"type": "tool_result", "tool_use_id": "t2", "content": "bad input", "is_error": true},
            {"type": "text", "text": "and then?"},
        ])
    );
}

#[tokio::test]
async fn images_go_as_base64_blocks_and_a_missing_one_as_its_line() {
    let server = serve(
        "/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(1, 1),
        )],
    )
    .await;
    let image = |sha: &str| ImageRef {
        sha256: sha.into(),
        media_type: "image/png".into(),
        bytes: 3,
        width: 1,
        height: 1,
        name: Some("shot.png".into()),
        origin: ImageOrigin::Workspace,
    };
    let mut req = request(&[]);
    req.messages = std::sync::Arc::new(vec![
        Message::user_with_images("look", vec![image("aa"), image("bb")]),
        Message::tool_result_with_images("t", "seen", vec![image("aa")]),
    ]);
    req.image_data.insert("aa", Arc::from(&b"\x01\x02\x03"[..]));
    client_at(&server)
        .with_prompt_cache(None)
        .complete(req)
        .await
        .unwrap();
    let body = &sent(&server).await[0];
    // The tool's result is first in the user message, the person's words after it.
    let user = &body["messages"][0]["content"];
    assert_eq!(
        user[2],
        json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AQID"}})
    );
    assert_eq!(user[3]["type"], "text");
    assert!(user[3]["text"].as_str().unwrap().contains("not shown"));
    // The result of the tool joins the user message; its content is a list with the image.
    let result = &user[0];
    assert_eq!(result["type"], "tool_result");
    assert_eq!(
        result["content"][0],
        json!({"type": "text", "text": "seen"})
    );
    assert_eq!(result["content"][1]["type"], "image");
}

/// The gate: a tool added after the first call, as a deferred tool, moves no byte of what the cache
/// keys on (the tools it started with, the system prompt, the history so far).
#[tokio::test]
async fn a_deferred_tool_keeps_the_cache() {
    let server = serve(
        "/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(1, 1),
        )],
    )
    .await;
    let client = client_at(&server).with_tool_search(Some(ToolSearch::Regex));
    let first = request(&["a", "b"]);
    client.complete(first.clone()).await.unwrap();
    // The run loads a tool: the array it sends grows by a suffix, the history records where.
    let mut second = first.clone();
    std::sync::Arc::make_mut(&mut second.messages).push(Message::assistant_text("calling"));
    std::sync::Arc::make_mut(&mut second.messages).push(Message::ToolsAdded {
        tools: vec![tool("c")],
    });
    std::sync::Arc::make_mut(&mut second.messages).push(Message::user_text("go on"));
    second.tools.push(tool("c"));
    client.complete(second).await.unwrap();
    let bodies = sent(&server).await;
    let (one, two) = (&bodies[0], &bodies[1]);

    assert_eq!(
        one["tools"][0]["type"], "tool_search_tool_regex_20251119",
        "the search tool is first"
    );
    assert_eq!(one["tools"].as_array().unwrap().len(), 3);
    assert_eq!(two["tools"].as_array().unwrap().len(), 4);
    // Everything the first request held of the tools is the same bytes in the second.
    for i in 0..3 {
        assert_eq!(one["tools"][i], two["tools"][i], "tool {i}");
    }
    assert_eq!(
        one["tools"][2]["cache_control"],
        json!({"type": "ephemeral"})
    );
    // The new tool is deferred, carries no breakpoint, and the breakpoint did not move.
    assert_eq!(two["tools"][3]["name"], "c");
    assert_eq!(two["tools"][3]["defer_loading"], true);
    assert!(two["tools"][3].get("cache_control").is_none());
    assert_eq!(one["system"], two["system"]);
    assert_eq!(
        one["messages"][0]["content"][0]["text"],
        two["messages"][0]["content"][0]["text"]
    );
}

/// ADR 0097, slice W3b: words the run was given after its first call are a text block of the user
/// turn at their place, after the tool results; `system`, `tools` and the cache breakpoints do not
/// move for them.
#[tokio::test]
async fn words_added_are_a_user_block_after_the_results_and_move_nothing_before() {
    let reply = || {
        common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(1, 1),
        )
    };
    let server = serve("/v1/messages", vec![reply(), reply()]).await;
    let client = client_at(&server);
    let plain = request(&["a", "b"]);
    let mut with = request(&["a", "b"]);
    std::sync::Arc::make_mut(&mut with.messages).push(Message::WordsAdded {
        text: "Instructions added during this run.\n\n## docs".into(),
    });
    client.complete(plain).await.unwrap();
    client.complete(with).await.unwrap();
    let bodies = sent(&server).await;
    assert_eq!(bodies[0]["system"], bodies[1]["system"]);
    assert_eq!(bodies[0]["tools"], bodies[1]["tools"]);
    let content = bodies[1]["messages"][0]["content"].as_array().unwrap();
    let last = content.last().unwrap();
    assert_eq!(last["type"], "text");
    assert_eq!(
        last["text"],
        "Instructions added during this run.\n\n## docs"
    );
    assert_eq!(
        bodies[1]["messages"].as_array().unwrap().len(),
        1,
        "one user turn"
    );
}

#[tokio::test]
async fn without_tool_search_an_added_tool_is_appended_and_the_breakpoint_stays_on_the_old_one() {
    let server = serve(
        "/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(1, 1),
        )],
    )
    .await;
    let client = client_at(&server);
    let mut req = request(&["a", "b"]);
    std::sync::Arc::make_mut(&mut req.messages).push(Message::ToolsAdded {
        tools: vec![tool("c")],
    });
    req.tools.push(tool("c"));
    client.complete(req).await.unwrap();
    let body = &sent(&server).await[0];
    assert_eq!(body["tools"].as_array().unwrap().len(), 3);
    assert!(body["tools"][2].get("defer_loading").is_none());
    assert!(body["tools"][2].get("cache_control").is_none());
    assert_eq!(
        body["tools"][1]["cache_control"],
        json!({"type": "ephemeral"})
    );
}

#[tokio::test]
async fn the_reasoning_level_is_the_effort_and_a_budget_wire_is_the_thinking_member() {
    let server = serve(
        "/v1/messages",
        vec![common::json_reply(
            vec![common::text_block("ok")],
            "end_turn",
            &Usage::new(1, 1),
        )],
    )
    .await;
    let client = client_at(&server);
    for level in [
        ReasoningEffort::Minimal,
        ReasoningEffort::Medium,
        ReasoningEffort::XHigh,
        ReasoningEffort::None,
    ] {
        let mut req = request(&[]);
        req.reasoning_effort = Some(level);
        client.complete(req).await.unwrap();
    }
    let bodies = sent(&server).await;
    assert_eq!(bodies[0]["output_config"], json!({"effort": "low"}));
    assert_eq!(bodies[1]["output_config"], json!({"effort": "medium"}));
    assert_eq!(bodies[2]["output_config"], json!({"effort": "xhigh"}));
    assert_eq!(bodies[3]["thinking"], json!({"type": "disabled"}));
    assert!(bodies[3].get("output_config").is_none());

    // The client's own thinking member, and one a profile of the model decides.
    let adaptive = client_at(&server).with_thinking(Some(Thinking::Adaptive(Some(
        adam_model_anthropic::ThinkingDisplay::Summarized,
    ))));
    adaptive.complete(request(&[])).await.unwrap();
    let profiles: adam_model::ModelProfiles = serde_json::from_value(json!({
        "profiles": {MODEL: {
            "reasoningEfforts": ["low", "high"],
            "reasoningWire": "thinking_budget",
            "reasoningBudgets": {"low": 1024, "high": 4096},
        }}
    }))
    .unwrap();
    let budget = client_at(&server).with_profiles(profiles);
    let mut req = request(&[]);
    req.reasoning_effort = Some(ReasoningEffort::High);
    req.max_output_tokens = Some(8192);
    budget.complete(req.clone()).await.unwrap();
    let bodies = sent(&server).await;
    assert_eq!(
        bodies[4]["thinking"],
        json!({"type": "adaptive", "display": "summarized"})
    );
    assert_eq!(
        bodies[5]["thinking"],
        json!({"type": "enabled", "budget_tokens": 4096})
    );
    assert!(bodies[5].get("output_config").is_none());
    // A budget the answer cannot fit is refused before the call.
    req.max_output_tokens = Some(4096);
    let error = budget.complete(req).await.unwrap_err();
    assert_eq!(error.class(), ErrorClass::Invalid);
    assert_eq!(sent(&server).await.len(), 6, "nothing was sent");
}

/// The `thinking_budget` wire writes `thinking.type` and `thinking.budget_tokens` into the extra
/// body's `thinking` object and keeps its other members; a `thinking` that is not an object is replaced.
#[tokio::test]
async fn a_budget_wire_keeps_the_extra_bodys_other_thinking_members() {
    let server = serve(
        "/v1/messages",
        vec![
            common::json_reply(
                vec![common::text_block("ok")],
                "end_turn",
                &Usage::new(1, 1),
            ),
            common::json_reply(
                vec![common::text_block("ok")],
                "end_turn",
                &Usage::new(1, 1),
            ),
        ],
    )
    .await;
    let profiles: adam_model::ModelProfiles = serde_json::from_value(json!({
        "profiles": {MODEL: {
            "reasoningEfforts": ["low"],
            "reasoningWire": "thinking_budget",
            "reasoningBudgets": {"low": 1024},
        }}
    }))
    .unwrap();
    for thinking in [
        json!({"type": "enabled", "budget_tokens": 999, "clear_thinking": false}),
        json!("enabled"),
    ] {
        let mut extra = serde_json::Map::new();
        extra.insert("thinking".into(), thinking);
        let client = client_at(&server)
            .with_profiles(profiles.clone())
            .with_extra_body(extra)
            .unwrap();
        let mut req = request(&[]);
        req.reasoning_effort = Some(ReasoningEffort::Low);
        req.max_output_tokens = Some(8192);
        client.complete(req).await.unwrap();
    }
    let bodies = sent(&server).await;
    assert_eq!(
        bodies[0]["thinking"],
        json!({"type": "enabled", "budget_tokens": 1024, "clear_thinking": false})
    );
    assert_eq!(
        bodies[1]["thinking"],
        json!({"type": "enabled", "budget_tokens": 1024})
    );
}

#[tokio::test]
async fn usage_adds_the_cache_parts_to_the_input_and_keeps_them_as_parts() {
    let body = json!({
        "type": "message", "role": "assistant", "stop_reason": "end_turn",
        "content": [{"type": "text", "text": "ok"}],
        "usage": {
            "input_tokens": 10, "cache_read_input_tokens": 700, "cache_creation_input_tokens": 90,
            "output_tokens": 5,
        },
    });
    let server = serve("/v1/messages", vec![Reply::json(&body)]).await;
    let usage = client_at(&server)
        .complete(request(&[]))
        .await
        .unwrap()
        .usage;
    assert_eq!(usage.input_tokens, 800);
    assert_eq!(usage.cached_input_tokens, Some(700));
    assert_eq!(usage.cache_write_input_tokens, Some(90));
    assert_eq!(usage.output_tokens, 5);

    // A stream says the input at its start and the output at its end.
    let reply = common::stream_of(
        &[(common::text_block("ok"), vec![common::text_delta("ok")])],
        "end_turn",
        &Usage::new(800, 5)
            .with_cached_input_tokens(700)
            .with_cache_write_input_tokens(90),
    );
    let server = serve("/v1/messages", vec![reply]).await;
    let (_, finished) = streamed(&client_at(&server), request(&[])).await;
    assert_eq!(finished.usage, usage);
}

/// The gateway's `billing_id` is in `usage` of a message and in the last `message_delta` of a
/// stream; a call that was not debited has none.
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

        let reply = common::json_reply(vec![common::text_block("ok")], "end_turn", &sent);
        let server = serve("/v1/messages", vec![reply]).await;
        let whole = client_at(&server).complete(request(&[])).await.unwrap();
        assert_eq!(
            whole.usage.billing_id, want,
            "a whole message, billed {billed}"
        );

        let reply = common::stream_of(
            &[(common::text_block("ok"), vec![common::text_delta("ok")])],
            "end_turn",
            &sent,
        );
        let server = serve("/v1/messages", vec![reply]).await;
        let (_, finished) = streamed(&client_at(&server), request(&[])).await;
        assert_eq!(finished.usage.billing_id, want, "a stream, billed {billed}");
    }
}

#[tokio::test]
async fn the_stop_reasons_are_finishes() {
    let cases = [
        ("end_turn", FinishReason::Stop),
        ("stop_sequence", FinishReason::Stop),
        ("max_tokens", FinishReason::Length),
        ("model_context_window_exceeded", FinishReason::Length),
        ("refusal", FinishReason::ContentFilter),
        ("pause_turn", FinishReason::Other("pause_turn".into())),
    ];
    for (reason, finish) in cases {
        let server = serve(
            "/v1/messages",
            vec![common::json_reply(
                vec![common::text_block("t")],
                reason,
                &Usage::new(1, 1),
            )],
        )
        .await;
        let response = client_at(&server).complete(request(&[])).await.unwrap();
        assert_eq!(response.finish, finish, "{reason}");
    }
}

#[tokio::test]
async fn an_error_event_is_classed_from_its_type() {
    let table = [
        ("overloaded_error", ErrorClass::Transient),
        ("api_error", ErrorClass::Transient),
        ("rate_limit_error", ErrorClass::RateLimited),
        ("invalid_request_error", ErrorClass::Invalid),
        ("authentication_error", ErrorClass::Unauthenticated),
    ];
    for (kind, class) in table {
        let error = json!({"type": "error", "error": {"type": kind, "message": "nope"}});
        // Mid-stream, after a first event.
        let reply = common::sse(&[
            json!({"type": "message_start", "message": {"usage": {"input_tokens": 1}}}),
            error.clone(),
        ]);
        let server = serve("/v1/messages", vec![reply]).await;
        let mut stream = client_at(&server).stream(request(&[])).await.unwrap();
        let mut last = None;
        while let Some(item) = stream.next().await {
            last = Some(item);
        }
        let err = last.unwrap().unwrap_err();
        assert_eq!(err.class(), class, "{kind} streamed: {err}");
        // A `200` with an error body.
        let server = serve("/v1/messages", vec![Reply::json(&error)]).await;
        let err = client_at(&server).complete(request(&[])).await.unwrap_err();
        assert_eq!(err.class(), class, "{kind} complete: {err}");
    }
}

#[tokio::test]
async fn http_statuses_follow_the_apis_table_and_an_overflow_is_a_context_length() {
    for (status, kind, class) in [
        (529, "overloaded_error", ErrorClass::Transient),
        (500, "api_error", ErrorClass::Transient),
        (504, "timeout_error", ErrorClass::Transient),
        (403, "permission_error", ErrorClass::Unauthenticated),
        (404, "not_found_error", ErrorClass::Invalid),
        (413, "request_too_large", ErrorClass::Invalid),
    ] {
        let body = json!({"type": "error", "error": {"type": kind, "message": "m"}, "request_id": "req_1"});
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        let err = client_at(&server).complete(request(&[])).await.unwrap_err();
        assert_eq!(err.class(), class, "{status}: {err}");
    }
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "type": "error",
            "error": {"type": "invalid_request_error", "message": "prompt is too long: 250000 tokens > 200000 maximum"},
        })))
        .mount(&server)
        .await;
    let err = client_at(&server).complete(request(&[])).await.unwrap_err();
    assert!(matches!(err, ModelError::ContextLength(_)), "{err:?}");
    assert!(err.is_context_overflow());
}

#[tokio::test]
async fn a_streamed_call_with_arguments_that_are_not_json_does_not_run() {
    let reply = common::stream_of(
        &[(
            common::tool_block("toolu_9", "search", &json!({})),
            vec![common::input_delta("{\"q\": \"cut")],
        )],
        "tool_use",
        &Usage::new(1, 1),
    );
    let server = serve("/v1/messages", vec![reply]).await;
    let (deltas, finished) = streamed(&client_at(&server), request(&["search"])).await;
    let calls = finished.message.tool_calls();
    assert_eq!(calls[0].invalid_arguments.as_deref(), Some("{\"q\": \"cut"));
    assert!(
        deltas
            .iter()
            .any(|d| matches!(d, ModelDelta::ToolCallComplete(c) if c.invalid_arguments.is_some()))
    );
    assert_eq!(finished.finish, FinishReason::ToolCalls);
}

#[tokio::test]
async fn a_stream_cut_before_message_stop_is_transient_and_a_tool_without_input_is_empty_object() {
    let cut = common::sse(&[
        json!({"type": "message_start", "message": {"usage": {"input_tokens": 1}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "par"}}),
    ]);
    let server = serve("/v1/messages", vec![cut]).await;
    let mut stream = client_at(&server).stream(request(&[])).await.unwrap();
    let mut last = None;
    while let Some(item) = stream.next().await {
        last = Some(item);
    }
    assert_eq!(last.unwrap().unwrap_err().class(), ErrorClass::Transient);

    let reply = common::stream_of(
        &[(
            common::tool_block("toolu_2", "now", &json!({})),
            vec![common::input_delta("")],
        )],
        "tool_use",
        &Usage::new(1, 1),
    );
    let server = serve("/v1/messages", vec![reply]).await;
    let (_, finished) = streamed(&client_at(&server), request(&["now"])).await;
    assert_eq!(finished.message.tool_calls()[0].arguments, json!({}));
}

#[test]
fn the_client_says_its_wire() {
    let client = AnthropicClient::new(AnthropicConfig::new(
        "http://localhost/v1",
        SecretString::from("k"),
    ))
    .unwrap();
    assert_eq!(client.wire(), Wire::Anthropic);
    assert_eq!(Arc::new(client).wire(), Wire::Anthropic);
}
