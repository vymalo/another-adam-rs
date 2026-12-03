//! A model call that outlives the process: the job port (ADR 0098, slice D3).
//!
//! A call of [`Urgency::Deferred`](crate::Urgency::Deferred) or [`Urgency::Bulk`](crate::Urgency::Bulk)
//! may take minutes to a day. A run must not hold a future open for that long: it **submits** the
//! request as a job, writes the provider's job id into its journal, parks, and on each wake **polls
//! once**. A client that can serve a call that way says so with [`ModelClient::jobs`](crate::ModelClient::jobs),
//! which returns a [`ModelJobs`].
//!
//! Three rules of this port, each one the reason for a signature:
//!
//! * **No waiting inside it.** `submit` returns as soon as the provider has accepted the job, `poll`
//!   asks once, and `cancel` is one request. The caller owns the wait (a journaled park), so a
//!   process that ends loses nothing. Dropping a future returned here never cancels a job: a parked
//!   run drops all of its futures and its job goes on.
//! * **A submit carries a [`JobKey`] the caller derives from the call**, so a submit that is made
//!   twice (a crash between the provider accepting the job and the caller writing its id) is
//!   recognised by a provider that honours the key, and found again by [`ModelJobs::find`] where the
//!   provider can look a job up by it ([`MechanismSupport::lookup_by_key`](crate::MechanismSupport::lookup_by_key)).
//!   Where neither works the result is one duplicate job: it costs money, never correctness.
//! * **Polling is the truth** (rule 5 of the repository): a webhook may only wake a run sooner.

use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::{ModelError, ModelRequest, ModelResponse};

/// The key a caller gives a submit, derived from the call (the run, the turn), so that the same call
/// always has the same key: a provider that honours it (an idempotency key, a batch `custom_id`)
/// does not make a second job, and [`ModelJobs::find`] looks the job up by it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobKey(String);

impl JobKey {
    /// The key of the model call of `turn` of `run`: `<run>/model:<turn>`. Deterministic, so a
    /// replay of the same call derives the same key.
    #[must_use]
    pub fn for_call(run: impl fmt::Display, turn: u32) -> Self {
        Self(format!("{run}/model:{turn}"))
    }

    /// A key of another shape (a test, a caller that is not the agent loop).
    #[must_use]
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    /// The key as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for JobKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The provider's id of a job: opaque to the caller, kept in the run's journal, and the only thing
/// [`ModelJobs::poll`] and [`ModelJobs::cancel`] need.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(String);

impl JobId {
    /// The id the provider gave.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a look at a job says to the endpoint besides its id: the model alias and the run the call
/// belongs to. A poll is an HTTP request to the same gateway as the submit, bound to the same run
/// and signed like any model call, so the run cannot be left out of it. Kept in the run's journal
/// beside the [`JobId`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JobScope {
    /// The model alias the job was submitted for ([`ModelRequest::model`]).
    pub model: String,
    /// The run it belongs to ([`ModelRequest::run`]), when the call named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
}

impl JobScope {
    /// The scope of `req`.
    #[must_use]
    pub fn of(req: &ModelRequest) -> Self {
        Self {
            model: req.model.clone(),
            run: req.run.clone(),
        }
    }

    /// A scope by hand: `model`, and the run when there is one.
    #[must_use]
    pub fn new(model: impl Into<String>, run: Option<String>) -> Self {
        Self {
            model: model.into(),
            run,
        }
    }
}

/// What one poll of a job saw. Closed on purpose (rule 3 of the repository): a state added later
/// must fail to compile in every host that waits on a job.
#[derive(Debug, Clone, PartialEq)]
pub enum JobPoll {
    /// Still queued or running. The provider may suggest when to look again; the caller never
    /// polls sooner than its own floor.
    Pending {
        /// How long the provider suggests waiting, when it said.
        poll_after: Option<Duration>,
    },
    /// The job ended with an answer: the [`ModelResponse`] a synchronous call returns, so nothing
    /// after the call knows how it was made.
    Done(Box<ModelResponse>),
    /// The job was cancelled (by [`ModelJobs::cancel`], or at the provider) and will never answer.
    Cancelled,
    /// The provider's window passed before it ran the request (an OpenAI batch past its 24 h): it
    /// will never answer, and it is **not a failure of the request**. The caller submits the call
    /// again one level more immediate ([`Urgency::more_immediate`](crate::Urgency::more_immediate)),
    /// and only when no level is left does it fail, as a transient error.
    Expired,
}

/// Model calls as jobs: submit, poll, cancel.
///
/// An implementation does not wait and does not retry; it reports a failure as [`ModelError`] and
/// the caller decides from its class. A job that **ended in failure** is `Err` from
/// [`poll`](Self::poll), classed as the same failure of a synchronous call would be (429
/// rate limited, 5xx transient, and so on); an id the provider does not know is
/// [`ErrorClass::NotFound`](crate::ErrorClass::NotFound) (a [`ModelError::InvalidRequest`] is
/// `Invalid`; implementations use [`ModelError::not_found`]).
#[async_trait]
pub trait ModelJobs: Send + Sync {
    /// Submit `req` as a job under `key`, and return the provider's id for it as soon as the provider
    /// has accepted it. A provider that honours the key (an idempotency key) answers the same id to a
    /// second submit of it.
    ///
    /// # Errors
    ///
    /// The failures of a model call, classed: the request refused ([`ModelError::InvalidRequest`]),
    /// the credentials ([`ModelError::Auth`]), a limit, the network.
    async fn submit(&self, key: &JobKey, req: ModelRequest) -> Result<JobId, ModelError>;

    /// The job a submit under `key` made, when the provider can look one up by its key
    /// ([`MechanismSupport::lookup_by_key`](crate::MechanismSupport::lookup_by_key)): `None` when
    /// there is none, and always `None` (the default) for a provider that cannot. A caller that
    /// does not know whether its last submit went through asks this before it submits again.
    ///
    /// # Errors
    ///
    /// The failures of a model call, classed.
    async fn find(&self, key: &JobKey, scope: &JobScope) -> Result<Option<JobId>, ModelError> {
        let _ = (key, scope);
        Ok(None)
    }

    /// Look at the job once: [`JobPoll::Pending`], [`JobPoll::Done`] with the answer, or
    /// [`JobPoll::Cancelled`]. A job that ended in failure, and an id nobody knows, are `Err`.
    ///
    /// # Errors
    ///
    /// The failure the job ended with, or the failure of the look itself, classed. An unknown id is
    /// [`ErrorClass::NotFound`](crate::ErrorClass::NotFound).
    async fn poll(&self, id: &JobId, scope: &JobScope) -> Result<JobPoll, ModelError>;

    /// Cancel the job. Idempotent: cancelling a job that is cancelled, or that already ended, is
    /// `Ok`. An id nobody knows is [`ErrorClass::NotFound`](crate::ErrorClass::NotFound).
    ///
    /// # Errors
    ///
    /// The failure of the request, classed.
    async fn cancel(&self, id: &JobId, scope: &JobScope) -> Result<(), ModelError>;
}

#[async_trait]
impl<T: ModelJobs + ?Sized> ModelJobs for std::sync::Arc<T> {
    async fn submit(&self, key: &JobKey, req: ModelRequest) -> Result<JobId, ModelError> {
        (**self).submit(key, req).await
    }

    async fn find(&self, key: &JobKey, scope: &JobScope) -> Result<Option<JobId>, ModelError> {
        (**self).find(key, scope).await
    }

    async fn poll(&self, id: &JobId, scope: &JobScope) -> Result<JobPoll, ModelError> {
        (**self).poll(id, scope).await
    }

    async fn cancel(&self, id: &JobId, scope: &JobScope) -> Result<(), ModelError> {
        (**self).cancel(id, scope).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_the_run_and_the_turn_and_the_same_call_has_the_same_key() {
        let a = JobKey::for_call("run-1", 3);
        assert_eq!(a, JobKey::for_call("run-1", 3));
        assert_ne!(a, JobKey::for_call("run-1", 4));
        assert_ne!(a, JobKey::for_call("run-2", 3));
        assert_eq!(a.as_str(), "run-1/model:3");
    }

    #[test]
    fn ids_and_keys_are_plain_strings_in_json() {
        assert_eq!(
            serde_json::to_string(&JobId::new("resp_1")).unwrap(),
            "\"resp_1\""
        );
        let key: JobKey = serde_json::from_str("\"r/model:0\"").unwrap();
        assert_eq!(key, JobKey::new("r/model:0"));
    }
}
