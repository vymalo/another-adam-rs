//! The wire-independent half of a provider batch (ADR 0098, slices D4 and D12): the `/files` and
//! `/batches` flow that OpenAI's Batch API and the providers that copy it (DeepInfra) share. A wire
//! crate builds the line (its own request body) and reads the answer (its own response); this module
//! does the rest: the multipart upload (built by hand, so the bytes sent are the bytes a signer
//! saw), the create, one poll, the output and error files, the line picked by `custom_id`, the status
//! mapping, the ids checked as path segments, and the cancel.
//!
//! Facts: *verified 2026-12-03* against OpenAI's Batch guide for the flow and the caps; DeepInfra's
//! chat batch uses the same objects per its profile in `adam-model` (*unverified* here by a live
//! call).

use std::time::Duration;

use adam_model::{Mechanism, MechanismSupport, ModelError, Retention, Wire};
use serde_json::{Value, json};

use crate::{Method, Post, read_body};

/// The only completion window the API has.
pub const WINDOW: Duration = Duration::from_secs(24 * 3600);
/// The provider's cap of requests of one batch.
pub const MAX_REQUESTS: u64 = 50_000;
/// The provider's cap of bytes of the input file.
pub const MAX_BYTES: u64 = 200 * 1024 * 1024;
/// How long the provider keeps a batch's output and error files by default.
pub const RETENTION_DAYS: u32 = 30;
/// The longest value of a batch's `metadata`.
pub const METADATA_VALUE_MAX: usize = 512;
/// The `metadata` member that carries the job key, beside the batch.
pub const KEY_METADATA: &str = "adam_custom_id";
/// What an `expired` batch's lines say of a request that did not run in time.
pub const EXPIRED_CODE: &str = "batch_expired";

/// What a client with batches on serves on `wire`: [`Mechanism::Batch`], `24h`, the caps above.
#[must_use]
pub fn support(wire: Wire) -> MechanismSupport {
    MechanismSupport::new(Mechanism::Batch)
        .with_window(WINDOW)
        .with_max_requests(MAX_REQUESTS)
        .with_max_bytes(MAX_BYTES)
        .on_wires([wire])
        .retaining(Retention::Days(RETENTION_DAYS))
}

/// Whether `id` is safe to put in a URL path as a provider's id.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A body read as JSON: a cut body is transient, another is a protocol error.
///
/// # Errors
///
/// A classed [`ModelError`].
pub fn json_body(bytes: &[u8]) -> Result<Value, ModelError> {
    serde_json::from_slice(bytes).map_err(|e| {
        if e.is_eof() {
            ModelError::transient("response body ended early").with_source(e)
        } else {
            ModelError::protocol("response is not JSON").with_source(e)
        }
    })
}

/// The `id` of an object the API made, checked as a path segment.
fn made_id(value: &Value, what: &str) -> Result<String, ModelError> {
    value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| valid_id(id))
        .map(str::to_owned)
        .ok_or_else(|| ModelError::protocol(format!("{what} came without a usable id")))
}

fn file_id(batch: &Value, member: &str) -> Result<Option<String>, ModelError> {
    match batch.get(member).and_then(Value::as_str) {
        None | Some("") => Ok(None),
        Some(id) if valid_id(id) => Ok(Some(id.to_owned())),
        Some(_) => Err(ModelError::protocol(format!(
            "the batch's {member} is not a usable id"
        ))),
    }
}

/// The `multipart/form-data` body of an upload of `line` as a batch input file, and its boundary,
/// with a named extra part (a mixed batch's manifest) before the file.
#[must_use]
pub fn multipart(line: &[u8], manifest: Option<(&str, &[u8])>) -> (Vec<u8>, String) {
    let manifest_bytes = manifest.map(|(_, bytes)| bytes);
    let mut boundary = String::from("adam-batch-boundary");
    while [Some(line), manifest_bytes]
        .into_iter()
        .flatten()
        .any(|part| {
            part.windows(boundary.len())
                .any(|w| w == boundary.as_bytes())
        })
    {
        boundary.push('x');
    }
    let mut body = Vec::with_capacity(line.len() + manifest_bytes.map_or(0, <[u8]>::len) + 400);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"purpose\"\r\n\r\nbatch\r\n"
        )
        .as_bytes(),
    );
    if let Some((name, manifest)) = manifest {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"manifest.json\"\r\n\
                 Content-Type: application/json\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(manifest);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"batch.jsonl\"\r\n\
             Content-Type: application/jsonl\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(line);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (body, boundary)
}

/// One batch line: `{"custom_id", "method": "POST", "url", "body"}` and a newline.
///
/// # Errors
///
/// [`ModelError::InvalidRequest`] when the line is not serializable.
pub fn line(custom_id: &str, url: &str, body: &Value) -> Result<Vec<u8>, ModelError> {
    let mut line = serde_json::to_vec(&json!({
        "custom_id": custom_id,
        "method": "POST",
        "url": url,
        "body": body,
    }))
    .map_err(|e| ModelError::invalid_request("request is not serializable").with_source(e))?;
    line.push(b'\n');
    Ok(line)
}

/// `POST /files` of `jsonl` (and the manifest of a mixed batch, if any). Returns the file id.
/// `post` is the call's identity (model, run, headers); its body is replaced by the upload.
///
/// # Errors
///
/// A classed [`ModelError`].
pub async fn upload(
    http: &crate::HttpEndpoint,
    post: Post<'_>,
    jsonl: &[u8],
    manifest: Option<(&str, &[u8])>,
) -> Result<String, ModelError> {
    let (body, boundary) = multipart(jsonl, manifest);
    let uploaded = http
        .request_at(
            Method::Post,
            "/files",
            &format!("multipart/form-data; boundary={boundary}"),
            Post {
                body: &body,
                streaming: false,
                ..post
            },
        )
        .await?;
    made_id(
        &json_body(&read_body(uploaded).await?)?,
        "the uploaded file",
    )
}

/// `POST /batches` for the uploaded file `input`, on `endpoint`, with the `24h` window and one
/// `metadata` member when given. Returns the batch id.
///
/// # Errors
///
/// A classed [`ModelError`].
pub async fn create(
    http: &crate::HttpEndpoint,
    post: Post<'_>,
    input: &str,
    endpoint: &str,
    metadata: Option<(&str, &str)>,
) -> Result<String, ModelError> {
    let mut create = json!({
        "input_file_id": input,
        "endpoint": endpoint,
        "completion_window": "24h",
    });
    if let Some((key, value)) = metadata {
        create["metadata"] = json!({ key: value });
    }
    let create = serde_json::to_vec(&create)
        .map_err(|e| ModelError::invalid_request("request is not serializable").with_source(e))?;
    let created = http
        .request_at(
            Method::Post,
            "/batches",
            "application/json",
            Post {
                body: &create,
                streaming: false,
                ..post
            },
        )
        .await?;
    made_id(&json_body(&read_body(created).await?)?, "the batch")
}

/// One `GET path`, read as JSON.
///
/// # Errors
///
/// A classed [`ModelError`].
pub async fn get_json(
    http: &crate::HttpEndpoint,
    post: Post<'_>,
    path: &str,
) -> Result<Value, ModelError> {
    let response = http
        .request_at(
            Method::Get,
            path,
            "application/json",
            Post {
                body: &[],
                streaming: false,
                ..post
            },
        )
        .await?;
    json_body(&read_body(response).await?)
}

/// What the status of a batch says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// `validating`, `in_progress` or `finalizing`.
    Pending,
    /// `cancelling` or `cancelled`.
    Cancelled,
    /// `completed`, or `expired` (some lines may not have run).
    Ended {
        /// The window ran out.
        expired: bool,
    },
}

/// The state of the batch object `batch`; a `failed` batch is the error of its refusal.
///
/// # Errors
///
/// The batch's refusal, or a protocol error for a status never heard of.
pub fn state(batch: &Value) -> Result<State, ModelError> {
    match batch.get("status").and_then(Value::as_str) {
        Some("validating" | "in_progress" | "finalizing") => Ok(State::Pending),
        Some("cancelling" | "cancelled") => Ok(State::Cancelled),
        Some("failed") => Err(batch_failed(batch)),
        Some("completed") => Ok(State::Ended { expired: false }),
        Some("expired") => Ok(State::Ended { expired: true }),
        other => Err(ModelError::protocol(format!(
            "the batch has an unknown status: {}",
            other.unwrap_or("none")
        ))),
    }
}

/// The error of a batch-level failure (`status: failed`): a code that names a limit is the
/// provider's to lift (`RateLimited`); every other is the request's (*unverified*: no codes listed).
fn batch_failed(batch: &Value) -> ModelError {
    let first = batch.pointer("/errors/data/0");
    let code = first
        .and_then(|e| e.get("code"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let message = first
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("the batch was refused");
    if code.contains("limit") {
        ModelError::RateLimited { retry_after: None }
    } else {
        ModelError::invalid_request(format!("the batch failed ({code}): {message}"))
    }
}

enum Line {
    Answered(u16, Value),
    Failed(Value),
}

fn parse_lines(text: &str) -> Result<Vec<(String, Line)>, ModelError> {
    let mut lines = Vec::new();
    for raw in text.lines().filter(|l| !l.trim().is_empty()) {
        let value = json_body(raw.as_bytes())?;
        let custom = value
            .get("custom_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let error = value.get("error").filter(|e| !e.is_null());
        let response = value.get("response").filter(|r| !r.is_null());
        let line = match (response, error) {
            (Some(response), None) => {
                let status = response
                    .get("status_code")
                    .and_then(Value::as_u64)
                    .and_then(|s| u16::try_from(s).ok())
                    .ok_or_else(|| ModelError::protocol("a batch line has no status code"))?;
                Line::Answered(status, response.get("body").cloned().unwrap_or(Value::Null))
            }
            (_, Some(error)) => Line::Failed(error.clone()),
            (None, None) => {
                return Err(ModelError::protocol(
                    "a batch line has neither a response nor an error",
                ));
            }
        };
        lines.push((custom, line));
    }
    Ok(lines)
}

/// What an ended batch says of one request.
#[derive(Debug)]
pub enum Outcome {
    /// The request ran and answered `200` with this `response.body`: the wire reads it.
    Answer(Value),
    /// The request did not run in time (the batch expired, or its line says so).
    Expired,
}

/// The outcome of the one line of an ended batch: `wanted` is the line's `custom_id` (a mixed
/// batch's job id names it), else the key kept in the batch's `metadata`. Reads the output file,
/// then the error file; a line that answered with another status, or failed, is its classed error.
///
/// # Errors
///
/// The line's own failure, or a protocol error when the batch holds no line, or several, for it.
pub async fn outcome(
    http: &crate::HttpEndpoint,
    post: Post<'_>,
    batch: &Value,
    expired: bool,
    wanted: Option<&str>,
) -> Result<Outcome, ModelError> {
    let wanted = wanted.or_else(|| {
        batch
            .pointer(&format!("/metadata/{KEY_METADATA}"))
            .and_then(Value::as_str)
    });
    let mut lines = Vec::new();
    for member in ["output_file_id", "error_file_id"] {
        if let Some(file) = file_id(batch, member)? {
            let response = http
                .request_at(
                    Method::Get,
                    &format!("/files/{file}/content"),
                    "application/json",
                    Post {
                        body: &[],
                        streaming: false,
                        ..post
                    },
                )
                .await?;
            let bytes = read_body(response).await?;
            lines.extend(parse_lines(&String::from_utf8_lossy(&bytes))?);
        }
    }
    let mut ours = lines
        .into_iter()
        .filter(|(custom, _)| wanted.is_none_or(|w| w == custom));
    let line = match (ours.next(), ours.next()) {
        (Some((_, line)), None) => line,
        (None, _) if expired => return Ok(Outcome::Expired),
        (None, _) => {
            return Err(ModelError::protocol(
                "the batch ended without a line for its request",
            ));
        }
        (Some(_), Some(_)) => {
            return Err(ModelError::protocol(
                "the batch holds more than one line for its request",
            ));
        }
    };
    match line {
        Line::Answered(200, body) => Ok(Outcome::Answer(body)),
        Line::Answered(status, body) => Err(crate::from_http(
            reqwest::StatusCode::from_u16(status)
                .unwrap_or(reqwest::StatusCode::INTERNAL_SERVER_ERROR),
            None,
            &body.to_string(),
        )),
        Line::Failed(error) => {
            if error.get("code").and_then(Value::as_str) == Some(EXPIRED_CODE) {
                return Ok(Outcome::Expired);
            }
            Err(crate::from_error_object(&json!({ "error": error })))
        }
    }
}

/// One `POST /batches/{batch}/cancel`. A batch that ended answers a conflict (`409`), which is not
/// an error here.
///
/// # Errors
///
/// A classed [`ModelError`].
pub async fn cancel(
    http: &crate::HttpEndpoint,
    post: Post<'_>,
    batch: &str,
) -> Result<(), ModelError> {
    match http
        .request_at(
            Method::Post,
            &format!("/batches/{batch}/cancel"),
            "application/json",
            Post {
                body: &[],
                streaming: false,
                ..post
            },
        )
        .await
    {
        Ok(_) => Ok(()),
        Err(ModelError::InvalidRequest { message, .. }) if message.starts_with("HTTP 409") => {
            Ok(())
        }
        Err(e) => Err(e),
    }
}
