//! The promotion pass as a scheduled run (ADR 0096 decisions 8 and 9, built by slice P2).
//!
//! [`PromotionAgent`] is [`SchedulerAgent`](crate::SchedulerAgent)'s sibling: a parked run that
//! wakes at each due time of the deployment's cron, runs the pass in a journaled step and parks
//! again. Its **state is the watermark** ([`PromotionState::watermark`]): the previous pass's
//! `next_watermark`, kept only when the pass answered `Ok`, so a failed pass moves nothing and the
//! next due time tries again from the same place. The run store keeps the state durable and leased,
//! so a restart loses nothing and two processes sharing a store step one run.
//!
//! * One open run per conversation (`adam.promotion:<agent>`), as a schedule's. The run is started,
//!   and kept, by [`reconcile_promotion`]; a changed cron or audience restarts it, and **the new
//!   run inherits nothing**: its first pass has no watermark and L1 resubmits everything (an upsert,
//!   so it costs time and not correctness).
//! * The pass runs under a timeout; a timeout is a failed pass like any other.
//! * A due time missed during downtime runs once ([`ScheduleSpec::latest_due`]), not once for each.

use std::sync::Arc;
use std::time::Duration;

use adam_agent_fs::Schedule;
use adam_core::time::Timestamp;
use adam_core::{ConversationScope, RunId, RunQuery, RunRecord};
use adam_error::{Classify as _, report};
use adam_memory::{Audience, DynPromotionPass, PassInput, PromotionPolicy};
use adam_runtime::{
    Agent, AgentError, Ctx, Inbound, Runtime, RuntimeError, Transition, view_from_record,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::{Due, ScheduleSpec};

/// The last segment of the promotion run's registered name: `<agent>/adam.promotion`.
pub const PROMOTION_SUFFIX: &str = "adam.promotion";

/// The name the promotion run of `agent` is registered under, `<agent>/adam.promotion`: a worker
/// claims the runs of the agents it registered, as it does for a scheduler's.
#[must_use]
pub fn promotion_agent_name(agent: &str) -> String {
    format!("{agent}/{PROMOTION_SUFFIX}")
}

/// The conversation of `agent`'s promotion run, `adam.promotion:<agent>`: one open run at a time,
/// whichever process started it.
#[must_use]
pub fn promotion_conversation_id(agent: &str) -> String {
    format!("adam.promotion:{agent}")
}

/// The [`Inbound::kind`] of the message that starts a promotion run: its payload is the
/// [`PromotionState`] to begin with.
pub const PROMOTION_START_KIND: &str = "adam.promotion.start";

/// How often a start refused because another process started one first is read again.
const BUSY_RETRIES: usize = 3;

/// The schedule name the cron is evaluated under; it is not a file.
const SCHEDULE_NAME: &str = "promotion";

/// How many outcomes the state keeps, newest last.
pub const PASSES_KEPT: usize = 10;

/// What one pass came to, as the state keeps it: data for the log and for whoever reads the run, **never
/// the truth** (L2 is).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassRecord {
    /// The due time it ran for.
    pub due: Timestamp,
    /// The time it ran at (the journaled clock).
    pub at: Timestamp,
    /// Whether the pass answered `Ok`. Only then did the watermark move.
    pub ok: bool,
    /// How many evidence records L1 sent.
    pub evidence_submitted: u32,
    /// How many candidates became lessons.
    pub promoted: u32,
    /// How many candidates the judge rejected.
    pub rejected: u32,
    /// How many candidates were left to the next pass.
    pub deferred: u32,
    /// Why it failed (the error chain; never a secret), when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Whether the failure is one the next pass may not have (a timeout, a delegate down): `true`
    /// for every failure that is not `Invalid` or `Unauthenticated`.
    #[serde(default)]
    pub retryable: bool,
    /// Due times skipped before this one (a downtime), as for a schedule.
    #[serde(default)]
    pub missed: u64,
}

/// The state of a promotion run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromotionState {
    /// The cron the deployment asked for (`MEMORY_PROMOTION_SCHEDULE`), evaluated in UTC.
    pub cron: String,
    /// The audience this process's L1 problems are filed under.
    pub audience: String,
    /// `sha256:<hex>` of the cron and the audience, which [`reconcile_promotion`] compares.
    pub hash: String,
    /// The time the run started: what the first due time is searched after.
    pub anchor: Timestamp,
    /// The last due time that ran (ok or not).
    pub last_due: Option<Timestamp>,
    /// **The watermark**: the last successful pass's `next_watermark`. `None` before the first.
    pub watermark: Option<Timestamp>,
    /// The last [`PASSES_KEPT`] passes, newest last.
    pub passes: Vec<PassRecord>,
}

impl PromotionState {
    /// The first state of a promotion run for `cron` and `audience`, anchored at `anchor`.
    #[must_use]
    pub fn new(cron: &str, audience: &str, anchor: Timestamp) -> Self {
        Self {
            cron: cron.to_owned(),
            audience: audience.to_owned(),
            hash: state_hash(cron, audience),
            anchor,
            last_due: None,
            watermark: None,
            passes: Vec::new(),
        }
    }
}

fn state_hash(cron: &str, audience: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let mut hash = Sha256::new();
    hash.update(b"adam-schedule/promotion/v1\0");
    for part in [cron, audience] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

/// The cron as a schedule the evaluation of this crate understands.
fn schedule_of(agent: &str, cron: &str) -> Schedule {
    Schedule {
        name: SCHEDULE_NAME.to_owned(),
        cron: cron.to_owned(),
        at: None,
        after: None,
        timezone: "UTC".to_owned(),
        agent: agent.to_owned(),
        prompt: String::new(),
        path: std::path::PathBuf::new(),
    }
}

/// What the pass step records: the report's counts, or why it failed.
#[derive(Serialize, Deserialize)]
struct Outcome {
    next_watermark: Timestamp,
    evidence_submitted: u32,
    promoted: u32,
    rejected: u32,
    deferred: u32,
}

#[derive(Serialize, Deserialize)]
struct Failure {
    message: String,
    retryable: bool,
}

/// The promotion run of one agent: register it on every runtime that steps that agent (a process
/// that holds an L1 folder), with the [`PromotionPass`](adam_memory::PromotionPass) that process
/// built.
#[derive(Clone)]
pub struct PromotionAgent {
    agent: String,
    name: String,
    pass: DynPromotionPass,
    policy: PromotionPolicy,
    timeout: Duration,
}

impl PromotionAgent {
    /// The promotion run of `agent`, running `pass` with the default policy and a ten-minute
    /// timeout.
    #[must_use]
    pub fn new(agent: impl Into<String>, pass: DynPromotionPass) -> Self {
        let agent = agent.into();
        Self {
            name: promotion_agent_name(&agent),
            agent,
            pass,
            policy: PromotionPolicy::default(),
            timeout: crate::DEFAULT_TIMEOUT,
        }
    }

    /// The thresholds of the rule, when they are not the defaults.
    #[must_use]
    pub fn policy(mut self, policy: PromotionPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// How long one pass may take before it is abandoned and counted as failed.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The agent whose memory it promotes.
    #[must_use]
    pub fn agent(&self) -> &str {
        &self.agent
    }
}

#[async_trait]
impl Agent for PromotionAgent {
    type State = PromotionState;

    fn name(&self) -> &str {
        &self.name
    }

    fn init(&self, input: Inbound) -> Result<PromotionState, AgentError> {
        if input.kind != PROMOTION_START_KIND {
            return Err(AgentError::permanent(format!(
                "a promotion run starts from a `{PROMOTION_START_KIND}` message, not `{}`",
                input.kind
            )));
        }
        serde_json::from_value(input.payload)
            .map_err(|e| AgentError::permanent(format!("not a promotion run's state: {e}")))
    }

    async fn step(
        &self,
        ctx: &mut Ctx,
        mut state: PromotionState,
    ) -> Result<Transition<PromotionState>, AgentError> {
        // A message is no instruction to this run: it only woke it early.
        drop(ctx.take_inbox());
        let spec = ScheduleSpec::from_schedule(&schedule_of(&self.agent, &state.cron))
            .map_err(AgentError::permanent)?;
        let now = ctx.now_journaled().await?;
        let since = state.last_due.unwrap_or(state.anchor);

        if let Some(Due { at: due, missed }) = spec.latest_due(since, now, state.anchor) {
            let mut input = PassInput::new(Audience::new(state.audience.clone()), now)
                .policy(self.policy.clone());
            if let Some(watermark) = state.watermark {
                input = input.watermark(watermark);
            }
            let pass = self.pass.clone();
            let timeout = self.timeout;
            let outcome = ctx
                .step("pass", move || async move {
                    match tokio::time::timeout(timeout, pass.run(&input)).await {
                        Ok(Ok(report)) => Ok(Outcome {
                            next_watermark: report.next_watermark,
                            evidence_submitted: report.evidence_submitted,
                            promoted: count(report.promoted.len()),
                            rejected: count(report.rejected.len()),
                            deferred: count(report.deferred.len()),
                        }),
                        Ok(Err(e)) => Err(Failure {
                            message: report(&e),
                            retryable: e.is_retryable(),
                        }),
                        Err(_) => Err(Failure {
                            message: format!("the pass took longer than {timeout:?}"),
                            retryable: true,
                        }),
                    }
                })
                .await?;
            let record = match outcome {
                Ok(done) => {
                    // The only place the watermark moves: a pass that answered `Ok`, never behind
                    // the one already held.
                    state.watermark = Some(
                        state
                            .watermark
                            .map_or(done.next_watermark, |held| held.max(done.next_watermark)),
                    );
                    tracing::info!(
                        agent = %self.agent,
                        promoted = done.promoted,
                        rejected = done.rejected,
                        deferred = done.deferred,
                        evidence = done.evidence_submitted,
                        missed,
                        "the promotion pass ran"
                    );
                    PassRecord {
                        due,
                        at: now,
                        ok: true,
                        evidence_submitted: done.evidence_submitted,
                        promoted: done.promoted,
                        rejected: done.rejected,
                        deferred: done.deferred,
                        error: None,
                        retryable: false,
                        missed,
                    }
                }
                Err(failed) => {
                    tracing::warn!(
                        agent = %self.agent,
                        error = %failed.message,
                        retryable = failed.retryable,
                        "the promotion pass failed; the watermark stays and the next due time tries again"
                    );
                    PassRecord {
                        due,
                        at: now,
                        ok: false,
                        evidence_submitted: 0,
                        promoted: 0,
                        rejected: 0,
                        deferred: 0,
                        error: Some(failed.message),
                        retryable: failed.retryable,
                        missed,
                    }
                }
            };
            state.last_due = Some(due);
            state.passes.push(record);
            let extra = state.passes.len().saturating_sub(PASSES_KEPT);
            state.passes.drain(..extra);
        }

        match spec.due_after(state.last_due.unwrap_or(since), state.anchor) {
            Some(next) => Ok(Transition::Park {
                state,
                wake_at: Some(next),
            }),
            None => Err(AgentError::permanent(format!(
                "the cron `{}` has no due time ahead",
                state.cron
            ))),
        }
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// What [`reconcile_promotion`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PromotionReconciled {
    /// An open run with the same cron and audience: nothing to do.
    Kept,
    /// A run was started (none was open, or the open one asked for another cron or audience, and
    /// was cancelled first).
    Started,
}

/// Why the cancelled run of a changed promotion schedule ended.
pub const PROMOTION_CHANGED_REASON: &str = "promotion schedule changed";

/// Make `agent`'s promotion run match `cron` and `audience`: keep an open run with the same ones,
/// cancel an open run with others, and start one when none is open. The runtime must have
/// [`PromotionAgent`] registered. A start refused with `ConversationBusy` (another process started
/// one first) is read again, up to three times.
///
/// # Errors
///
/// [`ReconcileError`](crate::ReconcileError): the cron does not evaluate (`Invalid`), or the
/// runtime's own error, with its class.
pub async fn reconcile_promotion(
    runtime: &Runtime,
    agent: &str,
    cron: &str,
    audience: &str,
) -> Result<PromotionReconciled, crate::ReconcileError> {
    ScheduleSpec::from_schedule(&schedule_of(agent, cron))?;
    let conversation = promotion_conversation_id(agent);
    let want = state_hash(cron, audience);
    let mut outcome = PromotionReconciled::Started;
    for _ in 0..=BUSY_RETRIES {
        let runs = runtime
            .store()
            .list_runs(&RunQuery::new(
                promotion_agent_name(agent),
                ConversationScope::Exact(conversation.clone()),
                100,
            ))
            .await
            .map_err(RuntimeError::from)?;
        if let Some(open) = runs.iter().find(|r| r.status.is_open()) {
            if hash_of(open).as_deref() == Some(want.as_str()) {
                return Ok(PromotionReconciled::Kept);
            }
            runtime.cancel(open.id, PROMOTION_CHANGED_REASON).await?;
        }
        let state = PromotionState::new(cron, audience, runtime.now());
        let payload = serde_json::to_value(&state).map_err(|e| {
            RuntimeError::Agent(AgentError::permanent(format!(
                "a promotion run's state does not serialize: {e}"
            )))
        })?;
        let started = runtime
            .start_with_id(
                RunId::new(),
                &promotion_agent_name(agent),
                Inbound::new(PROMOTION_START_KIND, payload),
                Some(&conversation),
            )
            .await;
        match started {
            Ok(_) => return Ok(PromotionReconciled::Started),
            // Another process started one first: read the conversation and decide again.
            Err(RuntimeError::ConversationBusy { .. }) => outcome = PromotionReconciled::Kept,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(outcome)
}

/// The hash a promotion run's state carries; only the field is read, so a later release that adds
/// fields to the state does not make every run unreadable.
fn hash_of(rec: &RunRecord) -> Option<String> {
    #[derive(Deserialize)]
    struct Hash {
        hash: String,
    }
    let view = view_from_record(rec.clone(), false).ok()?;
    serde_json::from_value::<Hash>(view.state)
        .ok()
        .map(|h| h.hash)
}

/// A binary's `promotion` worker component: [`reconcile_promotion`] once at start on a runtime of
/// its own over `store`, a retryable failure tried again with a backoff of up to a minute, then wait
/// for `stop`. A failure no retry mends is the error, which stops the process.
///
/// # Errors
///
/// A [`ReconcileError`](crate::ReconcileError) that is not retryable.
pub async fn promotion_until_stopped(
    store: adam_core::DynStore,
    agent: String,
    pass: DynPromotionPass,
    cron: String,
    audience: String,
    stop: CancellationToken,
) -> Result<(), crate::ReconcileError> {
    let runtime = Runtime::builder(store)
        .agent(PromotionAgent::new(agent.clone(), Arc::clone(&pass)))
        .build();
    let mut wait = Duration::from_secs(1);
    loop {
        let attempt = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            done = reconcile_promotion(&runtime, &agent, &cron, &audience) => done,
        };
        match attempt {
            Ok(done) => {
                tracing::info!(agent = %agent, ?done, cron = %cron, "the promotion pass is scheduled");
                break;
            }
            Err(e) if e.is_retryable() => {
                tracing::warn!(error = %e, retry_in = ?wait, "the promotion pass is not scheduled yet");
                tokio::select! {
                    () = stop.cancelled() => return Ok(()),
                    () = tokio::time::sleep(wait) => {}
                }
                wait = (wait * 2).min(Duration::from_secs(60));
            }
            Err(e) => return Err(e),
        }
    }
    stop.cancelled().await;
    Ok(())
}
