//! The Message Batches API as a job port (ADR 0098, slice D5): a call of urgency
//! [`Urgency::Bulk`](adam_model::Urgency::Bulk) is **one request in one batch**, polled by the id of
//! the batch until it ends, then read from the batch's results.
//!
//! The flow, as the batch processing page and the API reference say it (*verified 2026-12-03*, see
//! the crate README):
//!
//! * submit: `POST /v1/messages/batches` with `{"requests": [{"custom_id", "params"}]}`, where
//!   `params` is the Messages body this client builds for a normal call (without `stream`, which a
//!   batch does not take);
//! * poll: `GET /v1/messages/batches/{id}`: `in_progress` and `canceling` are pending, `ended` means
//!   the results are there;
//! * results: `GET /v1/messages/batches/{id}/results`, JSON lines; the line of the one request is
//!   `succeeded` (a `message`), `errored` (an `error`), `canceled` or `expired`;
//! * cancel: `POST /v1/messages/batches/{id}/cancel`.
//!
//! Every request goes through [`HttpEndpoint::request`](adam_model_http::HttpEndpoint::request), so
//! the credential provider (a signer) sees each one with its method and URL. There is no waiting
//! here and no cancel on drop: the wait is the caller's journaled park.

use adam_model::{
    JobId, JobKey, JobPoll, JobScope, Mechanism, MechanismSupport, ModelError, ModelJobs,
    ModelRequest, Retention, Serves, Wire,
};
use adam_model_http::{Method, Post, read_body};
use async_trait::async_trait;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::Duration;

use crate::{AnthropicClient, wire};

/// The window of a batch: it expires if processing does not complete within 24 hours.
const WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

/// What Anthropic keeps of a batch: request and response data for up to 29 days.
const RETENTION_DAYS: u32 = 29;

/// The caps of one batch: 100,000 requests or 256 MB, whichever comes first.
const MAX_REQUESTS: u64 = 100_000;
const MAX_BYTES: u64 = 256 << 20;

/// The most characters of a batch id this adapter puts in a path.
const MAX_ID_LEN: usize = 128;

/// The `custom_id` of the one request of the batch submitted under `key`: `adam-` and 48 hex digits
/// of the SHA-256 of the key. The API takes 1 to 64 characters of letters, digits, hyphens and
/// underscores, and a key (`<run>/model:<turn>`) holds characters it does not. The same key always
/// gives the same `custom_id`.
fn custom_id(key: &JobKey) -> String {
    let digest = Sha256::digest(key.as_str().as_bytes());
    let mut id = String::from("adam-");
    for byte in &digest[..24] {
        id.push_str(&format!("{byte:02x}"));
    }
    id
}

/// A batch id that is safe to put in a path: what the API issues (`msgbatch_...`) is letters,
/// digits and underscores. Anything else is refused before a request is made.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn checked(id: &JobId) -> Result<&str, ModelError> {
    if valid_id(id.as_str()) {
        Ok(id.as_str())
    } else {
        Err(ModelError::not_found(format!(
            "`{id}` is not a message batch id"
        )))
    }
}

/// A provider's 404 on a batch is an id it does not know, which polling never cures.
fn unknown_job(error: ModelError, id: &JobId) -> ModelError {
    match error {
        ModelError::InvalidRequest { message, .. } if message.starts_with("HTTP 404") => {
            ModelError::not_found(format!("the provider does not know the batch {id}"))
        }
        other => other,
    }
}

fn json_of(bytes: &[u8]) -> Result<Value, ModelError> {
    serde_json::from_slice(bytes).map_err(|e| {
        if e.is_eof() {
            ModelError::transient("response body ended early").with_source(e)
        } else {
            ModelError::protocol("response is not JSON").with_source(e)
        }
    })
}

impl AnthropicClient {
    pub(crate) fn serves_for(&self) -> Serves {
        let serves = Serves::interactive_only();
        if !self.batches {
            return serves;
        }
        serves.and(
            MechanismSupport::new(Mechanism::Batch)
                .with_window(WINDOW)
                .with_max_requests(MAX_REQUESTS)
                .with_max_bytes(MAX_BYTES)
                .on_wires([Wire::Anthropic])
                .retaining(Retention::Days(RETENTION_DAYS)),
        )
    }

    fn batches_on(&self, req: &ModelRequest) -> Result<(), ModelError> {
        if self.batches {
            Ok(())
        } else {
            Err(ModelError::unsupported(format!(
                "this client does not serve message batches (model {})",
                req.model
            )))
        }
    }

    /// One call on the batches endpoint of this client: `suffix` is `/batches...`, appended to the
    /// Messages URL, so the base URL and the gateway prefix apply as for a normal call.
    async fn batch_call(
        &self,
        method: Method,
        suffix: &str,
        body: &[u8],
        scope: &JobScope,
        headers: &BTreeMap<String, String>,
    ) -> Result<reqwest::Response, ModelError> {
        self.http
            .request(
                method,
                suffix,
                Post {
                    body,
                    streaming: false,
                    model: &scope.model,
                    run: scope.run.as_deref(),
                    prompt_statement: None,
                    headers,
                },
            )
            .await
            .map_err(wire::refine_http_error)
    }

    async fn batch_status(&self, id: &JobId, scope: &JobScope) -> Result<Value, ModelError> {
        let suffix = format!("/batches/{}", checked(id)?);
        let response = self
            .batch_call(Method::Get, &suffix, &[], scope, &BTreeMap::new())
            .await
            .map_err(|e| unknown_job(e, id))?;
        json_of(&read_body(response).await?)
    }
}

#[async_trait]
impl ModelJobs for AnthropicClient {
    /// `POST /batches` with one request whose `params` is the body of a normal call, and the key
    /// as its `custom_id` (hashed to `adam-` and 48 hex digits). Returns the batch's id; never polls. The API
    /// takes no idempotency key and cannot list by `custom_id`, so a submit that is made twice
    /// makes two batches.
    async fn submit(&self, key: &JobKey, req: ModelRequest) -> Result<JobId, ModelError> {
        self.batches_on(&req)?;
        let params: Value =
            serde_json::from_slice(&wire::build_request(&req, false, self.options(&req))?)
                .map_err(|e| {
                    ModelError::invalid_request("request is not serializable").with_source(e)
                })?;
        let body = serde_json::to_vec(&json!({
            "requests": [{"custom_id": custom_id(key), "params": params}],
        }))
        .map_err(|e| ModelError::invalid_request("request is not serializable").with_source(e))?;
        let response = self
            .http
            .request(
                Method::Post,
                "/batches",
                Post {
                    body: &body,
                    streaming: false,
                    model: &req.model,
                    run: req.run.as_deref(),
                    prompt_statement: req.prompt_statement.as_ref(),
                    headers: &req.headers,
                },
            )
            .await
            .map_err(wire::refine_http_error)?;
        let batch = json_of(&read_body(response).await?)?;
        let id = batch
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| valid_id(id))
            .ok_or_else(|| ModelError::protocol("a created batch has no usable id"))?;
        Ok(JobId::new(id))
    }

    /// One `GET /batches/{id}`: pending while `in_progress` or `canceling`; once `ended`, one
    /// `GET /batches/{id}/results` and the line of the batch's one request.
    async fn poll(&self, id: &JobId, scope: &JobScope) -> Result<JobPoll, ModelError> {
        let batch = self.batch_status(id, scope).await?;
        match batch.get("processing_status").and_then(Value::as_str) {
            Some("in_progress" | "canceling") => return Ok(JobPoll::Pending { poll_after: None }),
            Some("ended") => {}
            other => {
                return Err(ModelError::protocol(format!(
                    "a batch has an unknown processing status {other:?}"
                )));
            }
        }
        let suffix = format!("/batches/{}/results", checked(id)?);
        let response = self
            .batch_call(Method::Get, &suffix, &[], scope, &BTreeMap::new())
            .await
            .map_err(|e| unknown_job(e, id))?;
        let bytes = read_body(response).await?;
        let line = only_line(&bytes)?;
        let result = line.get("result").unwrap_or(&Value::Null);
        match result.get("type").and_then(Value::as_str) {
            Some("succeeded") => {
                let message = result
                    .get("message")
                    .ok_or_else(|| ModelError::protocol("a succeeded result has no message"))?;
                let finished = wire::parse_message(message)?;
                Ok(JobPoll::Done(Box::new(
                    self.stamped(finished, &scope.model),
                )))
            }
            Some("errored") => Err(wire::batch_error(result.get("error"))),
            Some("canceled") => Ok(JobPoll::Cancelled),
            // The batch's 24 hours passed before the request ran: not billed, and it will not
            // run. Transient, with its own words, so that the urgency ladder can tell it.
            Some("expired") => Err(ModelError::transient(EXPIRED)),
            other => Err(ModelError::protocol(format!(
                "a batch result has an unknown type {other:?}"
            ))),
        }
    }

    /// One `POST /batches/{id}/cancel`. A batch that ended, or is already being cancelled, is not
    /// an error: when the API refuses the cancel, the batch is read once, and `ended` or
    /// `canceling` is `Ok`.
    async fn cancel(&self, id: &JobId, scope: &JobScope) -> Result<(), ModelError> {
        let suffix = format!("/batches/{}/cancel", checked(id)?);
        match self
            .batch_call(Method::Post, &suffix, &[], scope, &BTreeMap::new())
            .await
        {
            Ok(_) => Ok(()),
            Err(error) => match unknown_job(error, id) {
                refused @ ModelError::InvalidRequest { .. } => {
                    let batch = self.batch_status(id, scope).await?;
                    match batch.get("processing_status").and_then(Value::as_str) {
                        Some("ended" | "canceling") => Ok(()),
                        _ => Err(refused),
                    }
                }
                other => Err(other),
            },
        }
    }
}

/// The message of the error of a request that expired inside its batch.
pub(crate) const EXPIRED: &str =
    "the message batch expired before the request ran (24 hour window)";

/// The one line of the results of a one-request batch.
fn only_line(bytes: &[u8]) -> Result<Value, ModelError> {
    let mut lines = bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace));
    let first = lines
        .next()
        .ok_or_else(|| ModelError::protocol("an ended batch has no result"))?;
    if lines.next().is_some() {
        return Err(ModelError::protocol(
            "a batch of one request has more than one result",
        ));
    }
    json_of(first)
}
