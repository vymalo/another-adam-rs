//! A run parked on a provider's job: a model call of urgency
//! [`Deferred`](adam_model::Urgency::Deferred) or [`Bulk`](adam_model::Urgency::Bulk) that the
//! provider answers later (ADR 0098, slice D3).
//!
//! The flow, with the names the journal and the state carry:
//!
//! 1. The turn's journaled step `model:<turn>` builds the request as for any call, then, instead
//!    of waiting for an answer, **submits** it under the key `<run>/model:<turn>`
//!    ([`JobKey::for_call`]). Before it submits it asks the provider whether a job with that key
//!    exists, when the client says it can look one up ([`MechanismSupport::lookup_by_key`]); the
//!    submit carries the key for a provider that deduplicates by it. The step's recorded result is
//!    "pending on job `<id>`", which is the journal of the id.
//! 2. The transition keeps the job in [`Conversation::model_job`](crate::Conversation::model_job) and parks with a wake
//!    time: the journaled clock plus the poll interval ([`LlmAgentBuilder::job_poll`](crate::LlmAgentBuilder::job_poll)).
//! 3. Each wake runs the same step again, and this time **polls once**: pending parks again, done
//!    is the call's answer (the same `ModelResponse` as a synchronous call), and a failure is the
//!    call's failure, classed as any other.
//! 4. A cancelled run cancels its job ([`Agent::on_cancelled`](adam_runtime::Agent::on_cancelled)).
//!
//! A crash before the step's result is journaled is a replay of step 1: the same key is derived
//! again, so a lookup finds the job, or a provider that deduplicates by key answers the same id;
//! with neither, one duplicate job is possible, logged, and costs money, never correctness.

use std::time::Duration;

use adam_core::time::Timestamp;
use adam_model::{JobId, JobKey, JobScope, Mechanism};
use serde::{Deserialize, Serialize};

/// The provider job a run waits on ([`Conversation::model_job`](crate::Conversation::model_job)).
///
/// It holds the key, the provider's id and what a poll says to the endpoint, **never a header, a
/// body or a credential**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ModelJob {
    /// The turn whose call this is ([`Conversation::turns`](crate::Conversation::turns) when it was submitted).
    pub turn: u32,
    /// The key the call was submitted under.
    pub key: JobKey,
    /// The provider's id for the job.
    pub id: JobId,
    /// The model alias and run a poll or a cancel names.
    pub scope: JobScope,
    /// How the provider serves it.
    pub mechanism: Mechanism,
    /// How many messages the history held when the request was built: an answer that did not read
    /// a message that arrived since is not the last word (as for a synchronous call).
    pub seen: usize,
    /// How many polls have found the job pending.
    #[serde(default)]
    pub polls: u32,
    /// The journaled time of the first park on this job.
    pub parked_since: Timestamp,
    /// When the run wakes to poll next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_at: Option<Timestamp>,
}

/// [`Conversation::model_job`](crate::Conversation::model_job) read leniently: a job this build
/// cannot read reads as none, so the rest of the conversation still loads.
pub(crate) fn lenient<'de, D>(deserializer: D) -> Result<Option<ModelJob>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|v| serde_json::from_value(v).ok()))
}

/// A model call that is pending on a job, as the journal records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RecordedJob {
    pub(crate) key: JobKey,
    pub(crate) id: JobId,
    pub(crate) scope: JobScope,
    pub(crate) mechanism: Mechanism,
    pub(crate) seen: usize,
    /// What the provider suggested, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) poll_after_ms: Option<u64>,
}

impl RecordedJob {
    pub(crate) fn poll_after(&self) -> Option<Duration> {
        self.poll_after_ms.map(Duration::from_millis)
    }
}

/// How long a run waits between two polls of a job, unless
/// [`LlmAgentBuilder::job_poll`](crate::LlmAgentBuilder::job_poll) says otherwise: 60 seconds.
pub const DEFAULT_JOB_POLL: Duration = Duration::from_secs(60);
