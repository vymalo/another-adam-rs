//! A cheaper service tier on the chat wire (ADR 0098, slice D7): off by default, `service_tier` in
//! the body of a deferred call only, an answer of "no capacity" retried within a budget and then
//! made again without the tier (a log line and a note), never billed, and told from an ordinary
//! rate limit. Against a local mock server; no provider is called.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;
use std::time::Duration;

use adam_cell::Cell;
use adam_model::{
    Classify, Downgrade, ErrorClass, Mechanism, Message, ModelClient, ModelDelta, ModelError,
    ModelRequest, Urgency, UrgencyNote, Usage, Wire,
};
use adam_model_openai::{OpenAiCompatible, OpenAiConfig, ServiceTier, TierBudget};
use futures::StreamExt;
use secrecy::SecretString;
use serde_json::{Value, json};
use tracing_subscriber::fmt::MakeWriter;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const NO_CAPACITY: &str = r#"{"error":{"message":"No capacity available for this tier, try again","type":"capacity"},"usage":{"prompt_tokens":999,"completion_tokens":999}}"#;
const RATE_LIMIT: &str =
    r#"{"error":{"message":"Rate limit exceeded: 60 requests per minute","type":"rate_limit"}}"#;

fn budget() -> TierBudget {
    TierBudget {
        retries: 2,
        backoff: Duration::from_millis(1),
        max_wait: Duration::from_millis(100),
        fall_back: true,
    }
}

fn plain(server: &MockServer) -> OpenAiCompatible {
    let config = OpenAiConfig::new(
        format!("{}/v1", server.uri()),
        SecretString::from("sk-test"),
    );
    OpenAiCompatible::new(config).expect("client")
}

fn tiered(server: &MockServer) -> OpenAiCompatible {
    plain(server)
        .with_service_tier(ServiceTier::Flex)
        .with_tier_budget(budget())
}

fn request(urgency: Urgency) -> ModelRequest {
    let mut req = ModelRequest::new("gw-model");
    Arc::make_mut(&mut req.messages).push(Message::user_text("hi"));
    req.urgency = urgency;
    req
}

fn has_tier(request: &Request) -> bool {
    request
        .body_json::<Value>()
        .is_ok_and(|b| b.get("service_tier").is_some())
}

fn answer() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "choices": [{"message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 20, "completion_tokens": 3}
    }))
}

fn stream_answer() -> ResponseTemplate {
    let mut body = String::new();
    for e in [
        r#"{"choices":[{"index":0,"delta":{"role":"assistant","content":"ok"}}]}"#,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
        r#"{"choices":[],"usage":{"prompt_tokens":20,"completion_tokens":3}}"#,
        "[DONE]",
    ] {
        body.push_str(&format!("data: {e}\n\n"));
    }
    ResponseTemplate::new(200).set_body_raw(body, "text/event-stream")
}

/// The tier answers `status` with `body` to every call that asks for it; a call that does not gets
/// `fallback`.
async fn tier_refuses(server: &MockServer, status: u16, body: &str, fallback: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(|r: &Request| has_tier(r))
        .respond_with(ResponseTemplate::new(status).set_body_string(body))
        .with_priority(1)
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(|r: &Request| !has_tier(r))
        .respond_with(fallback)
        .with_priority(2)
        .mount(server)
        .await;
}

async fn bodies(server: &MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .expect("recording")
        .iter()
        .map(|r| r.body_json().expect("json"))
        .collect()
}

#[derive(Clone, Default)]
struct Captured(Arc<Cell<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.with(|state| state.extend_from_slice(buf));
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Captured {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Capture what the current thread logs (a `#[tokio::test]` runs on one) at `WARN` and above.
fn capture() -> (Captured, tracing::subscriber::DefaultGuard) {
    let sink = Captured::default();
    let guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_writer(sink.clone())
            .with_max_level(tracing::Level::WARN)
            .finish(),
    );
    (sink, guard)
}

fn text(sink: &Captured) -> String {
    String::from_utf8(sink.0.get()).expect("utf-8")
}

fn dearer() -> UrgencyNote {
    UrgencyNote {
        asked: Urgency::Deferred,
        served: Urgency::Interactive,
        mechanism: Mechanism::Stream,
        cause: Downgrade::NoCapacity,
    }
}

#[tokio::test]
async fn with_no_tier_the_body_has_none_and_serves_has_no_tier() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(answer())
        .mount(&server)
        .await;
    let client = plain(&server);
    assert!(
        !client
            .serves("m")
            .all()
            .iter()
            .any(|s| s.mechanism == Mechanism::Tier)
    );
    assert!(!client.serves("m").serves(Urgency::Deferred));
    let resp = client.complete(request(Urgency::Deferred)).await.unwrap();
    assert_eq!(resp.usage, Usage::new(20, 3));
    assert_eq!(resp.usage.urgency, None, "it ran as it always ran");
    assert!(bodies(&server).await[0].get("service_tier").is_none());
}

#[tokio::test]
async fn with_a_tier_a_deferred_call_sends_it_and_serves_says_so() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(answer())
        .mount(&server)
        .await;
    let client = tiered(&server);
    let serves = client.serves("m");
    let support = serves.at(Urgency::Deferred).next().expect("a tier");
    assert_eq!(support.mechanism, Mechanism::Tier);
    assert_eq!(support.wires, vec![Wire::Chat]);
    assert!(!support.retention.keeps());
    assert_eq!(support.window, Some(Duration::from_secs(600)));
    assert!(serves.serves(Urgency::Interactive));
    assert!(!serves.serves(Urgency::Bulk));

    let resp = client.complete(request(Urgency::Deferred)).await.unwrap();
    assert_eq!(resp.usage.urgency, None, "served as asked: no note");
    assert_eq!(bodies(&server).await[0]["service_tier"], "flex");

    // The other word of the other provider.
    let spot = plain(&server).with_service_tier(ServiceTier::Spot);
    spot.complete(request(Urgency::Deferred)).await.unwrap();
    assert_eq!(bodies(&server).await[1]["service_tier"], "spot");
}

#[tokio::test]
async fn an_interactive_call_and_a_bulk_one_never_send_a_tier() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(answer())
        .mount(&server)
        .await;
    let client = tiered(&server);
    client
        .complete(request(Urgency::Interactive))
        .await
        .unwrap();
    client.complete(request(Urgency::Bulk)).await.unwrap();
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 2);
    assert!(
        sent.iter().all(|b| b.get("service_tier").is_none()),
        "{sent:?}"
    );
}

#[tokio::test]
async fn a_no_capacity_429_then_a_200_is_one_answer_and_only_the_200_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(429).set_body_string(NO_CAPACITY))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(answer())
        .with_priority(2)
        .mount(&server)
        .await;

    let (sink, _guard) = capture();
    let resp = tiered(&server)
        .complete(request(Urgency::Deferred))
        .await
        .unwrap();
    // The 429 body holds a usage of 999 tokens; none of it is in the report.
    assert_eq!(resp.usage, Usage::new(20, 3));
    assert_eq!(resp.usage.urgency, None, "the tier answered: as asked");
    assert_eq!(resp.message.text(), "ok");
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|b| b["service_tier"] == "flex"), "{sent:?}");
    assert!(
        !text(&sink).contains("more immediately"),
        "no fallback line when the tier answered: {}",
        text(&sink)
    );
}

#[tokio::test]
async fn a_spent_budget_makes_the_call_again_without_the_tier_with_the_line_and_the_note() {
    let server = MockServer::start().await;
    tier_refuses(&server, 429, NO_CAPACITY, answer()).await;
    let (sink, _guard) = capture();

    let resp = tiered(&server)
        .complete(request(Urgency::Deferred))
        .await
        .unwrap();

    // Three attempts at the tier (the first and two retries), then the ordinary request.
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 4, "{sent:?}");
    assert!(sent[..3].iter().all(|b| b["service_tier"] == "flex"));
    assert!(sent[3].get("service_tier").is_none(), "{:?}", sent[3]);
    // Only the call that ran is reported, and it says it was dearer than asked.
    assert_eq!(resp.usage.input_tokens, 20);
    assert_eq!(resp.usage.output_tokens, 3);
    assert_eq!(resp.usage.urgency, Some(dearer()));
    let line = text(&sink);
    for part in [
        "WARN",
        "adam_model::urgency",
        "asked=deferred",
        "served=interactive",
        "mechanism=stream",
        "cause=\"no_capacity\"",
    ] {
        assert!(line.contains(part), "{part} in {line}");
    }
}

#[tokio::test]
async fn a_503_is_no_capacity_for_a_spot_call() {
    let server = MockServer::start().await;
    tier_refuses(&server, 503, "service unavailable", answer()).await;
    let client = plain(&server)
        .with_service_tier(ServiceTier::Spot)
        .with_tier_budget(TierBudget {
            retries: 0,
            ..budget()
        });
    let resp = client.complete(request(Urgency::Deferred)).await.unwrap();
    assert_eq!(resp.usage.urgency, Some(dearer()));
    assert_eq!(
        bodies(&server).await.len(),
        2,
        "one tier attempt, one plain"
    );
}

#[tokio::test]
async fn an_ordinary_rate_limit_is_not_no_capacity() {
    let server = MockServer::start().await;
    tier_refuses(&server, 429, RATE_LIMIT, answer()).await;
    let err = tiered(&server)
        .complete(request(Urgency::Deferred))
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::RateLimited { .. }), "{err:?}");
    assert_eq!(err.class(), ErrorClass::RateLimited);
    assert_eq!(bodies(&server).await.len(), 1, "no retry, no fallback");
}

#[tokio::test]
async fn a_no_capacity_answer_is_transient_and_ends_the_call_when_the_fallback_is_off() {
    let server = MockServer::start().await;
    tier_refuses(&server, 429, NO_CAPACITY, answer()).await;
    let client = plain(&server)
        .with_service_tier(ServiceTier::Flex)
        .with_tier_budget(TierBudget {
            fall_back: false,
            ..budget()
        });
    let err = client
        .complete(request(Urgency::Deferred))
        .await
        .unwrap_err();
    assert!(matches!(err, ModelError::NoCapacity { .. }), "{err:?}");
    assert_eq!(err.class(), ErrorClass::Transient);
    assert!(err.is_retryable());
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 3, "the budget, and no plain request");
    assert!(sent.iter().all(|b| b["service_tier"] == "flex"));
}

#[tokio::test]
async fn a_stream_falls_back_the_same_way_and_its_last_delta_carries_the_note() {
    let server = MockServer::start().await;
    tier_refuses(&server, 429, NO_CAPACITY, stream_answer()).await;
    let stream = tiered(&server)
        .stream(request(Urgency::Deferred))
        .await
        .unwrap();
    let deltas: Vec<_> = stream.collect().await;
    let Some(Ok(ModelDelta::Finished(resp))) = deltas.last() else {
        panic!("a stream ends with Finished: {deltas:?}")
    };
    assert_eq!(resp.usage.input_tokens, 20);
    assert_eq!(resp.usage.urgency, Some(dearer()));
    let sent = bodies(&server).await;
    assert_eq!(sent.len(), 4);
    assert!(sent[3].get("service_tier").is_none());
    assert_eq!(sent[3]["stream"], true);
}
