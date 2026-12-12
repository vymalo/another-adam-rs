//! `HttpKeys`: the orchestrator's keys over HTTP (ADR 0072). No database.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_person::testkit::{ManualClock, Minter, claims};
use adam_person::{KeySource, KeySourceError, PersonGate, PersonMode, Presented};
use adam_service::{HttpKeys, person::MAX_KEYS_BYTES};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ISS: &str = "https://orchestrator.example.test";
const AUD: &str = "https://coder.example.test/.well-known/agent-card.json";

fn minter() -> Minter {
    Minter::new("k1", std::array::from_fn(|i| u8::try_from(i).unwrap()))
}

async fn keys_at(server: &MockServer) -> HttpKeys {
    HttpKeys::new(
        format!("{}/identity/v1/jwks.json", server.uri())
            .parse()
            .unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn the_published_keys_are_read_and_verify_an_assertion() {
    let server = MockServer::start().await;
    let set = minter().key_set();
    Mock::given(method("GET"))
        .and(path("/identity/v1/jwks.json"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/jwk-set+json")
                .set_body_string(set.to_jwks().to_string()),
        )
        .mount(&server)
        .await;
    let gate = PersonGate::with_clock(
        PersonMode::Required,
        ISS,
        AUD,
        Arc::new(keys_at(&server).await),
        ManualClock::at(1_800_000_010),
    );
    let token = minter().mint(&claims(
        ISS,
        AUD,
        "sub-1",
        "thr-1",
        "m-1",
        1_800_000_000,
        300,
    ));
    let person = gate
        .read(Presented {
            activated: true,
            assertion: Some(&token),
            message_id: "m-1",
            thread: None,
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(person.sub, "sub-1");
}

#[tokio::test]
async fn an_answer_that_is_not_the_keys_is_an_error_and_says_nothing_of_the_url() {
    let server = MockServer::start().await;
    let big = format!(r#"{{"keys":[],"pad":"{}"}}"#, "x".repeat(MAX_KEYS_BYTES));
    for (status, body, wanted) in [
        (404, String::new(), KeySourceError::Unreachable),
        (500, "{}".to_owned(), KeySourceError::Unreachable),
        (302, String::new(), KeySourceError::Unreachable),
        (200, "not json".to_owned(), KeySourceError::NotAKeySet),
        (200, r#"{"keys":[]}"#.to_owned(), KeySourceError::NotAKeySet),
        (
            200,
            r#"{"nokeys":1}"#.to_owned(),
            KeySourceError::NotAKeySet,
        ),
        (200, big, KeySourceError::NotAKeySet),
    ] {
        server.reset().await;
        let mut response = ResponseTemplate::new(status).set_body_string(body);
        if status == 302 {
            response = response.insert_header("location", "http://127.0.0.1:1/elsewhere");
        }
        Mock::given(method("GET"))
            .respond_with(response)
            .mount(&server)
            .await;
        let error = keys_at(&server).await.fetch().await.unwrap_err();
        assert_eq!(error, wanted, "{status}");
        assert!(!error.to_string().contains("127.0.0.1"));
    }
}

#[tokio::test]
async fn a_private_member_in_a_published_key_is_refused() {
    let server = MockServer::start().await;
    let mut set = minter().key_set().to_jwks();
    set["keys"][0]["d"] = "AAAA".into();
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(set.to_string()))
        .mount(&server)
        .await;
    assert_eq!(
        keys_at(&server).await.fetch().await.unwrap_err(),
        KeySourceError::NotAKeySet
    );
}

#[tokio::test]
async fn nothing_listens_is_unreachable() {
    let url = "http://127.0.0.1:1/identity/v1/jwks.json".parse().unwrap();
    let error = HttpKeys::new(url).unwrap().fetch().await.unwrap_err();
    assert_eq!(error, KeySourceError::Unreachable);
}
