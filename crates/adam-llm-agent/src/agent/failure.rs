//! How a failed model call is classed.

use super::*;

/// What a turn that a cancel ended says. The run is `Failed` with the reason the canceller gave
/// (`cancelled: <reason>`, written by `Runtime::cancel`); this text is only ever dropped with the
/// commit that carries it, and shows up in logs.
pub(super) const CANCELLED: &str = "cancelled: the run was cancelled while it worked";

/// A model failure in journal form: [`ModelError`] is not serializable, but
/// whether it is worth retrying must survive being recorded. The journal is a
/// persistence boundary, so the error chain is flattened here, once, with
/// [`report`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct ModelFailure {
    pub(super) retryable: bool,
    pub(super) message: String,
    /// The provider's `Retry-After`, in milliseconds. Absent in journals
    /// written before hints were honoured, which decode as `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) retry_after_ms: Option<u64>,
    /// The error's [`ErrorClass`], for whoever reads the journal. Absent in
    /// journals written before classes existed, which decode as `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) class: Option<String>,
    /// The provider rejected the prompt as too long ([`ModelError::is_context_overflow`]): the run
    /// compacts its history once and asks again. Absent from journals written before, which decode
    /// as `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) context_length: bool,
    /// The provider refused the request itself, not for its length, nor its credentials, nor a
    /// limit ([`ErrorClass::Invalid`]): the same request never succeeds. When the request carried
    /// images no earlier request carried, the run replaces them with lines and asks again. Absent
    /// from journals written before, which decode as `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) refused: bool,
    /// The endpoint refused the call and its provider parks the run on it
    /// ([`ModelError::Refused`], ADR 0067): its status, slug and wait, and nothing else of the
    /// answer. Absent from journals written before, and for every other failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) park: Option<RecordedPark>,
    /// No connection to the endpoint could be made ([`ModelError::Unreachable`]): a run whose
    /// endpoint parks ([`ModelParking::when_unreachable`]) parks once the step's retries are
    /// spent. Absent from journals written before, which decode as `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) unreachable: bool,
    /// The endpoint does not allow the model the request named ([`ModelError::ModelLocked`], ADR
    /// 0067 decision 7): the model's alias. A run with a fallback continues on it, once. Absent from
    /// journals written before, and for every other failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) locked: Option<String>,
    /// Not a failure: the call is a job the provider has not finished (ADR 0098 slice D3), and the
    /// run parks until it polls it. Its id is the journal of the submit. Absent from journals
    /// written before, and for every other failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) job: Option<Box<RecordedJob>>,
    /// The gateway answered busy ([`ModelError::ModelBusy`], a `429`): the run waits the
    /// `retry_after_ms` and asks again, within its bounds, and fails when there is none. Absent
    /// from journals written before, and for every other failure.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) busy: bool,
}

impl ModelFailure {
    /// The retryable class the provider's error had, as recorded (ADR 0061): `RateLimited` or
    /// `Conflict`, else `Transient` (a journal written before classes, or any other name).
    pub(super) fn retry_class(&self) -> adam_error::ErrorClass {
        match self.class.as_deref() {
            Some("RateLimited") => adam_error::ErrorClass::RateLimited,
            Some("Conflict") => adam_error::ErrorClass::Conflict,
            _ => adam_error::ErrorClass::Transient,
        }
    }

    /// A `model.request` hook ended the call before it was made: `retryable` for a hook failure
    /// that is worth another try, else the run fails with the message.
    pub(super) fn by_hook(message: String, retryable: bool) -> Self {
        Self {
            retryable,
            message,
            retry_after_ms: None,
            class: None,
            context_length: false,
            refused: false,
            park: None,
            unreachable: false,
            locked: None,
            job: None,
            busy: false,
        }
    }

    /// The call is a job the provider has not finished: the run parks on it.
    pub(super) fn pending_on(job: RecordedJob) -> Self {
        Self {
            message: format!("waiting on the provider's job {}", job.id),
            job: Some(Box::new(job)),
            ..Self::cancelled()
        }
    }

    /// The job ended without an answer and cannot be waited on again: the run fails with `message`.
    pub(super) fn job_ended(message: String) -> Self {
        Self {
            message,
            ..Self::cancelled()
        }
    }

    /// The call was dropped because the run was cancelled. Not retryable: nobody is waiting for it.
    pub(super) fn cancelled() -> Self {
        Self {
            retryable: false,
            message: CANCELLED.to_owned(),
            retry_after_ms: None,
            class: None,
            context_length: false,
            refused: false,
            park: None,
            unreachable: false,
            locked: None,
            job: None,
            busy: false,
        }
    }
}

impl From<text_stream::StreamStop> for ModelFailure {
    fn from(stop: text_stream::StreamStop) -> Self {
        match stop {
            text_stream::StreamStop::Failed(e) => e.into(),
            text_stream::StreamStop::Cancelled => Self::cancelled(),
        }
    }
}

impl From<ModelError> for ModelFailure {
    fn from(e: ModelError) -> Self {
        Self {
            retryable: e.is_retryable(),
            message: report(&e),
            retry_after_ms: e
                .retry_after()
                .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
            class: Some(format!("{:?}", e.class())),
            context_length: e.is_context_overflow(),
            refused: e.class() == adam_error::ErrorClass::Invalid && !e.is_context_overflow(),
            park: RecordedPark::of(&e),
            unreachable: matches!(e, ModelError::Unreachable { .. }),
            locked: match &e {
                ModelError::ModelLocked { model } => Some(model.clone()),
                _ => None,
            },
            job: None,
            busy: matches!(e, ModelError::ModelBusy { .. }),
        }
    }
}
