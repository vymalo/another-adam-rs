//! The bot a GitHub App commits as: `<slug>[bot]` and its noreply email, read from GitHub.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_code_host_github::testing::TestAppKey;
use adam_code_host_github::{AppKey, GitHubApp};
use adam_error::{Classify, ErrorClass};
use serde_json::json;
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn app(server: &MockServer) -> GitHubApp {
    let key = TestAppKey::generate();
    GitHubApp::new(
        server.uri(),
        "12345",
        67890,
        AppKey::from_pem(&key.pkcs1_pem).unwrap(),
    )
    .unwrap()
}

/// The bot's user answers at `/users/<slug>[bot]`, however the client spells the brackets.
const BOT_PATH: &str = r"^/users/another-coder(\[bot\]|%5[bB]bot%5[dD])$";

#[tokio::test]
async fn the_bot_is_the_slug_with_bot_and_the_noreply_email_of_its_user_id() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/app"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 12345, "slug": "another-coder", "html_url": "https://github.com/apps/another-coder"
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(BOT_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": 424242, "login": "another-coder[bot]", "type": "Bot"
        })))
        .mount(&server)
        .await;

    let bot = app(&server).bot_identity().await.unwrap();
    assert_eq!(bot.name(), "another-coder[bot]");
    assert_eq!(
        bot.email(),
        "424242+another-coder[bot]@users.noreply.github.com"
    );
}

#[tokio::test]
async fn an_app_github_cannot_read_is_an_error_and_not_a_guessed_identity() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/app"))
        .respond_with(
            ResponseTemplate::new(401).set_body_json(json!({"message": "Bad credentials"})),
        )
        .mount(&server)
        .await;
    let err = app(&server).bot_identity().await.unwrap_err();
    assert_eq!(err.class(), ErrorClass::Unauthenticated);
}

#[tokio::test]
async fn a_bot_user_github_does_not_know_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/app"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id": 1, "slug": "another-coder"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(BOT_PATH))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"message": "Not Found"})))
        .mount(&server)
        .await;
    assert!(app(&server).bot_identity().await.is_err());
}
