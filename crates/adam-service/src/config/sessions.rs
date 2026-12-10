//! [`SessionSettings`]: the session limits every role reads.

use super::*;

/// The default of `SESSION_IDLE_DAYS`.
pub const DEFAULT_SESSION_IDLE_DAYS: u64 = 7;

/// The most `SESSION_IDLE_DAYS` may say.
pub const MAX_SESSION_IDLE_DAYS: u64 = 365;

/// `SESSION_MAX_OPEN`, `SESSION_MAX_WORKING`, `SESSION_MAX_ROUNDS` and `SESSION_IDLE_DAYS`
/// ([ADR 0045](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0045-a-subagent-can-run-in-the-background-as-a-session.md)
/// decision 5): what the deployment allows of the sessions of one conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionSettings {
    /// The most open, the most working and the most rounds. The root agent's file may lower each
    /// (`AgentDef::session_limits` of `adam-assembly` takes these).
    pub limits: SessionLimits,
    /// How long a kept-open session may sit idle (its latest round ended, nobody wrote to it)
    /// before it reads closed ([`RuntimeOptions::session_idle_ttl`]).
    pub idle_ttl: Duration,
    /// `MAX_PARALLEL_TOOL_CALLS`, for the bounds of a person's `start.config` on **every role**
    /// (ADR 0054 decision 2): a control plane binds no agent, and holds a `config` to the same
    /// numbers the workers' session tools do. 1 to [`MAX_PARALLEL_TOOL_CALLS_LIMIT`], else
    /// [`DEFAULT_MAX_PARALLEL_TOOL_CALLS`]. Read **leniently**: a value out of range is the
    /// default here and no problem (the roles that run workers refuse it, with
    /// [`WorkerSettings::max_parallel_tool_calls`], and no worker runs on it), so a control plane
    /// still starts as it did.
    pub max_parallel_tool_calls: usize,
}

impl Default for SessionSettings {
    fn default() -> Self {
        Self {
            max_parallel_tool_calls: DEFAULT_MAX_PARALLEL_TOOL_CALLS,
            limits: SessionLimits::default(),
            idle_ttl: Duration::from_secs(DEFAULT_SESSION_IDLE_DAYS * 24 * 3600),
        }
    }
}

impl SessionSettings {
    /// Read the four variables, each the default when unset or blank; a value out of its range,
    /// and a `SESSION_MAX_WORKING` that is set and above `SESSION_MAX_OPEN`, are problems (and the
    /// default). A `SESSION_MAX_WORKING` that is not set is cut down to `SESSION_MAX_OPEN`, so
    /// setting a small `SESSION_MAX_OPEN` alone is not an error.
    pub fn parse(lookup: &impl Fn(&str) -> Option<String>, problems: &mut Vec<String>) -> Self {
        let get = |name: &str| not_blank(lookup, name);
        let default = Self::default();
        // The value, and whether it is usable: a bad one is a problem and the default.
        let mut bounded = |name: &str, default: u32, low: u32, high: u32| {
            let before = problems.len();
            let n = parse_or(&get, name, default, problems);
            if problems.len() != before {
                return (default, false);
            }
            if (low..=high).contains(&n) {
                return (n, true);
            }
            problems.push(format!("{name} must be between {low} and {high}, got {n}"));
            (default, false)
        };
        let page = u32::try_from(adam_runtime::MAX_SESSION_PAGE).unwrap_or(100);
        let (max_open, open_ok) = bounded("SESSION_MAX_OPEN", default.limits.max_open(), 1, page);
        let working_set = get("SESSION_MAX_WORKING").is_some();
        let (max_working, working_ok) = bounded(
            "SESSION_MAX_WORKING",
            // Unset: the default, never more than may be open.
            default.limits.max_working().min(max_open),
            1,
            SessionLimits::MAX_WORKING_BOUND,
        );
        let (low, high) = SessionLimits::MAX_ROUNDS_BOUNDS;
        let (max_rounds, _) = bounded("SESSION_MAX_ROUNDS", default.limits.max_rounds(), low, high);
        let days = parse_or(
            &get,
            "SESSION_IDLE_DAYS",
            DEFAULT_SESSION_IDLE_DAYS,
            problems,
        );
        let days = if (1..=MAX_SESSION_IDLE_DAYS).contains(&days) {
            days
        } else {
            problems.push(format!(
                "SESSION_IDLE_DAYS must be between 1 and {MAX_SESSION_IDLE_DAYS}, got {days}"
            ));
            DEFAULT_SESSION_IDLE_DAYS
        };
        // Only two values that are each fine can conflict; a bad one is already a problem.
        if open_ok && working_ok && working_set && max_working > max_open {
            problems.push(format!(
                "SESSION_MAX_WORKING ({max_working}) is more than SESSION_MAX_OPEN ({max_open})"
            ));
        }
        let limits =
            SessionLimits::new(max_open, max_working, max_rounds).unwrap_or(default.limits);
        // The roles that run workers report a bad value (`WorkerSettings`); here it is the
        // default, never a second problem and never a reason for a control plane not to start.
        let max_parallel_tool_calls = parse_max_parallel(&get, &mut Vec::new());
        Self {
            max_parallel_tool_calls,
            limits,
            idle_ttl: Duration::from_secs(days * 24 * 3600),
        }
    }
}
