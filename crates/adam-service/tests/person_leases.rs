//! `HttpLeases`: the lease of the person's GitHub token over HTTP (ADR 0072). No database.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_person::{LeaseError, LeaseSource};
use adam_service::{HttpLeases, LeaseKey};
use secrecy::{ExposeSecret as _, SecretString};
use serde_json::json;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "lease-key-0123456789abcdef0123456789abcdef";
const TOKEN: &str = "ghu_SENTINEL_leased_token";
const ASSERTION: &str = "SENTINEL.assertion.text";
const THREAD: &str = "4fbcd5b6-5c1e-4d57-9b1e-0a6f4a9d2c11";

fn assertion() -> SecretString {
    SecretString::from(ASSERTION.to_owned())
}

async fn leases_from(server: &MockServer) -> HttpLeases {
    HttpLeases::new(&server.uri(), &LeaseKey::parse(KEY).unwrap()).unwrap()
}

fn route() -> String {
    format!("/thread-tools/{THREAD}/person/lease")
}

#[tokio::test]
async fn a_lease_is_redeemed_with_the_key_as_bearer_and_the_assertion_as_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(route()))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .and(body_json(json!({"assertion": ASSERTION})))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("cache-control", "no-store")
                .set_body_json(json!({
                    "token": TOKEN, "tokenType": "bearer", "expiresAt": "2026-12-14T10:15:00Z"
                })),
        )
        .expect(1)
        .mount(&server)
        .await;
    let lease = leases_from(&server)
        .await
        .redeem(THREAD, &assertion())
        .await
        .unwrap();
    assert_eq!(lease.token().expose_secret(), TOKEN);
    assert_eq!(lease.expires_at().to_string(), "2026-12-14T10:15:00Z");
    let shown = format!("{lease:?}");
    assert!(!shown.contains(TOKEN), "{shown}");
}

#[tokio::test]
async fn every_refusal_of_the_contract_is_its_own_error() {
    for (status, code, expected) in [
        (401, None, LeaseError::Refused),
        (403, Some("lease_refused"), LeaseError::Refused),
        (409, Some("job_over"), LeaseError::JobOver),
        (404, Some("not_linked"), LeaseError::NotLinked),
        (409, Some("needs_relink"), LeaseError::NeedsRelink),
        (503, Some("provider_unavailable"), LeaseError::Unavailable),
        (503, Some("links_unavailable"), LeaseError::Unavailable),
        (
            503,
            Some("temporarily_unavailable"),
            LeaseError::Unavailable,
        ),
        (500, None, LeaseError::Unavailable),
        // An answer that is neither: a refusal, and never a token.
        (404, None, LeaseError::Refused),
        (409, None, LeaseError::Refused),
    ] {
        let server = MockServer::start().await;
        let mut answer = ResponseTemplate::new(status);
        if let Some(code) = code {
            answer = answer
                .set_body_json(json!({"code": code}))
                .insert_header("retry-after", "5");
        }
        Mock::given(method("POST"))
            .respond_with(answer)
            .mount(&server)
            .await;
        let got = leases_from(&server)
            .await
            .redeem(THREAD, &assertion())
            .await
            .map(|_| ())
            .unwrap_err();
        assert_eq!(got, expected, "{status} {code:?}");
    }
}

#[tokio::test]
async fn an_answer_with_a_renewal_handle_is_a_lease() {
    // What the orchestrator answers unless renewal is turned off.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(route()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "token": TOKEN, "tokenType": "bearer", "expiresAt": "2026-12-14T10:15:00Z",
            "renewal": "a.renewal.handle"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let leases = leases_from(&server).await;
    leases.redeem(THREAD, &assertion()).await.expect("a lease");
}

#[tokio::test]
async fn an_answer_that_is_not_the_contracts_is_no_lease() {
    for body in [
        json!({"token": "", "tokenType": "bearer", "expiresAt": "2026-12-14T10:15:00Z"}),
        json!({"token": TOKEN, "tokenType": "mac", "expiresAt": "2026-12-14T10:15:00Z"}),
        json!({"token": TOKEN, "tokenType": "bearer", "expiresAt": "soon"}),
        json!({"token": TOKEN, "tokenType": "bearer"}),
        json!({"token": TOKEN, "tokenType": "bearer", "expiresAt": "2026-12-14T10:15:00Z", "more": 1}),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(body.clone()))
            .mount(&server)
            .await;
        let got = leases_from(&server)
            .await
            .redeem(THREAD, &assertion())
            .await;
        assert!(matches!(got, Err(LeaseError::Unavailable)), "{body}");
    }
}

#[tokio::test]
async fn a_redirect_is_not_followed_and_so_the_key_does_not_leave() {
    let elsewhere = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "token": TOKEN, "tokenType": "bearer", "expiresAt": "2026-12-14T10:15:00Z"
        })))
        .mount(&elsewhere)
        .await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(307).insert_header("location", elsewhere.uri().as_str()),
        )
        .mount(&server)
        .await;
    let got = leases_from(&server)
        .await
        .redeem(THREAD, &assertion())
        .await;
    assert!(matches!(got, Err(LeaseError::Unavailable)));
    assert!(elsewhere.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_orchestrator_that_is_stopped_gives_no_lease() {
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", closed.local_addr().unwrap().port());
    drop(closed);
    let leases = HttpLeases::new(&url, &LeaseKey::parse(KEY).unwrap()).unwrap();
    assert!(matches!(
        leases.redeem(THREAD, &assertion()).await,
        Err(LeaseError::Unavailable)
    ));
}

#[tokio::test]
async fn a_thread_cannot_change_the_path_or_the_host() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    let leases = leases_from(&server).await;
    for thread in [
        "",
        ".",
        "..",
        "a/../../x",
        "a?b=c",
        "a#b",
        "@evil.example",
        "a b",
    ] {
        let _ = leases.redeem(thread, &assertion()).await;
    }
    for request in server.received_requests().await.unwrap() {
        let p = request.url.path().to_owned();
        assert!(
            p.starts_with("/thread-tools/") && p.ends_with("/person/lease"),
            "{p}"
        );
        assert_eq!(p.matches('/').count(), 4, "one segment for the thread: {p}");
        assert!(request.url.query().is_none() && request.url.fragment().is_none());
    }
}

#[test]
fn the_client_is_built_only_for_an_issuer_that_can_take_a_path() {
    let key = LeaseKey::parse(KEY).unwrap();
    for bad in [
        "not a url",
        "file:///x",
        "mailto:a@b",
        "https://u:p@o.example",
        "https://o.example/?q=1",
    ] {
        assert!(HttpLeases::new(bad, &key).is_none(), "{bad}");
    }
    assert!(HttpLeases::new("https://o.example", &key).is_some());
}

#[test]
fn debug_prints_neither_the_key_nor_the_client() {
    let key = LeaseKey::parse(KEY).unwrap();
    let leases = HttpLeases::new("https://o.example", &key).unwrap();
    for shown in [format!("{key:?}"), format!("{leases:?}")] {
        assert!(
            !shown.contains(KEY) && !shown.contains("0123456789"),
            "{shown}"
        );
    }
}
