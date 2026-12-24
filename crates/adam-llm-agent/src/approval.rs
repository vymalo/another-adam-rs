//! What a person is shown of a call that waits for their approval (`approvals/v1`), and the typed
//! answer the front hands the loop.
//!
//! The rule is **what is shown is what runs**: [`ApprovalShown`] holds the call's arguments whole, or
//! it says [`cut`](ApprovalShown::cut), and a client then offers no plain Allow. A call that cannot
//! be shown within the bounds of the contract, or whose id cannot name it alone, has none, and the
//! question stays in words.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::conversation::{CALLER_CONTEXT_KEY, Conversation};
use crate::step_io::StepIo;

/// The key of an inbound payload that holds the person's typed answer to an approval:
/// `{"callId", "decision": {"type": "allow"} | {"type": "refuse", "reason"?}}`. The front writes it
/// after it checked the answer, and takes out any a message brought.
pub const APPROVAL_ANSWER_KEY: &str = "approval_answer";

/// The key of an inbound payload (`true`) that says the client which sent the message answers
/// approvals by the call's id: its words never allow a call that is shown.
pub const APPROVALS_ACTIVE_KEY: &str = "approvals_active";

/// The most bytes of a call's arguments, serialized, that are shown whole: 16 KiB.
pub const MAX_SHOWN_ARGUMENTS_BYTES: usize = 16 * 1024;

/// The most bytes of the question shown: 4 KiB.
pub const MAX_SHOWN_QUESTION_BYTES: usize = 4 * 1024;

/// The most characters of a call id or a tool name that can be shown.
const MAX_NAME_CHARS: usize = 128;

/// What a client is shown of a call that waits for approval, through the agent's redactor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalShown {
    /// What the hook asked, at most [`MAX_SHOWN_QUESTION_BYTES`].
    pub question: String,
    /// The arguments the call runs with; `None` when they are not all here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Map<String, Value>>,
    /// Something is not shown as it is: arguments left out or masked, or a question cut short.
    pub cut: bool,
}

impl ApprovalShown {
    /// What is shown of the call `call_id` of `tool`; `None` when it cannot be put to the person as
    /// data: a name over the contract's bounds, or an id this run already asked about (an earlier
    /// answer that arrives late must not decide another call).
    pub(crate) fn of(
        state: &Conversation,
        io: &StepIo,
        (call_id, tool): (&str, &str),
        question: &str,
        arguments: &Value,
    ) -> Option<Self> {
        if !nameable(call_id)
            || !nameable(tool)
            || state.approvals_asked.iter().any(|c| c == call_id)
        {
            return None;
        }
        let scrubbed = io.scrub(question);
        let kept = head(&scrubbed, MAX_SHOWN_QUESTION_BYTES);
        let shortened = kept.len() < scrubbed.len();
        let (arguments, partial) = io.shown_whole(arguments, MAX_SHOWN_ARGUMENTS_BYTES);
        Some(Self {
            question: kept.to_owned(),
            arguments,
            cut: partial || shortened,
        })
    }
}

/// The longest start of `text` within `max` bytes.
fn head(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Whether `name` is one line of 1 to [`MAX_NAME_CHARS`] characters.
fn nameable(name: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && !name.chars().any(char::is_control)
}

/// A person's typed answer, as [`APPROVAL_ANSWER_KEY`] carries it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TypedAnswer {
    pub(crate) call_id: String,
    pub(crate) decision: TypedDecision,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(crate) enum TypedDecision {
    Allow,
    Refuse {
        #[serde(default)]
        reason: Option<String>,
    },
}

/// Whether `payload` is a typed answer, readable or not: it is never read as a person's words.
pub(crate) fn is_typed(payload: &Value) -> bool {
    payload.get(APPROVAL_ANSWER_KEY).is_some()
}

/// The typed answer of `payload` when it is for the call `state` holds.
pub(crate) fn answer_for_held(state: &Conversation, payload: &Value) -> Option<TypedAnswer> {
    let answer: TypedAnswer =
        serde_json::from_value(payload.get(APPROVAL_ANSWER_KEY)?.clone()).ok()?;
    let held = state.approval.as_ref()?;
    (!held.approved && held.shown.is_some() && held.call_id == answer.call_id).then_some(answer)
}

/// Whether the sender of `payload` answers approvals by the call's id.
pub(crate) fn answers_by_id(payload: &Value) -> bool {
    payload.get(APPROVALS_ACTIVE_KEY) == Some(&Value::Bool(true))
}

/// Whether another agent, and no person, is behind the newest message of the run that said who it
/// was sent for. An entry that cannot be read counts as an agent (fail closed).
pub(crate) fn asked_by_an_agent(context: &Map<String, Value>) -> bool {
    context
        .get(CALLER_CONTEXT_KEY)
        .filter(|entry| !entry.is_null())
        .is_some_and(|entry| entry.get("caller").and_then(Value::as_str) != Some("main"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn shown(io: &StepIo, question: &str, arguments: &Value) -> ApprovalShown {
        ApprovalShown::of(
            &Conversation::default(),
            io,
            ("c1", "effect"),
            question,
            arguments,
        )
        .expect("shown")
    }

    #[test]
    fn arguments_within_the_bound_are_shown_whole() {
        // Longer than a step's 512 characters and 4 KiB: a step cuts it, an approval must not.
        let arguments = json!({"body": "x".repeat(9000), "n": {"deep": [1, "two"]}});
        let shown = shown(&StepIo::default(), "may I?", &arguments);
        assert_eq!(shown.arguments.map(Value::Object), Some(arguments));
        assert!(!shown.cut);
    }

    #[test]
    fn what_is_left_out_or_masked_is_said() {
        let io = StepIo::default();
        let big = shown(
            &io,
            "q",
            &json!({"body": "x".repeat(MAX_SHOWN_ARGUMENTS_BYTES)}),
        );
        assert_eq!((big.arguments, big.cut), (None, true));
        let text = shown(&io, "q", &json!("not an object"));
        assert_eq!((text.arguments, text.cut), (None, true));
        let off = shown(&StepIo::off(), "q", &json!({"a": 1}));
        assert_eq!((off.arguments, off.cut), (None, true));
        let masking = StepIo::default().redact(|t| t.replace("hunter2", crate::REDACTED_MARKER));
        let masked = shown(&masking, "use hunter2?", &json!({"key": "hunter2"}));
        assert!(masked.cut);
        assert!(!serde_json::to_string(&masked).unwrap().contains("hunter2"));
        // A control character would hide on the card what the call runs with.
        let hidden = shown(&io, "q", &json!({"cmd": "ls\u{8}\u{8}rm"}));
        assert!(hidden.cut);
    }

    #[test]
    fn a_call_with_no_arguments_is_whole() {
        for none in [json!({}), Value::Null] {
            let shown = shown(&StepIo::default(), "q", &none);
            assert_eq!((shown.arguments, shown.cut), (Some(Map::new()), false));
        }
    }

    #[test]
    fn a_long_question_is_cut_on_a_character_and_said() {
        let shown = shown(&StepIo::default(), &"é".repeat(3000), &json!({}));
        assert!(shown.question.len() <= MAX_SHOWN_QUESTION_BYTES && shown.cut);
    }

    #[test]
    fn a_name_that_cannot_be_shown_or_an_id_asked_before_stays_in_words() {
        let io = StepIo::default();
        let mut state = Conversation::default();
        let of = |state: &Conversation, id: &str| {
            ApprovalShown::of(state, &io, (id, "effect"), "q", &json!({}))
        };
        assert!(of(&state, "").is_none());
        assert!(of(&state, "a\nb").is_none());
        assert!(of(&state, &"c".repeat(129)).is_none());
        assert!(of(&state, "c1").is_some());
        state.approvals_asked.push("c1".into());
        assert!(of(&state, "c1").is_none());
        assert!(of(&state, "c2").is_some());
    }

    #[test]
    fn only_the_main_caller_or_no_grant_is_a_person() {
        let of = |entry: Value| {
            asked_by_an_agent(json!({ CALLER_CONTEXT_KEY: entry }).as_object().unwrap())
        };
        assert!(!asked_by_an_agent(&Map::new()));
        assert!(!of(Value::Null));
        assert!(!of(json!({"caller": "main"})));
        assert!(of(json!({"caller": "ask:1"})));
        assert!(of(json!({"caller": "unreadable"})));
        assert!(of(json!("main")));
    }
}
