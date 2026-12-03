//! The Message Batches API as a job port (ADR 0098, slice D5): one request per batch, polled by the
//! batch's id, read from its results. Against a local mock server; the shapes are those of the
//! batch processing page and the API reference (*verified 2026-12-03*, see the crate README).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_cell::Cell;
use adam_model::{
    AfterRejection, Classify, CredentialHeaders, CredentialRequest, ErrorClass, JobId, JobKey,
    JobPoll, JobScope, Mechanism, Message, ModelClient, ModelCredentials, ModelError, ModelRequest,
    Rejection, Retention, Urgency, Usage, Wire,
};
use adam_model_anthropic::{AnthropicClient, AnthropicConfig};
use async_trait::async_trait;
use common::{message, text_block, thinking_block};
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MODEL: &str = "test-model";
const BATCH: &str = "msgbatch_01HkcTjaV5uDC8jWR4ZsDV8d";

fn client(server: &MockServer) -> AnthropicClient {
    AnthropicClient::new(AnthropicConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("k"),
    ))
    .unwrap()
    .with_message_batches()
}

fn bulk() -> ModelRequest {
    let mut req = ModelRequest::new(MODEL);
    req.urgency = Urgency::Bulk;
    req.run = Some("run-1".to_owned());
    Arc::make_mut(&mut req.messages).push(Message::user_text("summarise"));
    req
}

fn scope() -> JobScope {
    JobScope::new(MODEL, Some("run-1".to_owned()))
}

fn id() -> JobId {
    JobId::new(BATCH)
}

fn batch(status: &str) -> Value {
    let ended = status == "ended";
    json!({
        "id": BATCH, "type": "message_batch", "processing_status": status,
        "request_counts": {"processing": u32::from(!ended), "succeeded": u32::from(ended),
                           "errored": 0, "canceled": 0, "expired": 0},
        "ended_at": null, "created_at": "2026-12-03T10:00:00Z",
        "expires_at": "2026-12-04T10:00:00Z", "cancel_initiated_at": null,
        "results_url": if ended {
            json!(format!("https://api.anthropic.com/v1/messages/batches/{BATCH}/results"))
        } else { Value::Null },
    })
}

async fn status(server: &MockServer, status: &str) {
    Mock::given(method("GET"))
        .and(path(format!("/v1/messages/batches/{BATCH}")))
        .respond_with(ResponseTemplate::new(200).set_body_json(batch(status)))
        .mount(server)
        .await;
}

/// The results file: one JSON line.
async fn results(server: &MockServer, line: &Value) {
    Mock::given(method("GET"))
        .and(path(format!("/v1/messages/batches/{BATCH}/results")))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(format!("{line}\n"), "application/x-jsonl"),
        )
        .mount(server)
        .await;
}

fn line(result: &Value) -> Value {
    json!({"custom_id": "whatever", "result": result})
}

fn succeeded(content: Vec<Value>, usage: &Usage) -> Value {
    line(&json!({"type": "succeeded", "message": message(content, "end_turn", usage)}))
}

async fn polled(server: &MockServer) -> Result<JobPoll, ModelError> {
    use adam_model::ModelJobs;
    client(server).poll(&id(), &scope()).await
}

#[tokio::test]
async fn a_submit_sends_one_request_with_the_messages_body_and_no_stream() {
    use adam_model::ModelJobs;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages/batches"))
        .respond_with(ResponseTemplate::new(200).set_body_json(batch("in_progress")))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(message(
            vec![text_block("x")],
            "end_turn",
            &Usage::new(1, 1),
        )))
        .mount(&server)
        .await;
    let c = client(&server);
    let key = JobKey::for_call("run-1", 3);
    let got = c.submit(&key, bulk()).await.unwrap();
    assert_eq!(got, id());
    c.submit(&key, bulk()).await.unwrap();
    c.submit(&JobKey::for_call("run-1", 4), bulk())
        .await
        .unwrap();
    // The body a normal call sends for the same request.
    use adam_model::ModelClient as _;
    c.complete(bulk()).await.unwrap();

    let sent = server.received_requests().await.unwrap();
    let body = |i: usize| -> Value { serde_json::from_slice(&sent[i].body).unwrap() };
    let submits: Vec<Value> = sent
        .iter()
        .enumerate()
        .filter(|(_, r)| r.url.path() == "/v1/messages/batches")
        .map(|(i, _)| body(i))
        .collect();
    assert_eq!(submits.len(), 3);
    for submit in &submits {
        assert_eq!(
            submit["requests"].as_array().unwrap().len(),
            1,
            "one request"
        );
        let params = &submit["requests"][0]["params"];
        assert!(params.get("stream").is_none(), "a batch takes no stream");
        assert_eq!(params["model"], json!(MODEL));
    }
    let ids: Vec<&str> = submits
        .iter()
        .map(|s| s["requests"][0]["custom_id"].as_str().unwrap())
        .collect();
    for id in &ids {
        assert!(
            (1..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "a custom_id the API takes: {id}"
        );
    }
    assert_eq!(ids[0], ids[1], "the same key, the same custom_id");
    assert_ne!(ids[0], ids[2], "another key, another custom_id");
    let normal = sent
        .iter()
        .find(|r| r.url.path() == "/v1/messages")
        .map(|r| serde_json::from_slice::<Value>(&r.body).unwrap())
        .unwrap();
    assert_eq!(
        submits[0]["requests"][0]["params"], normal,
        "params is exactly the body of a normal call"
    );
}

#[tokio::test]
async fn a_batch_in_progress_or_canceling_is_pending_and_its_results_are_not_read() {
    for state in ["in_progress", "canceling"] {
        let server = MockServer::start().await;
        status(&server, state).await;
        assert!(matches!(
            polled(&server).await.unwrap(),
            JobPoll::Pending { .. }
        ));
        assert_eq!(
            server.received_requests().await.unwrap().len(),
            1,
            "{state}"
        );
    }
}

#[tokio::test]
async fn a_thinking_block_and_its_signature_survive_byte_for_byte() {
    let server = MockServer::start().await;
    status(&server, "ended").await;
    let signature = "EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiMOYds/\u{00e9}+==\n\"q\\";
    let blocks = vec![
        thinking_block("let me think", signature),
        json!({"type": "redacted_thinking", "data": "opaque=="}),
        text_block("the answer"),
    ];
    results(&server, &succeeded(blocks.clone(), &Usage::new(10, 5))).await;
    let JobPoll::Done(done) = polled(&server).await.unwrap() else {
        panic!("an ended batch with a succeeded line is done");
    };
    let Message::Assistant { provider, .. } = &done.message else {
        panic!("an assistant turn");
    };
    let provider = provider.as_ref().expect("the turn keeps its blocks");
    assert_eq!(provider.items, blocks, "the blocks, value for value");
    assert_eq!(provider.items[0]["signature"], json!(signature));
    assert_eq!(provider.wire, Wire::Anthropic);
    assert_eq!(provider.model, MODEL, "stamped with the alias");
    assert_eq!(done.message.text(), "the answer");
    assert_eq!(done.reasoning.as_deref(), Some("let me think"));
}

#[tokio::test]
async fn cached_tokens_are_recorded_when_the_result_has_them_and_never_required() {
    // A hit: what the API reports, recorded as for a normal call.
    let server = MockServer::start().await;
    status(&server, "ended").await;
    let mut hit = message(vec![text_block("a")], "end_turn", &Usage::new(100, 4));
    hit["usage"] = json!({"input_tokens": 20, "cache_read_input_tokens": 70,
                          "cache_creation_input_tokens": 10, "output_tokens": 4});
    results(
        &server,
        &line(&json!({"type": "succeeded", "message": hit})),
    )
    .await;
    let JobPoll::Done(done) = polled(&server).await.unwrap() else {
        panic!("done");
    };
    assert_eq!(done.usage.cached_input_tokens, Some(70));
    assert_eq!(done.usage.cache_write_input_tokens, Some(10));
    assert_eq!(done.usage.input_tokens, 100, "the three parts added");
    assert_eq!(done.usage.output_tokens, 4);

    // No hit and no cache fields: still a result, and no discount is invented in the usage.
    let server = MockServer::start().await;
    status(&server, "ended").await;
    let mut miss = message(vec![text_block("a")], "end_turn", &Usage::new(100, 4));
    miss["usage"] = json!({"input_tokens": 100, "output_tokens": 4});
    results(
        &server,
        &line(&json!({"type": "succeeded", "message": miss})),
    )
    .await;
    let JobPoll::Done(done) = polled(&server).await.unwrap() else {
        panic!("done");
    };
    assert_eq!(done.usage.cached_input_tokens, None);
    assert_eq!(done.usage.input_tokens, 100);
    assert_eq!(done.usage.urgency, None);
}

#[tokio::test]
async fn an_errored_line_has_the_class_of_its_error_type() {
    for (kind, class) in [
        ("invalid_request_error", ErrorClass::Invalid),
        ("rate_limit_error", ErrorClass::RateLimited),
        ("authentication_error", ErrorClass::Unauthenticated),
        ("overloaded_error", ErrorClass::Transient),
        ("api_error", ErrorClass::Transient),
    ] {
        let server = MockServer::start().await;
        status(&server, "ended").await;
        results(
            &server,
            &line(&json!({"type": "errored", "error": {
                "type": "error", "error": {"type": kind, "message": "nope"}}})),
        )
        .await;
        let error = polled(&server).await.expect_err(kind);
        assert_eq!(error.class(), class, "{kind}: {error}");
    }
    // The bare shape a gateway may leave, and an error with no body at all, are still failures.
    for error in [
        json!({"type": "invalid_request_error", "message": "bare"}),
        json!(null),
    ] {
        let server = MockServer::start().await;
        status(&server, "ended").await;
        results(&server, &line(&json!({"type": "errored", "error": error}))).await;
        assert!(polled(&server).await.is_err());
    }
}

#[tokio::test]
async fn a_canceled_line_is_cancelled_and_an_expired_one_is_a_transient_failure() {
    let server = MockServer::start().await;
    status(&server, "ended").await;
    results(&server, &line(&json!({"type": "canceled"}))).await;
    assert_eq!(polled(&server).await.unwrap(), JobPoll::Cancelled);

    let server = MockServer::start().await;
    status(&server, "ended").await;
    results(&server, &line(&json!({"type": "expired"}))).await;
    let error = polled(&server).await.expect_err("expired");
    assert_eq!(error.class(), ErrorClass::Transient);
    assert!(error.to_string().contains("expired"), "{error}");
}

#[tokio::test]
async fn results_that_are_not_one_line_are_a_protocol_failure() {
    for body in [
        "",
        "\n",
        "{\"result\":{\"type\":\"canceled\"}}\n{\"result\":{\"type\":\"canceled\"}}\n",
    ] {
        let server = MockServer::start().await;
        status(&server, "ended").await;
        Mock::given(method("GET"))
            .and(path(format!("/v1/messages/batches/{BATCH}/results")))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/x-jsonl"))
            .mount(&server)
            .await;
        let error = polled(&server).await.expect_err("not one line");
        assert_eq!(error.class(), ErrorClass::Corrupt, "{error}");
    }
}

#[tokio::test]
async fn a_cancel_posts_to_the_batch_and_an_ended_batch_is_not_an_error() {
    use adam_model::ModelJobs;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/messages/batches/{BATCH}/cancel")))
        .respond_with(ResponseTemplate::new(200).set_body_json(batch("canceling")))
        .expect(1)
        .mount(&server)
        .await;
    client(&server).cancel(&id(), &scope()).await.unwrap();

    // The API refuses a cancel of a batch that ended: the batch is read, and that is fine.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/messages/batches/{BATCH}/cancel")))
        .respond_with(
            ResponseTemplate::new(400).set_body_json(json!({"type": "error", "error": {
            "type": "invalid_request_error", "message": "batch already ended"}})),
        )
        .mount(&server)
        .await;
    status(&server, "ended").await;
    client(&server).cancel(&id(), &scope()).await.unwrap();

    // A refusal for any other reason stays a failure.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/messages/batches/{BATCH}/cancel")))
        .respond_with(
            ResponseTemplate::new(400).set_body_json(json!({"type": "error", "error": {
            "type": "invalid_request_error", "message": "no"}})),
        )
        .mount(&server)
        .await;
    status(&server, "in_progress").await;
    let error = client(&server).cancel(&id(), &scope()).await.unwrap_err();
    assert_eq!(error.class(), ErrorClass::Invalid);
}

#[tokio::test]
async fn an_unknown_batch_is_not_found_for_a_poll_and_a_cancel() {
    use adam_model::ModelJobs;
    let server = MockServer::start().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(
            ResponseTemplate::new(404).set_body_json(json!({"type": "error", "error": {
            "type": "not_found_error", "message": "no such batch"}})),
        )
        .mount(&server)
        .await;
    let c = client(&server);
    let poll = c.poll(&id(), &scope()).await.unwrap_err();
    assert_eq!(poll.class(), ErrorClass::NotFound, "{poll}");
    let cancel = c.cancel(&id(), &scope()).await.unwrap_err();
    assert_eq!(cancel.class(), ErrorClass::NotFound, "{cancel}");
}

#[tokio::test]
async fn an_id_that_is_not_path_safe_is_refused_before_any_request() {
    use adam_model::ModelJobs;
    let server = MockServer::start().await;
    let c = client(&server);
    for hostile in [
        "",
        "../../v1/organizations",
        "msgbatch_1/results",
        "msgbatch_1?x=1",
        "msgbatch_1#",
        "msgbatch 1",
        "msgbatch_1%2f..",
        &"a".repeat(500),
    ] {
        let hostile = JobId::new(hostile);
        let poll = c.poll(&hostile, &scope()).await.unwrap_err();
        assert_eq!(poll.class(), ErrorClass::NotFound, "{hostile}");
        let cancel = c.cancel(&hostile, &scope()).await.unwrap_err();
        assert_eq!(cancel.class(), ErrorClass::NotFound, "{hostile}");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn batches_are_served_only_when_turned_on() {
    let server = MockServer::start().await;
    let plain = AnthropicClient::new(AnthropicConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("k"),
    ))
    .unwrap();
    assert!(plain.jobs().is_none());
    assert!(!plain.serves(MODEL).serves(Urgency::Bulk));
    assert!(plain.serves(MODEL).serves(Urgency::Interactive));
    {
        use adam_model::ModelJobs;
        let error = plain
            .submit(&JobKey::new("k"), bulk())
            .await
            .expect_err("not turned on");
        assert_eq!(error.class(), ErrorClass::Unsupported);
    }

    let on = client(&server);
    assert!(on.jobs().is_some());
    let serves = on.serves(MODEL);
    assert!(serves.serves(Urgency::Bulk));
    assert!(
        !serves.serves(Urgency::Deferred),
        "a batch is Bulk, not Deferred"
    );
    let support = serves.at(Urgency::Bulk).next().unwrap();
    assert_eq!(support.mechanism, Mechanism::Batch);
    assert_eq!(support.window, Some(std::time::Duration::from_secs(86_400)));
    assert_eq!(support.wires, vec![Wire::Anthropic]);
    assert_eq!(support.retention, Retention::Days(29));
    assert!(!support.lookup_by_key, "the API cannot list by custom_id");
}

/// A credential provider that records each call it is asked to sign.
struct Recorder {
    seen: Cell<Vec<(String, String, usize)>>,
}

#[async_trait]
impl ModelCredentials for Recorder {
    async fn headers(&self, call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        self.seen.with(|seen| {
            seen.push((call.method.to_owned(), call.url.to_owned(), call.body.len()));
        });
        Ok(CredentialHeaders::none().with("x-api-key", SecretString::from("signed")))
    }

    async fn rejected(&self, _: CredentialRequest<'_>, _: &Rejection) -> AfterRejection {
        AfterRejection::GiveUp
    }
}

#[tokio::test]
async fn every_request_goes_through_the_credential_provider() {
    use adam_model::ModelJobs;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages/batches"))
        .respond_with(ResponseTemplate::new(200).set_body_json(batch("in_progress")))
        .mount(&server)
        .await;
    status(&server, "ended").await;
    results(
        &server,
        &succeeded(vec![text_block("ok")], &Usage::new(1, 1)),
    )
    .await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/messages/batches/{BATCH}/cancel")))
        .respond_with(ResponseTemplate::new(200).set_body_json(batch("canceling")))
        .mount(&server)
        .await;
    let recorder = Arc::new(Recorder {
        seen: Cell::new(Vec::new()),
    });
    let c = client(&server).with_credentials(recorder.clone());
    c.submit(&JobKey::new("k"), bulk()).await.unwrap();
    c.poll(&id(), &scope()).await.unwrap();
    c.cancel(&id(), &scope()).await.unwrap();

    let base = format!("{}/v1/messages/batches", server.uri());
    let seen = recorder.seen.read(Clone::clone);
    let calls: Vec<(&str, &str)> = seen
        .iter()
        .map(|(m, u, _)| (m.as_str(), u.as_str()))
        .collect();
    assert_eq!(
        calls,
        vec![
            ("POST", base.as_str()),
            ("GET", &format!("{base}/{BATCH}")),
            ("GET", &format!("{base}/{BATCH}/results")),
            ("POST", &format!("{base}/{BATCH}/cancel")),
        ]
    );
    assert!(seen[0].2 > 0, "the submit is signed over its body");
    assert_eq!(seen[1].2, 0, "a read has no body");
    // And the key the provider gave is the one that went out, on all four.
    for request in server.received_requests().await.unwrap() {
        assert_eq!(request.headers.get("x-api-key").unwrap(), "signed");
    }
}
