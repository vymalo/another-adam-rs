//! The Responses client's background mode as a job port (ADR 0098, slice D3): the shared job
//! suite of `adam-model-testkit` against a stateful mock of the provider that keeps responses by
//! id, answers `queued` until the test ends one, and 404 for an id it never issued.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use adam_cell::Cell;
use adam_model::{DynModel, JobId, ModelClient, Usage};
use adam_model_responses::{BackgroundWindow, ResponsesClient, ResponsesConfig};
use adam_model_testkit::JobsFixture;
use common::{message_item, response};
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// What the provider holds, by response id: its status and, once completed, the text.
#[derive(Default)]
struct Provider {
    responses: Cell<BTreeMap<String, (String, String)>>,
}

fn id_of(request: &Request) -> String {
    request
        .url
        .path()
        .trim_end_matches("/cancel")
        .rsplit('/')
        .next()
        .unwrap()
        .to_owned()
}

struct Create(Arc<Provider>);
struct Read(Arc<Provider>);
struct Cancel(Arc<Provider>);

impl Respond for Create {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(
            body["background"],
            json!(true),
            "a job is a background call"
        );
        assert!(
            request.headers.get("idempotency-key").is_some(),
            "a submit carries its key"
        );
        let id = self.0.responses.with(|r| {
            let id = format!("resp_{}", r.len() + 1);
            r.insert(id.clone(), ("queued".into(), String::new()));
            id
        });
        ResponseTemplate::new(200).set_body_json(
            json!({"id": id, "object": "response", "status": "queued", "output": []}),
        )
    }
}

impl Respond for Read {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let id = id_of(request);
        match self.0.responses.read(|r| r.get(&id).cloned()) {
            None => ResponseTemplate::new(404)
                .set_body_json(json!({"error": {"message": "no such response"}})),
            Some((status, text)) if status == "completed" => {
                let mut body = response(&status, vec![message_item(&text)], &Usage::new(3, 2));
                body["id"] = json!(id);
                ResponseTemplate::new(200).set_body_json(body)
            }
            Some((status, _)) => ResponseTemplate::new(200).set_body_json(
                json!({"id": id, "object": "response", "status": status, "output": []}),
            ),
        }
    }
}

impl Respond for Cancel {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let id = id_of(request);
        let known = self.0.responses.with(|r| {
            r.get_mut(&id).map(|(status, _)| {
                if status == "queued" || status == "in_progress" {
                    *status = "cancelled".into();
                }
            })
        });
        match known {
            Some(()) => ResponseTemplate::new(200).set_body_json(
                json!({"id": id, "object": "response", "status": "cancelled", "output": []}),
            ),
            None => ResponseTemplate::new(404)
                .set_body_json(json!({"error": {"message": "no such response"}})),
        }
    }
}

struct Fixture {
    provider: Arc<Provider>,
    server: tokio::sync::OnceCell<MockServer>,
}

fn fixture() -> Fixture {
    Fixture {
        provider: Arc::new(Provider::default()),
        server: tokio::sync::OnceCell::new(),
    }
}

#[async_trait::async_trait]
impl JobsFixture for Fixture {
    async fn client(&self) -> DynModel {
        let server = self
            .server
            .get_or_init(|| async {
                let server = MockServer::start().await;
                Mock::given(method("POST"))
                    .and(path_regex(r"^/v1/responses$"))
                    .respond_with(Create(Arc::clone(&self.provider)))
                    .mount(&server)
                    .await;
                Mock::given(method("POST"))
                    .and(path_regex(r"^/v1/responses/[^/]+/cancel$"))
                    .respond_with(Cancel(Arc::clone(&self.provider)))
                    .mount(&server)
                    .await;
                Mock::given(method("GET"))
                    .and(path_regex(r"^/v1/responses/[^/]+$"))
                    .respond_with(Read(Arc::clone(&self.provider)))
                    .mount(&server)
                    .await;
                server
            })
            .await;
        let client = ResponsesClient::new(ResponsesConfig::new(
            format!("{}/v1", server.uri()),
            SecretString::from("k"),
        ))
        .unwrap()
        .with_background_window(BackgroundWindow::TwoHours);
        assert!(client.jobs().is_some());
        Arc::new(client)
    }

    async fn finish(&self, id: &JobId, text: &str) {
        self.provider.responses.with(|r| {
            r.insert(
                id.as_str().to_owned(),
                ("completed".into(), text.to_owned()),
            );
        });
    }
}

adam_model_testkit::model_jobs_conformance!(fixture);

#[tokio::test]
async fn a_client_without_background_mode_has_no_jobs() {
    let client = ResponsesClient::new(ResponsesConfig::new(
        "http://127.0.0.1:9/v1",
        SecretString::from("k"),
    ))
    .unwrap();
    assert!(client.jobs().is_none());
}
