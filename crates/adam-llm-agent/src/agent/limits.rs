//! Run limits, model bindings and the end-of-run decision.

use super::*;

/// What the model is asked in the closing turn, the last model call of a run that reached
/// `max_turns` or `max_tool_calls`. Sent after the history, as a user message that is not kept in it.
pub const CLOSING_TURN: &str = "You have used all the steps this run may take. Do not call any \
tool. Reply in plain words: what you did, what is finished, and what is still left to do.";

/// What the model is told about the language the person's interface names (`locale/v1`, ADR 0069).
/// Sent before the closing turn, as a user message that is not kept in the history, and never in
/// `system`: the stable prefix of ADR 0044 keeps its bytes, so a provider's prompt cache still hits,
/// and the language belongs to the message that named it.
pub fn interface_language_turn(tag: &str) -> String {
    format!(
        "The person's interface language is {tag}: answer in it, and follow the person when they \
write in another language. Never translate code, paths or command output."
    )
}

/// What the model is told about today (`current_date:` of the agent's folder, `date` as
/// `2026-12-26`, UTC). Sent after the history on every call, as a user message that is not kept in
/// it, and never in `system`, like [`interface_language_turn`]. It names the day and no time, so the
/// calls of a day are told the same; [`CURRENT_TIME_TOOL`](crate::CURRENT_TIME_TOOL) answers the time.
pub fn current_date_turn(date: &str) -> String {
    format!(
        "Today is {date} (UTC). Your training ended before that, so the newest product, version or \
event you remember may be out of date: look up what is current, and search for it without a year or \
with this one."
    )
}

/// The most bytes of a tag this module prints: `adam_a2a::Locale`'s bound, restated here because
/// this crate does not depend on the A2A layer.
pub const MAX_INTERFACE_LANGUAGE_BYTES: usize = 64;

/// The interface language a run's context names ([`LOCALE_CONTEXT_KEY`]), when it is one to print: a
/// string of at most [`MAX_INTERFACE_LANGUAGE_BYTES`] bytes of ASCII letters, digits or `-` (the
/// characters of a BCP 47 `langtag`). A value that is anything else is ignored and nothing is sent, so
/// nothing a tool wrote can become a line of the prompt.
pub fn interface_language(context: &Map<String, Value>) -> Option<&str> {
    context
        .get(LOCALE_CONTEXT_KEY)
        .and_then(Value::as_str)
        .filter(|tag| {
            !tag.is_empty()
                && tag.len() <= MAX_INTERFACE_LANGUAGE_BYTES
                && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// What the model is told after a turn that reached the output limit while it was still thinking:
/// no words and no call, only reasoning. Kept in the history after that turn, except when the
/// next turn is the closing turn.
pub const THINKING_CUT_TURN: &str = "Your last turn reached the output limit while you were still \
thinking, before you wrote anything. Think briefly this time, then call a tool or answer.";

/// How many turns in a row may end at the output limit with reasoning only before the run fails
/// (each is continued with [`THINKING_CUT_TURN`] and counts as a model call against `max_turns`).
/// A turn with words or a tool call starts the count again.
pub const MAX_THINKING_CUTS: u32 = 2;

/// How many times `run.ending` hooks may keep one run going, unless the deployment says otherwise.
pub const DEFAULT_RUN_CONTINUATIONS: u32 = 3;
/// The most a deployment may allow ([`LlmAgentBuilder::max_run_continuations`]).
pub const MAX_RUN_CONTINUATIONS: u32 = 20;

/// What the journaled step `end:<turn>` records: whether the run ended or a hook kept it going.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct EndDecision {
    /// `allow`, `continue`, `capped` (a hook asked to go on past the cap), `stop` or `failed`.
    pub(super) verdict: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) plugin: Option<String>,
    /// The action a hook asked for (ADR 0050, decision 11, slice H1d), recorded in the step
    /// itself: a replay that finds the step recorded asks no hook again, and the loop performs
    /// the action as its own journaled step after this one. Absent when the hook did not ask for
    /// one, and from a journal written before H1d.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) action: Option<adam_plugin::HookAction>,
}

/// Asks the `run.ending` hooks about the answer; a retryable failure fails the try.
pub(super) fn ask_end(
    hooks: &HookSet,
    text: &str,
    continuations: u32,
    cap: u32,
) -> Result<EndDecision, String> {
    let end = HookedEnd {
        text,
        continuations,
    };
    let one = |verdict: &str,
               reason: Option<String>,
               plugin: Option<&str>,
               action: Option<adam_plugin::HookAction>| EndDecision {
        verdict: verdict.into(),
        reason,
        plugin: plugin.map(str::to_owned),
        action,
    };
    match hooks.run_ending(&end) {
        // No plugin decided: the end is allowed.
        Ok(None) => Ok(EndDecision {
            verdict: "allow".into(),
            reason: None,
            plugin: None,
            action: None,
        }),
        // A plugin decided: the verdict is the decision. An action is a decision with something to
        // perform beyond the verdict (slice H1d): the end is allowed, and the action (recorded
        // here) is performed as the loop's own step after this one.
        Ok(Some(adam_plugin::Decided { plugin, verdict })) => Ok(match verdict {
            Decision::Continue => one("allow", None, Some(plugin), None),
            Decision::Act(action) => one("allow", None, Some(plugin), Some(action)),
            Decision::Deny(reason) if continuations >= cap => {
                one("capped", Some(reason), Some(plugin), None)
            }
            Decision::Deny(reason) => one("continue", Some(reason), Some(plugin), None),
            Decision::Stop(reason) => one("stop", Some(reason), Some(plugin), None),
            Decision::Ask(reason) => one(
                "failed",
                Some(format!(
                    "the hook gave a verdict run.ending does not have: {reason}"
                )),
                Some(plugin),
                None,
            ),
        }),
        Err(error) if error.is_retryable() => Err(format!("{}: {}", error.plugin, error.reason)),
        Err(error) => Ok(one("failed", Some(error.reason), Some(&error.plugin), None)),
    }
}

/// The history budget of an agent whose `limits.max_history_tokens` is omitted, in tokens (ADR 0088):
/// [`Limits::default`]'s. The budget a run compacts at is the smaller of this and what the model's
/// window leaves, so a known smaller window still wins.
pub const DEFAULT_MAX_HISTORY_TOKENS: u32 = 200_000;

/// Bounds on one run. A run that reaches `max_turns` or `max_tool_calls` gets one closing model
/// call in which it may call no tool, and ends with that answer marked `limited` (the output's
/// `limited` and `limit`); if the closing call says nothing the run fails with a message naming the
/// limit (`RunView::error`). The history limit shortens old tool outputs instead (see
/// [`max_history_tokens`](Self::max_history_tokens)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Most model calls that may be followed by tools in one run. The call after them is the
    /// closing turn: one more, with the tools offered but none callable.
    pub max_turns: u32,
    /// Most tool calls in one run, counted when the model requests them. A
    /// model turn whose calls would go over the limit has none of them run (each is answered
    /// "not run"), and the next call is the closing turn.
    pub max_tool_calls: u32,
    /// Passed to the model as `max_output_tokens`; `0` leaves it to the model. The assembly
    /// resolves it per model from the agent's folder, its `model_preset`, the model's profile and
    /// the 128,000 fallback, then clamps it to the model's limit and window (ADR 0064); a host that
    /// builds an agent by hand gets this default, 4,096, and no resolution or clamp.
    pub max_output_tokens: u32,
    /// Budget for the history sent to the model, estimated as characters / 4.
    /// Over it, old tool outputs are truncated **in the stored history**, with an explicit marker,
    /// down to three quarters of the budget (so that it happens rarely and each request starts with
    /// the one before: [`Conversation::shortenings`] says when); the results the model has not seen
    /// yet are never touched, and the journal still holds the original outputs. `0` disables
    /// truncation, and the window's budget alone decides when the run compacts. Default
    /// [`DEFAULT_MAX_HISTORY_TOKENS`].
    pub max_history_tokens: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_turns: 50,
            max_tool_calls: 200,
            max_output_tokens: 4096,
            max_history_tokens: DEFAULT_MAX_HISTORY_TOKENS,
        }
    }
}

/// The key the loop gives a model client to route the requests of one conversation to the same cache:
/// the first 32 hex digits of the SHA-256 of the conversation id. The id itself never leaves, and the
/// length is bounded whatever the id is.
pub(super) fn prompt_cache_key(conversation_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(conversation_id.as_bytes());
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// The effort the run's context names ([`REASONING_EFFORT_CONTEXT_KEY`]): the `effort` member of
/// `{"effort": "<level>"}`. A value of another shape, or a word that is not a level, is ignored:
/// the A2A front refuses it before the message is written (ADR 0063).
pub(super) fn context_effort(context: Option<&Arc<Map<String, Value>>>) -> Option<ReasoningEffort> {
    context?
        .get(REASONING_EFFORT_CONTEXT_KEY)?
        .get("effort")?
        .as_str()?
        .parse()
        .ok()
}

/// The reasoning levels an alias declares, as a sentence: `low, medium or high`, or a phrase for
/// an alias that declares none. Used in the refusal of a session's undeclared level.
pub(super) fn levels_sentence(levels: &[ReasoningEffort]) -> String {
    match levels.split_last() {
        None => "it declares no reasoning level".to_owned(),
        Some((last, [])) => format!("its only level is {last}"),
        Some((last, rest)) => {
            let words: Vec<&str> = rest.iter().map(|level| level.as_str()).collect();
            format!("its levels are {} or {last}", words.join(", "))
        }
    }
}

/// The model a run's call may be bound to besides the agent's own, with what its profile resolves
/// for it: the alias, the output cap and the default reasoning level (ADR 0064, amended 2026-11-23).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelBinding {
    /// The gateway alias the request names.
    pub alias: String,
    /// The output cap of a request to it, resolved and clamped as the agent's own is
    /// (`Limits::max_output_tokens`; `0` leaves it to the model).
    pub max_output_tokens: u32,
    /// The reasoning level its requests ask for unless the run's context names one.
    pub reasoning_effort: Option<ReasoningEffort>,
}

impl ModelBinding {
    /// A binding to `alias` with the output cap `max_output_tokens` and no reasoning level.
    pub fn new(alias: impl Into<String>, max_output_tokens: u32) -> Self {
        Self {
            alias: alias.into(),
            max_output_tokens,
            reasoning_effort: None,
        }
    }

    /// The same binding with the default reasoning level `effort`.
    #[must_use]
    pub fn reasoning_effort(mut self, effort: Option<ReasoningEffort>) -> Self {
        self.reasoning_effort = effort;
        self
    }
}

/// The model alias the run's context names ([`MODEL_CONTEXT_KEY`]): the `model` member of
/// `{"model": "<alias>"}`. A value of another shape is ignored.
pub(super) fn context_model(context: &Map<String, Value>) -> Option<&str> {
    context
        .get(MODEL_CONTEXT_KEY)?
        .get("model")?
        .as_str()
        .filter(|alias| !alias.is_empty())
}

/// The model a model call of a run is made to: its alias, output cap and default reasoning level.
pub(super) struct LiveModel<'a> {
    pub(super) alias: &'a str,
    pub(super) max_output_tokens: u32,
    pub(super) reasoning_effort: Option<ReasoningEffort>,
}
