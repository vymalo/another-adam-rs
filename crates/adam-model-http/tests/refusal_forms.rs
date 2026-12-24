//! The two forms of a refusal from the signer and the gateway (no JSON problem document): the stream's error item with
//! its code in the `Error-Code` header, and the signed wire's answer with the code in `details.error_code`. Each parks
//! the run as the old problem `type` did, with the status and `Retry-After` unchanged.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use adam_model::{InjectedRun, ModelError, Park};
use adam_model_http::{HttpEndpoint, Post, Settings};
use ciborium::Value;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn cbor(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    ciborium::into_writer(value, &mut out).unwrap();
    out
}

fn text(s: &str) -> Value {
    Value::Text(s.into())
}

async fn refused_with(response: ResponseTemplate) -> ModelError {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(response)
        .mount(&server)
        .await;
    let extra = BTreeMap::new();
    let endpoint = HttpEndpoint::new(
        &Settings {
            base_url: &format!("{}/v1", server.uri()),
            path: "/responses",
            endpoint_prefix: "test",
            user_agent: "adam-model-http-test",
            timeout: Duration::from_secs(5),
            extra_headers: &extra,
        },
        Arc::new(InjectedRun::new()),
    )
    .unwrap();
    endpoint
        .post(Post {
            body: b"{}",
            streaming: false,
            model: "m",
            run: Some("run-root-1"),
            prompt_statement: None,
            headers: &BTreeMap::new(),
        })
        .await
        .expect_err("a refusal")
}

fn assert_parked(error: &ModelError, status: u16, slug: &str, park: Park) {
    let ModelError::Refused {
        status: got,
        slug: got_slug,
        park: got_park,
        ..
    } = error
    else {
        panic!("a refusal that parks, got {error:?}");
    };
    assert_eq!(
        (*got, got_slug.as_deref(), *got_park),
        (status, Some(slug), park)
    );
}

#[tokio::test]
async fn the_stream_form_names_its_code_in_the_error_code_header() {
    let item = cbor(&Value::Array(vec![
        Value::Integer(5.into()),
        Value::Map(vec![
            (text("class"), text("unauthenticated")),
            (text("retryable"), Value::Bool(false)),
            (text("message"), text("no")),
        ]),
    ]));
    let error = refused_with(
        ResponseTemplate::new(401)
            .insert_header("Error-Code", "missing_identity")
            .set_body_raw(item, "application/cbor-seq"),
    )
    .await;
    assert_parked(
        &error,
        401,
        "missing_identity",
        Park::OnTimer(adam_model::FIRST_PARK),
    );

    // A usage limit is a park until the person is back; the status and `Retry-After` are read as before.
    let error = refused_with(
        ResponseTemplate::new(429)
            .insert_header("Error-Code", "rate_limited")
            .insert_header("Retry-After", "120")
            .set_body_raw(b"\x80".to_vec(), "application/cbor-seq"),
    )
    .await;
    assert_parked(
        &error,
        429,
        "rate_limited",
        Park::OnTimer(Duration::from_secs(120)),
    );
    let error = refused_with(
        ResponseTemplate::new(403)
            .insert_header("Error-Code", "prompt_expired")
            .set_body_raw(b"\x80".to_vec(), "application/cbor-seq"),
    )
    .await;
    assert_parked(&error, 403, "prompt_expired", Park::UntilWoken);
}

#[tokio::test]
async fn the_signed_wires_form_names_its_code_in_details_error_code() {
    let mut body = cbor(&Value::Map(vec![(
        Value::Integer(2.into()),
        Value::Integer(1.into()),
    )]));
    body.extend(cbor(&Value::Map(vec![
        (text("code"), text("refused")),
        (text("message"), text("no")),
        (
            text("details"),
            Value::Map(vec![(text("error_code"), text("signature_refused"))]),
        ),
    ])));
    let error = refused_with(
        ResponseTemplate::new(401).set_body_raw(body, "application/vnd.another.cose+cbor-seq; v=1"),
    )
    .await;
    assert_parked(
        &error,
        401,
        "signature_refused",
        Park::OnTimer(adam_model::FIRST_PARK),
    );

    // The 503 code is still `unavailable`, and it waits as long as `Retry-After` says (at least the first park).
    let mut body = cbor(&Value::Map(vec![]));
    body.extend(cbor(&Value::Map(vec![
        (text("code"), text("unavailable")),
        (
            text("details"),
            Value::Map(vec![(text("error_code"), text("unavailable"))]),
        ),
    ])));
    let error = refused_with(
        ResponseTemplate::new(503)
            .insert_header("Retry-After", "90")
            .set_body_raw(body, "application/vnd.another.cose+cbor-seq; v=1"),
    )
    .await;
    assert_parked(
        &error,
        503,
        "unavailable",
        Park::OnTimer(Duration::from_secs(90)),
    );
}

/// A model that degenerates inside a tool call: the upstream's 500 names the broken arguments, with tens of
/// kilobytes of the model's own output. The call is final (one request, no park) and the error keeps none of it.
#[tokio::test]
async fn a_degenerate_tool_call_is_one_request_and_a_final_error_without_the_upstream_text() {
    let junk = "\u{fe0f}".repeat(8000);
    let body = serde_json::json!({"error": {"code": 500, "type": "server_error",
        "message": format!("Failed to parse tool call arguments as JSON: {junk}")}})
    .to_string();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500).set_body_raw(body, "application/json"))
        .mount(&server)
        .await;
    let extra = BTreeMap::new();
    let endpoint = HttpEndpoint::new(
        &Settings {
            base_url: &format!("{}/v1", server.uri()),
            path: "/responses",
            endpoint_prefix: "test",
            user_agent: "adam-model-http-test",
            timeout: Duration::from_secs(5),
            extra_headers: &extra,
        },
        Arc::new(adam_model::StaticBearer::new("k".to_owned().into())),
    )
    .unwrap();
    let headers = BTreeMap::new();
    let post = || Post {
        body: b"{}",
        streaming: false,
        model: "m",
        run: None,
        prompt_statement: None,
        headers: &headers,
    };
    let error = endpoint.post(post()).await.expect_err("a refusal");
    assert!(matches!(error, ModelError::OutputInvalid), "{error:?}");
    assert!(!adam_error::Classify::is_retryable(&error));
    let text = error.to_string();
    assert!(
        text.chars().count() <= 300 && !text.contains('\u{fe0f}'),
        "{text}"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 1);

    // The gateway's own code, in the stream form's header.
    let error = refused_with(
        ResponseTemplate::new(502)
            .insert_header("Error-Code", "model_output_invalid")
            .set_body_raw(b"\x80".to_vec(), "application/cbor-seq"),
    )
    .await;
    assert!(matches!(error, ModelError::OutputInvalid), "{error:?}");
}

fn problem(status: u16, code: &str, message: &str) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .insert_header("Retry-After", "120")
        .set_body_json(
            serde_json::json!({"error": {"code": code, "message": message, "type": "x"}}),
        )
}

/// A call to a person's own model that its key's state or cap refuses is final: not parked, not retried, never handed to
/// another model. The gateway's own sentence reaches the run; nothing else of the body does.
#[tokio::test]
async fn an_own_key_refusal_is_final_and_is_never_parked() {
    for (status, code, message) in [
        (
            403,
            "own_key_refused",
            "Your OpenAI key was refused by OpenAI.",
        ),
        (
            429,
            "own_key_cap_reached",
            "Your daily cap on your OpenAI key is reached. It resets at 00:00 UTC.",
        ),
    ] {
        let error = refused_with(problem(status, code, message)).await;
        let ModelError::OwnKey {
            status: got,
            code: got_code,
            message: got_message,
        } = &error
        else {
            panic!("{code}: not parked, a final own-key error; got {error:?}");
        };
        assert_eq!(
            (*got, got_code.as_str(), got_message.as_str()),
            (status, code, message)
        );
        assert!(!adam_error::Classify::is_retryable(&error), "{code}");
        assert_eq!(adam_error::Classify::retry_after(&error), None, "{code}");
    }
}

/// On the signed path the same refusals come in CBOR, never in JSON: the sentence is read there too.
#[tokio::test]
async fn an_own_key_refusal_on_the_signed_path_keeps_the_gateways_sentence() {
    let sentence = "Your daily cap on your OpenAI key is reached. It resets at 00:00 UTC.";
    let code = "own_key_cap_reached";
    let stream = ResponseTemplate::new(429)
        .insert_header("Error-Code", code)
        .set_body_raw(
            cbor(&Value::Array(vec![
                Value::Integer(5.into()),
                Value::Map(vec![
                    (text("class"), text("gateway")),
                    (text("retryable"), Value::Bool(false)),
                    (text("message"), text(sentence)),
                ]),
            ])),
            "application/cbor-seq",
        );
    let mut body = cbor(&Value::Map(vec![(
        Value::Integer(2.into()),
        Value::Integer(1.into()),
    )]));
    body.extend(cbor(&Value::Map(vec![
        (text("code"), text("resource_exhausted")),
        (text("message"), text(sentence)),
        (
            text("details"),
            Value::Map(vec![(text("error_code"), text(code))]),
        ),
    ])));
    let answer =
        ResponseTemplate::new(429).set_body_raw(body, "application/vnd.another.cose+cbor-seq; v=1");
    // a body that cannot be read still names the refusal, in the fixed sentence
    let broken = ResponseTemplate::new(429)
        .insert_header("Error-Code", code)
        .set_body_raw(b"\x80".to_vec(), "application/cbor-seq");
    for (form, response, expected) in [
        ("stream", stream, sentence),
        ("answer", answer, sentence),
        (
            "broken",
            broken,
            "Your own model key cannot be used right now.",
        ),
    ] {
        let error = refused_with(response).await;
        let ModelError::OwnKey { message, .. } = &error else {
            panic!("{form}: a final own-key error, got {error:?}");
        };
        assert_eq!(message, expected, "{form}");
    }
}

/// The other gateway answers for an own model keep the ways they had: a busy provider waits, a missing one is final.
#[tokio::test]
async fn the_other_own_key_answers_keep_their_old_reading() {
    let error = refused_with(problem(429, "provider_limited", "The provider is busy.")).await;
    assert!(!matches!(error, ModelError::OwnKey { .. }), "{error:?}");
    let error = refused_with(problem(404, "model_not_found", "no such model")).await;
    assert!(!matches!(error, ModelError::OwnKey { .. }), "{error:?}");
}
