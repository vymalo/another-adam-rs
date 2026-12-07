//! The Message Batches client as a job port (ADR 0098, slice D5): the shared job suite of
//! `adam-model-testkit` against a stateful mock of the provider that keeps batches by id, answers
//! `in_progress` until the test ends one, and 404 for an id it never issued.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use adam_cell::Cell;
use adam_model::{DynModel, JobId, ModelClient, Usage};
use adam_model_anthropic::{AnthropicClient, AnthropicConfig};
use adam_model_testkit::JobsFixture;
use common::{message, text_block};
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// What the provider holds, by batch id: its state (`in_progress`, `ended`, `canceled`) and, once
/// it ended with an answer, the text.
#[derive(Default)]
struct Provider {
    batches: Cell<BTreeMap<String, (String, String)>>,
}

fn id_of(request: &Request) -> String {
    let segments: Vec<&str> = request.url.path().split('/').collect();
    let at = segments.iter().position(|s| *s == "batches").unwrap();
    segments[at + 1].to_owned()
}

fn not_found() -> ResponseTemplate {
    ResponseTemplate::new(404).set_body_json(json!({"type": "error", "error": {
        "type": "not_found_error", "message": "no such batch"}}))
}

fn object(id: &str, state: &str) -> Value {
    let ended = state != "in_progress";
    json!({"id": id, "type": "message_batch",
           "processing_status": if ended { "ended" } else { "in_progress" },
           "results_url": null})
}

struct Create(Arc<Provider>);
struct Read(Arc<Provider>);
struct Results(Arc<Provider>);
struct Cancel(Arc<Provider>);

impl Respond for Create {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["requests"].as_array().unwrap().len(), 1);
        assert!(body["requests"][0]["params"].get("stream").is_none());
        let id = self.0.batches.with(|b| {
            let id = format!("msgbatch_{}", b.len() + 1);
            b.insert(id.clone(), ("in_progress".into(), String::new()));
            id
        });
        ResponseTemplate::new(200).set_body_json(object(&id, "in_progress"))
    }
}

impl Respond for Read {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let id = id_of(request);
        match self.0.batches.read(|b| b.get(&id).cloned()) {
            None => not_found(),
            Some((state, _)) => ResponseTemplate::new(200).set_body_json(object(&id, &state)),
        }
    }
}

impl Respond for Results {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let id = id_of(request);
        let line = match self.0.batches.read(|b| b.get(&id).cloned()) {
            None => return not_found(),
            Some((state, _)) if state == "canceled" => {
                json!({"custom_id": "x", "result": {"type": "canceled"}})
            }
            Some((_, text)) => json!({"custom_id": "x", "result": {"type": "succeeded",
                "message": message(vec![text_block(&text)], "end_turn", &Usage::new(3, 2))}}),
        };
        ResponseTemplate::new(200).set_body_raw(format!("{line}\n"), "application/x-jsonl")
    }
}

impl Respond for Cancel {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let id = id_of(request);
        let known = self.0.batches.with(|b| {
            b.get_mut(&id).map(|(state, _)| {
                if state == "in_progress" {
                    *state = "canceled".into();
                }
            })
        });
        match known {
            Some(()) => ResponseTemplate::new(200).set_body_json(object(&id, "canceled")),
            None => not_found(),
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
                let p = &self.provider;
                Mock::given(method("POST"))
                    .and(path_regex(r"^/v1/messages/batches$"))
                    .respond_with(Create(Arc::clone(p)))
                    .mount(&server)
                    .await;
                Mock::given(method("POST"))
                    .and(path_regex(r"^/v1/messages/batches/[^/]+/cancel$"))
                    .respond_with(Cancel(Arc::clone(p)))
                    .mount(&server)
                    .await;
                Mock::given(method("GET"))
                    .and(path_regex(r"^/v1/messages/batches/[^/]+/results$"))
                    .respond_with(Results(Arc::clone(p)))
                    .mount(&server)
                    .await;
                Mock::given(method("GET"))
                    .and(path_regex(r"^/v1/messages/batches/[^/]+$"))
                    .respond_with(Read(Arc::clone(p)))
                    .mount(&server)
                    .await;
                server
            })
            .await;
        let client = AnthropicClient::new(AnthropicConfig::new(
            format!("{}/v1", server.uri()),
            SecretString::from("k"),
        ))
        .unwrap()
        .with_message_batches();
        assert!(client.jobs().is_some());
        Arc::new(client)
    }

    async fn finish(&self, id: &JobId, text: &str) {
        self.provider.batches.with(|b| {
            b.insert(id.as_str().to_owned(), ("ended".into(), text.to_owned()));
        });
    }
}

adam_model_testkit::model_jobs_conformance!(fixture);
