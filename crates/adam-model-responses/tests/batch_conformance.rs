//! OpenAI Batch as a job port (ADR 0098, slice D4): the shared job suite of `adam-model-testkit`
//! against a stateful mock of the provider that keeps files and batches by id, answers `validating`
//! until the test ends one, and 404 for an id it never issued.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use adam_cell::Cell;
use adam_model::{
    CredentialHeaders, CredentialRequest, DynModel, InjectedRun, JobId, ModelClient,
    ModelCredentials, ModelError, Urgency, Usage,
};
use adam_model_responses::{BatchOptions, ResponsesClient, ResponsesConfig};
use adam_model_testkit::JobsFixture;
use async_trait::async_trait;
use common::{message_item, response};
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// The injector's credentials with a person's pair on every call (what a run holding a
/// `PromptStatement` sends), so a call can be a line of a mixed upload.
struct Paired;

#[async_trait]
impl ModelCredentials for Paired {
    async fn headers(&self, call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        let user = adam_core::turn::testkit::prompt_signature([1; 8], Some(b"p"));
        Ok(InjectedRun::new()
            .headers(call)
            .await?
            .with("Prompt-User-Signature", SecretString::from(user))
            .with("Prompt-Binding", SecretString::from("hGFhYWJj")))
    }
}

/// What the provider holds, by batch id: its status and, once completed, the text; and the custom
/// id of the line each batch was made from.
#[derive(Default)]
struct Provider {
    batches: Cell<BTreeMap<String, (String, String, String)>>,
    uploads: Cell<Vec<String>>,
}

fn id_of(request: &Request) -> String {
    request
        .url
        .path()
        .trim_end_matches("/cancel")
        .trim_end_matches("/content")
        .rsplit('/')
        .next()
        .unwrap()
        .to_owned()
}

struct Upload(Arc<Provider>);
struct Create(Arc<Provider>);
struct Read(Arc<Provider>);
struct Cancel(Arc<Provider>);
struct Content(Arc<Provider>);

impl Respond for Upload {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let text = String::from_utf8_lossy(&request.body).into_owned();
        let start =
            text.find("application/jsonl\r\n\r\n").unwrap() + "application/jsonl\r\n\r\n".len();
        let line: Value = serde_json::from_str(text[start..].lines().next().unwrap()).unwrap();
        let custom = line["custom_id"].as_str().unwrap().to_owned();
        let id = self.0.uploads.with(|u| {
            u.push(custom);
            format!("file-in{}", u.len())
        });
        ResponseTemplate::new(200).set_body_json(json!({"id": id, "object": "file"}))
    }
}

impl Respond for Create {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let file = body["input_file_id"].as_str().unwrap().to_owned();
        let n: usize = file.trim_start_matches("file-in").parse().unwrap();
        let custom = self.0.uploads.read(|u| u[n - 1].clone());
        let id = self.0.batches.with(|b| {
            let id = format!("batch_{}", b.len() + 1);
            b.insert(id.clone(), ("validating".into(), String::new(), custom));
            id
        });
        ResponseTemplate::new(200).set_body_json(
            json!({"id": id, "object": "batch", "status": "validating", "metadata": body["metadata"]}),
        )
    }
}

impl Respond for Read {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let id = id_of(request);
        match self.0.batches.read(|b| b.get(&id).cloned()) {
            None => ResponseTemplate::new(404)
                .set_body_json(json!({"error": {"message": "no such batch"}})),
            Some((status, _, custom)) => ResponseTemplate::new(200).set_body_json(json!({
                "id": id, "object": "batch", "status": status,
                "output_file_id": (status == "completed").then(|| format!("out-{id}")),
                "error_file_id": null,
                "metadata": {"adam_custom_id": custom},
            })),
        }
    }
}

impl Respond for Cancel {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let id = id_of(request);
        let known = self.0.batches.with(|b| {
            b.get_mut(&id).map(|(status, _, _)| {
                if status == "validating" || status == "in_progress" {
                    *status = "cancelled".into();
                }
            })
        });
        match known {
            Some(()) => ResponseTemplate::new(200)
                .set_body_json(json!({"id": id, "object": "batch", "status": "cancelling"})),
            None => ResponseTemplate::new(404)
                .set_body_json(json!({"error": {"message": "no such batch"}})),
        }
    }
}

impl Respond for Content {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let id = id_of(request).trim_start_matches("out-").to_owned();
        match self.0.batches.read(|b| b.get(&id).cloned()) {
            Some((_, text, custom)) => {
                let mut body = response("completed", vec![message_item(&text)], &Usage::new(3, 2));
                body["id"] = json!("resp_x");
                ResponseTemplate::new(200).set_body_string(
                    json!({"id": "batch_req_1", "custom_id": custom,
                           "response": {"status_code": 200, "request_id": "r", "body": body},
                           "error": null})
                    .to_string(),
                )
            }
            None => ResponseTemplate::new(404)
                .set_body_json(json!({"error": {"message": "no such file"}})),
        }
    }
}

struct Fixture {
    provider: Arc<Provider>,
    server: tokio::sync::OnceCell<MockServer>,
    /// Signed requests and mixed batches (ADR 0098 D11): one client for the whole case, as a
    /// running process has one collector.
    mixed: Option<tokio::sync::OnceCell<DynModel>>,
}

fn fixture() -> Fixture {
    Fixture {
        provider: Arc::new(Provider::default()),
        server: tokio::sync::OnceCell::new(),
        mixed: None,
    }
}

fn mixed_fixture() -> Fixture {
    Fixture {
        mixed: Some(tokio::sync::OnceCell::new()),
        ..fixture()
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
                    .and(path("/v1/files"))
                    .respond_with(Upload(Arc::clone(p)))
                    .mount(&server)
                    .await;
                Mock::given(method("POST"))
                    .and(path("/v1/batches"))
                    .respond_with(Create(Arc::clone(p)))
                    .mount(&server)
                    .await;
                Mock::given(method("POST"))
                    .and(path_regex(r"^/v1/batches/[^/]+/cancel$"))
                    .respond_with(Cancel(Arc::clone(p)))
                    .mount(&server)
                    .await;
                Mock::given(method("GET"))
                    .and(path_regex(r"^/v1/batches/[^/]+$"))
                    .respond_with(Read(Arc::clone(p)))
                    .mount(&server)
                    .await;
                Mock::given(method("GET"))
                    .and(path_regex(r"^/v1/files/[^/]+/content$"))
                    .respond_with(Content(Arc::clone(p)))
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
        .with_batch(BatchOptions::default());
        assert!(client.jobs().is_some());
        let Some(cell) = &self.mixed else {
            return Arc::new(client);
        };
        cell.get_or_init(|| async {
            let client = client
                .with_credentials(Arc::new(Paired))
                .with_mixed_batches(adam_model_responses::MixOptions::new(
                    std::time::Duration::from_millis(20),
                    10,
                ));
            Arc::new(client) as DynModel
        })
        .await
        .clone()
    }

    fn urgency(&self) -> Urgency {
        Urgency::Bulk
    }

    fn unknown_id(&self) -> JobId {
        JobId::new("batch:batch_nobody")
    }

    async fn finish(&self, id: &JobId, text: &str) {
        let batch = id.as_str().trim_start_matches("batch:");
        let batch = batch.split('#').next().unwrap().to_owned();
        self.provider.batches.with(|b| {
            let custom = b.get(&batch).map(|(_, _, c)| c.clone()).unwrap();
            b.insert(batch, ("completed".into(), text.to_owned(), custom));
        });
    }
}

adam_model_testkit::model_jobs_conformance!(fixture);

/// The same suite with mixing on and every call carrying the person's pair: a call is one line of a mixed upload with a
/// manifest, and its job id names its line.
mod mixed {
    use super::*;

    adam_model_testkit::model_jobs_conformance!(mixed_fixture);
}
