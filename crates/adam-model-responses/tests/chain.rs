//! A conversation chained at the provider: the response is kept (`store: true`), and a request
//! sends only what came after the last turn the provider holds, with that turn's
//! `previous_response_id`. Recovery when the provider forgot the response, a history that no longer
//! matches, a client that does not chain, and a signed prompt on a chained turn. Against a local mock
//! server that behaves like a gateway: it knows the ids it issued, and answers a `404`
//! `response_not_found` for any other.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use adam_cell::Cell;
use adam_model::{
    Classify, ErrorClass, InjectedRun, Message, ModelClient, ModelDelta, ModelRequest,
    PromptStatement, ToolSpec, Usage,
};
use adam_model_responses::{ResponsesClient, ResponsesConfig};
use adam_model_testkit::Reply;
use common::{call_item, message_item, stream_of, text_delta, usage};
use futures::StreamExt;
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const MODEL: &str = "gw-model";

/// A gateway in miniature. It issues `{prefix}_1`, `{prefix}_2`, ...; a request that names a
/// `previous_response_id` it did not issue gets the gateway's own `404`. It answers a tool call
/// to a request that ends with a user message, and text to one that ends with a tool result.
struct Gateway {
    issued: Arc<Cell<BTreeSet<String>>>,
    count: Cell<usize>,
    /// What the response objects say in `store`; `None` leaves the member out.
    store: Option<bool>,
    /// Whether the response objects echo the `previous_response_id` of the request, as a provider
    /// that keeps the chain does. A gateway that does not answers `200` and ignores the id: the
    /// model sees the new input alone.
    echo: bool,
}

impl Gateway {
    fn new(issued: Arc<Cell<BTreeSet<String>>>, store: Option<bool>) -> Self {
        Self {
            issued,
            count: Cell::new(0),
            store,
            echo: true,
        }
    }

    /// A gateway that honours the id as far as it knows it, and never echoes it.
    fn ignoring(issued: Arc<Cell<BTreeSet<String>>>) -> Self {
        Self {
            echo: false,
            ..Self::new(issued, None)
        }
    }
}

impl Respond for Gateway {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        if let Some(previous) = body["previous_response_id"].as_str()
            && !self.issued.with(|issued| issued.contains(previous))
        {
            return ResponseTemplate::new(404).set_body_json(json!({"error": {
                "message": format!("No response found with id '{previous}'."),
                "type": "invalid_request_error",
                "code": "response_not_found",
                "param": null,
            }}));
        }
        let number = self.count.with(|count| {
            *count += 1;
            *count
        });
        let id = format!("resp_{number}");
        self.issued.with(|issued| issued.insert(id.clone()));
        let last = body["input"].as_array().and_then(|items| items.last());
        let answers_a_tool = last.is_some_and(|item| item["type"] == "function_call_output");
        let item = if answers_a_tool && !self.echo && body.get("previous_response_id").is_some() {
            // Only the tool's output reached the model: it has lost the task.
            message_item("what task?")
        } else if answers_a_tool {
            message_item("sunny, then")
        } else {
            call_item("call_1", "weather", &json!({"city": "Paris"}))
        };
        let mut object = json!({
            "id": id, "object": "response", "status": "completed", "error": null,
            "incomplete_details": null, "output": [item], "usage": usage(&Usage::new(3, 2)),
        });
        if let Some(store) = self.store {
            object["store"] = json!(store);
        }
        if self.echo
            && let Some(previous) = body.get("previous_response_id")
        {
            object["previous_response_id"] = previous.clone();
        }
        let reply = if body["stream"] == true {
            let item = item_of(&object);
            let deltas = item["content"][0]["text"]
                .as_str()
                .map(|text| vec![text_delta(text)])
                .unwrap_or_default();
            stream_of(&[(item, deltas)], "response.completed", object)
        } else {
            Reply::json(&object)
        };
        ResponseTemplate::new(reply.status).set_body_raw(reply.body, &reply.content_type)
    }
}

fn item_of(object: &Value) -> Value {
    object["output"][0].clone()
}

async fn serve() -> MockServer {
    serve_forgetting().await.0
}

/// The server, and the set of ids it knows: clear it and the gateway has forgotten them all.
async fn serve_forgetting() -> (MockServer, Arc<Cell<BTreeSet<String>>>) {
    serve_storing(None).await
}

/// As [`serve_forgetting`], with `store` in every response object (`None`: left out).
async fn serve_storing(store: Option<bool>) -> (MockServer, Arc<Cell<BTreeSet<String>>>) {
    let issued = Arc::new(Cell::new(BTreeSet::new()));
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(Gateway::new(Arc::clone(&issued), store))
        .mount(&server)
        .await;
    (server, issued)
}

fn client(server: &MockServer) -> ResponsesClient {
    ResponsesClient::new(ResponsesConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("k"),
    ))
    .unwrap()
}

fn tool() -> ToolSpec {
    ToolSpec {
        name: "weather".into(),
        description: "Get the weather".into(),
        parameters: json!({"type": "object", "properties": {"city": {"type": "string"}}}),
    }
}

fn request(messages: &[Message]) -> ModelRequest {
    let mut req = ModelRequest::new(MODEL);
    req.system = Some("be brief".into());
    req.tools = vec![tool()];
    req.messages = Arc::new(messages.to_vec());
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

/// A conversation: the person asks, the model calls the tool, the tool answers.
struct Chat {
    messages: Vec<Message>,
}

impl Chat {
    fn new() -> Self {
        Self {
            messages: vec![Message::user_text("weather in Paris?")],
        }
    }

    /// Send the conversation as it stands and add the model's answer to it.
    async fn turn(&mut self, client: &ResponsesClient) -> Message {
        let answer = client
            .complete(request(&self.messages))
            .await
            .unwrap()
            .message;
        self.messages.push(answer.clone());
        answer
    }

    fn tool_result(&mut self) {
        self.messages.push(Message::tool_result("call_1", "sunny"));
    }

    fn user(&mut self, text: &str) {
        self.messages.push(Message::user_text(text));
    }
}

#[tokio::test]
async fn a_turn_is_chained_by_id_and_sends_only_what_is_new() {
    let server = serve().await;
    let client = client(&server);
    let mut chat = Chat::new();
    chat.turn(&client).await; // the tool call, resp_1
    chat.tool_result();
    chat.turn(&client).await; // the answer, resp_2
    chat.user("and tomorrow?");
    chat.turn(&client).await;

    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3);
    // The first call has nothing to chain to: the whole history, kept at the provider.
    assert!(sent[0].get("previous_response_id").is_none());
    assert_eq!(sent[0]["store"], json!(true));
    assert_eq!(
        sent[0]["input"],
        json!([{"role": "user", "content": "weather in Paris?"}])
    );
    // The second sends the tool's output and nothing else.
    assert_eq!(sent[1]["previous_response_id"], "resp_1");
    assert_eq!(sent[1]["store"], json!(true));
    assert_eq!(
        sent[1]["input"],
        json!([{"type": "function_call_output", "call_id": "call_1", "output": "sunny"}])
    );
    // The third chains to the second, not to the first.
    assert_eq!(sent[2]["previous_response_id"], "resp_2");
    assert_eq!(
        sent[2]["input"],
        json!([{"role": "user", "content": "and tomorrow?"}])
    );
    // What a chained request does not carry over, it sends again: the instructions and the tools.
    for body in &sent {
        assert_eq!(body["instructions"], "be brief");
        assert_eq!(body["tools"][0]["name"], "weather");
        assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
    }
}

#[tokio::test]
async fn a_streamed_turn_is_chained_too() {
    let server = serve().await;
    let client = client(&server);
    let mut messages = vec![Message::user_text("weather in Paris?")];
    for step in 0..2 {
        let mut stream = client.stream(request(&messages)).await.unwrap();
        let mut finished = None;
        while let Some(delta) = stream.next().await {
            if let ModelDelta::Finished(response) = delta.unwrap() {
                finished = Some(response.message);
            }
        }
        messages.push(finished.unwrap());
        if step == 0 {
            messages.push(Message::tool_result("call_1", "sunny"));
        }
    }
    let sent = bodies(&server).await;
    assert_eq!(sent[0]["stream"], true);
    assert_eq!(sent[1]["previous_response_id"], "resp_1");
    assert_eq!(sent[1]["input"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_response_the_provider_forgot_is_recovered_with_the_whole_history_once() {
    let (server, issued) = serve_forgetting().await;
    let client = client(&server);
    let mut chat = Chat::new();
    chat.turn(&client).await; // resp_1
    chat.tool_result();
    // The response expired (or was deleted) at the provider.
    issued.with(BTreeSet::clear);
    chat.turn(&client).await; // resp_2, after a refused call

    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3, "the first call, the refused one, the resend");
    assert_eq!(sent[1]["previous_response_id"], "resp_1");
    assert_eq!(sent[1]["input"].as_array().unwrap().len(), 1);
    assert!(sent[2].get("previous_response_id").is_none());
    assert_eq!(sent[2]["store"], json!(true));
    let input = sent[2]["input"].as_array().unwrap();
    assert_eq!(
        input.len(),
        3,
        "the question, the model's call, the tool's output"
    );
    assert_eq!(input[0]["role"], "user");
    assert_eq!(input[1]["type"], "function_call");
    assert_eq!(input[2]["type"], "function_call_output");

    // The answer to the resend heads a new chain, which the next turn follows: no second recovery.
    chat.user("and tomorrow?");
    chat.turn(&client).await;
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[3]["previous_response_id"], "resp_2");
    assert_eq!(sent[3]["input"].as_array().unwrap().len(), 1);
}

/// A gateway that answers `429` with `Retry-After` to the calls whose (1-based) number is listed,
/// and is the [`Gateway`] for the others. A refused call issues no response id.
struct RateLimited {
    refuse: Vec<usize>,
    calls: Cell<usize>,
    inner: Gateway,
}

impl Respond for RateLimited {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let call = self.calls.with(|calls| {
            *calls += 1;
            *calls
        });
        if self.refuse.contains(&call) {
            return ResponseTemplate::new(429)
                .insert_header("Retry-After", "2")
                .set_body_json(json!({"error": {
                    "message": "slow down", "type": "rate_limit_exceeded",
                }}));
        }
        self.inner.respond(request)
    }
}

#[tokio::test]
async fn a_rate_limited_call_is_retried_by_the_caller_on_the_same_chain() {
    // Call 1 answers, call 2 (chained to it) is refused with 429, call 3 is the caller's retry. The
    // refusal leaves no state, so the retry carries the same body and chains to the last response
    // the provider issued.
    let issued = Arc::new(Cell::new(BTreeSet::new()));
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(RateLimited {
            refuse: vec![2],
            calls: Cell::new(0),
            inner: Gateway::new(issued, None),
        })
        .mount(&server)
        .await;
    let client = client(&server);
    let mut chat = Chat::new();
    chat.turn(&client).await; // resp_1
    chat.tool_result();

    let error = client.complete(request(&chat.messages)).await.unwrap_err();
    assert_eq!(error.class(), ErrorClass::RateLimited, "{error}");
    assert_eq!(
        error.retry_after(),
        Some(std::time::Duration::from_secs(2)),
        "the hint reaches the caller"
    );
    // The caller sends the same request again: it completes, and it is chained to resp_1, never to
    // the refused attempt (which issued nothing), nor with the whole history.
    chat.turn(&client).await; // resp_2

    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3, "the first call, the refused one, the retry");
    assert_eq!(sent[1], sent[2], "a retry is the same request");
    assert_eq!(sent[2]["previous_response_id"], "resp_1");
    assert_eq!(sent[2]["input"].as_array().unwrap().len(), 1);

    // And the answer to the retry heads the chain: the next turn follows it.
    chat.user("and tomorrow?");
    chat.turn(&client).await;
    let sent = bodies(&server).await;
    assert_eq!(sent[3]["previous_response_id"], "resp_2");
}

#[tokio::test]
async fn a_rate_limited_first_call_is_retried_whole_and_chains_after() {
    let issued = Arc::new(Cell::new(BTreeSet::new()));
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(RateLimited {
            refuse: vec![1],
            calls: Cell::new(0),
            inner: Gateway::new(issued, None),
        })
        .mount(&server)
        .await;
    let client = client(&server);
    let mut chat = Chat::new();
    let error = client.complete(request(&chat.messages)).await.unwrap_err();
    assert_eq!(error.class(), ErrorClass::RateLimited);
    chat.turn(&client).await; // resp_1
    chat.tool_result();
    chat.turn(&client).await;

    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3);
    assert!(sent[1].get("previous_response_id").is_none());
    assert_eq!(sent[1]["input"], sent[0]["input"]);
    assert_eq!(sent[2]["previous_response_id"], "resp_1");
}

#[tokio::test]
async fn a_not_found_on_a_request_that_chains_to_nothing_is_the_answer() {
    // A `response_not_found` on a request that names no previous response is not ours to fix: it
    // surfaces, classed, and the request is not sent again.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"error": {
            "message": "No response found.", "type": "invalid_request_error",
            "code": "response_not_found",
        }})))
        .mount(&server)
        .await;
    let error = client(&server)
        .complete(request(&[Message::user_text("hi")]))
        .await
        .unwrap_err();
    assert_eq!(error.class(), ErrorClass::NotFound);
    assert_eq!(bodies(&server).await.len(), 1);
}

#[tokio::test]
async fn a_history_that_changed_is_sent_in_full_and_chains_again_after() {
    let server = serve().await;
    let client = client(&server);
    let mut chat = Chat::new();
    chat.turn(&client).await;
    chat.tool_result();
    chat.turn(&client).await;
    // A compaction rewrote the start of the history: the provider holds the old one.
    chat.messages[0] = Message::user_text("summary: the person asked about Paris");
    chat.user("and tomorrow?");
    chat.turn(&client).await;
    chat.user("and the day after?");
    chat.turn(&client).await;

    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 4);
    assert!(sent[2].get("previous_response_id").is_none(), "{}", sent[2]);
    assert_eq!(sent[2]["store"], json!(true));
    assert_eq!(sent[2]["input"].as_array().unwrap().len(), 5);
    // The answer to the full request is the new head of the chain.
    assert_eq!(sent[3]["previous_response_id"], "resp_3");
    assert_eq!(sent[3]["input"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_turn_of_another_model_is_sent_in_full() {
    let server = serve().await;
    let client = client(&server);
    let mut chat = Chat::new();
    chat.turn(&client).await;
    chat.tool_result();
    let mut req = request(&chat.messages);
    req.model = "another-model".into();
    client.complete(req).await.unwrap();
    let sent = bodies(&server).await;
    assert!(sent[1].get("previous_response_id").is_none());
    assert_eq!(sent[1]["input"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn a_client_that_does_not_chain_is_stateless() {
    let server = serve().await;
    let client = client(&server).with_chaining(false);
    let mut chat = Chat::new();
    let call = chat.turn(&client).await;
    chat.tool_result();
    chat.turn(&client).await;
    let sent = bodies(&server).await;
    for body in &sent {
        assert_eq!(body["store"], json!(false));
        assert!(body.get("previous_response_id").is_none());
    }
    assert_eq!(sent[1]["input"].as_array().unwrap().len(), 3);
    let Message::Assistant { provider, .. } = call else {
        panic!("an answer is an assistant message")
    };
    assert!(provider.unwrap().response.is_none(), "nothing to chain to");
}

#[tokio::test]
async fn a_signed_prompt_goes_with_every_call_of_a_chained_run() {
    const BINDING: &str = "hGFhYWJj";
    let envelope = adam_core::turn::testkit::prompt_signature([1; 8], Some(b"p"));
    let server = serve().await;
    let client = client(&server).with_credentials(Arc::new(InjectedRun::new()));
    let pair = PromptStatement::new(envelope.clone(), BINDING).unwrap();
    let mut chat = Chat::new();
    let send = |chat: &Chat| {
        let mut req = request(&chat.messages);
        req.run = Some("run-root-7f3a".into());
        req.prompt_statement = Some(pair.clone());
        req
    };
    let answer = client.complete(send(&chat)).await.unwrap().message;
    chat.messages.push(answer);
    chat.tool_result();
    let answer = client.complete(send(&chat)).await.unwrap().message;
    chat.messages.push(answer);
    chat.user("and tomorrow?");
    client.complete(send(&chat)).await.unwrap();

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 3);
    let chained: Vec<_> = requests
        .iter()
        .map(|r| {
            let body: Value = serde_json::from_slice(&r.body).unwrap();
            body["previous_response_id"].as_str().map(str::to_owned)
        })
        .collect();
    assert_eq!(
        chained,
        [None, Some("resp_1".to_owned()), Some("resp_2".to_owned())]
    );
    // The person's envelope binds the message that started the run, not the body of a call: each
    // call, chained or not, carries the pair byte for byte, and never in the body.
    for request in &requests {
        let header = |name: &str| request.headers.get(name).unwrap().to_str().unwrap();
        assert_eq!(header("prompt-user-signature"), envelope);
        assert_eq!(header("prompt-binding"), BINDING);
        assert_eq!(header("x-run-id"), "run-root-7f3a");
        let body = String::from_utf8_lossy(&request.body);
        assert!(
            !body.contains(&envelope) && !body.contains(BINDING),
            "{body}"
        );
    }
}

/// A provider that keeps no responses says so in the body, even though the request asked for
/// `store: true`: the next call must not name an id it will refuse.
#[tokio::test]
async fn a_response_the_provider_did_not_store_is_not_chained_to() {
    let (server, _) = serve_storing(Some(false)).await;
    let client = client(&server);
    let mut chat = Chat::new();
    let call = chat.turn(&client).await;
    chat.tool_result();
    chat.turn(&client).await;
    chat.user("and tomorrow?");
    chat.turn(&client).await;
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3);
    for body in &sent {
        assert!(body.get("previous_response_id").is_none());
    }
    assert_eq!(
        sent[1]["input"].as_array().unwrap().len(),
        3,
        "the whole history"
    );
    assert_eq!(
        sent[2]["input"].as_array().unwrap().len(),
        5,
        "the whole history"
    );
    let Message::Assistant { provider, .. } = call else {
        panic!("an answer is an assistant message")
    };
    assert!(provider.unwrap().response.is_none(), "no chaining point");
}

#[tokio::test]
async fn a_streamed_response_the_provider_did_not_store_is_not_chained_to() {
    let (server, _) = serve_storing(Some(false)).await;
    let client = client(&server);
    let mut req = request(&[Message::user_text("weather in Paris?")]);
    let mut stream = client.stream(req.clone()).await.unwrap();
    let mut answer = None;
    while let Some(delta) = stream.next().await {
        if let ModelDelta::Finished(response) = delta.unwrap() {
            answer = Some(response.message);
        }
    }
    let mut messages = vec![Message::user_text("weather in Paris?"), answer.unwrap()];
    messages.push(Message::tool_result("call_1", "sunny"));
    req = request(&messages);
    client.complete(req).await.unwrap();
    let sent = bodies(&server).await;
    assert!(sent[1].get("previous_response_id").is_none());
    assert_eq!(sent[1]["input"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn a_response_the_provider_stored_is_chained_to() {
    let (server, _) = serve_storing(Some(true)).await;
    let client = client(&server);
    let mut chat = Chat::new();
    chat.turn(&client).await;
    chat.tool_result();
    chat.turn(&client).await;
    let sent = bodies(&server).await;
    assert_eq!(sent[1]["previous_response_id"], "resp_1");
    assert_eq!(sent[1]["input"].as_array().unwrap().len(), 1);
}

/// A gateway that answers `200` to a chained call and ignores its `previous_response_id`.
async fn serve_ignoring() -> MockServer {
    let issued = Arc::new(Cell::new(BTreeSet::new()));
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(Gateway::ignoring(issued))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn a_gateway_that_ignores_the_id_gets_the_call_again_in_full_and_no_chain_after() {
    let server = serve_ignoring().await;
    let client = client(&server);
    let mut chat = Chat::new();
    chat.turn(&client).await; // resp_1, not chained: nothing to chain to
    chat.tool_result();
    // Chained to resp_1, answered without the echo: dropped, sent again in full.
    let answer = chat.turn(&client).await;
    assert_eq!(answer.text(), "sunny, then", "only the second answer");
    chat.user("and tomorrow?");
    chat.turn(&client).await;

    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 4, "first, chained, the same call again, next");
    assert!(sent[0].get("previous_response_id").is_none());
    assert_eq!(sent[1]["previous_response_id"], "resp_1");
    assert_eq!(sent[1]["input"].as_array().unwrap().len(), 1);
    assert!(sent[2].get("previous_response_id").is_none());
    assert_eq!(sent[2]["store"], json!(false));
    assert_eq!(sent[2]["input"].as_array().unwrap().len(), 3);
    // The client has stopped chaining.
    assert!(sent[3].get("previous_response_id").is_none());
    assert_eq!(sent[3]["store"], json!(false));
    assert_eq!(sent[3]["input"].as_array().unwrap().len(), 5);
}

#[tokio::test]
async fn a_clone_of_a_client_that_stopped_chaining_does_not_chain_either() {
    let server = serve_ignoring().await;
    let client = client(&server);
    let clone = client.clone();
    let mut chat = Chat::new();
    chat.turn(&client).await;
    chat.tool_result();
    chat.turn(&client).await; // the call that shows the gateway ignores the id
    chat.user("and tomorrow?");
    chat.turn(&clone).await;
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 4);
    assert!(sent[3].get("previous_response_id").is_none());
    assert_eq!(sent[3]["store"], json!(false));
}

#[tokio::test]
async fn a_streamed_call_to_a_gateway_that_ignores_the_id_is_sent_again_and_loses_no_delta() {
    let server = serve_ignoring().await;
    let client = client(&server);
    let mut messages = vec![Message::user_text("weather in Paris?")];
    let mut texts = Vec::new();
    for step in 0..3 {
        let mut stream = client.stream(request(&messages)).await.unwrap();
        let mut text = String::new();
        let mut finished = None;
        while let Some(delta) = stream.next().await {
            match delta.unwrap() {
                ModelDelta::Text(piece) => text.push_str(&piece),
                ModelDelta::Finished(response) => finished = Some(response.message),
                _ => {}
            }
        }
        texts.push(text);
        messages.push(finished.unwrap());
        match step {
            0 => messages.push(Message::tool_result("call_1", "sunny")),
            _ => messages.push(Message::user_text("and tomorrow?")),
        }
    }
    // Only the answers of the full calls reached the caller.
    assert_eq!(texts, ["", "sunny, then", ""], "a tool call has no text");
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[1]["previous_response_id"], "resp_1");
    assert!(sent[2].get("previous_response_id").is_none());
    assert_eq!(sent[2]["store"], json!(false));
    assert_eq!(sent[2]["stream"], json!(true));
    assert_eq!(sent[2]["input"].as_array().unwrap().len(), 3);
    assert!(sent[3].get("previous_response_id").is_none());
    assert_eq!(sent[3]["store"], json!(false));
}

#[tokio::test]
async fn a_gateway_that_echoes_the_id_keeps_the_chain_and_each_call_is_sent_once() {
    let server = serve().await;
    let client = client(&server);
    let mut chat = Chat::new();
    chat.turn(&client).await;
    chat.tool_result();
    chat.turn(&client).await;
    chat.user("and tomorrow?");
    chat.turn(&client).await;
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3, "no call is sent twice");
    assert_eq!(sent[1]["previous_response_id"], "resp_1");
    assert_eq!(sent[2]["previous_response_id"], "resp_2");
    assert_eq!(sent[2]["store"], json!(true));
}
