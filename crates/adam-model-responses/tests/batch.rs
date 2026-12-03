//! OpenAI Batch as a job port, one run per batch (ADR 0098, slice D4): a `Bulk` call is one line
//! uploaded as a file and run as a batch, polled by id, its line read from the output or the error
//! file. Against a local mock server; the shapes are those of the batch guide and the API reference
//! (*verified 2026-12-03*, see the crate README).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_cell::Cell;
use adam_core::turn::{ModelCall, TurnKeys, verify_request};
use adam_model::{
    Classify, ErrorClass, InjectedRun, JobId, JobKey, JobPoll, JobScope, Mechanism, Message,
    ModelClient, ModelRequest, ModelResponse, Retention, SignedRequests, Urgency, UrgencyPolicy,
    Usage, Wire, resolve,
};
use adam_model_responses::{BackgroundWindow, BatchOptions, ResponsesClient, ResponsesConfig};
use common::{message_item, response};
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const MODEL: &str = "gw-model";
const RUN: &str = "run-batch";

fn config(server: &MockServer) -> ResponsesConfig {
    ResponsesConfig::new(format!("{}/v1", server.uri()), SecretString::from("k"))
}

fn client(server: &MockServer) -> ResponsesClient {
    ResponsesClient::new(config(server))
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

/// A batch object of `status`, with the files the test names.
fn batch(status: &str, output: Option<&str>, error: Option<&str>) -> Value {
    json!({
        "id": "batch_1", "object": "batch", "endpoint": "/v1/responses",
        "status": status, "input_file_id": "file-in",
        "output_file_id": output, "error_file_id": error,
        "completion_window": "24h", "errors": null,
        "metadata": {"adam_custom_id": key().as_str()},
        "request_counts": {"total": 1, "completed": 1, "failed": 0}
    })
}

/// The output file line of `status` and `body`.
fn answered(status: u16, body: &Value) -> String {
    json!({
        "id": "batch_req_1", "custom_id": key().as_str(),
        "response": {"status_code": status, "request_id": "req_1", "body": body},
        "error": null
    })
    .to_string()
}

/// The error file line of `error`.
fn failed(error: &Value) -> String {
    json!({"id": "batch_req_1", "custom_id": key().as_str(), "response": null, "error": error})
        .to_string()
}

fn completed_body(text: &str) -> Value {
    response("completed", vec![message_item(text)], &Usage::new(3, 2))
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

/// Answers each request with the next of `bodies`, the last one repeating.
struct Sequence(Cell<std::collections::VecDeque<Value>>);

impl Respond for Sequence {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let body = self.0.with(|q| {
            if q.len() > 1 {
                q.pop_front()
            } else {
                q.front().cloned()
            }
            .unwrap()
        });
        ResponseTemplate::new(200).set_body_json(body)
    }
}

async fn mount_submit(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/v1/files"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": "file-in", "object": "file", "purpose": "batch"})),
        )
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/batches"))
        .respond_with(ResponseTemplate::new(200).set_body_json(batch("validating", None, None)))
        .mount(server)
        .await;
}

/// The one JSON line inside a multipart upload.
fn line_of(upload: &[u8]) -> Value {
    let text = String::from_utf8(upload.to_vec()).unwrap();
    let start = text.find("application/jsonl\r\n\r\n").expect("a file part")
        + "application/jsonl\r\n\r\n".len();
    let end = text[start..].find('\n').expect("a line ends") + start;
    serde_json::from_str(&text[start..end]).unwrap()
}

#[tokio::test]
async fn a_submit_uploads_one_line_and_creates_a_batch_and_never_polls() {
    let server = MockServer::start().await;
    mount_submit(&server).await;
    let id = client(&server)
        .jobs()
        .unwrap()
        .submit(&key(), bulk())
        .await
        .unwrap();
    assert_eq!(id, batch_id(), "the id is the batch's, in our namespace");

    let seen = server.received_requests().await.unwrap();
    assert_eq!(seen.len(), 2, "an upload and a create, no poll");
    let upload = &seen[0];
    assert_eq!(
        (upload.method.as_str(), upload.url.path()),
        ("POST", "/v1/files")
    );
    let content_type = upload
        .headers
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        content_type.starts_with("multipart/form-data; boundary="),
        "{content_type}"
    );
    let text = String::from_utf8(upload.body.clone()).unwrap();
    assert!(text.contains("name=\"purpose\"\r\n\r\nbatch\r\n"), "{text}");
    assert_eq!(text.matches("\"custom_id\"").count(), 1, "one line");
    assert_eq!(text.matches("\n{").count(), 1, "one line");
    let line = line_of(&upload.body);
    assert_eq!(
        line["custom_id"],
        json!(key().as_str()),
        "derived from the job key"
    );
    assert_eq!(line["method"], "POST");
    assert_eq!(line["url"], "/v1/responses");
    assert_eq!(line["body"]["model"], MODEL);
    assert_eq!(line["body"]["store"], json!(false));
    assert!(
        line["body"].get("background").is_none(),
        "a batch line is no background call"
    );
    assert!(line["body"].get("stream").is_none());

    let create: Value = serde_json::from_slice(&seen[1].body).unwrap();
    assert_eq!(create["input_file_id"], "file-in");
    assert_eq!(create["endpoint"], "/v1/responses");
    assert_eq!(create["completion_window"], "24h");
    assert_eq!(create["metadata"]["adam_custom_id"], json!(key().as_str()));
}

#[tokio::test]
async fn a_poll_walks_validating_in_progress_finalizing_to_completed_and_returns_the_line() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/batches/batch_1"))
        .respond_with(Sequence(Cell::new(
            [
                batch("validating", None, None),
                batch("in_progress", None, None),
                batch("finalizing", None, None),
                batch("completed", Some("file-out"), None),
            ]
            .into(),
        )))
        .mount(&server)
        .await;
    file(
        &server,
        "file-out",
        answered(200, &completed_body("the answer")),
    )
    .await;
    let jobs = client(&server);
    let jobs = jobs.jobs().unwrap();
    for _ in 0..3 {
        assert!(matches!(
            jobs.poll(&batch_id(), &scope()).await.unwrap(),
            JobPoll::Pending { .. }
        ));
    }
    match jobs.poll(&batch_id(), &scope()).await.unwrap() {
        JobPoll::Done(response) => {
            assert_eq!(response.message.text(), "the answer");
            assert_eq!(response.usage.input_tokens, 3);
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_failed_line_gives_the_class_of_its_status() {
    for (status, class) in [
        (429, ErrorClass::RateLimited),
        (500, ErrorClass::Transient),
        (400, ErrorClass::Invalid),
        (401, ErrorClass::Unauthenticated),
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
}

#[tokio::test]
async fn an_error_file_line_gives_its_class() {
    for (code, class) in [
        ("rate_limit_exceeded", ErrorClass::RateLimited),
        ("invalid_request", ErrorClass::Invalid),
        ("server_error", ErrorClass::Transient),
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
    // With the line in the error file as the guide words it.
    let server = MockServer::start().await;
    batch_is(&server, &batch("expired", None, Some("file-err"))).await;
    file(
        &server,
        "file-err",
        failed(&json!({"code": "batch_expired", "message": "This request could not be executed before the completion window expired."})),
    )
    .await;
    assert_eq!(poll(&server).await.unwrap(), JobPoll::Expired);

    // With no file at all.
    let server = MockServer::start().await;
    batch_is(&server, &batch("expired", None, None)).await;
    assert_eq!(poll(&server).await.unwrap(), JobPoll::Expired);

    // A line that ran before the window passed is still its answer.
    let server = MockServer::start().await;
    batch_is(&server, &batch("expired", Some("file-out"), None)).await;
    file(
        &server,
        "file-out",
        answered(200, &completed_body("in time")),
    )
    .await;
    assert!(matches!(poll(&server).await.unwrap(), JobPoll::Done(_)));

    // The same code on a completed batch is an expiry too.
    let server = MockServer::start().await;
    batch_is(&server, &batch("completed", None, Some("file-err"))).await;
    file(
        &server,
        "file-err",
        failed(&json!({"code": "batch_expired", "message": "m"})),
    )
    .await;
    assert_eq!(poll(&server).await.unwrap(), JobPoll::Expired);
}

#[tokio::test]
async fn a_cancelled_or_cancelling_batch_is_cancelled_and_a_failed_one_is_refused() {
    for status in ["cancelling", "cancelled"] {
        let server = MockServer::start().await;
        batch_is(&server, &batch(status, None, None)).await;
        assert_eq!(poll(&server).await.unwrap(), JobPoll::Cancelled, "{status}");
    }
    let server = MockServer::start().await;
    let mut failed = batch("failed", None, None);
    failed["errors"] = json!({"data": [{"code": "invalid_json_line", "message": "bad line"}]});
    batch_is(&server, &failed).await;
    let error = poll(&server).await.expect_err("a refused batch");
    assert_eq!(error.class(), ErrorClass::Invalid, "{error}");
}

#[tokio::test]
async fn an_ended_batch_with_no_line_for_its_request_is_a_protocol_error() {
    let server = MockServer::start().await;
    batch_is(&server, &batch("completed", Some("file-out"), None)).await;
    file(&server, "file-out", String::new()).await;
    let error = poll(&server).await.expect_err("no line");
    assert!(
        matches!(error, adam_model::ModelError::Protocol { .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn cancel_posts_to_the_batch_and_is_idempotent_and_an_unknown_id_is_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/batches/batch_1/cancel"))
        .respond_with(ResponseTemplate::new(200).set_body_json(batch("cancelling", None, None)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/batches/batch_done/cancel"))
        .respond_with(ResponseTemplate::new(409).set_body_json(
            json!({"error": {"message": "Cannot cancel a batch with status completed"}}),
        ))
        .mount(&server)
        .await;
    let client = client(&server);
    let jobs = client.jobs().unwrap();
    jobs.cancel(&batch_id(), &scope()).await.unwrap();
    jobs.cancel(&batch_id(), &scope()).await.unwrap();
    jobs.cancel(&JobId::new("batch:batch_done"), &scope())
        .await
        .unwrap();
    let error = jobs
        .cancel(&JobId::new("batch:batch_nobody"), &scope())
        .await
        .expect_err("unknown");
    assert_eq!(error.class(), ErrorClass::NotFound, "{error}");
    let poll = jobs
        .poll(&JobId::new("batch:batch_nobody"), &scope())
        .await
        .expect_err("unknown");
    assert_eq!(poll.class(), ErrorClass::NotFound, "{poll}");
}

#[tokio::test]
async fn an_id_that_is_not_a_path_segment_is_not_found_and_sends_nothing() {
    let server = MockServer::start().await;
    let client = client(&server);
    let jobs = client.jobs().unwrap();
    for bad in [
        "batch:",
        "batch:../files",
        "batch:a/b",
        "batch:a?x=1",
        "batch:a b",
    ] {
        let id = JobId::new(bad);
        let poll = jobs.poll(&id, &scope()).await.expect_err(bad);
        assert_eq!(poll.class(), ErrorClass::NotFound, "{bad}");
        let cancel = jobs.cancel(&id, &scope()).await.expect_err(bad);
        assert_eq!(cancel.class(), ErrorClass::NotFound, "{bad}");
    }
    // A file id the provider hands back is checked too.
    batch_is(&server, &batch("completed", Some("../secret"), None)).await;
    let error = jobs
        .poll(&batch_id(), &scope())
        .await
        .expect_err("a bad file id");
    assert!(
        matches!(error, adam_model::ModelError::Protocol { .. }),
        "{error:?}"
    );
    let sent = server.received_requests().await.unwrap();
    assert_eq!(sent.len(), 1, "only the poll of the batch itself: {sent:?}");
}

#[tokio::test]
async fn batches_are_served_only_when_turned_on() {
    let off = ResponsesClient::new(ResponsesConfig::new(
        "http://127.0.0.1:9/v1",
        SecretString::from("k"),
    ))
    .unwrap();
    assert!(off.jobs().is_none());
    assert!(!off.serves(MODEL).serves(Urgency::Bulk));
    assert!(off.batch_options().is_none());

    let on = ResponsesClient::new(ResponsesConfig::new(
        "http://127.0.0.1:9/v1",
        SecretString::from("k"),
    ))
    .unwrap()
    .with_batch(BatchOptions::default());
    assert!(on.jobs().is_some());
    let serves = on.serves(MODEL);
    let batch = serves.at(Urgency::Bulk).next().expect("a batch is served");
    assert_eq!(batch.mechanism, Mechanism::Batch);
    assert_eq!(
        batch.window,
        Some(std::time::Duration::from_secs(24 * 3600))
    );
    assert_eq!(batch.wires, vec![Wire::Responses]);
    assert_eq!(batch.retention, Retention::Days(30));
    assert_eq!(batch.max_requests, Some(50_000));
    assert!(!batch.lookup_by_key, "the API lists no filter by metadata");
    assert!(
        !serves.serves(Urgency::Deferred),
        "background stays its own switch"
    );
    assert_eq!(
        resolve(Urgency::Bulk, &serves, &UrgencyPolicy::default())
            .unwrap()
            .mechanism(),
        Mechanism::Batch
    );

    // Both on: each urgency has its mechanism, and a forbidding retention policy skips both.
    let both = on.with_background_window(BackgroundWindow::TwoHours);
    let serves = both.serves(MODEL);
    assert!(serves.serves(Urgency::Bulk) && serves.serves(Urgency::Deferred));
}

#[tokio::test]
async fn a_call_is_submitted_by_the_mechanism_that_serves_its_urgency() {
    let server = MockServer::start().await;
    // Batches on, background off: a deferred submit is refused, not sent.
    let error = client(&server)
        .jobs()
        .unwrap()
        .submit(
            &key(),
            ModelRequest {
                urgency: Urgency::Deferred,
                ..bulk()
            },
        )
        .await
        .expect_err("not served");
    assert_eq!(error.class(), ErrorClass::Unsupported, "{error}");
    // Background on, batches off: a bulk submit is refused.
    let background = ResponsesClient::new(config(&server))
        .unwrap()
        .with_background_window(BackgroundWindow::TwoHours);
    let error = background
        .jobs()
        .unwrap()
        .submit(&key(), bulk())
        .await
        .expect_err("not served");
    assert_eq!(error.class(), ErrorClass::Unsupported, "{error}");
    assert!(server.received_requests().await.unwrap().is_empty());
}

/// Every request of the flow (the upload, the create, a poll, the download of the output, the
/// cancel) goes through the credential provider with its real method and URL and is signed bound to
/// the run: the signature verifies over what the server received, for the run.
#[tokio::test]
async fn the_request_signature_covers_upload_poll_download_and_cancel() {
    let keys = <dyn TurnKeys>::ephemeral().unwrap();
    let set = keys.key_set().await.unwrap();
    let server = MockServer::start().await;
    mount_submit(&server).await;
    batch_is(&server, &batch("completed", Some("file-out"), None)).await;
    file(
        &server,
        "file-out",
        answered(200, &completed_body("signed")),
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/v1/batches/batch_1/cancel"))
        .respond_with(ResponseTemplate::new(200).set_body_json(batch("cancelling", None, None)))
        .mount(&server)
        .await;
    let client = client(&server).with_credentials(Arc::new(SignedRequests::new(
        Arc::new(InjectedRun::new()),
        keys,
    )));
    let jobs = client.jobs().unwrap();
    let id = jobs.submit(&key(), bulk()).await.unwrap();
    assert!(matches!(
        jobs.poll(&id, &scope()).await.unwrap(),
        JobPoll::Done(response) if { let r: &ModelResponse = &response; r.message.text() == "signed" }
    ));
    jobs.cancel(&id, &scope()).await.unwrap();

    let seen = server.received_requests().await.unwrap();
    let flow: Vec<(String, String)> = seen
        .iter()
        .map(|r| (r.method.to_string(), r.url.path().to_owned()))
        .collect();
    assert_eq!(
        flow,
        [
            ("POST", "/v1/files"),
            ("POST", "/v1/batches"),
            ("GET", "/v1/batches/batch_1"),
            ("GET", "/v1/files/file-out/content"),
            ("POST", "/v1/batches/batch_1/cancel"),
        ]
        .map(|(m, p)| (m.to_owned(), p.to_owned())),
        "every request of the flow reached the endpoint"
    );
    let now = jiff::Timestamp::now().as_second();
    for r in &seen {
        let text = |name: &str| r.headers.get(name).map(|v| v.to_str().unwrap().to_owned());
        let jws = text("turn-signature")
            .unwrap_or_else(|| panic!("{} {} is unsigned", r.method, r.url.path()));
        assert_eq!(text("x-run-id").as_deref(), Some(RUN), "bound to the run");
        verify_request(
            &set,
            &jws,
            &ModelCall {
                run: RUN,
                method: r.method.as_str(),
                path: r.url.path(),
                query: r.url.query(),
                body: &r.body,
                prompt_nonce: None,
            },
            now,
        )
        .unwrap_or_else(|e| panic!("{} {}: {e:?}", r.method, r.url.path()));
    }
    // The upload's signature covers the multipart bytes: a different body does not verify.
    let upload = &seen[0];
    let jws = upload
        .headers
        .get("turn-signature")
        .unwrap()
        .to_str()
        .unwrap();
    let mut tampered = upload.body.clone();
    tampered.push(b' ');
    assert!(
        verify_request(
            &set,
            jws,
            &ModelCall {
                run: RUN,
                method: "POST",
                path: "/v1/files",
                query: None,
                body: &tampered,
                prompt_nonce: None,
            },
            now,
        )
        .is_err()
    );
}

/// A signer refuses a call with no run, so a batch request without one is not sent at all.
#[tokio::test]
async fn a_signed_batch_call_with_no_run_is_not_sent() {
    let keys = <dyn TurnKeys>::ephemeral().unwrap();
    let server = MockServer::start().await;
    mount_submit(&server).await;
    let client = client(&server).with_credentials(Arc::new(SignedRequests::new(
        Arc::new(InjectedRun::new()),
        keys,
    )));
    let mut req = bulk();
    req.run = None;
    let error = client
        .jobs()
        .unwrap()
        .submit(&key(), req)
        .await
        .expect_err("no run");
    assert_eq!(error.class(), ErrorClass::Invalid, "{error}");
    assert!(server.received_requests().await.unwrap().is_empty());
}
