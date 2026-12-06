//! Conformance suite for [`adam_model::ModelClient`] wires ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)).
//!
//! Every wire of adam (chat completions, Responses, Messages) says the same things to the agent
//! loop in a different dialect. A wire's crate gives [`model_client_conformance!`] a function that
//! builds a [`WireFixture`]: how to make its client for a base URL, and what its provider's answer
//! looks like for each [`Answer`] the suite asks for. The generated tests run the client against a
//! local mock server and check what the loop relies on, whatever the dialect: text, streamed text
//! that equals the complete answer, a tool call that survives a round trip, usage with its cached
//! tokens, a refusal, the class of each failing status, and a request that is the same bytes when
//! it is built twice from the same input (the cache's prefix rule, ADR 0044).
//!
//! ```ignore
//! struct Chat;
//! impl adam_model_testkit::WireFixture for Chat { /* client, endpoint_path, completion, stream */ }
//! fn chat() -> Chat { Chat }
//! adam_model_testkit::model_client_conformance!(chat);
//! ```
//!
//! No case needs a database or the network: each starts its own mock server, so cases run in
//! parallel. The cases are also plain async functions in [`cases`], for a harness that does not
//! use the macro.

#![warn(missing_docs)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // a test kit asserts by unwrapping

use adam_cell::Cell;
use std::collections::VecDeque;

use adam_model::{DynModel, Usage};
use serde_json::Value;
use wiremock::{Request, Respond, ResponseTemplate};

pub use serde_json;
pub use wiremock;

/// What the provider answers, as the suite asks for it. A fixture renders each as its wire's
/// response (a JSON body for [`WireFixture::completion`], server-sent events for
/// [`WireFixture::stream`]).
///
/// Closed on purpose: a case the suite adds is an answer every wire must be able to render.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The model answers with `text` (streamed in the chunks of `chunks`, in order, which joined
    /// are `text`).
    Text {
        /// The whole answer.
        text: String,
        /// The answer cut in the pieces a stream sends it in.
        chunks: Vec<String>,
        /// What the call cost.
        usage: Usage,
    },
    /// The model asks for one tool to run.
    ToolCall {
        /// The id of the call, which the result is sent back under.
        id: String,
        /// The tool's name.
        name: String,
        /// The arguments, an object.
        arguments: Value,
        /// What the call cost.
        usage: Usage,
    },
    /// The model declines: the provider's content filter or safety stop ends the answer, with the
    /// words it said. The finish is [`adam_model::FinishReason::ContentFilter`].
    Refusal {
        /// What the model said.
        text: String,
        /// What the call cost.
        usage: Usage,
    },
}

/// The provider's HTTP answer: a status, a content type and a body.
#[derive(Debug, Clone)]
pub struct Reply {
    /// The status.
    pub status: u16,
    /// The `Content-Type` (`application/json`, `text/event-stream`).
    pub content_type: String,
    /// The body.
    pub body: String,
}

impl Reply {
    /// A `200` with a JSON body.
    #[must_use]
    pub fn json(body: &Value) -> Self {
        Self {
            status: 200,
            content_type: "application/json".to_owned(),
            body: body.to_string(),
        }
    }

    /// A `200` with server-sent events, each `data` already the event's payload; `event` names the
    /// event of each when the wire has names (Responses, Messages), else `None`.
    #[must_use]
    pub fn sse(events: &[(Option<&str>, String)]) -> Self {
        let mut body = String::new();
        for (name, data) in events {
            if let Some(name) = name {
                body.push_str("event: ");
                body.push_str(name);
                body.push('\n');
            }
            body.push_str("data: ");
            body.push_str(data);
            body.push_str("\n\n");
        }
        Self {
            status: 200,
            content_type: "text/event-stream".to_owned(),
            body,
        }
    }
}

/// One wire, as the suite needs it.
///
/// Implemented in the wire's crate, in its tests. The fixture knows the dialect; the suite knows
/// what the agent loop needs.
pub trait WireFixture: Send + Sync {
    /// The wire's client for the API at `base_url` (a mock server's, with `/v1`), with a key.
    fn client(&self, base_url: &str) -> DynModel;

    /// The path the wire posts to, under the base URL: `/chat/completions`.
    fn endpoint_path(&self) -> &str;

    /// The model alias the suite's requests name.
    fn model(&self) -> &str {
        "conformance-model"
    }

    /// The answer to a call that does not stream.
    fn completion(&self, answer: &Answer) -> Reply;

    /// The answer to a call that streams.
    fn stream(&self, answer: &Answer) -> Reply;
}

/// A mock that answers its calls from a queue, the last one for every call after.
struct Sequence(Cell<VecDeque<Reply>>);

impl Respond for Sequence {
    fn respond(&self, _request: &Request) -> ResponseTemplate {
        self.0.with(|queue| {
            let reply = if queue.len() > 1 {
                queue.pop_front()
            } else {
                queue.front().cloned()
            }
            .expect("a reply to give");
            ResponseTemplate::new(reply.status).set_body_raw(reply.body, &reply.content_type)
        })
    }
}

/// Generates one `#[tokio::test]` per case.
///
/// `$make` is a path to a function that returns the wire's [`WireFixture`]. The calling crate
/// needs `tokio` (with the `macros` and `rt` features) as a dev-dependency.
#[macro_export]
macro_rules! model_client_conformance {
    ($make:path) => {
        $crate::model_client_conformance!(@cases $make;
            a_text_answer,
            a_streamed_text_answer_equals_the_complete_one,
            a_tool_call_survives_a_round_trip,
            a_streamed_tool_call_equals_the_complete_one,
            usage_says_the_cached_tokens,
            a_refusal_is_its_text_and_a_content_filter_finish,
            a_streamed_refusal_is_its_text_and_a_content_filter_finish,
            each_failing_status_has_its_class,
            the_same_input_is_the_same_bytes,
            a_file_is_sent_by_id_or_refused_with_a_class,
        );
    };
    (@cases $make:path; $($case:ident),+ $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                $crate::cases::$case(&$make()).await;
            }
        )+
    };
}

/// The cases, as plain async functions for harnesses that do not use the macro.
pub mod cases {
    use adam_cell::Cell;
    use std::collections::{BTreeMap, VecDeque};
    use std::time::Duration;

    use adam_model::{
        Classify, ContentPart, ErrorClass, FileRef, FinishReason, Message, ModelDelta, ModelError,
        ModelRequest, ModelResponse, ToolChoice, ToolSpec, Usage,
    };
    use futures::StreamExt;
    use serde_json::json;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::{Answer, Reply, Sequence, WireFixture};
    use std::sync::Arc;

    /// The question every case asks.
    const QUESTION: &str = "what is the weather in Paris?";

    fn request(fixture: &dyn WireFixture) -> ModelRequest {
        let mut req = ModelRequest::new(fixture.model());
        req.system = Some("be brief".into());
        Arc::make_mut(&mut req.messages).push(Message::user_text(QUESTION));
        req.tools = vec![ToolSpec {
            name: "weather".into(),
            description: "Get the weather of a city".into(),
            parameters: json!({
                "type": "object",
                "properties": {"city": {"type": "string"}},
                "required": ["city"]
            }),
        }];
        req.tool_choice = ToolChoice::Auto;
        req.max_output_tokens = Some(256);
        req
    }

    /// A mock server that answers the wire's path with `replies`, one per call (the last one
    /// again for any call after), and the client of `fixture` on it.
    async fn serve(
        fixture: &dyn WireFixture,
        replies: Vec<Reply>,
    ) -> (MockServer, adam_model::DynModel) {
        let server = MockServer::start().await;
        let route = format!("/v1{}", fixture.endpoint_path());
        Mock::given(method("POST"))
            .and(path(route.as_str()))
            .respond_with(Sequence(Cell::new(VecDeque::from(replies))))
            .mount(&server)
            .await;
        let client = fixture.client(&format!("{}/v1", server.uri()));
        (server, client)
    }

    async fn bodies(server: &MockServer) -> Vec<Vec<u8>> {
        server
            .received_requests()
            .await
            .expect("the server records")
            .into_iter()
            .map(|request| request.body)
            .collect()
    }

    async fn streamed(client: &adam_model::DynModel, req: ModelRequest) -> (String, ModelResponse) {
        let mut stream = client.stream(req).await.expect("a stream");
        let mut text = String::new();
        let mut finished = None;
        while let Some(item) = stream.next().await {
            match item.expect("no error mid-stream") {
                ModelDelta::Text(piece) => text.push_str(&piece),
                ModelDelta::Finished(response) => finished = Some(response),
                _ => {}
            }
        }
        (text, finished.expect("the stream ends with `Finished`"))
    }

    fn text_answer() -> Answer {
        Answer::Text {
            text: "Sunny, 21 degrees.".into(),
            chunks: vec!["Sunny, ".into(), "21 ".into(), "degrees.".into()],
            usage: Usage::new(40, 6),
        }
    }

    fn tool_answer() -> Answer {
        Answer::ToolCall {
            id: "call_conformance_1".into(),
            name: "weather".into(),
            arguments: json!({"city": "Paris"}),
            usage: Usage::new(52, 11),
        }
    }

    /// A text answer: the text, the finish and the usage as the provider said them.
    pub async fn a_text_answer(fixture: &dyn WireFixture) {
        let (server, client) = serve(fixture, vec![fixture.completion(&text_answer())]).await;
        let response = client.complete(request(fixture)).await.unwrap();
        assert_eq!(response.message.text(), "Sunny, 21 degrees.");
        assert!(response.message.tool_calls().is_empty());
        assert_eq!(response.finish, FinishReason::Stop);
        assert_eq!(response.usage.input_tokens, 40);
        assert_eq!(response.usage.output_tokens, 6);
        assert_eq!(bodies(&server).await.len(), 1, "one call, no retries");
    }

    /// The pieces of a stream join to the complete answer, and its `Finished` is that answer.
    pub async fn a_streamed_text_answer_equals_the_complete_one(fixture: &dyn WireFixture) {
        let answer = text_answer();
        let (_complete_server, complete_client) =
            serve(fixture, vec![fixture.completion(&answer)]).await;
        let complete = complete_client.complete(request(fixture)).await.unwrap();
        let (_stream_server, stream_client) = serve(fixture, vec![fixture.stream(&answer)]).await;
        let (text, finished) = streamed(&stream_client, request(fixture)).await;
        assert_eq!(text, "Sunny, 21 degrees.", "the pieces, joined");
        assert_eq!(finished.message.text(), complete.message.text());
        assert_eq!(finished.finish, complete.finish);
        assert_eq!(finished.usage, complete.usage);
    }

    /// The model asks for a tool; the result goes back; the second request carries the call (its
    /// id, its name, its arguments) and its result, and the model answers. A wire that chains a
    /// request to the provider's copy of the conversation (`previous_response_id`) carries the
    /// result only: the question and the call are the provider's.
    pub async fn a_tool_call_survives_a_round_trip(fixture: &dyn WireFixture) {
        let replies = vec![
            fixture.completion(&tool_answer()),
            fixture.completion(&text_answer()),
        ];
        let (server, client) = serve(fixture, replies).await;
        let first = client.complete(request(fixture)).await.unwrap();
        assert_eq!(first.finish, FinishReason::ToolCalls);
        let calls = first.message.tool_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_conformance_1");
        assert_eq!(calls[0].name, "weather");
        assert_eq!(calls[0].arguments, json!({"city": "Paris"}));

        let mut second = request(fixture);
        Arc::make_mut(&mut second.messages).push(first.message.clone());
        Arc::make_mut(&mut second.messages)
            .push(Message::tool_result("call_conformance_1", "sunny, 21C"));
        let last = client.complete(second).await.unwrap();
        assert_eq!(last.message.text(), "Sunny, 21 degrees.");
        assert_eq!(last.finish, FinishReason::Stop);

        let sent = bodies(&server).await;
        assert_eq!(sent.len(), 2);
        let second_body = String::from_utf8(sent[1].clone()).expect("a JSON body");
        let chained = second_body.contains("\"previous_response_id\"");
        let needles: &[&str] = if chained {
            &["call_conformance_1", "sunny, 21C"]
        } else {
            &[
                QUESTION,
                "call_conformance_1",
                "weather",
                "Paris",
                "sunny, 21C",
            ]
        };
        for needle in needles {
            assert!(
                second_body.contains(needle),
                "the second request lacks `{needle}`: {second_body}"
            );
        }
    }

    /// A call that streams its arguments is the call a complete answer holds.
    pub async fn a_streamed_tool_call_equals_the_complete_one(fixture: &dyn WireFixture) {
        let answer = tool_answer();
        let (_complete_server, complete_client) =
            serve(fixture, vec![fixture.completion(&answer)]).await;
        let complete = complete_client.complete(request(fixture)).await.unwrap();
        let (_stream_server, stream_client) = serve(fixture, vec![fixture.stream(&answer)]).await;
        let (text, finished) = streamed(&stream_client, request(fixture)).await;
        assert!(text.is_empty(), "no text: {text}");
        assert_eq!(finished.finish, FinishReason::ToolCalls);
        let (a, b) = (finished.message.tool_calls(), complete.message.tool_calls());
        assert_eq!(a.len(), 1);
        assert_eq!((&a[0].id, &a[0].name), (&b[0].id, &b[0].name));
        assert_eq!(a[0].arguments, b[0].arguments);
        assert_eq!(finished.usage, complete.usage);
    }

    /// The cached part of the prompt is said, and is a part of the input, never an addition.
    pub async fn usage_says_the_cached_tokens(fixture: &dyn WireFixture) {
        for streaming in [false, true] {
            let answer = Answer::Text {
                text: "ok".into(),
                chunks: vec!["ok".into()],
                usage: Usage::new(1000, 7).with_cached_input_tokens(768),
            };
            let reply = if streaming {
                fixture.stream(&answer)
            } else {
                fixture.completion(&answer)
            };
            let (_server, client) = serve(fixture, vec![reply]).await;
            let usage = if streaming {
                streamed(&client, request(fixture)).await.1.usage
            } else {
                client.complete(request(fixture)).await.unwrap().usage
            };
            assert_eq!(usage.input_tokens, 1000, "streaming: {streaming}");
            assert_eq!(usage.output_tokens, 7, "streaming: {streaming}");
            assert_eq!(
                usage.cached_input_tokens,
                Some(768),
                "streaming: {streaming}"
            );
        }
    }

    fn refusal() -> Answer {
        Answer::Refusal {
            text: "I can't help with that.".into(),
            usage: Usage::new(30, 6),
        }
    }

    /// A refusal is the words the model said and a content-filter finish: not an error.
    pub async fn a_refusal_is_its_text_and_a_content_filter_finish(fixture: &dyn WireFixture) {
        let (_server, client) = serve(fixture, vec![fixture.completion(&refusal())]).await;
        let response = client.complete(request(fixture)).await.unwrap();
        assert_eq!(response.finish, FinishReason::ContentFilter);
        assert_eq!(response.message.text(), "I can't help with that.");
        assert!(response.message.tool_calls().is_empty());
    }

    /// The same, streamed.
    pub async fn a_streamed_refusal_is_its_text_and_a_content_filter_finish(
        fixture: &dyn WireFixture,
    ) {
        let (_server, client) = serve(fixture, vec![fixture.stream(&refusal())]).await;
        let (_, finished) = streamed(&client, request(fixture)).await;
        assert_eq!(finished.finish, FinishReason::ContentFilter);
        assert_eq!(finished.message.text(), "I can't help with that.");
    }

    fn failing(status: u16, retry_after: Option<&str>) -> ResponseTemplate {
        let template = ResponseTemplate::new(status).set_body_raw(
            json!({"error": {"message": "conformance failure", "type": "error"}}).to_string(),
            "application/json",
        );
        match retry_after {
            Some(seconds) => template.insert_header("retry-after", seconds),
            None => template,
        }
    }

    /// `429` is a rate limit with its wait, `5xx` is transient and retryable, `401` is the key and
    /// `400` is the request: each by class, never by wording; and the client retries none of them.
    pub async fn each_failing_status_has_its_class(fixture: &dyn WireFixture) {
        let table: [(u16, Option<&str>, ErrorClass, bool); 5] = [
            (429, Some("7"), ErrorClass::RateLimited, true),
            (500, None, ErrorClass::Transient, true),
            (503, None, ErrorClass::Transient, true),
            (401, None, ErrorClass::Unauthenticated, false),
            (400, None, ErrorClass::Invalid, false),
        ];
        for (status, retry_after, class, retryable) in table {
            let server = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path(format!("/v1{}", fixture.endpoint_path()).as_str()))
                .respond_with(failing(status, retry_after))
                .mount(&server)
                .await;
            let client = fixture.client(&format!("{}/v1", server.uri()));
            let error = client.complete(request(fixture)).await.unwrap_err();
            assert_eq!(error.class(), class, "status {status}: {error}");
            assert_eq!(error.is_retryable(), retryable, "status {status}");
            if status == 429 {
                assert!(
                    matches!(
                        error,
                        ModelError::RateLimited { retry_after: Some(wait) } if wait == Duration::from_secs(7)
                    ),
                    "{error:?}"
                );
            }
            // A stream refused before it starts is the same error.
            let refused = client.stream(request(fixture)).await.err();
            assert_eq!(
                refused.map(|e| e.class()),
                Some(class),
                "status {status}, streaming"
            );
            assert_eq!(
                bodies(&server).await.len(),
                2,
                "no retry of status {status}"
            );
        }
    }

    /// A file named by id is sent, with its id, or the request is refused with class `Invalid`
    /// and no call; it is never dropped. A wire that can send a file shows it in the body, one that
    /// cannot refuses the call and the stream alike, and neither retries.
    pub async fn a_file_is_sent_by_id_or_refused_with_a_class(fixture: &dyn WireFixture) {
        let with_file = || {
            let mut req = request(fixture);
            Arc::make_mut(&mut req.messages).push(Message::User {
                content: vec![
                    ContentPart::text("read this"),
                    ContentPart::File(FileRef::new("file-conformance-1", "application/pdf")),
                ],
            });
            req
        };
        let (server, client) = serve(fixture, vec![fixture.completion(&text_answer())]).await;
        let complete = client.complete(with_file()).await;
        let stream = client.stream(with_file()).await.map(|_| ());
        let sent = bodies(&server).await;
        match (complete, stream) {
            (Ok(_), Ok(())) => {
                assert_eq!(sent.len(), 2);
                for body in &sent {
                    assert!(
                        String::from_utf8_lossy(body).contains("file-conformance-1"),
                        "a wire that takes the call sends the file's id"
                    );
                }
            }
            (complete, stream) => {
                let error = complete.expect_err("a refused call is refused whole");
                assert_eq!(error.class(), ErrorClass::Invalid, "{error}");
                assert!(!error.is_retryable());
                assert!(
                    !error.to_string().contains("file-conformance-1"),
                    "an error never holds the id"
                );
                let refused = stream.expect_err("a refused stream is refused whole");
                assert_eq!(refused.class(), ErrorClass::Invalid, "{refused}");
                assert!(sent.is_empty(), "refused before any call: {}", sent.len());
            }
        }
    }

    /// The request is a pure function of its input: built twice, it is the same bytes (the prefix
    /// the provider's cache keys on, ADR 0044), however the maps inside it were filled.
    pub async fn the_same_input_is_the_same_bytes(fixture: &dyn WireFixture) {
        let reply = fixture.completion(&text_answer());
        let (server, client) = serve(fixture, vec![reply]).await;
        let build = |order: &[(&str, &str)]| {
            let mut req = request(fixture);
            req.metadata = order
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>();
            req
        };
        let one = build(&[("run_id", "r-1"), ("agent", "a")]);
        let two = build(&[("agent", "a"), ("run_id", "r-1")]);
        client.complete(one.clone()).await.unwrap();
        client.complete(one).await.unwrap();
        client.complete(two).await.unwrap();
        let sent = bodies(&server).await;
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[0], sent[1], "the same request, the same bytes");
        assert_eq!(sent[0], sent[2], "the same input, however it was built");
        assert!(
            !sent[0].is_empty() && String::from_utf8_lossy(&sent[0]).contains(QUESTION),
            "the request holds the question"
        );
    }
}

/// One job provider, as [`model_jobs_conformance!`] needs it.
///
/// Implemented in the adapter's crate, in its tests: it makes the client (over a mock of its
/// provider) and says how the provider ends a job, which only the provider's side can do.
#[async_trait::async_trait]
pub trait JobsFixture: Send + Sync {
    /// The client under test. Its [`jobs`](adam_model::ModelClient::jobs) must be `Some`.
    async fn client(&self) -> DynModel;

    /// The model alias the cases name.
    fn model(&self) -> &str {
        "conformance-model"
    }

    /// The urgency the cases submit at: the one the mechanism under test serves
    /// ([`Urgency::Deferred`](adam_model::Urgency::Deferred) by default, `Bulk` for a batch).
    fn urgency(&self) -> adam_model::Urgency {
        adam_model::Urgency::Deferred
    }

    /// An id of the shape the provider's jobs have, that it never issued: the unknown id the
    /// `NotFound` case polls and cancels.
    fn unknown_id(&self) -> adam_model::JobId {
        adam_model::JobId::new("resp_nobody")
    }

    /// Make the provider end the job `id` with `text` as the model's answer.
    async fn finish(&self, id: &adam_model::JobId, text: &str);
}

/// Generates one `#[tokio::test]` per case of the job port
/// ([`adam_model::ModelJobs`], ADR 0098 slice D3): a submit returns without waiting, a poll is
/// pending and then done, an unknown id is `NotFound`, a cancelled job polls as cancelled, a cancel
/// is idempotent, and a client that finds jobs by key finds the one it submitted.
///
/// `$make` is a path to a function that returns the adapter's [`JobsFixture`]. The calling crate
/// needs `tokio` (with `macros` and `rt`) as a dev-dependency.
#[macro_export]
macro_rules! model_jobs_conformance {
    ($make:path) => {
        $crate::model_jobs_conformance!(@cases $make;
            a_submit_returns_before_the_job_ends,
            a_job_is_pending_then_done_with_the_answer,
            an_unknown_job_is_not_found,
            a_cancelled_job_polls_as_cancelled,
            cancel_is_idempotent,
            a_job_is_found_by_its_key_when_the_client_says_it_can,
        );
    };
    (@cases $make:path; $($case:ident),+ $(,)?) => {
        $(
            #[tokio::test]
            async fn $case() {
                $crate::job_cases::$case(&$make()).await;
            }
        )+
    };
}

/// The cases of [`model_jobs_conformance!`], as plain async functions.
pub mod job_cases {
    use std::sync::Arc;
    use std::time::Duration;

    use adam_model::{
        Classify, ErrorClass, JobId, JobKey, JobPoll, JobScope, Message, ModelRequest,
    };

    use super::JobsFixture;

    fn request(fixture: &dyn JobsFixture) -> ModelRequest {
        let mut req = ModelRequest::new(fixture.model());
        req.urgency = fixture.urgency();
        req.run = Some("run-conformance".to_owned());
        Arc::make_mut(&mut req.messages).push(Message::user_text("take your time"));
        req
    }

    fn scope(fixture: &dyn JobsFixture) -> JobScope {
        JobScope::new(fixture.model(), Some("run-conformance".to_owned()))
    }

    /// A key no other case uses.
    fn key(case: &str) -> JobKey {
        JobKey::new(format!("run-conformance/model:{case}"))
    }

    async fn submitted(
        fixture: &dyn JobsFixture,
        client: &adam_model::DynModel,
        case: &str,
    ) -> JobId {
        let jobs = client.jobs().expect("the client serves jobs");
        jobs.submit(&key(case), request(fixture))
            .await
            .expect("a submit")
    }

    /// A submit returns the id as soon as the provider accepted the job: it does not wait for the
    /// answer, which the provider has not made.
    pub async fn a_submit_returns_before_the_job_ends(fixture: &dyn JobsFixture) {
        let client = fixture.client().await;
        let jobs = client.jobs().expect("the client serves jobs");
        let id = tokio::time::timeout(
            Duration::from_secs(5),
            jobs.submit(&key("returns"), request(fixture)),
        )
        .await
        .expect("a submit does not wait for the job")
        .expect("a submit");
        assert!(!id.as_str().is_empty(), "the provider's id is not empty");
    }

    /// A poll of a job that has not ended is pending; once the provider ends it, the poll is the
    /// answer the model gave.
    pub async fn a_job_is_pending_then_done_with_the_answer(fixture: &dyn JobsFixture) {
        let client = fixture.client().await;
        let jobs = client.jobs().expect("the client serves jobs");
        let id = submitted(fixture, &client, "done").await;
        let scope = scope(fixture);
        assert!(
            matches!(
                jobs.poll(&id, &scope).await.expect("a poll"),
                JobPoll::Pending { .. }
            ),
            "a job nobody ended is pending"
        );
        fixture.finish(&id, "the answer").await;
        match jobs.poll(&id, &scope).await.expect("a poll") {
            JobPoll::Done(response) => assert_eq!(response.message.text(), "the answer"),
            other => panic!("a finished job is done, not {other:?}"),
        }
    }

    /// An id the provider does not know is class `NotFound`, for a poll and for a cancel.
    pub async fn an_unknown_job_is_not_found(fixture: &dyn JobsFixture) {
        let client = fixture.client().await;
        let jobs = client.jobs().expect("the client serves jobs");
        let scope = scope(fixture);
        let nobody = fixture.unknown_id();
        let poll = jobs.poll(&nobody, &scope).await.expect_err("an unknown id");
        assert_eq!(poll.class(), ErrorClass::NotFound, "{poll}");
        let cancel = jobs
            .cancel(&nobody, &scope)
            .await
            .expect_err("an unknown id");
        assert_eq!(cancel.class(), ErrorClass::NotFound, "{cancel}");
    }

    /// After a cancel, a poll says the job was cancelled.
    pub async fn a_cancelled_job_polls_as_cancelled(fixture: &dyn JobsFixture) {
        let client = fixture.client().await;
        let jobs = client.jobs().expect("the client serves jobs");
        let id = submitted(fixture, &client, "cancelled").await;
        let scope = scope(fixture);
        jobs.cancel(&id, &scope).await.expect("a cancel");
        assert_eq!(
            jobs.poll(&id, &scope).await.expect("a poll"),
            JobPoll::Cancelled
        );
    }

    /// Cancelling twice is not an error, and the job stays cancelled.
    pub async fn cancel_is_idempotent(fixture: &dyn JobsFixture) {
        let client = fixture.client().await;
        let jobs = client.jobs().expect("the client serves jobs");
        let id = submitted(fixture, &client, "twice").await;
        let scope = scope(fixture);
        jobs.cancel(&id, &scope).await.expect("the first cancel");
        jobs.cancel(&id, &scope).await.expect("the second cancel");
        assert_eq!(
            jobs.poll(&id, &scope).await.expect("a poll"),
            JobPoll::Cancelled
        );
    }

    /// A client whose `serves` says a job is found by its key finds the job it submitted under
    /// that key, and none under another; any other client finds nothing.
    pub async fn a_job_is_found_by_its_key_when_the_client_says_it_can(fixture: &dyn JobsFixture) {
        let client = fixture.client().await;
        let jobs = client.jobs().expect("the client serves jobs");
        let scope = scope(fixture);
        let id = submitted(fixture, &client, "found").await;
        let lookup = client
            .serves(fixture.model())
            .all()
            .iter()
            .any(|s| s.lookup_by_key);
        let found = jobs.find(&key("found"), &scope).await.expect("a find");
        let other = jobs.find(&key("other"), &scope).await.expect("a find");
        assert_eq!(other, None, "no job was submitted under another key");
        if lookup {
            assert_eq!(found, Some(id), "the job submitted under the key");
        } else {
            assert_eq!(
                found, None,
                "a client that cannot look up by key finds nothing"
            );
        }
    }
}
