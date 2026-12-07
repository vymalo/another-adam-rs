//! Provider batch on the Chat Completions wire (ADR 0098, slice D12): a call of urgency
//! [`Urgency::Bulk`] is one line `{custom_id, method: POST, url: /v1/chat/completions, body}` of a
//! JSONL file, uploaded and run as a batch with the `24h` window, and the run parks until polling sees
//! it end. The flow (`/files`, `/batches`, poll, the output and error files, the line picked by
//! `custom_id`) is [`adam_model_http::batch`], the one OpenAI Batch and the providers that copy it
//! (DeepInfra) share with the Responses wire; this module is the chat part: the line's body is the
//! body a plain call builds (`stream: false`), and the line's `response.body` is read by the chat
//! wire's own parser, so usage, tool calls and opaque members are read as a plain call's are.
//!
//! *Verified 2026-12-03* (OpenAI Batch guide): `/v1/chat/completions` is a batch endpoint, one model
//! per file, the lines of the output file are in no order and carry `custom_id`. DeepInfra's
//! `/files` and `/batches` under its OpenAI base URL are as its profile in `adam-model` says
//! (*unverified* here by a live call). Mixed batches (several runs per file, D11) stay on the
//! Responses wire.

use adam_model::{
    JobId, JobKey, JobPoll, JobScope, MechanismSupport, ModelError, ModelJobs, ModelRequest,
    Urgency, Wire,
};
use adam_model_http::Post;
use adam_model_http::batch::{self as shared, Outcome, State};
use async_trait::async_trait;
use serde_json::Value;

use crate::{OpenAiCompatible, wire};

/// The prefix of a batch's job id: our own namespace in the journal.
const ID_PREFIX: &str = "batch:";

/// How a batch is used ([`OpenAiCompatible::with_batch`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchOptions {
    /// The endpoint a line posts to and the batch is created for: `/v1/chat/completions`, with the
    /// `/v1` the API's reference gives it, whatever prefix the base URL has.
    pub endpoint: String,
}

impl Default for BatchOptions {
    fn default() -> Self {
        Self {
            endpoint: "/v1/chat/completions".to_owned(),
        }
    }
}

/// What a client with batches on serves: [`Mechanism::Batch`](adam_model::Mechanism::Batch), `24h`,
/// on the chat wire.
pub(crate) fn support() -> MechanismSupport {
    shared::support(Wire::Chat)
}

fn batch_id(id: &JobId) -> Result<&str, ModelError> {
    id.as_str()
        .strip_prefix(ID_PREFIX)
        .filter(|batch| shared::valid_id(batch))
        .ok_or_else(|| ModelError::not_found(format!("`{id}` is not a batch id")))
}

/// A provider's 404 on a job is an id it does not know, which polling never cures.
fn unknown_job(error: ModelError, id: &JobId) -> ModelError {
    match error {
        ModelError::InvalidRequest { message, .. } if message.starts_with("HTTP 404") => {
            ModelError::not_found(format!("the provider does not know the job {id}"))
        }
        other => other,
    }
}

impl OpenAiCompatible {
    /// Serve [`Urgency::Bulk`] by a provider batch on the chat wire, one run per batch, with
    /// `options`. **Off until this is called**: whether the endpoint has `/files` and `/batches`
    /// (OpenAI does, DeepInfra does; OpenRouter and Together have APIs of their own) is the
    /// deployment's to know. The batch keeps its files at the provider for 30 days
    /// ([`Retention::Days`](adam_model::Retention::Days)), and
    /// [`ModelClient::serves`](adam_model::ModelClient::serves) says so.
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

    fn scoped_post<'a>(
        scope: &'a JobScope,
        headers: &'a std::collections::BTreeMap<String, String>,
    ) -> Post<'a> {
        Post {
            body: &[],
            streaming: false,
            model: &scope.model,
            run: scope.run.as_deref(),
            prompt_statement: None,
            headers,
        }
    }
}

#[async_trait]
impl ModelJobs for OpenAiCompatible {
    /// `POST /files` then `POST /batches`. Returns `batch:<id>`; never polls.
    async fn submit(&self, key: &JobKey, req: ModelRequest) -> Result<JobId, ModelError> {
        let Some(options) = self.batch.as_ref().filter(|_| req.urgency == Urgency::Bulk) else {
            return Err(ModelError::unsupported(format!(
                "this client serves only a bulk call by batch (model {})",
                req.model
            )));
        };
        let body = wire::build_request(&req, false, self.options(None))?;
        let body: Value = serde_json::from_slice(&body).map_err(|e| {
            ModelError::invalid_request("request is not serializable").with_source(e)
        })?;
        let line = shared::line(key.as_str(), &options.endpoint, &body)?;
        if line.len() as u64 > shared::MAX_BYTES {
            return Err(ModelError::invalid_request(
                "the request is over the 200 MB a batch file may hold",
            ));
        }
        let post = Post {
            body: &[],
            streaming: false,
            model: &req.model,
            run: req.run.as_deref(),
            prompt_statement: req.prompt_statement.as_ref(),
            headers: &req.headers,
        };
        let input = shared::upload(&self.http, post, &line, None).await?;
        let metadata = (key.as_str().len() <= shared::METADATA_VALUE_MAX)
            .then(|| (shared::KEY_METADATA, key.as_str()));
        let batch = shared::create(&self.http, post, &input, &options.endpoint, metadata)
            .await
            .inspect_err(|e| {
                // The file stays at the provider for its retention: nothing here can delete it.
                tracing::warn!(error = %e, file = %input, "a batch was not created after its file was uploaded");
            })?;
        Ok(JobId::new(format!("{ID_PREFIX}{batch}")))
    }

    /// One `GET /batches/{id}`, and the files when it ended.
    async fn poll(&self, id: &JobId, scope: &JobScope) -> Result<JobPoll, ModelError> {
        let batch = batch_id(id)?;
        let headers = std::collections::BTreeMap::new();
        let post = Self::scoped_post(scope, &headers);
        let object = shared::get_json(&self.http, post, &format!("/batches/{batch}"))
            .await
            .map_err(|e| unknown_job(e, id))?;
        match shared::state(&object)? {
            State::Pending => Ok(JobPoll::Pending { poll_after: None }),
            State::Cancelled => Ok(JobPoll::Cancelled),
            State::Ended { expired } => {
                match shared::outcome(&self.http, post, &object, expired, None).await? {
                    Outcome::Answer(body) => {
                        let bytes = serde_json::to_vec(&body).map_err(|e| {
                            ModelError::protocol("a batch line's body is not serializable")
                                .with_source(e)
                        })?;
                        let response = wire::parse_completion(&bytes)?;
                        Ok(JobPoll::Done(Box::new(self.echoed(response, &scope.model))))
                    }
                    Outcome::Expired => Ok(JobPoll::Expired),
                }
            }
        }
    }

    /// One `POST /batches/{id}/cancel`.
    async fn cancel(&self, id: &JobId, scope: &JobScope) -> Result<(), ModelError> {
        let batch = batch_id(id)?;
        let headers = std::collections::BTreeMap::new();
        shared::cancel(&self.http, Self::scoped_post(scope, &headers), batch)
            .await
            .map_err(|e| unknown_job(e, id))
    }
}
