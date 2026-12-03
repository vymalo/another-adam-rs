//! The loop that delivers notifications: it claims the configs that are due from the
//! [`PushStore`], tells each webhook what it has not heard, and records how far it got.
//!
//! The sequence is in `https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md` ("Push notification delivery"). In short, per
//! config, per round:
//!
//! 1. `claim_due` leases the config (a lease is a latency-and-duplicates optimisation; the
//!    version compare-and-swap of `commit` is what keeps the cursor from going backwards).
//! 2. The task is read as its owner ([`TaskBackend::get`]); a task that is gone ends the config.
//! 3. The cursor says what the webhook has not heard; the first such event is sent.
//! 4. A 2xx answer advances the cursor and makes the config due **at once**, so the next event
//!    follows without waiting for a poll. A failure keeps the event pending and schedules a
//!    retry with capped exponential backoff; after [`PushDeliveryOptions::give_up_after`] of
//!    failures the config is [`PushState::GaveUp`] and the reason recorded.
//! 5. A config that has heard everything is due again after the poll interval, and is
//!    [`PushState::Done`] once the task is terminal.
//!
//! A notification (the [`nudge`](PushDeliverer::nudge)) only makes a round start sooner. Polling
//! and the store decide.

use std::sync::Arc;
use std::time::Duration;

use a2a::StreamResponse;
use adam_core::time::Timestamp;
use adam_error::Classify;
use futures::stream::{self, StreamExt};
use tokio::sync::Notify;

use super::cursor::{PushCursor, is_final};
use super::sender::{PushSender, SendError};
use super::store::{DynPushStore, PushProgress, PushRecord, PushState, PushStoreError};
use crate::backend::{Caller, DynTaskBackend};

/// How delivery is tuned. Every field has a default for a production deployment; tests shorten
/// them.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct PushDeliveryOptions {
    /// How often an idle config is looked at again, and how often the loop asks the store for due
    /// configs when nothing nudged it (default 2 s).
    pub poll_interval: Duration,
    /// The wait after the first failure (default 1 s); it doubles per failure.
    pub backoff_initial: Duration,
    /// The longest wait between attempts (default 5 min).
    pub backoff_cap: Duration,
    /// How long one event may keep failing before the config gives up (default 1 hour).
    pub give_up_after: Duration,
    /// How long a lease lasts (default 60 s): longer than a request can take.
    pub lease_ttl: Duration,
    /// Configs claimed per round, and delivered at the same time (default 16).
    pub batch: usize,
    /// How long one request to a webhook may take (default 15 s; the specification recommends
    /// 10 to 30 seconds).
    pub request_timeout: Duration,
}

impl Default for PushDeliveryOptions {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(2),
            backoff_initial: Duration::from_secs(1),
            backoff_cap: Duration::from_secs(300),
            give_up_after: Duration::from_secs(3600),
            lease_ttl: Duration::from_secs(60),
            batch: 16,
            request_timeout: Duration::from_secs(15),
        }
    }
}

impl PushDeliveryOptions {
    /// Defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set [`poll_interval`](Self::poll_interval).
    #[must_use]
    pub fn with_poll_interval(mut self, d: Duration) -> Self {
        self.poll_interval = d.max(Duration::from_millis(1));
        self
    }

    /// Set the backoff: the first wait, and the cap.
    #[must_use]
    pub fn with_backoff(mut self, initial: Duration, cap: Duration) -> Self {
        self.backoff_initial = initial.max(Duration::from_millis(1));
        self.backoff_cap = cap.max(self.backoff_initial);
        self
    }

    /// Set [`give_up_after`](Self::give_up_after).
    #[must_use]
    pub fn with_give_up_after(mut self, d: Duration) -> Self {
        self.give_up_after = d;
        self
    }

    /// Set [`lease_ttl`](Self::lease_ttl).
    #[must_use]
    pub fn with_lease_ttl(mut self, d: Duration) -> Self {
        self.lease_ttl = d.max(Duration::from_millis(1));
        self
    }

    /// Set [`batch`](Self::batch).
    #[must_use]
    pub fn with_batch(mut self, n: usize) -> Self {
        self.batch = n.max(1);
        self
    }

    /// Set [`request_timeout`](Self::request_timeout).
    #[must_use]
    pub fn with_request_timeout(mut self, d: Duration) -> Self {
        self.request_timeout = d.max(Duration::from_millis(1));
        self
    }

    /// The wait before attempt number `attempts + 1`: the initial wait doubled per failure, capped,
    /// with up to a fifth added so replicas that failed together do not retry together.
    fn backoff(&self, attempts: u32, jitter: u32) -> Duration {
        let doublings = attempts.saturating_sub(1).min(20);
        let wait = self
            .backoff_initial
            .saturating_mul(1u32 << doublings)
            .min(self.backoff_cap);
        wait + wait.mul_f64(f64::from(jitter % 200) / 1000.0)
    }
}

/// Delivers push notifications from a [`PushStore`](super::PushStore): see the module docs.
#[derive(Clone)]
pub struct PushDeliverer {
    backend: DynTaskBackend,
    store: DynPushStore,
    sender: PushSender,
    options: PushDeliveryOptions,
    worker: String,
    nudge: Arc<Notify>,
}

impl std::fmt::Debug for PushDeliverer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PushDeliverer")
            .field("worker", &self.worker)
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl PushDeliverer {
    /// A deliverer that reads tasks from `backend`, keeps its state in `store` and sends with
    /// `sender`.
    pub fn new(
        backend: DynTaskBackend,
        store: DynPushStore,
        sender: PushSender,
        options: PushDeliveryOptions,
    ) -> Self {
        Self {
            backend,
            store,
            sender,
            options,
            worker: format!("push-{}", uuid::Uuid::new_v4().simple()),
            nudge: Arc::new(Notify::new()),
        }
    }

    /// Share `nudge` with whoever creates configs, so a new config is looked at at once.
    #[must_use]
    pub fn with_nudge(mut self, nudge: Arc<Notify>) -> Self {
        self.nudge = nudge;
        self
    }

    /// Start a round now instead of at the next poll. A hint: nothing depends on it. Call it when
    /// a task changed, or a config was created.
    pub fn nudge(&self) {
        self.nudge.notify_one();
    }

    /// A handle that nudges this deliverer, for whoever learns that a task changed.
    pub fn nudger(&self) -> Arc<Notify> {
        self.nudge.clone()
    }

    /// Deliver until `stop` resolves. Returns when it does; the round in progress finishes first
    /// (it is bounded by [`PushDeliveryOptions::request_timeout`]), so that what it claimed is
    /// committed and its leases released rather than left to run out for the next instance.
    pub async fn run(&self, stop: impl std::future::Future<Output = ()> + Send) {
        use futures::FutureExt as _;
        tokio::pin!(stop);
        loop {
            // A stop is looked at between rounds, never in the middle of one: dropping a round
            // after `claim_due` would strand its configs behind a lease of `lease_ttl`.
            if stop.as_mut().now_or_never().is_some() {
                return;
            }
            let worked = self.round().await;
            if worked {
                // There was something to do: look again at once (the next event of a config is
                // due immediately), but let a stop through.
                tokio::task::yield_now().await;
                continue;
            }
            tokio::select! {
                () = &mut stop => return,
                () = self.nudge.notified() => {}
                () = tokio::time::sleep(self.options.poll_interval) => {}
            }
        }
    }

    /// One round: claim what is due and deliver it. Whether anything was claimed.
    pub async fn round(&self) -> bool {
        let claimed = match self
            .store
            .claim_due(
                &self.worker,
                adam_core::store::now(),
                self.options.lease_ttl,
                self.options.batch,
            )
            .await
        {
            Ok(claimed) => claimed,
            Err(err) => {
                tracing::warn!(error = %adam_error::report(&err), retryable = err.is_retryable(), "claiming push notifications failed");
                return false;
            }
        };
        if claimed.is_empty() {
            return false;
        }
        stream::iter(claimed)
            .for_each_concurrent(self.options.batch, |record| self.deliver(record))
            .await;
        true
    }

    /// One config, one step: send the next event, or find there is none.
    async fn deliver(&self, record: PushRecord) {
        let (task_id, id, version) = (record.task_id.clone(), record.id.clone(), record.version);
        let progress = self.step(record).await;
        match self.store.commit(&task_id, &id, version, progress).await {
            Ok(_) => {}
            // Replaced or deleted while it was being delivered: the newer write wins, and this
            // round's progress is dropped. (An in-flight request may still have reached the
            // webhook once: at least once, never exactly once.)
            Err(PushStoreError::NotFound | PushStoreError::Conflict) => {
                tracing::debug!(
                    task_id,
                    config_id = id,
                    "a push config changed during delivery; the progress is dropped"
                );
            }
            Err(err) => {
                // The lease runs out and the config is claimed again; the event is sent again.
                tracing::warn!(task_id, config_id = id, error = %adam_error::report(&err), "recording push progress failed");
            }
        }
    }

    /// The progress to record for `record` after one delivery attempt.
    async fn step(&self, record: PushRecord) -> PushProgress {
        let now = adam_core::store::now();
        let idle = |cursor: PushCursor, state: PushState| PushProgress {
            state,
            cursor,
            attempts: 0,
            last_error: None,
            next_attempt_at: now + adam_core::time::span_of(self.options.poll_interval),
        };
        let gave_up = |cursor: PushCursor, reason: String| {
            tracing::warn!(task_id = %record.task_id, config_id = %record.id, reason, "push notifications abandoned for this config");
            PushProgress {
                state: PushState::GaveUp,
                cursor,
                attempts: record.attempts,
                last_error: Some(reason),
                next_attempt_at: now,
            }
        };

        let mut cursor = record.cursor.clone();
        let caller = Caller::new(record.owner.clone());
        let task = match self.backend.get(&caller, &record.task_id).await {
            Ok(Some(task)) => task,
            Ok(None) => return gave_up(cursor, "the task no longer exists".into()),
            Err(err) => {
                // Not the webhook's fault: look again later, and do not count it.
                tracing::warn!(task_id = %record.task_id, error = %adam_error::report(&err), "reading the task for a push notification failed");
                return self.retry_without_counting(&record, cursor, now);
            }
        };

        let Some(event) = cursor.next_event(&task) else {
            let state = if is_final(&task) {
                PushState::Done
            } else {
                PushState::Active
            };
            return idle(cursor, state);
        };

        match self.sender.send(&record.config, &event).await {
            Ok(()) => {
                cursor.acknowledge(&event);
                // Heard everything and the task is over: done now, no extra round.
                let state = if cursor.next_event(&task).is_none() && is_final(&task) {
                    PushState::Done
                } else {
                    PushState::Active
                };
                PushProgress {
                    state,
                    cursor,
                    attempts: 0,
                    last_error: None,
                    // Due at once: the next event does not wait for a poll.
                    next_attempt_at: now,
                }
            }
            Err(SendError::Permanent(reason)) => gave_up(cursor, reason),
            Err(SendError::Retryable(reason)) => self.failed(&record, cursor, event, reason, now),
        }
    }

    fn failed(
        &self,
        record: &PushRecord,
        mut cursor: PushCursor,
        event: StreamResponse,
        reason: String,
        now: Timestamp,
    ) -> PushProgress {
        cursor.fail(event, now);
        let attempts = record.attempts.saturating_add(1);
        let since = cursor.failing_since.unwrap_or(now);
        if now - since >= adam_core::time::span_of(self.options.give_up_after) {
            tracing::warn!(task_id = %record.task_id, config_id = %record.id, attempts, reason, "push notifications abandoned: the webhook kept failing");
            return PushProgress {
                state: PushState::GaveUp,
                cursor,
                attempts,
                last_error: Some(format!("gave up after {attempts} attempts: {reason}")),
                next_attempt_at: now,
            };
        }
        tracing::debug!(task_id = %record.task_id, config_id = %record.id, attempts, reason, "push notification failed; will retry");
        PushProgress {
            state: PushState::Active,
            cursor,
            attempts,
            last_error: Some(reason),
            next_attempt_at: now
                + adam_core::time::span_of(self.options.backoff(attempts, subsec_millis(now))),
        }
    }

    fn retry_without_counting(
        &self,
        record: &PushRecord,
        cursor: PushCursor,
        now: Timestamp,
    ) -> PushProgress {
        PushProgress {
            state: PushState::Active,
            cursor,
            attempts: record.attempts,
            last_error: record.last_error.clone(),
            next_attempt_at: now
                + adam_core::time::span_of(
                    self.options
                        .backoff(record.attempts.max(1), subsec_millis(now)),
                ),
        }
    }
}

/// The millisecond part of `at`, which jitters a backoff (0..1000).
fn subsec_millis(at: Timestamp) -> u32 {
    at.subsec_nanosecond().unsigned_abs() / 1_000_000
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The backoff's jitter is the millisecond part of the clock, as chrono's
    /// `timestamp_subsec_millis` gave it.
    #[test]
    fn the_jitter_is_the_millisecond_part_of_the_clock() {
        let at: Timestamp = "2026-01-02T03:04:05.120Z".parse().expect("a timestamp");
        assert_eq!(subsec_millis(at), 120);
        let whole: Timestamp = "2026-01-02T03:04:05Z".parse().expect("a timestamp");
        assert_eq!(subsec_millis(whole), 0);
    }

    #[test]
    fn backoff_doubles_and_is_capped() {
        let o = PushDeliveryOptions::new()
            .with_backoff(Duration::from_secs(1), Duration::from_secs(60));
        let waits: Vec<u64> = [1, 2, 3, 4, 5, 6, 7, 40]
            .into_iter()
            .map(|n| o.backoff(n, 0).as_secs())
            .collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
        // Jitter adds at most a fifth.
        assert!(o.backoff(3, 199) <= Duration::from_millis(4800));
        assert!(o.backoff(3, 199) >= Duration::from_secs(4));
    }

    /// A cursor written by the previous build has the digest but no fingerprint. It survives the
    /// store: the first round backfills the fingerprint and commits it, so the second round — which
    /// claims the cursor back — does not digest the artifact again.
    #[tokio::test]
    async fn a_legacy_cursor_is_digested_once_across_two_rounds_through_the_store() {
        use std::collections::HashMap;

        use a2a::{Artifact, Part, Task, TaskPushNotificationConfig, TaskState, TaskStatus};
        use futures::StreamExt as _;
        use serde_json::json;

        use crate::push::cursor::work;
        use crate::push::{
            InMemoryPushStore, NewPushConfig, PushPolicy, PushSender, PushStore,
            REPLACEABLE_ARTIFACT,
        };
        use crate::{BackendError, Caller, TaskBackend, TaskEvent};

        /// The one task the deliverer reads; it never writes.
        struct OneTask(Task);

        #[async_trait::async_trait]
        impl TaskBackend for OneTask {
            async fn submit(
                &self,
                _caller: Caller,
                _message: a2a::Message,
                _task_id: Option<String>,
                _context_id: Option<String>,
            ) -> Result<Task, BackendError> {
                Err(BackendError::internal("a deliverer only reads"))
            }

            async fn get(
                &self,
                _caller: &Caller,
                _task_id: &str,
            ) -> Result<Option<Task>, BackendError> {
                Ok(Some(self.0.clone()))
            }

            async fn cancel(&self, _caller: &Caller, _task_id: &str) -> Result<Task, BackendError> {
                Err(BackendError::internal("a deliverer only reads"))
            }

            fn subscribe(
                &self,
                _caller: &Caller,
                _task_id: &str,
            ) -> futures::stream::BoxStream<'static, Result<TaskEvent, BackendError>> {
                futures::stream::empty().boxed()
            }
        }

        let task = Task {
            id: "t".into(),
            context_id: "c".into(),
            status: TaskStatus {
                state: TaskState::Working,
                message: None,
                timestamp: None,
            },
            artifacts: Some(vec![Artifact {
                artifact_id: "plan-x".into(),
                name: Some("plan".into()),
                description: None,
                parts: vec![Part::text("A")],
                metadata: Some(HashMap::from([(
                    REPLACEABLE_ARTIFACT.to_owned(),
                    json!(true),
                )])),
                extensions: None,
            }]),
            history: None,
            metadata: None,
        };
        // What a worker of the previous build wrote: the digest, and no fingerprint.
        let mut cursor = PushCursor::baseline(&task);
        cursor.fingerprints.clear();

        let store = Arc::new(InMemoryPushStore::new());
        store
            .put(NewPushConfig {
                task_id: task.id.clone(),
                id: "c1".into(),
                owner: "token-0".into(),
                config: TaskPushNotificationConfig {
                    url: "https://hooks.example.com/x".into(),
                    id: Some("c1".into()),
                    task_id: task.id.clone(),
                    token: None,
                    authentication: None,
                    tenant: None,
                },
                cursor,
            })
            .await
            .unwrap();
        let sender = PushSender::new(
            PushPolicy::new(["hooks.example.com"]).unwrap(),
            Duration::from_secs(1),
        )
        .unwrap();
        let deliverer = PushDeliverer::new(
            Arc::new(OneTask(task)),
            store.clone(),
            sender,
            PushDeliveryOptions::new().with_poll_interval(Duration::from_millis(1)),
        );

        let before = work::digests();
        assert!(deliverer.round().await, "the config is due");
        assert_eq!(
            work::digests(),
            before + 1,
            "a legacy cursor digests the artifact once"
        );
        assert_eq!(
            store.records()[0].cursor.fingerprints.len(),
            1,
            "the fingerprint is committed with the progress"
        );

        tokio::time::sleep(Duration::from_millis(5)).await;
        assert!(deliverer.round().await, "the config is due again");
        assert_eq!(
            work::digests(),
            before + 1,
            "the cursor claimed back from the store is not digested again"
        );
    }
}
