//! What a run still owes to its totals: the helpers it has not counted.
//!
//! An agent adds a helper's tokens and sandbox time to its own totals when it takes the helper's
//! answer, or when it ends. A run that is cancelled or fails does neither for the helpers it still
//! owes. Whoever needs those totals, a read of its task or a parent that counts it, reads them here,
//! from what each helper's state holds now.
//!
//! What a run owes is in its agent state (`adam_llm_agent::Conversation`): the rounds in
//! `rounds_started` (a counted one has left it), a blocking sub-agent in `pending_wait`, and a
//! start whose step had not committed, in `pending_calls`. Only a run that names the walked run as
//! its parent is added, so a round a person started is not.

use std::collections::HashSet;

use adam_core::{RunId, RunRecord};
use serde_json::Value;

use crate::child::child_run_id;
use crate::runtime::{Runtime, RuntimeError, view_from_record};
use crate::session::SessionLimits;
use crate::usage::{SandboxUsage, UsageTotals};

/// The most helper runs one walk looks at: the most rounds one session can be given. No limit on
/// the depth of delegation exists, so this also bounds the depth.
const MAX_OWED_RUNS: usize = SessionLimits::MAX_ROUNDS_BOUNDS.1 as usize;

/// The calls that start a round without waiting, which may run beside other calls: the names of
/// `adam-llm-agent`'s `SUBAGENT_START` and `SUBAGENT_SEND`.
pub const ROUND_STARTING_CALLS: [&str; 2] = ["subagent_start", "subagent_send"];

/// What [`Runtime::owed_usage`] found.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct OwedUsage {
    /// The tokens of the helpers that were read, their own helpers' included.
    pub totals: UsageTotals,
    /// Their sandbox usage, likewise.
    pub sandbox: SandboxUsage,
    /// Why a helper is missing from the sums, when one could not be read: the first failure worth
    /// retrying, else the first one. The others were read all the same.
    pub unread: Option<RuntimeError>,
}

impl OwedUsage {
    fn failed(&mut self, error: RuntimeError) {
        let retryable = |e: &RuntimeError| adam_error::Classify::is_retryable(e);
        if self
            .unread
            .as_ref()
            .is_none_or(|first| !retryable(first) && retryable(&error))
        {
            self.unread = Some(error);
        }
    }
}

/// The runs `state`, the state of `run`, may still owe to its totals, each beside `run`.
fn owed(run: RunId, state: &Value) -> Vec<(RunId, RunId)> {
    let list = |member: &str| {
        state
            .get(member)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let rounds = list("rounds_started").filter_map(Value::as_str);
    let calls = list("pending_calls")
        .filter(|call| {
            call["name"]
                .as_str()
                .is_some_and(|name| ROUND_STARTING_CALLS.contains(&name))
        })
        .filter_map(|call| call["id"].as_str());
    let waited = state
        .pointer("/pending_wait/run")
        .and_then(|child| serde_json::from_value::<RunId>(child.clone()).ok());
    rounds
        .chain(calls)
        .map(|call| child_run_id(run, call))
        .chain(waited)
        .map(|child| (child, run))
        .collect()
}

/// The tokens and the sandbox time `state` holds; nothing for a member it does not have.
fn counted(state: &Value) -> (UsageTotals, SandboxUsage) {
    let member = |name: &str| state.get(name).cloned().unwrap_or_default();
    (
        serde_json::from_value(member("usage_totals")).unwrap_or_default(),
        serde_json::from_value(member("sandbox_usage")).unwrap_or_default(),
    )
}

impl Runtime {
    /// The totals of the helpers that `run`, whose agent state is `state`, has not counted, and of
    /// their own helpers: nothing, with no read, when it owes none. Each helper is read once, by
    /// its head, and at most 200 are read. A helper that cannot be read is left out with a warning
    /// and said in [`OwedUsage::unread`].
    ///
    /// Like [`view`](Self::view), it does not check a stored signature.
    pub async fn owed_usage(&self, run: RunId, state: &Value) -> OwedUsage {
        self.walk_owed(run, state, false).await
    }

    /// [`owed_usage`](Self::owed_usage); `verify` checks each helper's stored signature, for totals
    /// that go into a run's own state.
    pub(crate) async fn walk_owed(&self, run: RunId, state: &Value, verify: bool) -> OwedUsage {
        let mut queue = owed(run, state);
        let mut seen = HashSet::from([run]);
        let mut found = OwedUsage::default();
        let mut reads = 0;
        while let Some((helper, parent)) = queue.pop() {
            if !seen.insert(helper) {
                continue;
            }
            if reads == MAX_OWED_RUNS {
                tracing::warn!(
                    task = %run,
                    limit = MAX_OWED_RUNS,
                    "a task has more helpers to count than one read looks at; its totals are short"
                );
                break;
            }
            reads += 1;
            match self.helper_state(helper, parent, verify).await {
                Ok(Some(state)) => {
                    let (totals, sandbox) = counted(&state);
                    found.totals.merge(&totals);
                    found.sandbox.merge(&sandbox);
                    queue.extend(owed(helper, &state));
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(task = %run, run = %helper, %error, "a helper could not be read; the totals leave it out");
                    found.failed(error);
                }
            }
        }
        found
    }

    /// The agent state of `run` when it is a child of `parent`.
    async fn helper_state(
        &self,
        run: RunId,
        parent: RunId,
        verify: bool,
    ) -> Result<Option<Value>, RuntimeError> {
        let record: Option<RunRecord> = self.store().load_head(run).await?;
        let Some(record) = record.filter(|r| r.parent_id == Some(parent)) else {
            return Ok(None);
        };
        if verify {
            self.inner.verify_child(&record).await?;
        }
        Ok(Some(view_from_record(record, false)?.state))
    }
}
