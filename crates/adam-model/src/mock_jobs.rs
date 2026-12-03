//! A scripted [`ModelJobs`] for tests: an in-memory provider that holds jobs until the test
//! finishes them, counts every submit, poll and cancel, and can be told to lose the answer to a
//! submit. Always compiled, like [`MockModel`](crate::MockModel), which carries one
//! ([`MockModel::with_jobs`](crate::MockModel::with_jobs)).

use std::time::Duration;

use adam_cell::Cell;
use async_trait::async_trait;

use crate::{JobId, JobKey, JobPoll, JobScope, ModelError, ModelJobs, ModelRequest, ModelResponse};

#[derive(Clone)]
enum Phase {
    Pending,
    Done(Box<ModelResponse>),
    Failed { retryable: bool, message: String },
    Cancelled,
    Expired,
}

struct Job {
    id: JobId,
    key: JobKey,
    phase: Phase,
}

#[derive(Default)]
struct Inner {
    jobs: Vec<Job>,
    submits: Vec<(JobKey, ModelRequest)>,
    finds: Vec<JobKey>,
    polls: Vec<JobId>,
    cancels: Vec<JobId>,
    /// The next submit makes its job and then never answers (a process killed before it could
    /// write the id).
    hang_after_accept: bool,
}

/// An in-memory job provider.
///
/// By default a provider **does not** honour a key: a second submit under the same key makes a
/// second job, and [`find`](ModelJobs::find) finds nothing. [`idempotent_submit`](Self::idempotent_submit)
/// and [`found_by_key`](Self::found_by_key) turn each on.
#[derive(Default)]
pub struct MockJobs {
    inner: Cell<Inner>,
    idempotent: bool,
    lookup: bool,
    poll_after: Option<Duration>,
}

impl MockJobs {
    /// A provider with no jobs, that honours no key.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A second submit under a key answers the first job's id instead of making another.
    #[must_use]
    pub fn idempotent_submit(mut self) -> Self {
        self.idempotent = true;
        self
    }

    /// [`find`](ModelJobs::find) looks a job up by its key.
    #[must_use]
    pub fn found_by_key(mut self) -> Self {
        self.lookup = true;
        self
    }

    /// A pending poll suggests looking again after `after`.
    #[must_use]
    pub fn polling_after(mut self, after: Duration) -> Self {
        self.poll_after = Some(after);
        self
    }

    /// Whether [`find`](ModelJobs::find) works (what a client says in its `serves`).
    #[must_use]
    pub fn finds_by_key(&self) -> bool {
        self.lookup
    }

    /// The next submit makes its job and then never returns, as a process killed after the provider
    /// accepted the job and before the caller wrote its id. Spent by that one submit.
    pub fn hang_after_accept_once(&self) {
        self.inner.with(|i| i.hang_after_accept = true);
    }

    /// End `id` with `response`. Nothing happens to a job that is not pending.
    pub fn finish(&self, id: &JobId, response: ModelResponse) {
        self.settle(id, Phase::Done(Box::new(response)));
    }

    /// End `id` with a text answer.
    pub fn finish_text(&self, id: &JobId, text: &str) {
        self.finish(id, ModelResponse::text(text));
    }

    /// End `id` as an expired job: its window passed before the provider ran it. A poll then
    /// answers [`JobPoll::Expired`]. Nothing happens to a job that is not pending.
    pub fn expire(&self, id: &JobId) {
        self.settle(id, Phase::Expired);
    }

    /// End `id` in failure: a poll then returns a transient error (`retryable`) or an invalid
    /// request, with `message`.
    pub fn fail(&self, id: &JobId, retryable: bool, message: &str) {
        self.settle(
            id,
            Phase::Failed {
                retryable,
                message: message.to_owned(),
            },
        );
    }

    fn settle(&self, id: &JobId, phase: Phase) {
        self.inner.with(|i| {
            if let Some(job) = i.jobs.iter_mut().find(|j| &j.id == id)
                && matches!(job.phase, Phase::Pending)
            {
                job.phase = phase;
            }
        });
    }

    /// Every submit received, in order, with its key and request (also one that hung).
    #[must_use]
    pub fn submits(&self) -> Vec<(JobKey, ModelRequest)> {
        self.inner.read(|i| i.submits.clone())
    }

    /// The ids of the jobs made, in order.
    #[must_use]
    pub fn created(&self) -> Vec<JobId> {
        self.inner
            .read(|i| i.jobs.iter().map(|j| j.id.clone()).collect())
    }

    /// The keys asked of [`find`](ModelJobs::find), in order.
    #[must_use]
    pub fn finds(&self) -> Vec<JobKey> {
        self.inner.read(|i| i.finds.clone())
    }

    /// Every poll received, by id, in order.
    #[must_use]
    pub fn polls(&self) -> Vec<JobId> {
        self.inner.read(|i| i.polls.clone())
    }

    /// Every cancel received, by id, in order (a repeated cancel is listed each time).
    #[must_use]
    pub fn cancels(&self) -> Vec<JobId> {
        self.inner.read(|i| i.cancels.clone())
    }
}

#[async_trait]
impl ModelJobs for MockJobs {
    async fn submit(&self, key: &JobKey, req: ModelRequest) -> Result<JobId, ModelError> {
        let (id, hang) = self.inner.with(|i| {
            i.submits.push((key.clone(), req));
            if self.idempotent
                && let Some(job) = i.jobs.iter().find(|j| &j.key == key)
            {
                return (job.id.clone(), false);
            }
            let id = JobId::new(format!("job-{}", i.jobs.len() + 1));
            i.jobs.push(Job {
                id: id.clone(),
                key: key.clone(),
                phase: Phase::Pending,
            });
            (id, std::mem::take(&mut i.hang_after_accept))
        });
        if hang {
            std::future::pending::<()>().await;
        }
        Ok(id)
    }

    async fn find(&self, key: &JobKey, _scope: &JobScope) -> Result<Option<JobId>, ModelError> {
        self.inner.with(|i| {
            i.finds.push(key.clone());
            Ok(self
                .lookup
                .then(|| i.jobs.iter().find(|j| &j.key == key).map(|j| j.id.clone()))
                .flatten())
        })
    }

    async fn poll(&self, id: &JobId, _scope: &JobScope) -> Result<JobPoll, ModelError> {
        self.inner.with(|i| {
            i.polls.push(id.clone());
            let job = i
                .jobs
                .iter()
                .find(|j| &j.id == id)
                .ok_or_else(|| ModelError::not_found(format!("job {id}")))?;
            match &job.phase {
                Phase::Pending => Ok(JobPoll::Pending {
                    poll_after: self.poll_after,
                }),
                Phase::Done(response) => Ok(JobPoll::Done(response.clone())),
                Phase::Failed { retryable, message } => Err(if *retryable {
                    ModelError::transient(message.clone())
                } else {
                    ModelError::invalid_request(message.clone())
                }),
                Phase::Cancelled => Ok(JobPoll::Cancelled),
                Phase::Expired => Ok(JobPoll::Expired),
            }
        })
    }

    async fn cancel(&self, id: &JobId, _scope: &JobScope) -> Result<(), ModelError> {
        self.inner.with(|i| {
            i.cancels.push(id.clone());
            let job = i
                .jobs
                .iter_mut()
                .find(|j| &j.id == id)
                .ok_or_else(|| ModelError::not_found(format!("job {id}")))?;
            if matches!(job.phase, Phase::Pending) {
                job.phase = Phase::Cancelled;
            }
            Ok(())
        })
    }
}
