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
use crate::mixed::{Entry, MixOptions, Mixing, Proof};
use crate::wire;

/// The prefix of a batch's job id: our own namespace in the journal, so a poll knows a batch from a
/// background response without asking the provider, and no gateway's id format matters.
const ID_PREFIX: &str = "batch:";

/// The only completion window the API has (*verified 2026-12-03*).
const WINDOW: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// The provider's caps of one batch (*verified 2026-12-03*): requests, and bytes of the input file.
pub(crate) const MAX_REQUESTS: u64 = 50_000;
pub(crate) const MAX_BYTES: u64 = 200 * 1024 * 1024;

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

/// The provider's batch id inside `id`, when `id` is a batch job's: `batch:<id>` of a one-run batch,
/// `batch:<id>#<line>` of a run's line in a mixed batch (the part after `#` is not read here).
pub(crate) fn batch_id(id: &JobId) -> Option<&str> {
    let rest = id.as_str().strip_prefix(ID_PREFIX)?;
    Some(
        rest.split_once(crate::mixed::LINE_SEPARATOR)
            .map_or(rest, |(batch, _)| batch),
    )
}

/// The line a job id of a mixed batch names: `Ok(None)` for a one-run batch's id, an error for a
/// `#` suffix that names no key.
fn line_of(job: &JobId) -> Result<Option<String>, ModelError> {
    if !job.as_str().contains(crate::mixed::LINE_SEPARATOR) {
        return Ok(None);
    }
    crate::mixed::line_of(job)
        .map(Some)
        .ok_or_else(|| ModelError::not_found(format!("`{job}` is not a batch line id")))
}

/// The `multipart/form-data` body of an upload of `line` as a batch input file, and its boundary,
/// with the manifest of a mixed batch as a part before the file (`manifest`). Built by hand so the
/// exact bytes are the ones signed.
fn multipart(line: &[u8], manifest: Option<&[u8]>) -> (Vec<u8>, String) {
    let mut boundary = String::from("adam-batch-boundary");
    while [Some(line), manifest].into_iter().flatten().any(|part| {
        part.windows(boundary.len())
            .any(|w| w == boundary.as_bytes())
    }) {
        boundary.push('x');
    }
    let mut body = Vec::with_capacity(line.len() + manifest.map_or(0, <[u8]>::len) + 400);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"purpose\"\r\n\r\nbatch\r\n"
        )
        .as_bytes(),
    );
    if let Some(manifest) = manifest {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"manifest.json\"\r\n\
                 Content-Type: application/json\r\n\r\n",
                crate::mixed::MANIFEST_PART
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

    /// Let batches carry the `Bulk` calls of **several runs** (ADR 0098, slice D11), with `options`.
    /// **Off until this is called**, and it does nothing unless [`with_batch`](Self::with_batch)
    /// is on too. A call joins the open window (the first call of a window waits at most
    /// `options.window`) and the calls of the window become one upload with a manifest, bound to
    /// their runs by each run's own signature of its line; the README's *Mixed batches* is the
    /// contract a verifier in front of the model implements. A call that names no run, whose
    /// credentials sign nothing or whose signer refuses its line is not mixed: it takes the one-run
    /// path. Clones of the client share the window.
    ///
    /// Not a breaking change: [`BatchOptions`] is unchanged.
    #[must_use]
    pub fn with_mixed_batches(mut self, options: MixOptions) -> Self {
        self.mixing = Some(Mixing {
            options: options.clamped(),
            collector: std::sync::Arc::default(),
        });
        self
    }

    /// Whether batches are mixed, and how.
    #[must_use]
    pub fn mix_options(&self) -> Option<MixOptions> {
        self.mixing.as_ref().map(|m| m.options)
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
        if let Some(mixing) = &self.mixing
            && let Some(entry) = self.mixable(key, options, &req).await?
        {
            return self.join_mixed(mixing, options, entry).await;
        }
        let line = self.batch_line(key, options, &req)?;
        if line.len() as u64 > MAX_BYTES {
            return Err(ModelError::invalid_request(
                "the request is over the 200 MB a batch file may hold",
            ));
        }
        let ctx = Ctx::of(&req);
        let (body, boundary) = multipart(&line, None);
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

    /// The entry of `req` for a mixed batch, or `None` when it takes the one-run path: a call that
    /// names no run, or whose credentials sign nothing (an unsigned line cannot be bound to its
    /// run), or whose signer **refuses** its line (the one-run path meets the same signer and the
    /// call fails with its refusal; it is never dropped or sent under another run's name).
    async fn mixable(
        &self,
        key: &JobKey,
        options: &BatchOptions,
        req: &ModelRequest,
    ) -> Result<Option<Entry>, ModelError> {
        let Some(run) = req.run.clone().filter(|run| !run.is_empty()) else {
            return Ok(None);
        };
        let body = wire::build_request(req, false, self.options_with(None))?;
        let body: Value = serde_json::from_slice(&body).map_err(|e| {
            ModelError::invalid_request("request is not serializable").with_source(e)
        })?;
        let body = serde_json::to_vec(&body).map_err(|e| {
            ModelError::invalid_request("request is not serializable").with_source(e)
        })?;
        let ctx = Ctx::of(req);
        let proof = match self
            .http
            .signature_headers_at(Method::Post, &options.endpoint, ctx.post_body(&body, false))
            .await
        {
            Ok(headers) => match Proof::of(&headers) {
                Some(proof) => proof,
                None => return Ok(None),
            },
            Err(error) => {
                tracing::warn!(%error, "a run's signer refused its line of a mixed batch; it takes the one-run path");
                return Ok(None);
            }
        };
        let entry = Entry {
            custom_id: key.as_str().to_owned(),
            run,
            body_sha256: crate::mixed::sha256_hex(&body),
            body,
            proof,
            ctx,
            waiters: Vec::new(),
        };
        if entry.body.len() as u64 > MAX_BYTES {
            return Err(ModelError::invalid_request(
                "the request is over the 200 MB a batch file may hold",
            ));
        }
        Ok(Some(entry))
    }

    /// Put `entry` in the window that is open, and wait for the upload that carries it.
    async fn join_mixed(
        &self,
        mixing: &Mixing,
        options: &BatchOptions,
        mut entry: Entry,
    ) -> Result<JobId, ModelError> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        entry.waiters.push(tx);
        let added = mixing
            .collector
            .add(entry, &options.endpoint, mixing.options);
        for batch in added.flush {
            let client = self.clone();
            tokio::spawn(async move { client.flush_mixed(batch).await });
        }
        if let Some(generation) = added.timer {
            let client = self.clone();
            let window = mixing.options.window;
            tokio::spawn(async move {
                tokio::time::sleep(window).await;
                if let Some(mixing) = &client.mixing {
                    let batch = mixing.collector.take_window(generation);
                    if !batch.is_empty() {
                        client.flush_mixed(batch).await;
                    }
                }
            });
        }
        rx.await
            .map_err(|_| ModelError::transient("the mixed batch was abandoned before its upload"))?
    }

    /// Upload `entries` as one batch and tell each waiting run its own job id, or the failure.
    pub(crate) async fn flush_mixed(&self, entries: Vec<Entry>) {
        let result = self.upload_mixed(&entries).await;
        for mut entry in entries {
            for waiter in entry.waiters.drain(..) {
                let answer = match &result {
                    Ok(batch) => Ok(crate::mixed::job_id(batch, &entry.custom_id)),
                    Err(error) => Err(crate::mixed::replicate(error)),
                };
                let _ = waiter.send(answer);
            }
        }
    }

    /// `POST /files` (the file and the manifest, signed as the first line's run) then
    /// `POST /batches` (bound to the manifest by `metadata`). Returns the batch id.
    async fn upload_mixed(&self, entries: &[Entry]) -> Result<String, ModelError> {
        let (Some(options), Some(mixing), Some(first)) =
            (self.batch.as_ref(), self.mixing.as_ref(), entries.first())
        else {
            return Err(ModelError::unsupported("this client does not mix batches"));
        };
        let upload = crate::mixed::assemble(entries, &options.endpoint, mixing.options.window)?;
        // The uploader is the first line's run: its signature on the upload is the batch-level one,
        // and the manifest names its run, so a verifier can require that.
        let ctx = &first.ctx;
        let (body, boundary) = multipart(&upload.jsonl, Some(&upload.manifest));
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
        let create = serde_json::to_vec(&json!({
            "input_file_id": input,
            "endpoint": options.endpoint,
            "completion_window": "24h",
            "metadata": { crate::mixed::MANIFEST_METADATA: upload.manifest_sha256 },
        }))
        .map_err(|e| ModelError::invalid_request("request is not serializable").with_source(e))?;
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
                tracing::warn!(error = %e, file = %input, "a mixed batch was not created after its file was uploaded");
            })?;
        let created = json_body(&read_body(created).await?)?;
        let batch = made_id(&created, "the batch")?;
        mixing
            .collector
            .record(&batch, entries.iter().map(|e| e.custom_id.clone()));
        Ok(batch)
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
        let line = line_of(job)?;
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
                self.batch_answer(&ctx, &object, status == "expired", line.as_deref())
                    .await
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
        line: Option<&str>,
    ) -> Result<JobPoll, ModelError> {
        // A mixed batch's line is named by the job id; a one-run batch's by its metadata.
        let wanted = line.or_else(|| {
            batch
                .pointer(&format!("/metadata/{KEY_METADATA}"))
                .and_then(Value::as_str)
        });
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
        if let Some(line) = line_of(job)? {
            // A mixed batch is the other runs' too: this run abandons its line, and the batch is
            // cancelled only when this process knows every line of it is cancelled.
            let every = self.mixing.as_ref().is_some_and(|m| {
                m.collector.cancel_line(batch, &line) == crate::mixed::CancelRule::Batch
            });
            if !every {
                return Ok(());
            }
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
