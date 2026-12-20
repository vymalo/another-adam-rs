//! `resources/v1` (ADR 0117): what the agent's pools hold, said to the callers the deployment named.
//!
//! A caller whose subject is in [`Resources::recipients`] is sent, as a `working` status update with
//! **no message** and the report in `metadata` under the extension's URI, the report of the process's
//! pools: once when the task starts to work, then at most every [`INTERVAL`] while it works.
//!
//! ```json
//! {"https://agents.vymalo.com/a2a/extensions/resources/v1": {
//!   "pools": {"modelCalls": {"limit": 2, "inUse": 1, "waiting": 0},
//!             "processes": {"limit": null, "inUse": 3, "waiting": 0}},
//!   "tokens": {"limit": 60000, "available": 41200}}}
//! ```
//!
//! `limit: null` means no ceiling, never `0`. `commandMemory` counts MiB; the other pools count one per
//! item. `tokens` is absent when the budget meters none. No person, run or conversation is in it.
//! A caller that is not a recipient is sent nothing and told nothing: no error says who is.
//!
//! The report is built by one function, [`report`], over [`adam_budget::Usage`], the value both
//! `Admission::snapshot` and `Engine::resources().usage()` give, so the embedded stream and the
//! served one cannot differ. A failure to read it never fails or delays a task: that report is
//! skipped and the next tick tries again.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

use a2a::{TaskState, TaskStatus, TaskStatusUpdateEvent};
use adam_a2a::{RESOURCES_EXTENSION, TaskEvent};
use adam_budget::Usage;
use serde_json::{Map, Value, json};

/// The most often a report is sent to one subscriber (ADR 0065 decision 9, ADR 0117): the rate of
/// the embedded stream's `Resources` event.
pub const INTERVAL: Duration = Duration::from_secs(2);

/// Where a report is read: the process's pools now, or `None` when they cannot be read.
pub type UsageSource = Arc<dyn Fn() -> Option<Usage> + Send + Sync>;

/// `resources/v1` as the deployment turned it on: the pools to read and the callers who may read
/// them.
#[derive(Clone)]
pub struct Resources {
    source: UsageSource,
    recipients: Arc<HashSet<String>>,
}

impl std::fmt::Debug for Resources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resources")
            .field("recipients", &self.recipients.len())
            .finish_non_exhaustive()
    }
}

impl Resources {
    /// Report `source` to the callers whose subject (`Caller::subject`, `token-<index>`) is in
    /// `recipients`. An empty set has no recipient: nothing is ever sent.
    pub fn new(source: UsageSource, recipients: impl IntoIterator<Item = String>) -> Self {
        Self {
            source,
            recipients: Arc::new(recipients.into_iter().collect()),
        }
    }

    /// Whether `subject` is a recipient.
    #[must_use]
    pub fn sends_to(&self, subject: &str) -> bool {
        self.recipients.contains(subject)
    }

    /// The status update that says the pools now, or `None` when they cannot be read. A source that
    /// panics is the same as one that says nothing: the report is skipped, the task is not touched.
    pub(crate) fn event(&self, task_id: &str, context_id: &str) -> Option<TaskEvent> {
        let usage = catch_unwind(AssertUnwindSafe(|| (self.source)())).ok()??;
        Some(TaskEvent::Status(TaskStatusUpdateEvent {
            task_id: task_id.to_owned(),
            context_id: context_id.to_owned(),
            status: TaskStatus {
                state: TaskState::Working,
                message: None,
                timestamp: Some(chrono::Utc::now()),
            },
            metadata: Some(HashMap::from([(
                RESOURCES_EXTENSION.to_owned(),
                report(&usage),
            )])),
        }))
    }
}

/// A source that reads `admission`, the process's pools ([`adam_budget::Admission::snapshot`]): what
/// a binary that built an admission gives [`Resources`].
#[must_use]
pub fn admission_source(admission: adam_budget::DynAdmission) -> UsageSource {
    Arc::new(move || Some(admission.snapshot()))
}

/// What a deployment that gave the process no admission reports: every pool with no ceiling and
/// nothing held, as `Engine::resources` says for an engine with no admission.
#[must_use]
pub fn unlimited() -> Usage {
    Usage::new(
        adam_budget::Pool::ALL.map(|pool| {
            adam_budget::PoolUsage::new(pool, adam_budget::Budget::UNLIMITED.ceiling(pool), 0, 0)
        }),
        None,
    )
}

/// The wire form of `usage`: `{"pools": {"<pool>": {"limit", "inUse", "waiting"}}, "tokens"?}`.
/// Pool keys are camelCase; an unlimited pool has `"limit": null`.
#[must_use]
pub fn report(usage: &Usage) -> Value {
    let pools: Map<String, Value> = usage
        .pools()
        .map(|line| {
            (
                camel(line.pool().as_str()),
                json!({
                    "limit": line.limit().at_most(),
                    "inUse": line.in_use(),
                    "waiting": line.waiting(),
                }),
            )
        })
        .collect();
    let mut members = Map::new();
    members.insert("pools".into(), Value::Object(pools));
    if let Some(tokens) = usage.tokens() {
        members.insert(
            "tokens".into(),
            json!({"limit": tokens.limit(), "available": tokens.available()}),
        );
    }
    Value::Object(members)
}

/// `model_calls` as `modelCalls`.
fn camel(snake: &str) -> String {
    let mut out = String::with_capacity(snake.len());
    let mut up = false;
    for c in snake.chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use adam_budget::{Limit, Pool, PoolUsage, TokenUsage};

    use super::*;

    fn usage() -> Usage {
        Usage::new(
            [
                PoolUsage::new(Pool::ModelCalls, Limit::AtMost(2), 1, 0),
                PoolUsage::new(Pool::Processes, Limit::Unlimited, 3, 2),
                PoolUsage::new(Pool::CommandMemory, Limit::AtMost(512), 100, 0),
            ],
            Some(TokenUsage::new(60_000, 41_200)),
        )
    }

    #[test]
    fn pool_keys_are_camel_case_and_an_unlimited_pool_is_null_never_zero() {
        let said = report(&usage());
        assert_eq!(
            said,
            json!({
                "pools": {
                    "modelCalls": {"limit": 2, "inUse": 1, "waiting": 0},
                    "processes": {"limit": null, "inUse": 3, "waiting": 2},
                    "commandMemory": {"limit": 512, "inUse": 100, "waiting": 0},
                },
                "tokens": {"limit": 60_000, "available": 41_200},
            })
        );
    }

    #[test]
    fn tokens_are_left_out_when_the_budget_meters_none() {
        let said = report(&Usage::new([], None));
        assert_eq!(said, json!({"pools": {}}));
    }

    #[test]
    fn every_pool_has_a_camel_case_key_and_the_report_names_no_device() {
        let said = report(&unlimited());
        let pools = said["pools"].as_object().unwrap();
        let keys: Vec<&str> = pools.keys().map(String::as_str).collect();
        let mut expected = [
            "runs",
            "modelCalls",
            "toolCalls",
            "processes",
            "git",
            "mcpServers",
            "commandMemory",
        ];
        let mut got = keys.clone();
        got.sort_unstable();
        expected.sort_unstable();
        assert_eq!(got, expected);
        for line in pools.values() {
            assert_eq!(line, &json!({"limit": null, "inUse": 0, "waiting": 0}));
        }
        assert!(said.get("device").is_none() && said.get("tokens").is_none());
    }

    #[test]
    fn a_source_that_fails_or_panics_gives_no_event() {
        let none = Resources::new(Arc::new(|| None), ["token-0".to_owned()]);
        assert!(none.event("t", "c").is_none());
        let panics = Resources::new(Arc::new(|| panic!("no pools")), ["token-0".to_owned()]);
        assert!(panics.event("t", "c").is_none());
    }

    #[test]
    fn the_event_is_a_working_update_with_no_message_and_the_report_under_the_uri() {
        let on = Resources::new(Arc::new(|| Some(usage())), ["token-0".to_owned()]);
        let Some(TaskEvent::Status(update)) = on.event("t", "c") else {
            panic!("a status update");
        };
        assert_eq!(update.status.state, TaskState::Working);
        assert!(update.status.message.is_none());
        let metadata = update.metadata.unwrap();
        assert_eq!(metadata.len(), 1);
        assert_eq!(metadata[RESOURCES_EXTENSION], report(&usage()));
    }

    #[test]
    fn only_a_named_subject_is_a_recipient() {
        let on = Resources::new(Arc::new(|| None), ["token-1".to_owned()]);
        assert!(on.sends_to("token-1") && !on.sends_to("token-0"));
        assert!(!Resources::new(Arc::new(|| None), []).sends_to("token-0"));
    }
}
