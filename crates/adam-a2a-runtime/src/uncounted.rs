//! The totals of a cancelled or failed task hold the helpers its run had not counted.
//!
//! A run that is cancelled or fails does not add the helpers it still owes to its own totals, so a
//! read of its task adds them ([`Runtime::owed_usage`](adam_runtime::Runtime::owed_usage)). Nothing
//! is written: the run's state is as the agent left it.

use std::borrow::Cow;

use adam_core::RunStatus;
use adam_runtime::{RunView, SandboxUsage, UsageTotals};
use serde_json::Value;

use crate::RuntimeTaskBackend;

impl RuntimeTaskBackend {
    /// `view` with the totals of the helpers it had not counted added to its own, when its run was
    /// cancelled or failed; `view` itself, with no read, for every other run. A helper that cannot
    /// be read is left out: the task is served with the totals that are known.
    pub(crate) async fn with_uncounted<'a>(&self, view: &'a RunView) -> Cow<'a, RunView> {
        if view.status != RunStatus::Failed {
            return Cow::Borrowed(view);
        }
        let owed = self.runtime.owed_usage(view.id, &view.state).await;
        if owed.totals.is_empty() && owed.sandbox == SandboxUsage::default() {
            return Cow::Borrowed(view);
        }
        let member = |name: &str| view.state.get(name).cloned().unwrap_or_default();
        let mut totals: UsageTotals =
            serde_json::from_value(member("usage_totals")).unwrap_or_default();
        let mut sandbox: SandboxUsage =
            serde_json::from_value(member("sandbox_usage")).unwrap_or_default();
        totals.merge(&owed.totals);
        sandbox.merge(&owed.sandbox);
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
