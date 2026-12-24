//! Mapping of HTTP failures and in-band error objects onto [`ModelError`].

use std::time::{Duration, SystemTime};

use adam_model::{ModelError, ProblemType};
use reqwest::StatusCode;
use serde_json::Value;

/// How much of an unparseable error body is kept in the message.
const BODY_SNIPPET: usize = 500;

/// The error codes that say "no such stored response": adam-gateway's and OpenAI's.
const UNKNOWN_RESPONSE_CODES: [&str; 2] = ["response_not_found", "previous_response_not_found"];

/// Map a non-2xx response.
pub fn from_http(status: StatusCode, retry_after: Option<Duration>, body: &str) -> ModelError {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    // The model's own output was unusable (tool-call arguments that are not JSON): the same request
    // degenerates the same way, so this is final, and no upstream text is kept (a degenerate answer
    // can be tens of kilobytes of one character).
    if status.as_u16() >= 400
        && !matches!(status.as_u16(), 401 | 403 | 429)
        && is_output_invalid(parsed.as_ref(), body)
    {
        return ModelError::OutputInvalid;
    }
    let detail = clip(
        &parsed
            .as_ref()
            .and_then(error_message)
            .unwrap_or_else(|| snippet(body)),
        MAX_DETAIL,
    );
    let message = format!("HTTP {}: {detail}", status.as_u16());
    let context_length = parsed.as_ref().is_some_and(is_context_length) || {
        // Servers that do not send a structured code (vLLM, some gateways).
        let lower = detail.to_ascii_lowercase();
        lower.contains("maximum context length") || lower.contains("context_length_exceeded")
    };

    // A stored response the endpoint does not know (never issued, expired, deleted): the code of
    // adam-gateway (`response_not_found`, HTTP 404) and of OpenAI (`previous_response_not_found`,
    // *unverified* 2026-12-05: from memory of the API, not read from its reference). Waiting or
    // sending the same request again cures nothing, but a request that does not name the response
    // any more does.
    if matches!(status.as_u16(), 400 | 404)
        && parsed
            .as_ref()
            .and_then(|value| error_field(value, "code"))
            .is_some_and(|code| UNKNOWN_RESPONSE_CODES.contains(&code.as_str()))
    {
        return ModelError::not_found(message);
    }

    match status.as_u16() {
        401 | 403 => ModelError::Auth(message),
        429 => ModelError::ModelBusy { retry_after },
        408 => ModelError::transient(message),
        400 | 413 | 422 if context_length => ModelError::ContextLength(message),
        500..=599 => ModelError::transient(message),
        400..=499 => ModelError::invalid_request(message),
        // 1xx/3xx: redirects are not followed, so this is not an API answer.
        _ => ModelError::protocol(message),
    }
}

/// The gateway's refusal of a call to a person's own model that no wait and no other model cures
/// ([`ModelError::OwnKey`]): its key was refused by the provider, or the day's cap on it is reached. `None` for any other slug.
/// The message is the gateway's own sentence, cut; a body that has none gets a fixed one. It is read in every form a
/// refusal has ([`refusal_code`]): JSON, the stream's error item and the signed wire's answer.
#[must_use]
pub fn own_key_refusal(
    status: u16,
    slug: &str,
    content_type: Option<&str>,
    body: &[u8],
) -> Option<ModelError> {
    if slug != adam_model::OWN_KEY_REFUSED_SLUG && slug != adam_model::OWN_KEY_CAP_REACHED_SLUG {
        return None;
    }
    let message = refusal_message(content_type, body)
        .map(|m| clip(&m, MAX_DETAIL))
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| "Your own model key cannot be used right now.".to_owned());
    Some(ModelError::OwnKey {
        status,
        code: slug.to_owned(),
        message,
    })
}

/// Whether an answer of `status` with `body` says that a cheaper service tier has **no capacity**
/// (ADR 0098 slice D7), as against an ordinary rate limit.
///
/// * `503`: yes. Fireworks says spot "can return `429` or `503`" under high load (*verified
///   2026-12-03*, <https://docs.fireworks.ai/guides/large-workloads>).
/// * `429`: yes when the body speaks of capacity (the word `capacity`, in any letter case). Neither
///   DeepInfra nor Fireworks documents the body of that answer (*unverified* 2026-12-03:
///   <https://deepinfra.com/blog/flex-service-tier> says only that flex "waits up to 10 minutes for
///   available capacity" and then fails with a `429`), so this is a reading of the words and not of
///   a field. A `429` with any other body is an ordinary rate limit.
/// * Any other status: no.
#[must_use]
pub fn no_capacity(status: u16, body: &str) -> bool {
    match status {
        503 => true,
        429 => body.to_ascii_lowercase().contains("capacity"),
        _ => false,
    }
}

/// The longest slug a problem type is read as: a word of the gateway's vocabulary, not a sentence.
const MAX_SLUG: usize = 64;

/// Whether a `Content-Type` is `application/problem+json` (RFC 9457), whatever its parameters
/// and its case.
fn is_problem_json(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|value| value.split(';').next())
        .is_some_and(|essence| {
            essence
                .trim()
                .eq_ignore_ascii_case("application/problem+json")
        })
}

/// The problem type of a refusal (ADR 0067 decision 3), read from one of three bodies:
///
/// * a body whose `Content-Type` is `application/problem+json` (RFC 9457): its `type` member;
/// * any other JSON object with an `error` object, the shape of OpenAI's errors: `error.code`;
/// * the same with no `error.code`, the shape of Anthropic's errors: `error.details.error_code`.
///
/// What it returns:
///
/// * [`ProblemType::Absent`]: no such body, an empty body, no `type` or code (or a `null` one),
///   `about:blank`.
/// * [`ProblemType::Slug`]: the code, or the `type`'s last path segment
///   (`https://gw.example/problems/run_not_bound` is `run_not_bound`), when it is a word of at most
///   64 letters, digits, `_`, `-` and `.`.
/// * [`ProblemType::Unreadable`]: any other `type` or code (a `urn:`, a query, a fragment, a
///   trailing `/`, a member that is not a string), and a problem document that is not a JSON object.
///
/// The slug is the only part of a refusal's body an error keeps.
pub fn problem_type(content_type: Option<&str>, body: &str) -> ProblemType {
    if body.trim().is_empty() {
        return ProblemType::Absent;
    }
    if !is_problem_json(content_type) {
        return error_code(body);
    }
    let Ok(Value::Object(document)) = serde_json::from_str::<Value>(body) else {
        return ProblemType::Unreadable;
    };
    let kind = match document.get("type") {
        None => return ProblemType::Absent,
        Some(Value::String(kind)) => kind.trim(),
        Some(_) => return ProblemType::Unreadable,
    };
    if kind == "about:blank" {
        return ProblemType::Absent;
    }
    slug(kind.rsplit('/').next().unwrap_or(kind))
}

/// The refusal code of a gateway that refuses in one of two forms, or in the older JSON ones
/// ([`problem_type`]); the first of these that names a code wins:
///
/// * the `Error-Code` header, which the stream form of a refusal carries (the request's `Accept` named
///   `application/cbor-seq`; its body is the error item `[5, {class, retryable, message}]`, which holds no
///   code);
/// * a body on the signed wire's media type (`application/vnd.another.cose+cbor-seq`): item 0, the answer's
///   configuration, then the error item `{code, message, details: {error_code}}`; `details.error_code` is the
///   code, and `code` is read when it has none;
/// * [`problem_type`] over the text of the body.
///
/// The code is a slug as [`problem_type`] reads one: a word of at most 64 letters, digits, `_`, `-` and `.`;
/// anything else is [`ProblemType::Unreadable`]. Nothing else of the body is kept.
pub fn refusal_code(
    error_code_header: Option<&str>,
    content_type: Option<&str>,
    body: &[u8],
) -> ProblemType {
    if let Some(code) = error_code_header.map(str::trim).filter(|c| !c.is_empty()) {
        return slug(code);
    }
    if is_signed_wire(content_type) {
        return signed_wire_code(body);
    }
    problem_type(content_type, &String::from_utf8_lossy(body))
}

/// The sentence of a refusal, in the form its media type names.
fn refusal_message(content_type: Option<&str>, body: &[u8]) -> Option<String> {
    let item = if is_signed_wire(content_type) {
        signed_wire_error(body)?
    } else if is_media_type(content_type, "application/cbor-seq") {
        stream_error(body)?
    } else {
        return error_message(&serde_json::from_slice(body).ok()?);
    };
    member(&item, "message")?.into_text().ok()
}

fn is_signed_wire(content_type: Option<&str>) -> bool {
    is_media_type(content_type, "application/vnd.another.cose+cbor-seq")
}

fn is_media_type(content_type: Option<&str>, name: &str) -> bool {
    content_type
        .and_then(|value| value.split(';').next())
        .is_some_and(|essence| essence.trim().eq_ignore_ascii_case(name))
}

type Entries = Vec<(ciborium::Value, ciborium::Value)>;

fn member(entries: &Entries, name: &str) -> Option<ciborium::Value> {
    entries
        .iter()
        .find(|(key, _)| key.as_text() == Some(name))
        .map(|(_, value)| value.clone())
}

/// The map of the stream's error item, `[5, {class, retryable, message}]`.
fn stream_error(body: &[u8]) -> Option<Entries> {
    let item: ciborium::Value = ciborium::from_reader(body).ok()?;
    match <[ciborium::Value; 2]>::try_from(item.into_array().ok()?).ok()? {
        [kind, ciborium::Value::Map(error)] if kind == ciborium::Value::Integer(5.into()) => {
            Some(error)
        }
        _ => None,
    }
}

/// The error item of a signed-wire answer: the sequence's second item, after the answer's configuration.
fn signed_wire_error(body: &[u8]) -> Option<Entries> {
    let mut rest = body;
    ciborium::from_reader::<ciborium::Value, _>(&mut rest).ok()?;
    let error: ciborium::Value = ciborium::from_reader(&mut rest).ok()?;
    error.into_map().ok()
}

/// The code of the error item of a signed-wire answer.
fn signed_wire_code(body: &[u8]) -> ProblemType {
    use ciborium::Value;
    let Some(error) = signed_wire_error(body) else {
        return ProblemType::Absent;
    };
    let code = member(&error, "details")
        .and_then(|details| match details {
            Value::Map(details) => member(&details, "error_code"),
            _ => None,
        })
        .filter(|code| !code.is_null())
        .or_else(|| member(&error, "code"));
    match code {
        None | Some(Value::Null) => ProblemType::Absent,
        Some(Value::Text(code)) => slug(code.trim()),
        Some(_) => ProblemType::Unreadable,
    }
}

/// The code of an OpenAI-shaped (`error.code`) or Anthropic-shaped (`error.details.error_code`) error
/// body. A body of another shape has none.
fn error_code(body: &str) -> ProblemType {
    let Ok(Value::Object(document)) = serde_json::from_str::<Value>(body) else {
        return ProblemType::Absent;
    };
    let Some(Value::Object(error)) = document.get("error") else {
        return ProblemType::Absent;
    };
    let code = match error.get("code") {
        None | Some(Value::Null) => error
            .get("details")
            .and_then(|details| details.get("error_code")),
        code => code,
    };
    match code {
        None | Some(Value::Null) => ProblemType::Absent,
        Some(Value::String(code)) => slug(code.trim()),
        Some(_) => ProblemType::Unreadable,
    }
}

/// `word` as a slug, when it is one.
fn slug(word: &str) -> ProblemType {
    let is_word = !word.is_empty()
        && word.len() <= MAX_SLUG
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
    if is_word {
        ProblemType::Slug(word.to_owned())
    } else {
        ProblemType::Unreadable
    }
}

/// Map an error object delivered inside a 200 response or mid-stream, where
/// there is no status code to go by.
///
/// Such an object is the upstream model's, never the gateway's refusal: a gateway refuses before a
/// response streams, so a refusal is always an HTTP answer ([`from_http`]), and nothing here parks.
pub fn from_error_object(value: &Value) -> ModelError {
    let detail = error_message(value).unwrap_or_else(|| snippet(&value.to_string()));
    let message = format!("error in response body: {detail}");
    if is_context_length(value) {
        return ModelError::ContextLength(message);
    }
    match error_field(value, "type").or_else(|| error_field(value, "code")) {
        Some(t) if t.contains("rate_limit") => ModelError::RateLimited { retry_after: None },
        Some(t) if t.contains("invalid_request") || t.contains("authentication") => {
            ModelError::invalid_request(message)
        }
        // Anything else that fails after the request was accepted is treated
        // like a server-side failure.
        _ => ModelError::transient(message),
    }
}

/// Parse a `Retry-After` header: delay-seconds, or an HTTP-date. A number of seconds too large for
/// a `u64` is the longest wait there is, not none: the endpoint asked for a long one (a park clamps
/// it, `adam_model::MAX_PARK`).
pub fn parse_retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        return Some(Duration::from_secs(
            value.parse::<u64>().unwrap_or(u64::MAX),
        ));
    }
    let at = httpdate::parse_http_date(value).ok()?;
    Some(at.duration_since(now).unwrap_or(Duration::ZERO))
}

/// The wait a `429` asks for, from its headers, as [`ModelError::ModelBusy`] carries it: `Retry-After`
/// (seconds or an HTTP date, [`parse_retry_after`]); when it is absent or unreadable,
/// `RateLimit-Reset` (delta-seconds); failing that, the `reset=` parameter of the structured
/// `RateLimit` field. `None` when none of them says.
#[must_use]
pub fn busy_wait(
    retry_after: Option<&str>,
    ratelimit_reset: Option<&str>,
    ratelimit: Option<&str>,
    now: SystemTime,
) -> Option<Duration> {
    let seconds = |value: &str| {
        let value = value.trim();
        (!value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
            .then(|| Duration::from_secs(value.parse::<u64>().unwrap_or(u64::MAX)))
    };
    retry_after
        .and_then(|v| parse_retry_after(v, now))
        .or_else(|| ratelimit_reset.and_then(seconds))
        .or_else(|| {
            ratelimit?
                .split([',', ';'])
                .find_map(|part| part.trim().strip_prefix("reset="))
                .and_then(seconds)
        })
}

fn error_object(value: &Value) -> Option<&Value> {
    value
        .get("error")
        .filter(|e| e.is_object() || e.is_string())
}

fn error_message(value: &Value) -> Option<String> {
    match error_object(value)? {
        Value::String(s) => Some(s.clone()),
        obj => obj.get("message")?.as_str().map(str::to_owned),
    }
}

/// The most characters of an upstream's own words an error keeps: with the status and the framing of
/// the runtime it stays under the 300 characters an event may carry.
pub const MAX_DETAIL: usize = 160;

/// `text` cut to `max` characters, with `...` when it was cut, on a character boundary.
fn clip(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text.to_owned(),
    }
}

/// Whether an answer says the model's tool-call arguments are not valid JSON: the gateway's code
/// `model_output_invalid`, or llama.cpp's "Failed to parse tool call arguments as JSON".
fn is_output_invalid(parsed: Option<&Value>, body: &str) -> bool {
    if parsed
        .and_then(|value| error_field(value, "code"))
        .is_some_and(|code| code == adam_model::MODEL_OUTPUT_INVALID_SLUG)
    {
        return true;
    }
    let head = &body[..body.floor_char_boundary(body.len().min(4096))];
    head.to_ascii_lowercase()
        .contains("failed to parse tool call arguments")
}

/// A string-ish field (`code` may be a string or a number) of the error object.
fn error_field(value: &Value, name: &str) -> Option<String> {
    match error_object(value)?.get(name)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn is_context_length(value: &Value) -> bool {
    error_field(value, "code").is_some_and(|c| c == "context_length_exceeded")
}

fn snippet(body: &str) -> String {
    let body = body.trim();
    if body.is_empty() {
        return "(empty body)".into();
    }
    match body.char_indices().nth(BODY_SNIPPET) {
        Some((cut, _)) => format!("{}...", &body[..cut]),
        None => body.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn cbor(value: &ciborium::Value) -> Vec<u8> {
        let mut out = Vec::new();
        ciborium::into_writer(value, &mut out).unwrap();
        out
    }

    fn text(s: &str) -> ciborium::Value {
        ciborium::Value::Text(s.into())
    }

    const SIGNED_WIRE: &str = "application/vnd.another.cose+cbor-seq; v=1";

    /// The signed wire's refusal: the answer's configuration, then `{code, message, details: {error_code}}`.
    #[test]
    fn the_signed_wires_refusal_names_its_code_in_details() {
        use ciborium::Value;
        let mut body = cbor(&Value::Map(vec![(
            Value::Integer(2.into()),
            Value::Integer(1.into()),
        )]));
        body.extend(cbor(&Value::Map(vec![
            (text("code"), text("refused")),
            (text("message"), text("no")),
            (
                text("details"),
                Value::Map(vec![(text("error_code"), text("signature_refused"))]),
            ),
        ])));
        assert_eq!(
            refusal_code(None, Some(SIGNED_WIRE), &body),
            ProblemType::Slug("signature_refused".into())
        );
        // With no `details`, the `code` is the code.
        let mut body = cbor(&Value::Map(vec![]));
        body.extend(cbor(&Value::Map(vec![(text("code"), text("unavailable"))])));
        assert_eq!(
            refusal_code(None, Some(SIGNED_WIRE), &body),
            ProblemType::Slug("unavailable".into())
        );
        // A body that is not the sequence has no code, and a code that is no word cannot be read.
        assert_eq!(
            refusal_code(None, Some(SIGNED_WIRE), b"\xff\xff"),
            ProblemType::Absent
        );
        let mut body = cbor(&Value::Map(vec![]));
        body.extend(cbor(&Value::Map(vec![(
            text("details"),
            Value::Map(vec![(text("error_code"), text("not a word"))]),
        )])));
        assert_eq!(
            refusal_code(None, Some(SIGNED_WIRE), &body),
            ProblemType::Unreadable
        );
    }

    /// The stream form: the code is the `Error-Code` header, whatever the body is (the error item
    /// `[5, {class, retryable, message}]` holds none).
    #[test]
    fn the_stream_forms_refusal_names_its_code_in_the_error_code_header() {
        use ciborium::Value;
        let body = cbor(&Value::Array(vec![
            Value::Integer(5.into()),
            Value::Map(vec![
                (text("class"), text("refused")),
                (text("retryable"), Value::Bool(false)),
                (text("message"), text("no")),
            ]),
        ]));
        assert_eq!(
            refusal_code(
                Some("missing_identity"),
                Some("application/cbor-seq"),
                &body
            ),
            ProblemType::Slug("missing_identity".into())
        );
        assert_eq!(
            refusal_code(Some(" prompt_expired "), None, &body),
            ProblemType::Slug("prompt_expired".into())
        );
        // No header, no code: the item holds none.
        assert_eq!(
            refusal_code(None, Some("application/cbor-seq"), &body),
            ProblemType::Absent
        );
    }

    #[test]
    fn unusable_tool_call_arguments_are_final_and_keep_no_upstream_text() {
        // llama.cpp: a 500 whose message is the degenerate output itself.
        let junk = "\u{fe0f}".repeat(8000);
        let body = json!({"error": {"code": 500, "type": "server_error",
            "message": format!("Failed to parse tool call arguments as JSON: {junk}")}})
        .to_string();
        let error = map(500, &body);
        assert!(matches!(error, ModelError::OutputInvalid), "{error:?}");
        assert!(!adam_error::Classify::is_retryable(&error));
        let text = error.to_string();
        assert!(
            text.chars().count() <= 300 && !text.contains('\u{fe0f}'),
            "{text}"
        );
        // The gateway's own code, on any status.
        let gateway = r#"{"error":{"code":"model_output_invalid","message":"x"}}"#;
        assert!(matches!(map(502, gateway), ModelError::OutputInvalid));
        // A plain 500 is still a transient failure.
        assert!(matches!(
            map(500, r#"{"error":{"message":"boom"}}"#),
            ModelError::Transient { .. }
        ));
    }

    #[test]
    fn an_upstream_message_is_clipped_in_the_error() {
        let junk = "x".repeat(23_000);
        for body in [
            json!({"error": {"message": junk}}).to_string(),
            junk.clone(),
        ] {
            let text = map(500, &body).to_string();
            assert!(
                text.chars().count() <= 300,
                "{} characters",
                text.chars().count()
            );
        }
    }

    #[test]
    fn the_json_forms_are_still_read() {
        let gateway = br#"{"error":{"code":"over_limit"}}"#;
        assert_eq!(
            refusal_code(None, Some("application/json"), gateway),
            ProblemType::Slug("over_limit".into())
        );
    }

    fn map(status: u16, body: &str) -> ModelError {
        from_http(StatusCode::from_u16(status).unwrap(), None, body)
    }

    #[test]
    fn a_stored_response_the_endpoint_does_not_know_is_not_found() {
        let gateway = r#"{"error":{"type":"invalid_request_error","code":"response_not_found","message":"No response found with id 'resp_x'."}}"#;
        let openai = r#"{"error":{"type":"invalid_request_error","code":"previous_response_not_found","message":"Previous response with id 'resp_x' not found."}}"#;
        for (status, body) in [(404, gateway), (400, openai), (404, openai)] {
            let error = map(status, body);
            assert!(
                matches!(error, ModelError::NotFound { ref message } if message.starts_with(&format!("HTTP {status}"))),
                "{status} {body}: {error:?}"
            );
        }
        // Only that code, and only on a 400 or a 404: a route that is not there, or another
        // refusal, stays what it was.
        for (status, body) in [
            (404, "not found"),
            (
                404,
                r#"{"error":{"code":"model_not_found","message":"no model"}}"#,
            ),
            (500, gateway),
            (403, gateway),
        ] {
            assert!(
                !matches!(map(status, body), ModelError::NotFound { .. }),
                "{status} {body}"
            );
        }
    }

    #[test]
    fn a_tier_has_no_capacity_on_a_503_or_a_429_that_says_so() {
        assert!(no_capacity(503, ""));
        assert!(no_capacity(
            429,
            r#"{"error":{"message":"No capacity available for this model"}}"#
        ));
        assert!(no_capacity(429, "NO CAPACITY"));
        assert!(!no_capacity(
            429,
            r#"{"error":{"message":"Rate limit exceeded: 60 requests per minute"}}"#
        ));
        assert!(!no_capacity(429, ""));
        assert!(!no_capacity(500, "capacity"));
        assert!(!no_capacity(400, "capacity"));
    }

    #[test]
    fn status_mapping() {
        assert!(matches!(map(401, ""), ModelError::Auth(_)));
        assert!(matches!(map(403, ""), ModelError::Auth(_)));
        assert!(matches!(map(408, ""), ModelError::Transient { .. }));
        assert!(matches!(map(500, ""), ModelError::Transient { .. }));
        assert!(matches!(map(503, ""), ModelError::Transient { .. }));
        assert!(matches!(map(404, ""), ModelError::InvalidRequest { .. }));
        assert!(matches!(map(409, ""), ModelError::InvalidRequest { .. }));
        assert!(matches!(
            map(400, "nope"),
            ModelError::InvalidRequest { .. }
        ));
        assert!(matches!(
            map(413, "too big"),
            ModelError::InvalidRequest { .. }
        ));
        assert!(matches!(map(302, ""), ModelError::Protocol { .. }));
        assert!(matches!(
            from_http(
                StatusCode::TOO_MANY_REQUESTS,
                Some(Duration::from_secs(3)),
                ""
            ),
            ModelError::ModelBusy { retry_after: Some(d) } if d == Duration::from_secs(3)
        ));
        // No wait said: busy all the same, and the agent will not ask again.
        assert!(matches!(
            from_http(StatusCode::TOO_MANY_REQUESTS, None, ""),
            ModelError::ModelBusy { retry_after: None }
        ));
    }

    #[test]
    fn a_ratelimit_reset_is_the_wait_when_there_is_no_retry_after() {
        let now = SystemTime::UNIX_EPOCH;
        let wait = |retry: Option<&str>, reset: Option<&str>, structured: Option<&str>| {
            busy_wait(retry, reset, structured, now)
        };
        let secs = |n| Some(Duration::from_secs(n));
        assert_eq!(wait(Some("7"), Some("30"), None), secs(7));
        assert_eq!(wait(None, Some("30"), None), secs(30));
        assert_eq!(
            wait(None, None, Some("limit=10, remaining=0, reset=12")),
            secs(12)
        );
        assert_eq!(wait(None, Some("30"), Some("limit=10, reset=12")), secs(30));
        assert_eq!(wait(Some("soon"), Some("30"), None), secs(30));
        assert_eq!(wait(None, Some("later"), Some("limit=10")), None);
        assert_eq!(wait(None, None, None), None);
    }

    #[test]
    fn a_retry_after_date_is_the_wait_from_now() {
        let now = httpdate::parse_http_date("Wed, 21 Oct 2015 07:28:00 GMT").unwrap();
        assert_eq!(
            busy_wait(Some("Wed, 21 Oct 2015 07:28:09 GMT"), None, None, now),
            Some(Duration::from_secs(9))
        );
        // A date in the past is no wait, not no hint.
        assert_eq!(
            busy_wait(Some("Wed, 21 Oct 2015 07:27:00 GMT"), None, None, now),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn context_length_by_code_or_message() {
        let by_code = json!({"error": {"code": "context_length_exceeded", "message": "too long"}});
        assert!(matches!(
            map(400, &by_code.to_string()),
            ModelError::ContextLength(_)
        ));
        assert!(matches!(
            map(413, &by_code.to_string()),
            ModelError::ContextLength(_)
        ));
        let by_message = json!({"error": {"message": "This model's maximum context length is 8192 tokens", "code": null}});
        assert!(matches!(
            map(400, &by_message.to_string()),
            ModelError::ContextLength(_)
        ));
        // A 500 is still transient even if the words match.
        assert!(matches!(
            map(500, &by_code.to_string()),
            ModelError::Transient { .. }
        ));
    }

    #[test]
    fn message_comes_from_error_object_or_body() {
        let e = map(
            400,
            r#"{"error":{"message":"bad tool","type":"invalid_request_error"}}"#,
        );
        assert!(
            matches!(&e, ModelError::InvalidRequest { message, source: None } if message == "HTTP 400: bad tool"),
            "{e:?}"
        );
        let e = map(400, "plain text");
        assert!(
            matches!(&e, ModelError::InvalidRequest { message, source: None } if message == "HTTP 400: plain text"),
            "{e:?}"
        );
    }

    #[test]
    fn long_bodies_are_truncated() {
        let e = map(400, &"x".repeat(5000));
        let ModelError::InvalidRequest { message: m, .. } = e else {
            panic!()
        };
        assert!(m.len() < 600, "{}", m.len());
    }

    #[test]
    fn in_band_errors() {
        let v = json!({"error": {"message": "slow down", "type": "rate_limit_error"}});
        assert!(matches!(
            from_error_object(&v),
            ModelError::RateLimited { .. }
        ));
        let v = json!({"error": {"message": "x", "code": "context_length_exceeded"}});
        assert!(matches!(
            from_error_object(&v),
            ModelError::ContextLength(_)
        ));
        let v = json!({"error": {"message": "overloaded"}});
        assert!(matches!(
            from_error_object(&v),
            ModelError::Transient { .. }
        ));
        let v = json!({"error": {"message": "bad", "type": "invalid_request_error"}});
        assert!(matches!(
            from_error_object(&v),
            ModelError::InvalidRequest { .. }
        ));
    }

    #[test]
    fn a_problem_type_is_read_by_its_last_segment() {
        let read = |body: &str| problem_type(Some("application/problem+json"), body);
        let slug = |s: &str| ProblemType::Slug(s.to_owned());
        assert_eq!(
            read(r#"{"type":"https://gw.example/problems/run_not_bound","title":"x"}"#),
            slug("run_not_bound")
        );
        assert_eq!(
            read(r#"{"type":"/problems/over_limit"}"#),
            slug("over_limit")
        );
        assert_eq!(read(r#"{"type":"lease_expired"}"#), slug("lease_expired"));
        let at_cap = "a".repeat(MAX_SLUG);
        assert_eq!(read(&format!(r#"{{"type":"{at_cap}"}}"#)), slug(&at_cap));
        // No problem type: the status says it all.
        for absent in [
            "",
            "  ",
            r#"{"title":"no type"}"#,
            r#"{"type":"about:blank"}"#,
        ] {
            assert_eq!(read(absent), ProblemType::Absent, "{absent}");
        }
        // A type that is there and cannot be read: never taken for no type.
        let long = format!(r#"{{"type":"{}"}}"#, "a".repeat(MAX_SLUG + 1));
        for unreadable in [
            "not json",
            "[]",
            r#""run_not_bound""#,
            r#"{"type":7}"#,
            r#"{"type":null}"#,
            r#"{"type":""}"#,
            r#"{"type":"urn:gw:model_locked"}"#,
            r#"{"type":"https://gw.example/problems/model_locked?v=1"}"#,
            r#"{"type":"https://gw.example/problems#run_not_bound"}"#,
            r#"{"type":"https://gw.example/"}"#,
            r#"{"type":"/problems/over_limit/"}"#,
            r#"{"type":"two words"}"#,
            r#"{"type":"sk-live 0123"}"#,
            long.as_str(),
        ] {
            assert_eq!(read(unreadable), ProblemType::Unreadable, "{unreadable}");
        }
    }

    #[test]
    fn a_problem_document_is_told_by_its_content_type() {
        let body = r#"{"type":"over_limit"}"#;
        for yes in [
            "application/problem+json",
            "Application/Problem+JSON",
            "application/problem+json; charset=utf-8",
        ] {
            assert_eq!(
                problem_type(Some(yes), body),
                ProblemType::Slug("over_limit".into()),
                "{yes}"
            );
        }
        for no in [
            "application/json",
            "text/plain",
            "",
            "application/problem+xml",
        ] {
            // A `type` member is read only from a problem document.
            assert_eq!(problem_type(Some(no), body), ProblemType::Absent, "{no}");
            assert_eq!(
                problem_type(Some(no), "not json"),
                ProblemType::Absent,
                "{no}"
            );
        }
        assert_eq!(problem_type(None, body), ProblemType::Absent);
    }

    #[test]
    fn a_gateway_code_is_read_from_an_openai_or_anthropic_error_body() {
        let read = |body: &str| problem_type(Some("application/json"), body);
        let slug = |s: &str| ProblemType::Slug(s.to_owned());
        // The OpenAI shape: `error.code`.
        assert_eq!(
            read(
                r#"{"error":{"message":"too old","type":"permission_error","param":null,"code":"prompt_expired"}}"#
            ),
            slug("prompt_expired")
        );
        // The Anthropic shape: `error.details.error_code`.
        assert_eq!(
            read(
                r#"{"type":"error","error":{"type":"permission_error","message":"bad","details":{"error_code":"prompt_signature_invalid"}}}"#
            ),
            slug("prompt_signature_invalid")
        );
        // The same with no content type at all.
        assert_eq!(
            problem_type(None, r#"{"error":{"code":"prompt_signature_required"}}"#),
            slug("prompt_signature_required")
        );
        // No code: the status says it all.
        for absent in [
            "not json",
            "[]",
            r#"{"title":"no error"}"#,
            r#"{"error":"a string"}"#,
            r#"{"error":{"message":"no code"}}"#,
            r#"{"error":{"code":null,"message":"x"}}"#,
            r#"{"type":"error","error":{"type":"permission_error","message":"x"}}"#,
        ] {
            assert_eq!(read(absent), ProblemType::Absent, "{absent}");
        }
        // A code that is there and is no word: never taken for no code.
        for unreadable in [
            r#"{"error":{"code":401}}"#,
            r#"{"error":{"code":"two words"}}"#,
            r#"{"error":{"details":{"error_code":["x"]}}}"#,
        ] {
            assert_eq!(read(unreadable), ProblemType::Unreadable, "{unreadable}");
        }
    }

    #[test]
    fn retry_after_seconds_and_date() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        assert_eq!(parse_retry_after("3", now), Some(Duration::from_secs(3)));
        assert_eq!(
            parse_retry_after(" 120 ", now),
            Some(Duration::from_secs(120))
        );
        assert_eq!(parse_retry_after("soon", now), None);
        assert_eq!(parse_retry_after("-5", now), None);
        assert_eq!(parse_retry_after("1.5", now), None);
        // Too large for a u64: the longest wait, not none.
        assert_eq!(
            parse_retry_after("99999999999999999999999999", now),
            Some(Duration::from_secs(u64::MAX))
        );
        assert_eq!(
            parse_retry_after(&u64::MAX.to_string(), now),
            Some(Duration::from_secs(u64::MAX))
        );
        assert!(
            parse_retry_after("Fri, 31 Dec 9999 23:59:59 GMT", now)
                .is_some_and(|d| d > Duration::from_secs(200 * 365 * 24 * 3600)),
            "a date far ahead is a long wait"
        );
        assert_eq!(parse_retry_after("", now), None);
        // 2001-09-09T01:46:40Z is exactly 1_000_000_000; ten seconds later:
        assert_eq!(
            parse_retry_after("Sun, 09 Sep 2001 01:46:50 GMT", now),
            Some(Duration::from_secs(10))
        );
        // A date in the past means "now".
        assert_eq!(
            parse_retry_after("Sun, 09 Sep 2001 01:46:30 GMT", now),
            Some(Duration::ZERO)
        );
    }
}
