//! OpenAI Batch as a job port, one run per batch (ADR 0098, slice D4): a call of urgency
//! [`Urgency::Bulk`](adam_model::Urgency::Bulk) is one line of a JSONL file, uploaded and run as a
//! batch with the `24h` window, at a discount, and the run parks until polling sees it end.
//!
//! The flow (*verified 2026-12-03*, see the crate README):
//!
//! * submit: `POST /files` (multipart, `purpose=batch`, one line), then `POST /batches`
//!   (`input_file_id`, `endpoint`, `completion_window: "24h"`, `metadata`). The job id is
//!   `batch:<batch id>`;
//! * poll: `GET /batches/{id}`: `validating`, `in_progress` and `finalizing` are pending; `completed`
//!   and `expired` read the output file, then the error file, with `GET /files/{id}/content`;
//!   `cancelling` and `cancelled` are cancelled; `failed` is the batch refused;
//! * cancel: `POST /batches/{id}/cancel`.
//!
//! Every one of those requests goes through the endpoint's credentials with its real method and URL,
//! bound to the run ([`HttpEndpoint::request_at`](adam_model_http::HttpEndpoint::request_at)), so
//! a request signature covers the upload, the create, each poll, each download and the cancel.

use adam_model::{
    JobId, JobKey, JobPoll, JobScope, Mechanism, MechanismSupport, ModelError, ModelRequest,
    Retention, Wire,
};
use adam_model_http::{Method, read_body};
use serde_json::{Value, json};

use crate::ResponsesClient;
use crate::background::{Ctx, unknown_job};
use crate::wire;

/// The prefix of a batch's job id: our own namespace in the journal, so a poll knows a batch from a
/// background response without asking the provider, and no gateway's id format matters.
const ID_PREFIX: &str = "batch:";

/// The only completion window the API has (*verified 2026-12-03*).
const WINDOW: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// The provider's caps of one batch (*verified 2026-12-03*): requests, and bytes of the input file.
const MAX_REQUESTS: u64 = 50_000;
const MAX_BYTES: u64 = 200 * 1024 * 1024;

/// How long OpenAI keeps a batch's output and error files by default (*verified 2026-12-03*).
const RETENTION_DAYS: u32 = 30;

/// The longest value of a batch's `metadata` (*verified 2026-12-03*).
const METADATA_VALUE_MAX: usize = 512;

/// The `metadata` member that carries the job key, beside the batch.
const KEY_METADATA: &str = "adam_custom_id";

/// How OpenAI Batch is used ([`ResponsesClient::with_batch`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchOptions {
    /// The endpoint a line posts to and the batch is created for: `/v1/responses`, with the `/v1`
    /// the API's reference gives it (*verified 2026-12-03*), whatever prefix the base URL has.
    pub endpoint: String,
}

impl Default for BatchOptions {
    fn default() -> Self {
        Self {
            endpoint: "/v1/responses".to_owned(),
        }
    }
}

/// What a client with batches turned on serves: [`Mechanism::Batch`], `24h`, on the Responses wire.
pub(crate) fn support() -> MechanismSupport {
    MechanismSupport::new(Mechanism::Batch)
        .with_window(WINDOW)
        .with_max_requests(MAX_REQUESTS)
        .with_max_bytes(MAX_BYTES)
        .on_wires([Wire::Responses])
        .retaining(Retention::Days(RETENTION_DAYS))
}

/// The provider's batch id inside `id`, when `id` is a batch job's.
pub(crate) fn batch_id(id: &JobId) -> Option<&str> {
    id.as_str().strip_prefix(ID_PREFIX)
}

/// The `multipart/form-data` body of an upload of `line` as a batch input file, and its boundary.
/// Built by hand so the exact bytes are the ones signed.
fn multipart(line: &[u8]) -> (Vec<u8>, String) {
    let mut boundary = String::from("adam-batch-boundary");
    while line
        .windows(boundary.len())
        .any(|window| window == boundary.as_bytes())
    {
        boundary.push('x');
    }
    let mut body = Vec::with_capacity(line.len() + 300);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"purpose\"\r\n\r\nbatch\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"batch.jsonl\"\r\n\
             Content-Type: application/jsonl\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(line);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (body, boundary)
}

fn json_body(bytes: &[u8]) -> Result<Value, ModelError> {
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
        .filter(|id| wire::valid_id(id))
        .map(str::to_owned)
        .ok_or_else(|| ModelError::protocol(format!("{what} came without a usable id")))
}

/// A file id out of a batch object, when it names one.
fn file_id(batch: &Value, member: &str) -> Result<Option<String>, ModelError> {
    match batch.get(member).and_then(Value::as_str) {
        None | Some("") => Ok(None),
        Some(id) if wire::valid_id(id) => Ok(Some(id.to_owned())),
        Some(_) => Err(ModelError::protocol(format!(
            "the batch's {member} is not a usable id"
        ))),
    }
}

/// What one line of an output or error file says.
enum Line {
    /// The request ran and answered with this status and body.
    Answered(u16, Value),
    /// The request did not run: the error object.
    Failed(Value),
}

/// What an `expired` batch's lines say of a request that did not run in time (*verified 2026-12-03*).
const EXPIRED_CODE: &str = "batch_expired";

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

/// The error of a batch-level failure (`status: failed`): the request was refused as a whole. A code
/// that names a limit is the provider's to lift, so it is `RateLimited`; every other is the
/// request's (*unverified*: the API lists no codes on the pages read).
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

impl ResponsesClient {
    /// Serve [`Urgency::Bulk`](adam_model::Urgency::Bulk) by OpenAI Batch, one run per batch, with
    /// `options`. **Off until this is called**: whether the gateway in front passes `/files` and
    /// `/batches` through (and a request signer accepts them) is the deployment's to know. A batch
    /// keeps its input and output files at OpenAI for 30 days by default
    /// ([`Retention::Days`]), and
    /// [`ModelClient::serves`](adam_model::ModelClient::serves) says so. Without it, a
    /// `Bulk` call is not served and runs one level more immediate, or is refused, by the
    /// deployment's urgency policy.
    #[must_use]
    pub fn with_batch(mut self, options: BatchOptions) -> Self {
        self.batch = Some(options);
        self
    }

    /// Whether batches are on, and how.
    #[must_use]
    pub fn batch_options(&self) -> Option<&BatchOptions> {
        self.batch.as_ref()
    }

    fn batch_for(&self, req: &ModelRequest) -> Result<&BatchOptions, ModelError> {
        self.batch.as_ref().ok_or_else(|| {
            ModelError::unsupported(format!(
                "this client does not serve batches (model {})",
                req.model
            ))
        })
    }

    /// The one line of the batch: `{"custom_id", "method", "url", "body"}` and a newline.
    fn batch_line(
        &self,
        key: &JobKey,
        options: &BatchOptions,
        req: &ModelRequest,
    ) -> Result<Vec<u8>, ModelError> {
        let body = wire::build_request(req, false, self.options_with(None))?;
        let body: Value = serde_json::from_slice(&body).map_err(|e| {
            ModelError::invalid_request("request is not serializable").with_source(e)
        })?;
        let mut line = serde_json::to_vec(&json!({
            "custom_id": key.as_str(),
            "method": "POST",
            "url": options.endpoint,
            "body": body,
        }))
        .map_err(|e| ModelError::invalid_request("request is not serializable").with_source(e))?;
        line.push(b'\n');
        Ok(line)
    }

    /// `POST /files` then `POST /batches`. Returns `batch:<id>`; never polls.
    pub(crate) async fn submit_batch(
        &self,
        key: &JobKey,
        req: ModelRequest,
    ) -> Result<JobId, ModelError> {
        let options = self.batch_for(&req)?;
        let line = self.batch_line(key, options, &req)?;
        if line.len() as u64 > MAX_BYTES {
            return Err(ModelError::invalid_request(
                "the request is over the 200 MB a batch file may hold",
            ));
        }
        let ctx = Ctx::of(&req);
        let (body, boundary) = multipart(&line);
        let uploaded = self
            .http
            .request_at(
                Method::Post,
                "/files",
                &format!("multipart/form-data; boundary={boundary}"),
                ctx.post_body(&body, false),
            )
            .await?;
        let uploaded = json_body(&read_body(uploaded).await?)?;
        let input = made_id(&uploaded, "the uploaded file")?;

        let mut create = json!({
            "input_file_id": input,
            "endpoint": options.endpoint,
            "completion_window": "24h",
        });
        if key.as_str().len() <= METADATA_VALUE_MAX {
            create["metadata"] = json!({ KEY_METADATA: key.as_str() });
        }
        let create = serde_json::to_vec(&create).map_err(|e| {
            ModelError::invalid_request("request is not serializable").with_source(e)
        })?;
        let created = self
            .http
            .request_at(
                Method::Post,
                "/batches",
                "application/json",
                ctx.post_body(&create, false),
            )
            .await
            .inspect_err(|e| {
                // The file stays at the provider for its retention: nothing here can delete it.
                tracing::warn!(error = %e, file = %input, "a batch was not created after its file was uploaded");
            })?;
        let created = json_body(&read_body(created).await?)?;
        let batch = made_id(&created, "the batch")?;
        Ok(JobId::new(format!("{ID_PREFIX}{batch}")))
    }

    async fn get_json(&self, ctx: &Ctx, path: &str) -> Result<Value, ModelError> {
        let response = self
            .http
            .request_at(Method::Get, path, "application/json", ctx.post(false))
            .await?;
        json_body(&read_body(response).await?)
    }

    async fn get_lines(&self, ctx: &Ctx, file: &str) -> Result<Vec<(String, Line)>, ModelError> {
        let response = self
            .http
            .request_at(
                Method::Get,
                &format!("/files/{file}/content"),
                "application/json",
                ctx.post(false),
            )
            .await?;
        let bytes = read_body(response).await?;
        parse_lines(&String::from_utf8_lossy(&bytes))
    }

    /// One `GET /batches/{id}`, and the files when it ended.
    pub(crate) async fn poll_batch(
        &self,
        job: &JobId,
        batch: &str,
        scope: &JobScope,
    ) -> Result<JobPoll, ModelError> {
        if !wire::valid_id(batch) {
            return Err(ModelError::not_found(format!("`{job}` is not a batch id")));
        }
        let ctx = Ctx::scoped(scope);
        let object = self
            .get_json(&ctx, &format!("/batches/{batch}"))
            .await
            .map_err(|e| unknown_job(e, job))?;
        match object.get("status").and_then(Value::as_str) {
            Some("validating" | "in_progress" | "finalizing") => {
                Ok(JobPoll::Pending { poll_after: None })
            }
            Some("cancelling" | "cancelled") => Ok(JobPoll::Cancelled),
            Some("failed") => Err(batch_failed(&object)),
            Some(status @ ("completed" | "expired")) => {
                self.batch_answer(&ctx, &object, status == "expired").await
            }
            other => Err(ModelError::protocol(format!(
                "the batch has an unknown status: {}",
                other.unwrap_or("none")
            ))),
        }
    }

    /// The outcome of the one line of an ended batch: its answer, its failure, or its expiry.
    async fn batch_answer(
        &self,
        ctx: &Ctx,
        batch: &Value,
        expired: bool,
    ) -> Result<JobPoll, ModelError> {
        let wanted = batch
            .pointer(&format!("/metadata/{KEY_METADATA}"))
            .and_then(Value::as_str);
        let mut lines = Vec::new();
        for member in ["output_file_id", "error_file_id"] {
            if let Some(file) = file_id(batch, member)? {
                lines.extend(self.get_lines(ctx, &file).await?);
            }
        }
        let mut ours = lines
            .into_iter()
            .filter(|(custom, _)| wanted.is_none_or(|w| w == custom));
        let line = match (ours.next(), ours.next()) {
            (Some((_, line)), None) => line,
            (None, _) if expired => return Ok(JobPoll::Expired),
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
        let model = ctx.model.as_str();
        match line {
            Line::Answered(200, body) => {
                let response = wire::parse_response(&body)?;
                Ok(JobPoll::Done(Box::new(self.stamped(response, model))))
            }
            Line::Answered(status, body) => Err(adam_model_http::from_http(
                reqwest::StatusCode::from_u16(status)
                    .unwrap_or(reqwest::StatusCode::INTERNAL_SERVER_ERROR),
                None,
                &body.to_string(),
            )),
            Line::Failed(error) => {
                if error.get("code").and_then(Value::as_str) == Some(EXPIRED_CODE) {
                    return Ok(JobPoll::Expired);
                }
                Err(adam_model_http::from_error_object(
                    &json!({ "error": error }),
                ))
            }
        }
    }

    /// One `POST /batches/{id}/cancel`. The batch goes `cancelling` for up to ten minutes, then
    /// `cancelled` (*verified 2026-12-03*); a batch that ended answers a refusal the provider words
    /// as it likes, which is not an error here when it is a conflict.
    pub(crate) async fn cancel_batch(
        &self,
        job: &JobId,
        batch: &str,
        scope: &JobScope,
    ) -> Result<(), ModelError> {
        if !wire::valid_id(batch) {
            return Err(ModelError::not_found(format!("`{job}` is not a batch id")));
        }
        let ctx = Ctx::scoped(scope);
        match self
            .http
            .request_at(
                Method::Post,
                &format!("/batches/{batch}/cancel"),
                "application/json",
                ctx.post(false),
            )
            .await
        {
            Ok(_) => Ok(()),
            Err(ModelError::InvalidRequest { message, .. }) if message.starts_with("HTTP 409") => {
                Ok(())
            }
            Err(e) => Err(unknown_job(e, job)),
        }
    }
}
