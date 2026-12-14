//! The credential header is the provider's choice (ADR 0097): a wire that does not speak
//! `Authorization: Bearer` sends its key under its own name, with its fixed companions.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use adam_model::{StaticBearer, StaticKeyHeader};
use adam_model_http::{HttpEndpoint, Post, Settings};
use secrecy::SecretString;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn endpoint(
    server: &MockServer,
    prefix: &str,
    credentials: adam_model::DynCredentials,
) -> HttpEndpoint {
    let extra = BTreeMap::new();
    HttpEndpoint::new(
        &Settings {
            base_url: &format!("{}/v1", server.uri()),
            path: "/messages",
            endpoint_prefix: prefix,
            user_agent: "adam-model-http-test",
            timeout: Duration::from_secs(5),
            extra_headers: &extra,
        },
        credentials,
    )
    .unwrap()
}

async fn post(endpoint: &HttpEndpoint) -> Result<reqwest::Response, adam_model::ModelError> {
    let headers = BTreeMap::new();
    endpoint
        .post(Post {
            body: br#"{"model":"m"}"#,
            streaming: false,
            model: "m",
            run: None,
            prompt_statement: None,
            headers: &headers,
        })
        .await
}

#[tokio::test]
async fn a_key_header_and_its_companions_replace_the_bearer() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_string("{}"))
        .mount(&server)
        .await;
    let provider = StaticKeyHeader::new("x-api-key", SecretString::from("sk-ant-1"))
        .with_header("anthropic-version", "2023-06-01");
    let endpoint = endpoint(&server, "anthropic", Arc::new(provider));
    post(&endpoint).await.unwrap();

    let seen = &server.received_requests().await.unwrap()[0];
    assert_eq!(seen.headers.get("x-api-key").unwrap(), "sk-ant-1");
    assert_eq!(seen.headers.get("anthropic-version").unwrap(), "2023-06-01");
    assert!(
        seen.headers.get("authorization").is_none(),
        "no bearer beside it"
    );
    assert_eq!(seen.body, br#"{"model":"m"}"#, "the exact bytes");
}

#[tokio::test]
async fn the_bearer_is_still_what_a_bearer_provider_sends() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_string("{}"))
        .mount(&server)
        .await;
    let endpoint = endpoint(
        &server,
        "openai",
        Arc::new(StaticBearer::new(SecretString::from("sk-1"))),
    );
    post(&endpoint).await.unwrap();
    let seen = &server.received_requests().await.unwrap()[0];
    assert_eq!(seen.headers.get("authorization").unwrap(), "Bearer sk-1");
    assert!(seen.headers.get("x-api-key").is_none());
}

#[tokio::test]
async fn two_wires_on_one_url_never_share_an_endpoint_id() {
    let server = MockServer::start().await;
    let key = || Arc::new(StaticBearer::new(SecretString::from("k")));
    let chat = endpoint(&server, "openai", key());
    let responses = endpoint(&server, "responses", key());
    assert!(chat.endpoint().starts_with("openai:"));
    assert!(responses.endpoint().starts_with("responses:"));
    assert_ne!(chat.endpoint(), responses.endpoint());
    assert_eq!(chat.url(), responses.url(), "the same URL");
}

#[tokio::test]
async fn a_status_is_a_classed_error_and_nothing_is_retried() {
    use adam_model::{Classify, ErrorClass, ModelError};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "7"))
        .mount(&server)
        .await;
    let endpoint = endpoint(
        &server,
        "openai",
        Arc::new(StaticBearer::new(SecretString::from("k"))),
    );
    let err = post(&endpoint).await.unwrap_err();
    assert!(matches!(
        err,
        ModelError::ModelBusy { retry_after: Some(d) } if d == Duration::from_secs(7)
    ));
    assert!(err.is_retryable());
    assert_eq!(err.class(), ErrorClass::RateLimited);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

/// A `429` is "the model is busy", and its wait is read from `Retry-After` (seconds or an HTTP
/// date), else `RateLimit-Reset`; with none of them there is no wait to give.
#[tokio::test]
async fn a_429_is_model_busy_with_the_wait_the_gateway_said() {
    use adam_model::ModelError;
    let date = httpdate::fmt_http_date(std::time::SystemTime::now() + Duration::from_secs(90));
    type Case = (Vec<(&'static str, String)>, Option<Duration>);
    let cases: [Case; 5] = [
        (
            vec![("retry-after", "7".into())],
            Some(Duration::from_secs(7)),
        ),
        (
            vec![("ratelimit-reset", "11".into())],
            Some(Duration::from_secs(11)),
        ),
        (
            vec![
                ("retry-after", "3".into()),
                ("ratelimit-reset", "11".into()),
            ],
            Some(Duration::from_secs(3)),
        ),
        (vec![], None),
        (vec![("retry-after", date)], Some(Duration::from_secs(90))),
    ];
    for (headers, expected) in cases {
        let server = MockServer::start().await;
        let mut template = ResponseTemplate::new(429);
        for (name, value) in &headers {
            template = template.insert_header(*name, value.as_str());
        }
        Mock::given(method("POST"))
            .respond_with(template)
            .mount(&server)
            .await;
        let endpoint = endpoint(
            &server,
            "openai",
            Arc::new(StaticBearer::new(SecretString::from("k"))),
        );
        let err = post(&endpoint).await.unwrap_err();
        let ModelError::ModelBusy { retry_after } = err else {
            panic!("{headers:?}: {err:?}");
        };
        match (retry_after, expected) {
            (None, None) => {}
            // The date is read against the clock, a moment after it was written.
            (Some(got), Some(want)) => {
                assert!(
                    got <= want && want - got <= Duration::from_secs(2),
                    "{headers:?}: {got:?} vs {want:?}"
                );
            }
            (got, want) => panic!("{headers:?}: {got:?} vs {want:?}"),
        }
        assert_eq!(server.received_requests().await.unwrap().len(), 1);
    }
}
