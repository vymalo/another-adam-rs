//! Background mode on the Responses wire (ADR 0098, slice D2): created with `background: true`,
//! polled by id, cancelled on a deadline or a drop, a cut `soonest` stream resumed with
//! `starting_after`. Against a local mock server; the shapes are those of the background guide
//! (*verified 2026-12-03*, see the crate README).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::time::Duration;

use adam_cell::Cell;
use adam_model::{
    Classify, ErrorClass, Mechanism, ModelClient, ModelDelta, ModelRequest, Retention, Urgency,
    UrgencyPolicy, Usage, Wire, resolve,
};
use adam_model_responses::{BackgroundWindow, Polling, ResponsesClient, ResponsesConfig};
use common::{message_item, response, sse, text_delta};
use futures::StreamExt;
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const MODEL: &str = "gw-model";

fn fast() -> Polling {
    Polling {
        first: Duration::from_millis(5),
        max: Duration::from_millis(10),
        deadline: Some(Duration::from_secs(5)),
        max_failures: 2,
        max_resumes: 2,
    }
}

fn client(server: &MockServer, window: BackgroundWindow) -> ResponsesClient {
    ResponsesClient::new(ResponsesConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("k"),
    ))
    .unwrap()
    .with_background_window(window)
    .with_polling(fast())
}

/// A client nobody turned background mode on for: what every deployment gets by default.
fn plain(server: &MockServer) -> ResponsesClient {
    ResponsesClient::new(ResponsesConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("k"),
    ))
    .unwrap()
}

fn deferred() -> ModelRequest {
    let mut req = ModelRequest::new(MODEL);
    req.messages = std::sync::Arc::new(vec![adam_model::Message::user_text("summarise")]);
    req.urgency = Urgency::Deferred;
    req
}

/// A response object of `status` with an id (what create and retrieve answer).
fn object(status: &str) -> Value {
    let mut value = if status == "completed" {
        response(status, vec![message_item("done")], &Usage::new(3, 2))
    } else {
        json!({"id": "resp_bg1", "object": "response", "status": status, "output": []})
    };
    value["id"] = json!("resp_bg1");
    value
}

/// Answers each request with the next of `bodies`, the last one repeating.
struct Sequence(Cell<std::collections::VecDeque<ResponseTemplate>>);

impl Respond for Sequence {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        self.0.with(|q| {
            if q.len() > 1 {
                q.pop_front()
            } else {
                q.front().cloned()
            }
            .unwrap()
        })
    }
}

fn json_template(body: &Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

async fn mount_sequence(server: &MockServer, method_name: &str, p: &str, bodies: &[Value]) {
    let templates = bodies.iter().map(json_template).collect();
    Mock::given(method(method_name))
        .and(path(p))
        .respond_with(Sequence(Cell::new(templates)))
        .mount(server)
        .await;
}

async fn requests(server: &MockServer) -> Vec<(String, String, Vec<u8>)> {
    server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .map(|r| {
            let target = match r.url.query() {
                Some(q) => format!("{}?{q}", r.url.path()),
                None => r.url.path().to_owned(),
            };
            (r.method.to_string(), target, r.body)
        })
        .collect()
}

async fn until_requests(server: &MockServer, n: usize) {
    for _ in 0..200 {
        if server.received_requests().await.unwrap().len() >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("fewer than {n} requests arrived");
}

#[tokio::test]
async fn a_background_call_is_polled_from_queued_through_in_progress_to_completed() {
    let server = MockServer::start().await;
    mount_sequence(&server, "POST", "/v1/responses", &[object("queued")]).await;
    mount_sequence(
        &server,
        "GET",
        "/v1/responses/resp_bg1",
        &[object("queued"), object("in_progress"), object("completed")],
    )
    .await;
    let answer = client(&server, BackgroundWindow::TwoHours)
        .complete(deferred())
        .await
        .unwrap();
    assert_eq!(answer.message.text(), "done");
    assert_eq!(answer.usage.output_tokens, 2);
    let seen = requests(&server).await;
    let methods: Vec<_> = seen
        .iter()
        .map(|(m, t, _)| (m.as_str(), t.as_str()))
        .collect();
    assert_eq!(
        methods,
        [
            ("POST", "/v1/responses"),
            ("GET", "/v1/responses/resp_bg1"),
            ("GET", "/v1/responses/resp_bg1"),
            ("GET", "/v1/responses/resp_bg1"),
        ],
        "create, then one poll per status, and no cancel of a finished response"
    );
}

#[tokio::test]
async fn the_two_and_eight_hour_bodies_say_the_window_and_send_no_stream() {
    for (window, word) in [
        (BackgroundWindow::TwoHours, "2h"),
        (BackgroundWindow::EightHours, "8h"),
    ] {
        let server = MockServer::start().await;
        mount_sequence(&server, "POST", "/v1/responses", &[object("completed")]).await;
        client(&server, window).complete(deferred()).await.unwrap();
        let (_, _, body) = requests(&server).await.remove(0);
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["background"], json!(true), "{word}");
        assert_eq!(
            body["background_options"],
            json!({"completion_window": word})
        );
        assert!(
            body.get("stream").is_none(),
            "{word} sends no stream: {body}"
        );
        assert_eq!(body["store"], json!(false), "the call stays stateless");
    }
}

#[tokio::test]
async fn a_deferred_stream_on_two_hours_is_one_finished_with_no_stream_member() {
    let server = MockServer::start().await;
    mount_sequence(&server, "POST", "/v1/responses", &[object("queued")]).await;
    mount_sequence(
        &server,
        "GET",
        "/v1/responses/resp_bg1",
        &[object("completed")],
    )
    .await;
    let deltas: Vec<_> = client(&server, BackgroundWindow::TwoHours)
        .stream(deferred())
        .await
        .unwrap()
        .collect()
        .await;
    assert_eq!(deltas.len(), 1, "{deltas:?}");
    assert!(matches!(deltas[0], Ok(ModelDelta::Finished(_))));
    let (_, _, body) = requests(&server).await.remove(0);
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert!(body.get("stream").is_none(), "{body}");
}

fn cut_stream() -> ResponseTemplate {
    let events = [
        json!({"type": "response.created", "sequence_number": 0,
               "response": {"id": "resp_bg1", "status": "queued", "output": []}}),
        {
            let mut d = text_delta("Hel");
            d["sequence_number"] = json!(1);
            d["output_index"] = json!(0);
            d
        },
    ];
    let reply = sse(&events);
    ResponseTemplate::new(200).set_body_raw(reply.body, &reply.content_type)
}

fn rest_of_stream() -> ResponseTemplate {
    let mut delta = text_delta("lo");
    delta["sequence_number"] = json!(2);
    delta["output_index"] = json!(0);
    let mut done = object("completed");
    done["output"] = json!([message_item("Hello")]);
    let reply = sse(&[
        delta,
        json!({"type": "response.completed", "sequence_number": 3, "response": done}),
    ]);
    ResponseTemplate::new(200).set_body_raw(reply.body, &reply.content_type)
}

#[tokio::test]
async fn a_dropped_soonest_stream_resumes_with_starting_after() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(cut_stream())
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/responses/resp_bg1"))
        .and(query_param("stream", "true"))
        .and(query_param("starting_after", "1"))
        .respond_with(rest_of_stream())
        .mount(&server)
        .await;
    let deltas: Vec<_> = client(&server, BackgroundWindow::Soonest)
        .stream(deferred())
        .await
        .unwrap()
        .collect()
        .await;
    let deltas: Vec<_> = deltas.into_iter().map(Result::unwrap).collect();
    let text: String = deltas
        .iter()
        .filter_map(|d| match d {
            ModelDelta::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello", "the pieces of both segments, once each");
    let Some(ModelDelta::Finished(done)) = deltas.last() else {
        panic!("no Finished: {deltas:?}");
    };
    assert_eq!(done.message.text(), "Hello");
    let seen = requests(&server).await;
    assert_eq!(seen.len(), 2, "{seen:?}: no cancel of a finished response");
    assert_eq!(seen[1].0, "GET");
    assert!(
        seen[1].1.ends_with("?stream=true&starting_after=1"),
        "{}",
        seen[1].1
    );
    let first: Value = serde_json::from_slice(&seen[0].2).unwrap();
    assert_eq!(first["stream"], json!(true));
    assert_eq!(
        first["background_options"]["completion_window"],
        json!("soonest")
    );
}

#[tokio::test]
async fn a_background_call_is_cancelled_when_its_deadline_passes() {
    let server = MockServer::start().await;
    mount_sequence(&server, "POST", "/v1/responses", &[object("queued")]).await;
    mount_sequence(
        &server,
        "GET",
        "/v1/responses/resp_bg1",
        &[object("in_progress")],
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/v1/responses/resp_bg1/cancel"))
        .respond_with(json_template(&object("cancelled")))
        .mount(&server)
        .await;
    let mut polling = fast();
    polling.deadline = Some(Duration::from_millis(60));
    let err = client(&server, BackgroundWindow::TwoHours)
        .with_polling(polling)
        .complete(deferred())
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Transient, "{err}");
    let seen = requests(&server).await;
    let last = seen.last().unwrap();
    assert_eq!(
        (last.0.as_str(), last.1.as_str()),
        ("POST", "/v1/responses/resp_bg1/cancel")
    );
}

#[tokio::test]
async fn dropping_the_call_cancels_the_response() {
    let server = MockServer::start().await;
    mount_sequence(&server, "POST", "/v1/responses", &[object("queued")]).await;
    mount_sequence(
        &server,
        "GET",
        "/v1/responses/resp_bg1",
        &[object("in_progress")],
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/v1/responses/resp_bg1/cancel"))
        .respond_with(json_template(&object("cancelled")))
        .mount(&server)
        .await;
    let model = client(&server, BackgroundWindow::TwoHours);
    let call = tokio::spawn(async move { model.complete(deferred()).await });
    until_requests(&server, 2).await; // created and polled once
    call.abort();
    let _ = call.await;
    until_requests(&server, 3).await;
    let seen = requests(&server).await;
    assert!(
        seen.iter()
            .any(|(m, t, _)| m == "POST" && t == "/v1/responses/resp_bg1/cancel"),
        "{seen:?}"
    );
}

#[tokio::test]
async fn a_failed_response_is_classed_by_its_code_and_a_cancelled_one_is_transient() {
    for (status, error, class) in [
        (
            "failed",
            json!({"code": "invalid_prompt", "message": "no"}),
            ErrorClass::Invalid,
        ),
        (
            "failed",
            json!({"code": "server_error", "message": "boom"}),
            ErrorClass::Transient,
        ),
        ("cancelled", Value::Null, ErrorClass::Transient),
    ] {
        let server = MockServer::start().await;
        let mut ended = object(status);
        ended["error"] = error;
        mount_sequence(&server, "POST", "/v1/responses", &[object("queued")]).await;
        mount_sequence(&server, "GET", "/v1/responses/resp_bg1", &[ended]).await;
        let err = client(&server, BackgroundWindow::TwoHours)
            .complete(deferred())
            .await
            .unwrap_err();
        assert_eq!(err.class(), class, "{status}: {err}");
    }
}

#[tokio::test]
async fn a_poll_that_fails_for_a_moment_is_tried_again_and_one_that_keeps_failing_cancels() {
    let server = MockServer::start().await;
    mount_sequence(&server, "POST", "/v1/responses", &[object("queued")]).await;
    let templates = vec![
        ResponseTemplate::new(503),
        json_template(&object("completed")),
    ];
    Mock::given(method("GET"))
        .and(path("/v1/responses/resp_bg1"))
        .respond_with(Sequence(Cell::new(templates.into())))
        .mount(&server)
        .await;
    let answer = client(&server, BackgroundWindow::TwoHours)
        .complete(deferred())
        .await
        .unwrap();
    assert_eq!(answer.message.text(), "done");

    let server = MockServer::start().await;
    mount_sequence(&server, "POST", "/v1/responses", &[object("queued")]).await;
    Mock::given(method("GET"))
        .and(path("/v1/responses/resp_bg1"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/responses/resp_bg1/cancel"))
        .respond_with(json_template(&object("cancelled")))
        .mount(&server)
        .await;
    let err = client(&server, BackgroundWindow::TwoHours)
        .complete(deferred())
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Transient);
    let seen = requests(&server).await;
    assert!(seen.last().unwrap().1.ends_with("/cancel"), "{seen:?}");
}

#[tokio::test]
async fn an_id_that_is_not_a_path_segment_is_refused_before_it_is_polled() {
    let server = MockServer::start().await;
    let mut bad = object("queued");
    bad["id"] = json!("../../admin");
    mount_sequence(&server, "POST", "/v1/responses", &[bad]).await;
    let err = client(&server, BackgroundWindow::TwoHours)
        .complete(deferred())
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Corrupt, "{err}");
    assert_eq!(requests(&server).await.len(), 1);
}

#[tokio::test]
async fn serves_declares_background_with_its_window_and_retention() {
    let server = MockServer::start().await;
    for (window, expected) in [
        (BackgroundWindow::TwoHours, Some(Duration::from_secs(7200))),
        (
            BackgroundWindow::EightHours,
            Some(Duration::from_secs(28800)),
        ),
        (BackgroundWindow::Soonest, None),
    ] {
        let serves = client(&server, window).serves(MODEL);
        assert!(serves.serves(Urgency::Interactive));
        let support = serves.at(Urgency::Deferred).next().expect("background");
        assert_eq!(support.mechanism, Mechanism::Background);
        assert_eq!(support.window, expected);
        assert_eq!(support.retention, Retention::Temporary);
        assert_eq!(support.wires, [Wire::Responses]);
        assert!(!serves.serves(Urgency::Bulk));
        let resolved = resolve(Urgency::Deferred, &serves, &UrgencyPolicy::default()).unwrap();
        assert_eq!(resolved.mechanism(), Mechanism::Background);
        assert_eq!(resolved.cause, None);
    }
    // Off until asked for, and under a policy that forbids retention, a deferred call runs interactive.
    let off = plain(&server);
    assert_eq!(off.serves(MODEL), adam_model::Serves::interactive_only());
    assert_eq!(off.background_window(), None);
    let forbid = UrgencyPolicy {
        retention: adam_model::RetentionPolicy::Forbid,
        ..UrgencyPolicy::default()
    };
    let resolved = resolve(
        Urgency::Deferred,
        &client(&server, BackgroundWindow::TwoHours).serves(MODEL),
        &forbid,
    )
    .unwrap();
    assert_eq!(resolved.served, Urgency::Interactive);
}

#[tokio::test]
async fn a_call_the_client_does_not_serve_is_unsupported_and_sends_nothing() {
    let server = MockServer::start().await;
    let off = plain(&server);
    let mut bulk = deferred();
    bulk.urgency = Urgency::Bulk;
    for (model, req) in [
        (&off, deferred()),
        (&client(&server, BackgroundWindow::TwoHours), bulk),
    ] {
        let err = model.complete(req.clone()).await.unwrap_err();
        assert_eq!(err.class(), ErrorClass::Unsupported, "{err}");
        let Err(err) = model.stream(req).await else {
            panic!("a stream was opened")
        };
        assert_eq!(err.class(), ErrorClass::Unsupported, "{err}");
    }
    assert!(requests(&server).await.is_empty());
}

#[tokio::test]
async fn the_background_members_are_the_clients_not_an_extra_bodys() {
    let server = MockServer::start().await;
    let mut extra = serde_json::Map::new();
    extra.insert("background".into(), json!(true));
    assert!(
        client(&server, BackgroundWindow::TwoHours)
            .with_extra_body(extra)
            .is_err()
    );
    let mut req = deferred();
    let mut call_extra = serde_json::Map::new();
    call_extra.insert("background_options".into(), json!({}));
    req.extra_body = Some(call_extra);
    let err = client(&server, BackgroundWindow::TwoHours)
        .complete(req)
        .await
        .unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid, "{err}");
}
