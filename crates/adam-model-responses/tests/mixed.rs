//! Mixed batches (ADR 0098, slice D11): the `Bulk` calls of several runs in one upload, bound to their
//! runs by a manifest and each run's own signature of its line. Against a stateful mock of files and
//! batches that keeps what it was sent. Shapes of the provider as in `tests/batch.rs`
//! (*verified 2026-12-03*); that a real provider accepts the manifest part is *unverified*.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use adam_cell::Cell;
use adam_core::turn::{DynTurnKeys, ModelCall, TurnKeys, verify_request};
use adam_model::{
    Classify, CredentialHeaders, CredentialRequest, DynCredentials, ErrorClass, InjectedRun, JobId,
    JobKey, JobPoll, JobScope, Message, ModelClient, ModelCredentials, ModelError, ModelRequest,
    SignedRequests, Urgency, Usage,
};
use adam_model_responses::{
    BatchOptions, MANIFEST_METADATA, MANIFEST_PART, MixOptions, ResponsesClient, ResponsesConfig,
    sha256_hex, verify_upload,
};
use async_trait::async_trait;
use common::{message_item, response};
use secrecy::SecretString;
use serde_json::{Value, json};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const MODEL: &str = "gw-model";

/// What the provider holds: the upload bodies, the create bodies, the answers it will give by
/// `custom_id`, the batches that ended, and how many cancels it saw.
#[derive(Default)]
struct Provider {
    files: Cell<Vec<Vec<u8>>>,
    creates: Cell<Vec<Value>>,
    answers: Cell<BTreeMap<String, String>>,
    completed: Cell<bool>,
    cancels: Cell<u32>,
}

struct Upload(Arc<Provider>);
struct Create(Arc<Provider>);
struct Read(Arc<Provider>);
struct Content(Arc<Provider>);
struct Cancel(Arc<Provider>);

impl Respond for Upload {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let id = self.0.files.with(|f| {
            f.push(request.body.clone());
            format!("file-in{}", f.len())
        });
        ResponseTemplate::new(200).set_body_json(json!({"id": id, "object": "file"}))
    }
}

impl Respond for Create {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let id = self.0.creates.with(|c| {
            c.push(body);
            format!("batch_{}", c.len())
        });
        ResponseTemplate::new(200)
            .set_body_json(json!({"id": id, "object": "batch", "status": "validating"}))
    }
}

impl Respond for Read {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let id = request.url.path().rsplit('/').next().unwrap().to_owned();
        let done = self.0.completed.get();
        ResponseTemplate::new(200).set_body_json(json!({
            "id": id, "object": "batch",
            "status": if done { "completed" } else { "in_progress" },
            "output_file_id": done.then(|| format!("out-{id}")),
            "error_file_id": null,
        }))
    }
}

impl Respond for Content {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        // The lines in the reverse of the key order, so a reader that takes the first one is wrong.
        let lines: Vec<String> = self.0.answers.read(|answers| {
            answers
                .iter()
                .rev()
                .map(|(custom, text)| {
                    let mut body =
                        response("completed", vec![message_item(text)], &Usage::new(3, 2));
                    body["id"] = json!("resp_x");
                    json!({"id": "batch_req", "custom_id": custom,
                           "response": {"status_code": 200, "request_id": "r", "body": body},
                           "error": null})
                    .to_string()
                })
                .collect()
        });
        ResponseTemplate::new(200).set_body_string(lines.join("\n"))
    }
}

impl Respond for Cancel {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        self.0.cancels.with(|n| *n += 1);
        ResponseTemplate::new(200)
            .set_body_json(json!({"id": "batch_1", "object": "batch", "status": "cancelling"}))
    }
}

async fn provider() -> (MockServer, Arc<Provider>) {
    let server = MockServer::start().await;
    let p = Arc::new(Provider::default());
    Mock::given(method("POST"))
        .and(path("/v1/files"))
        .respond_with(Upload(p.clone()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/batches"))
        .respond_with(Create(p.clone()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"^/v1/batches/[^/]+/cancel$"))
        .respond_with(Cancel(p.clone()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/v1/batches/[^/]+$"))
        .respond_with(Read(p.clone()))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/v1/files/[^/]+/content$"))
        .respond_with(Content(p.clone()))
        .mount(&server)
        .await;
    (server, p)
}

/// A client that mixes: `window` and `max_lines`, and its credentials when given (the config's bearer
/// signs nothing).
fn client(
    server: &MockServer,
    credentials: Option<DynCredentials>,
    window: Duration,
    max_lines: usize,
) -> ResponsesClient {
    let client = ResponsesClient::new(ResponsesConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("k"),
    ))
    .unwrap()
    .with_batch(BatchOptions::default())
    .with_mixed_batches(MixOptions::new(window, max_lines));
    match credentials {
        Some(credentials) => client.with_credentials(credentials),
        None => client,
    }
}

fn signed(keys: &DynTurnKeys) -> DynCredentials {
    Arc::new(SignedRequests::new(
        Arc::new(InjectedRun::new()),
        Arc::clone(keys),
    ))
}

fn bulk(run: &str) -> ModelRequest {
    let mut req = ModelRequest::new(MODEL);
    req.messages = Arc::new(vec![Message::user_text(format!("summarise for {run}"))]);
    req.urgency = Urgency::Bulk;
    req.run = Some(run.to_owned());
    req
}

fn key(run: &str) -> JobKey {
    JobKey::for_call(run, 1)
}

fn scope(run: &str) -> JobScope {
    JobScope::new(MODEL, Some(run.to_owned()))
}

/// The bytes of the multipart part `name`.
fn part(body: &[u8], name: &str) -> Vec<u8> {
    let boundary_end = body.windows(2).position(|w| w == b"\r\n").unwrap();
    let boundary = body[..boundary_end].to_vec();
    let marker = format!("name=\"{name}\"");
    let at = body
        .windows(marker.len())
        .position(|w| w == marker.as_bytes())
        .unwrap();
    let start = at
        + body[at..]
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .unwrap()
        + 4;
    let mut end_marker = b"\r\n".to_vec();
    end_marker.extend(&boundary);
    let end = start
        + body[start..]
            .windows(end_marker.len())
            .position(|w| w == end_marker.as_slice())
            .unwrap();
    body[start..end].to_vec()
}

fn header(request: &Request, name: &str) -> Option<String> {
    request
        .headers
        .get(name)
        .map(|v| v.to_str().unwrap().to_owned())
}

/// Two runs submit at once.
async fn both(
    jobs: &dyn adam_model::ModelJobs,
    a: &str,
    b: &str,
) -> (Result<JobId, ModelError>, Result<JobId, ModelError>) {
    let (ka, kb) = (key(a), key(b));
    tokio::join!(jobs.submit(&ka, bulk(a)), jobs.submit(&kb, bulk(b)))
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// Two runs call within one window: one upload and one batch hold both lines; the manifest verifies
/// and each run's proof verifies for its own run and body; each run gets its own answer.
#[tokio::test]
async fn two_runs_share_one_upload_and_each_gets_its_own_answer() {
    let keys = <dyn TurnKeys>::ephemeral().unwrap();
    let set = keys.key_set().await.unwrap();
    let (server, provider) = provider().await;
    let client = client(
        &server,
        Some(signed(&keys)),
        Duration::from_millis(200),
        100,
    );
    let jobs = client.jobs().unwrap();

    let (a, b) = both(jobs, "run-a", "run-b").await;
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a, b);
    assert!(
        a.as_str().starts_with("batch:batch_1#") && b.as_str().starts_with("batch:batch_1#"),
        "{a} {b}"
    );
    assert_eq!(provider.files.get().len(), 1, "one upload");
    assert_eq!(provider.creates.get().len(), 1, "one batch");

    let seen = server.received_requests().await.unwrap();
    let upload = seen.iter().find(|r| r.url.path() == "/v1/files").unwrap();
    let jsonl = part(&upload.body, "file");
    let manifest = part(&upload.body, MANIFEST_PART);
    let verified = verify_upload(&jsonl, &manifest).unwrap();
    let runs: Vec<&str> = verified
        .manifest
        .lines
        .iter()
        .map(|l| l.run.as_str())
        .collect();
    assert_eq!(runs.len(), 2);
    assert!(runs.contains(&"run-a") && runs.contains(&"run-b"));

    // Each run authorised its own line: its proof verifies for its run, POST, the endpoint and its body.
    for (line, body) in verified.manifest.lines.iter().zip(&verified.bodies) {
        verify_request(
            &set,
            &line.proof.turn_signature,
            &ModelCall {
                run: &line.run,
                method: "POST",
                path: &verified.manifest.endpoint,
                query: None,
                body,
                prompt_nonce: None,
            },
            now(),
        )
        .unwrap_or_else(|e| panic!("{}: {e:?}", line.run));
        // ... and for no other run.
        let other = if line.run == "run-a" {
            "run-b"
        } else {
            "run-a"
        };
        assert!(
            verify_request(
                &set,
                &line.proof.turn_signature,
                &ModelCall {
                    run: other,
                    method: "POST",
                    path: &verified.manifest.endpoint,
                    query: None,
                    body,
                    prompt_nonce: None
                },
                now(),
            )
            .is_err()
        );
        let text = String::from_utf8_lossy(body);
        assert!(
            text.contains(&format!("summarise for {}", line.run)),
            "{text}"
        );
    }

    // The upload is signed (the batch-level signature) by one of the runs of the manifest, over the
    // whole multipart body; the create is bound to the manifest by its metadata and signed too.
    let uploader = header(upload, "x-run-id").unwrap();
    assert!(runs.contains(&uploader.as_str()));
    verify_request(
        &set,
        &header(upload, "turn-signature").unwrap(),
        &ModelCall {
            run: &uploader,
            method: "POST",
            path: "/v1/files",
            query: None,
            body: &upload.body,
            prompt_nonce: None,
        },
        now(),
    )
    .unwrap();
    let create = seen.iter().find(|r| r.url.path() == "/v1/batches").unwrap();
    let create_body: Value = serde_json::from_slice(&create.body).unwrap();
    assert_eq!(
        create_body["metadata"][MANIFEST_METADATA],
        json!(sha256_hex(&manifest))
    );
    assert_eq!(
        header(create, "x-run-id").as_deref(),
        Some(uploader.as_str())
    );
    verify_request(
        &set,
        &header(create, "turn-signature").unwrap(),
        &ModelCall {
            run: &uploader,
            method: "POST",
            path: "/v1/batches",
            query: None,
            body: &create.body,
            prompt_nonce: None,
        },
        now(),
    )
    .unwrap();

    // Each run polls with its own signature and reads its own line.
    provider.answers.with(|m| {
        m.insert(key("run-a").as_str().to_owned(), "answer-a".to_owned());
        m.insert(key("run-b").as_str().to_owned(), "answer-b".to_owned());
    });
    assert!(matches!(
        jobs.poll(&a, &scope("run-a")).await.unwrap(),
        JobPoll::Pending { .. }
    ));
    provider.completed.set(true);
    for (id, run, text) in [(&a, "run-a", "answer-a"), (&b, "run-b", "answer-b")] {
        match jobs.poll(id, &scope(run)).await.unwrap() {
            JobPoll::Done(response) => assert_eq!(response.message.text(), text),
            other => panic!("{run}: {other:?}"),
        }
    }
    let polls: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/v1/batches/batch_1")
        .map(|r| header(r, "x-run-id").unwrap())
        .collect();
    assert_eq!(
        polls,
        ["run-a", "run-a", "run-b"],
        "each poll is signed for its own run"
    );

    // A restart: a client that never saw the batch finds the line by the id the run journaled.
    let restarted = self::client(
        &server,
        Some(signed(&keys)),
        Duration::from_millis(200),
        100,
    );
    match restarted
        .jobs()
        .unwrap()
        .poll(&b, &scope("run-b"))
        .await
        .unwrap()
    {
        JobPoll::Done(response) => assert_eq!(response.message.text(), "answer-b"),
        other => panic!("{other:?}"),
    }
}

/// A run whose credentials sign nothing is not mixed: its call is its own one-run batch, with no
/// manifest and the id of a one-run batch.
#[tokio::test]
async fn a_run_with_no_signer_is_not_mixed() {
    let (server, provider) = provider().await;
    let client = client(&server, None, Duration::from_millis(200), 100);
    let jobs = client.jobs().unwrap();
    let (a, b) = both(jobs, "run-a", "run-b").await;
    for id in [a.unwrap(), b.unwrap()] {
        assert!(!id.as_str().contains('#'), "{id}");
    }
    let files = provider.files.get();
    assert_eq!(files.len(), 2, "one upload each");
    for file in &files {
        assert!(!String::from_utf8_lossy(file).contains(MANIFEST_PART));
    }
}

/// A signer that signs for every run but one, which it refuses.
struct Gate {
    inner: SignedRequests,
    denied: &'static str,
}

#[async_trait]
impl ModelCredentials for Gate {
    async fn headers(&self, call: CredentialRequest<'_>) -> Result<CredentialHeaders, ModelError> {
        if call.run == Some(self.denied) {
            return Err(ModelError::Auth(
                "the signer may not call for this run".to_owned(),
            ));
        }
        self.inner.headers(call).await
    }
}

/// A run the signer refuses is not put in the batch: its call fails with the refusal (it is not
/// dropped), nothing of it is uploaded, and the other run's call goes on, mixed or not.
#[tokio::test]
async fn a_run_the_signer_refuses_is_not_put_in_the_batch() {
    let keys = <dyn TurnKeys>::ephemeral().unwrap();
    let (server, provider) = provider().await;
    let credentials: DynCredentials = Arc::new(Gate {
        inner: SignedRequests::new(Arc::new(InjectedRun::new()), keys),
        denied: "run-denied",
    });
    let client = client(&server, Some(credentials), Duration::from_millis(150), 100);
    let jobs = client.jobs().unwrap();
    let (denied, ok) = both(jobs, "run-denied", "run-ok").await;
    let error = denied.expect_err("refused, not dropped");
    assert_eq!(error.class(), ErrorClass::Unauthenticated, "{error}");
    assert!(ok.unwrap().as_str().contains('#'));
    let files = provider.files.get();
    assert_eq!(files.len(), 1);
    let text = String::from_utf8_lossy(&files[0]).into_owned();
    assert!(
        text.contains("run-ok") && !text.contains("run-denied"),
        "{text}"
    );
}

/// The line cap closes a window at once, and a call that names no run is never mixed.
#[tokio::test]
async fn the_line_cap_closes_the_upload_at_once() {
    let keys = <dyn TurnKeys>::ephemeral().unwrap();
    let (server, provider) = provider().await;
    let client = client(&server, Some(signed(&keys)), Duration::from_secs(600), 2);
    let jobs = client.jobs().unwrap();
    let (a, b) = both(jobs, "run-a", "run-b").await;
    a.unwrap();
    b.unwrap();
    assert_eq!(provider.files.get().len(), 1);
    let mut no_run = bulk("x");
    no_run.run = None;
    let error = jobs
        .submit(&key("none"), no_run)
        .await
        .expect_err("a signer refuses a call with no run");
    assert_eq!(error.class(), ErrorClass::Invalid, "{error}");
    assert_eq!(provider.files.get().len(), 1, "nothing of it was uploaded");
}

/// One run's cancel leaves the other's batch and answer alone; the batch is cancelled at the provider
/// when the last line is.
#[tokio::test]
async fn one_runs_cancel_leaves_the_others_answer_intact() {
    let keys = <dyn TurnKeys>::ephemeral().unwrap();
    let (server, provider) = provider().await;
    let client = client(
        &server,
        Some(signed(&keys)),
        Duration::from_millis(150),
        100,
    );
    let jobs = client.jobs().unwrap();
    let (a, b) = both(jobs, "run-a", "run-b").await;
    let (a, b) = (a.unwrap(), b.unwrap());

    jobs.cancel(&a, &scope("run-a")).await.unwrap();
    jobs.cancel(&a, &scope("run-a")).await.unwrap();
    assert_eq!(provider.cancels.get(), 0, "run-b still waits on the batch");
    // A process that never saw the batch cannot know its other lines: it abandons, never cancels.
    let restarted = self::client(
        &server,
        Some(signed(&keys)),
        Duration::from_millis(150),
        100,
    );
    restarted
        .jobs()
        .unwrap()
        .cancel(&b, &scope("run-b"))
        .await
        .unwrap();
    assert_eq!(provider.cancels.get(), 0);

    provider.answers.with(|m| {
        m.insert(key("run-b").as_str().to_owned(), "answer-b".to_owned());
    });
    provider.completed.set(true);
    match jobs.poll(&b, &scope("run-b")).await.unwrap() {
        JobPoll::Done(response) => assert_eq!(response.message.text(), "answer-b"),
        other => panic!("{other:?}"),
    }
    jobs.cancel(&b, &scope("run-b")).await.unwrap();
    assert_eq!(
        provider.cancels.get(),
        1,
        "the last line cancelled: the batch is"
    );
}

/// A mixed id with a suffix that names no key is not found, and mixing is off until it is asked for.
#[tokio::test]
async fn a_bad_line_id_is_not_found_and_mixing_is_off_by_default() {
    let (server, _) = provider().await;
    let client = client(&server, None, Duration::from_millis(10), 10);
    let error = client
        .jobs()
        .unwrap()
        .poll(&JobId::new("batch:batch_1#!!"), &scope("run-a"))
        .await
        .expect_err("not a key");
    assert_eq!(error.class(), ErrorClass::NotFound);
    let plain = ResponsesClient::new(ResponsesConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("k"),
    ))
    .unwrap()
    .with_batch(BatchOptions::default());
    assert_eq!(plain.mix_options(), None);
    assert!(client.mix_options().is_some());
}
