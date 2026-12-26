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
    JobId, JobKey, JobPoll, JobScope, MechanismSupport, ModelError, ModelRequest, Wire,
};
use adam_model_http::Method;
use adam_model_http::batch::{self as shared, Outcome, State};
use serde_json::Value;

use crate::ResponsesClient;
use crate::background::{Ctx, unknown_job};
use crate::mixed::{Entry, MixOptions, Mixing, Proof};
use crate::wire;

/// The prefix of a batch's job id: our own namespace in the journal, so a poll knows a batch from a
/// background response without asking the provider, and no gateway's id format matters.
const ID_PREFIX: &str = "batch:";

/// The provider's caps of one batch, shared with the other wires (`adam_model_http::batch`).
pub(crate) use shared::{MAX_BYTES, MAX_REQUESTS};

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
    shared::support(Wire::Responses)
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

impl ResponsesClient {
    /// Serve [`Urgency::Bulk`](adam_model::Urgency::Bulk) by OpenAI Batch, one run per batch, with
    /// `options`. **Off until this is called**: whether the gateway in front passes `/files` and
    /// `/batches` through (and a request signer accepts them) is the deployment's to know. A batch
    /// keeps its input and output files at OpenAI for 30 days by default
    /// ([`Retention::Days`](adam_model::Retention::Days)), and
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
        shared::line(key.as_str(), &options.endpoint, &body)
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
        let input = shared::upload(&self.http, ctx.post(false), &line, None).await?;
        let metadata = (key.as_str().len() <= shared::METADATA_VALUE_MAX)
            .then(|| (shared::KEY_METADATA, key.as_str()));
        let batch = shared::create(
            &self.http,
            ctx.post(false),
            &input,
            &options.endpoint,
            metadata,
        )
        .await
        .inspect_err(|e| {
            // The file stays at the provider for its retention: nothing here can delete it.
            tracing::warn!(error = %e, file = %input, "a batch was not created after its file was uploaded");
        })?;
        Ok(JobId::new(format!("{ID_PREFIX}{batch}")))
    }

    /// The entry of `req` for a mixed batch, or `None` when it takes the one-run path: a call that
    /// names no run, or whose credentials sign nothing (an unsigned line cannot be bound to its
    /// run), or whose signer **refuses** its line (the one-run path meets the same signer and the
    /// call fails with its refusal; it is never dropped or sent under another run's name). A call that a
    /// project's owner pays for is not mixed either: a line's proof has no member for the pledge, and
    /// without it the line would be charged to the sender.
    async fn mixable(
        &self,
        key: &JobKey,
        options: &BatchOptions,
        req: &ModelRequest,
    ) -> Result<Option<Entry>, ModelError> {
        let Some(run) = req.run.clone().filter(|run| !run.is_empty()) else {
            return Ok(None);
        };
        if req
            .prompt_statement
            .as_ref()
            .is_some_and(|pair| pair.pledge().is_some())
        {
            return Ok(None);
        }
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
        let manifest = (crate::mixed::MANIFEST_PART, upload.manifest.as_slice());
        let input =
            shared::upload(&self.http, ctx.post(false), &upload.jsonl, Some(manifest)).await?;
        let batch = shared::create(
            &self.http,
            ctx.post(false),
            &input,
            &options.endpoint,
            Some((crate::mixed::MANIFEST_METADATA, upload.manifest_sha256.as_str())),
        )
        .await
        .inspect_err(|e| {
            tracing::warn!(error = %e, file = %input, "a mixed batch was not created after its file was uploaded");
        })?;
        mixing
            .collector
            .record(&batch, entries.iter().map(|e| e.custom_id.clone()));
        Ok(batch)
    }

    async fn get_json(&self, ctx: &Ctx, path: &str) -> Result<Value, ModelError> {
        shared::get_json(&self.http, ctx.post(false), path).await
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
        match shared::state(&object)? {
            State::Pending => Ok(JobPoll::Pending { poll_after: None }),
            State::Cancelled => Ok(JobPoll::Cancelled),
            State::Ended { expired } => {
                self.batch_answer(&ctx, &object, expired, line.as_deref())
                    .await
            }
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
        let model = ctx.model.as_str();
        match shared::outcome(&self.http, ctx.post(false), batch, expired, line).await? {
            Outcome::Answer(body) => {
                let response = wire::parse_response(&body)?;
                Ok(JobPoll::Done(Box::new(self.stamped(response, model))))
            }
            Outcome::Expired => Ok(JobPoll::Expired),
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
        shared::cancel(&self.http, ctx.post(false), batch)
            .await
            .map_err(|e| unknown_job(e, job))
    }
}
