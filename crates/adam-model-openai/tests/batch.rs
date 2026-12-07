//! Provider batch on the chat wire (ADR 0098, slice D12): a `Bulk` call is one line of a JSONL file
//! uploaded and run as a batch, polled by id, its line read from the output or the error file as a
//! chat completion. Against a local mock server; the shapes are those of the batch guide
//! (*verified 2026-12-03*: OpenAI's Batch API accepts `/v1/chat/completions` lines).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_model::{
    Classify, ErrorClass, JobId, JobKey, JobPoll, JobScope, Mechanism, Message, ModelClient,
    ModelRequest, Retention, Urgency, Wire,
};
use adam_model_openai::{BatchOptions, OpenAiCompatible, OpenAiConfig};
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MODEL: &str = "gw-model";
const RUN: &str = "run-batch";

fn client(server: &MockServer) -> OpenAiCompatible {
    OpenAiCompatible::new(OpenAiConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("k"),
    ))
    .unwrap()
    .with_batch(BatchOptions::default())
}

fn bulk() -> ModelRequest {
    let mut req = ModelRequest::new(MODEL);
    req.messages = Arc::new(vec![Message::user_text("summarise")]);
    req.urgency = Urgency::Bulk;
    req.run = Some(RUN.to_owned());
    req
}

fn scope() -> JobScope {
    JobScope::new(MODEL, Some(RUN.to_owned()))
}

fn key() -> JobKey {
    JobKey::for_call(RUN, 4)
}

fn batch_id() -> JobId {
    JobId::new("batch:batch_1")
}

fn batch(status: &str, output: Option<&str>, error: Option<&str>) -> Value {
    json!({
        "id": "batch_1", "object": "batch", "endpoint": "/v1/chat/completions",
        "status": status, "input_file_id": "file-in",
        "output_file_id": output, "error_file_id": error,
        "completion_window": "24h", "errors": null,
        "metadata": {"adam_custom_id": key().as_str()},
    })
}

fn answered(status: u16, body: &Value) -> String {
    json!({
        "id": "batch_req_1", "custom_id": key().as_str(),
        "response": {"status_code": status, "request_id": "req_1", "body": body},
        "error": null
    })
    .to_string()
}

fn failed(error: &Value) -> String {
    json!({"id": "batch_req_1", "custom_id": key().as_str(), "response": null, "error": error})
        .to_string()
}

fn completion(text: Option<&str>, tool: Option<(&str, &str)>) -> Value {
    let mut message = json!({"role": "assistant", "content": text});
    let mut finish = "stop";
    if let Some((name, args)) = tool {
        message["tool_calls"] = json!([{
            "id": "call_1", "type": "function",
            "function": {"name": name, "arguments": args}
        }]);
        finish = "tool_calls";
    }
    json!({
        "id": "chatcmpl-1", "object": "chat.completion", "model": "m",
        "choices": [{"index": 0, "message": message, "finish_reason": finish}],
        "usage": {"prompt_tokens": 11, "completion_tokens": 7, "total_tokens": 18}
    })
}

async fn file(server: &MockServer, id: &str, content: String) {
    Mock::given(method("GET"))
        .and(path(format!("/v1/files/{id}/content")))
        .respond_with(ResponseTemplate::new(200).set_body_string(content))
        .mount(server)
        .await;
}

async fn batch_is(server: &MockServer, object: &Value) {
    Mock::given(method("GET"))
        .and(path("/v1/batches/batch_1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(object))
        .mount(server)
        .await;
}

async fn poll(server: &MockServer) -> Result<JobPoll, adam_model::ModelError> {
    client(server)
        .jobs()
        .unwrap()
        .poll(&batch_id(), &scope())
        .await
}

#[tokio::test]
async fn a_chat_batch_round_trip_uploads_one_chat_line_and_reads_the_answer_with_usage_and_a_tool_call()
 {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "file-in"})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/batches"))
        .respond_with(ResponseTemplate::new(200).set_body_json(batch("validating", None, None)))
        .mount(&server)
        .await;
    batch_is(&server, &batch("completed", Some("file-out"), None)).await;
    file(
        &server,
        "file-out",
        answered(
            200,
            &completion(Some("on it"), Some(("read_file", r#"{"path":"a.rs"}"#))),
        ),
    )
    .await;

    let c = client(&server);
    let jobs = c.jobs().unwrap();
    let id = jobs.submit(&key(), bulk()).await.unwrap();
    assert_eq!(id, batch_id());

    let seen = server.received_requests().await.unwrap();
    assert_eq!(seen.len(), 2, "an upload and a create, no poll");
    assert_eq!(seen[0].url.path(), "/v1/files");
    let text = String::from_utf8(seen[0].body.clone()).unwrap();
    assert!(text.contains("name=\"purpose\"\r\n\r\nbatch\r\n"), "{text}");
    let start = text.find("application/jsonl\r\n\r\n").unwrap() + "application/jsonl\r\n\r\n".len();
    let line: Value = serde_json::from_str(text[start..].lines().next().unwrap()).unwrap();
    assert_eq!(line["custom_id"], json!(key().as_str()));
    assert_eq!(line["method"], "POST");
    assert_eq!(line["url"], "/v1/chat/completions");
    assert_eq!(line["body"]["model"], MODEL);
    assert!(line["body"]["messages"].is_array());
    assert!(
        line["body"]
            .get("stream")
            .is_none_or(|s| s == &json!(false)),
        "a batch line does not stream"
    );
    let create: Value = serde_json::from_slice(&seen[1].body).unwrap();
    assert_eq!(create["input_file_id"], "file-in");
    assert_eq!(create["endpoint"], "/v1/chat/completions");
    assert_eq!(create["completion_window"], "24h");
    assert_eq!(create["metadata"]["adam_custom_id"], json!(key().as_str()));

    match jobs.poll(&id, &scope()).await.unwrap() {
        JobPoll::Done(response) => {
            assert_eq!(response.message.text(), "on it");
            assert_eq!(response.usage.input_tokens, 11);
            assert_eq!(response.usage.output_tokens, 7);
            let Message::Assistant { tool_calls, .. } = &response.message else {
                panic!("an assistant message");
            };
            assert_eq!(tool_calls.len(), 1);
            assert_eq!(tool_calls[0].name, "read_file");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn pending_and_cancelled_states_and_a_failed_batch() {
    for (status, pending) in [
        ("validating", true),
        ("in_progress", true),
        ("finalizing", true),
    ] {
        let server = MockServer::start().await;
        batch_is(&server, &batch(status, None, None)).await;
        assert_eq!(
            matches!(poll(&server).await.unwrap(), JobPoll::Pending { .. }),
            pending
        );
    }
    let server = MockServer::start().await;
    batch_is(&server, &batch("cancelled", None, None)).await;
    assert_eq!(poll(&server).await.unwrap(), JobPoll::Cancelled);
    let server = MockServer::start().await;
    batch_is(&server, &batch("failed", None, None)).await;
    assert_eq!(
        poll(&server).await.unwrap_err().class(),
        ErrorClass::Invalid
    );
}

#[tokio::test]
async fn a_failed_line_gives_its_class() {
    for (status, class) in [
        (429, ErrorClass::RateLimited),
        (500, ErrorClass::Transient),
        (400, ErrorClass::Invalid),
    ] {
        let server = MockServer::start().await;
        batch_is(&server, &batch("completed", Some("file-out"), None)).await;
        file(
            &server,
            "file-out",
            answered(status, &json!({"error": {"message": "no", "type": "x"}})),
        )
        .await;
        let error = poll(&server).await.expect_err("a failed line is an error");
        assert_eq!(error.class(), class, "{status}: {error}");
    }
    for (code, class) in [
        ("rate_limit_exceeded", ErrorClass::RateLimited),
        ("invalid_request", ErrorClass::Invalid),
    ] {
        let server = MockServer::start().await;
        batch_is(&server, &batch("completed", None, Some("file-err"))).await;
        file(
            &server,
            "file-err",
            failed(&json!({"code": code, "message": "m"})),
        )
        .await;
        let error = poll(&server).await.expect_err("an error line");
        assert_eq!(error.class(), class, "{code}: {error}");
    }
}

#[tokio::test]
async fn an_expired_batch_is_the_escalation_outcome_not_an_error() {
    let server = MockServer::start().await;
    batch_is(&server, &batch("expired", None, Some("file-err"))).await;
    file(
        &server,
        "file-err",
        failed(&json!({"code": "batch_expired", "message": "expired"})),
    )
    .await;
    assert_eq!(poll(&server).await.unwrap(), JobPoll::Expired);

    let server = MockServer::start().await;
    batch_is(&server, &batch("expired", None, None)).await;
    assert_eq!(poll(&server).await.unwrap(), JobPoll::Expired);
}

#[tokio::test]
async fn batches_are_served_only_when_turned_on_and_only_for_a_bulk_call() {
    let server = MockServer::start().await;
    let off = OpenAiCompatible::new(OpenAiConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("k"),
    ))
    .unwrap();
    assert!(off.jobs().is_none());
    assert!(!off.serves(MODEL).serves(Urgency::Bulk));
    assert!(off.batch_options().is_none());

    let on = client(&server);
    let serves = on.serves(MODEL);
    let batch = serves.at(Urgency::Bulk).next().expect("batch is served");
    assert_eq!(batch.mechanism, Mechanism::Batch);
    assert_eq!(batch.wires, vec![Wire::Chat]);
    assert_eq!(batch.retention, Retention::Days(30));
    assert_eq!(batch.max_requests, Some(50_000));
    assert!(!serves.serves(Urgency::Deferred));

    let mut deferred = bulk();
    deferred.urgency = Urgency::Deferred;
    let error = on
        .jobs()
        .unwrap()
        .submit(&key(), deferred)
        .await
        .unwrap_err();
    assert_eq!(error.class(), ErrorClass::Unsupported);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn cancel_posts_to_the_batch_and_an_id_that_is_no_path_segment_sends_nothing() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/batches/batch_1/cancel"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "cancelling"})))
        .expect(1)
        .mount(&server)
        .await;
    let c = client(&server);
    let jobs = c.jobs().unwrap();
    jobs.cancel(&batch_id(), &scope()).await.unwrap();
    for bad in ["batch:../x", "resp_1", "batch:a/b"] {
        let error = jobs.poll(&JobId::new(bad), &scope()).await.unwrap_err();
        assert_eq!(error.class(), ErrorClass::NotFound, "{bad}");
    }
}
