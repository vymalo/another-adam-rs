//! The totals of a cancelled or failed task hold the helpers its run had not counted.
//!
//! An agent adds a helper's tokens and sandbox time to its own totals when it takes the helper's
//! answer, or when it ends. A run that is cancelled or fails does neither for the helpers it still
//! owes, so a read of its task adds them, from what each helper's state holds now. Nothing is
//! written: the run's state is as the agent left it.
//!
//! What a run still owes is in its state (`adam_llm_agent::Conversation`): the rounds in
//! `rounds_started` (a counted one has left it), a blocking sub-agent in `pending_wait`, and a
//! start whose step had not committed, in `pending_calls`. Only a run that names this run as its
//! parent is added, so a round a person started is not.

use std::borrow::Cow;
use std::collections::HashSet;

use adam_core::{RunId, RunStatus};
use adam_runtime::{
    RunView, SandboxUsage, SessionLimits, UsageTotals, child_run_id, view_from_record,
};
use serde_json::Value;

use crate::RuntimeTaskBackend;

/// The most helper runs one read of a task looks at: the most rounds one session can be given. No
/// limit on the depth of delegation exists, so this also bounds the depth.
const MAX_UNCOUNTED_RUNS: usize = SessionLimits::MAX_ROUNDS_BOUNDS.1 as usize;

/// The calls of `adam-llm-agent` that start a round without waiting, which may run beside other
/// calls (`SUBAGENT_START` and `SUBAGENT_SEND`).
const STARTS_A_ROUND: [&str; 2] = ["subagent_start", "subagent_send"];

/// The runs `state`, the state of `run`, may still owe to its totals.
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
                .is_some_and(|name| STARTS_A_ROUND.contains(&name))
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

impl RuntimeTaskBackend {
    /// `view` with the totals of the helpers it had not counted added to its own, when its run was
    /// cancelled or failed; `view` itself, with no read, for every other run.
    ///
    /// Each helper is read once, and its own helpers after it. A helper that cannot be read is left
    /// out with a warning: the task is served with the totals that are known.
    pub(crate) async fn with_uncounted<'a>(&self, view: &'a RunView) -> Cow<'a, RunView> {
        if view.status != RunStatus::Failed {
            return Cow::Borrowed(view);
        }
        let mut queue = owed(view.id, &view.state);
        let mut seen = HashSet::from([view.id]);
        let (mut totals, mut sandbox) = counted(&view.state);
        let mut added = false;
        let mut reads = 0;
        while let Some((run, parent)) = queue.pop() {
            if !seen.insert(run) {
                continue;
            }
            if reads == MAX_UNCOUNTED_RUNS {
                tracing::warn!(
                    task = %view.id,
                    limit = MAX_UNCOUNTED_RUNS,
                    "a task has more helpers to count than one read looks at; its totals are short"
                );
                break;
            }
            reads += 1;
            let record = match self.runtime.store().load_head(run).await {
                Ok(Some(record)) if record.parent_id == Some(parent) => record,
                Ok(_) => continue,
                Err(error) => {
                    tracing::warn!(task = %view.id, %run, %error, "a helper could not be read; the totals leave it out");
                    continue;
                }
            };
            let helper = match view_from_record(record, false) {
                Ok(helper) => helper,
                Err(error) => {
                    tracing::warn!(task = %view.id, %run, %error, "a helper has an unreadable state; the totals leave it out");
                    continue;
                }
            };
            let (more_totals, more_sandbox) = counted(&helper.state);
            totals.merge(&more_totals);
            sandbox.merge(&more_sandbox);
            added = true;
            queue.extend(owed(run, &helper.state));
        }
        if !added {
            return Cow::Borrowed(view);
        }
        let mut full = view.clone();
        if let Value::Object(state) = &mut full.state {
            for (name, value) in [
                ("usage_totals", serde_json::to_value(&totals)),
                ("sandbox_usage", serde_json::to_value(&sandbox)),
            ] {
                match value {
                    Ok(value) => {
                        state.insert(name.to_owned(), value);
                    }
                    Err(error) => {
                        tracing::warn!(task = %view.id, %error, "the helpers' totals could not be added");
                    }
                }
            }
        }
        Cow::Owned(full)
    }
}
