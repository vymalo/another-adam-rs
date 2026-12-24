//! `approvals/v1` on a run: the call it holds as a data part of its `input-required` status, and the
//! person's typed answer to it.
//!
//! Only a request that **activated** the extension sees the part or may answer with one. For such a
//! request words never allow a call that is shown: a message with words is refused while the call
//! waits. A client without it reads the question in words and answers in words, as before.
//!
//! What a client is shown is decided once, by the loop, when the call is asked about
//! (`adam_llm_agent::ApprovalShown`): this module reads it from the run's record. A call with
//! nothing to show is asked about in words, whoever reads the task.

use a2a::{Message, Part, PartContent, TaskState, TaskStatus};
use adam_a2a::{
    APPROVAL_ANSWER_MEDIA_TYPE, APPROVAL_MEDIA_TYPE, APPROVALS_EXTENSION, BackendError, Caller,
};
use adam_core::RunStatus;
use adam_runtime::{Inbound, RunView};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::caller::{CONTEXT_CALLER, asked_by_an_agent};
use crate::child_sessions::{ContextKind, kind_of};
use crate::vymalo::claims_media;

/// The key of the inbound payload that carries a checked answer. It is
/// `adam_llm_agent::APPROVAL_ANSWER_KEY` (a test keeps the two equal).
pub const PAYLOAD_APPROVAL_ANSWER: &str = "approval_answer";

/// The key of the inbound payload that says the request activated `approvals/v1`. It is
/// `adam_llm_agent::APPROVALS_ACTIVE_KEY` (a test keeps the two equal).
pub const PAYLOAD_APPROVALS_ACTIVE: &str = "approvals_active";

/// The reason an answer to a call the task does not hold is refused with: another id, a second
/// answer, or one that came too late. Nothing is delivered.
pub const APPROVAL_NOT_WAITING: &str = "the task does not wait for an answer to this call";

/// The reason a message with words is refused with while a call it is shown waits for the person.
pub const APPROVAL_PENDING: &str =
    "a call waits for the person's approval: answer it by its callId (approvals/v1) first";

/// The most characters of the reason of a refusal.
const MAX_REASON_CHARS: usize = 500;

/// What stands for the words of an answer, which has none. The loop never reads it.
const ANSWER_TEXT: &str = "(an answer to an approval)";

/// A person's answer to a call, as `application/vnd.vymalo.approval-answer+json` carries it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Answer {
    pub(crate) call_id: String,
    decision: Decision,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Decision {
    Allow,
    Refuse {
        #[serde(default)]
        reason: Option<String>,
    },
}

impl Answer {
    fn payload(&self) -> Value {
        let decision = match &self.decision {
            Decision::Allow => json!({"type": "allow"}),
            Decision::Refuse { reason: None } => json!({"type": "refuse"}),
            Decision::Refuse {
                reason: Some(reason),
            } => json!({"type": "refuse", "reason": reason}),
        };
        json!({"callId": self.call_id, "decision": decision})
    }
}

/// Whether `message` carries a part of the answer's media type, readable or not.
pub(crate) fn carries_answer(message: &Message) -> bool {
    message
        .parts
        .iter()
        .any(|part| claims_media(part, APPROVAL_ANSWER_MEDIA_TYPE))
}

/// The answer `message` carries, if any.
///
/// # Errors
///
/// `InvalidParams` when the request did not activate the extension, the answer is not the only part,
/// or it is malformed. Nothing is written, and it is never read as words.
pub(crate) fn answer_of(
    caller: &Caller,
    message: &Message,
) -> Result<Option<Answer>, BackendError> {
    if !carries_answer(message) {
        return Ok(None);
    }
    let refused = |why: &str| Err(BackendError::InvalidParams(format!("approvals/v1: {why}")));
    if !caller.has_extension(APPROVALS_EXTENSION) {
        return refused("the request did not activate the extension");
    }
    let [part] = message.parts.as_slice() else {
        return refused("an answer is the only part of its message");
    };
    let PartContent::Data(data) = &part.content else {
        return refused("an answer is a data part");
    };
    let Ok(answer) = serde_json::from_value::<Answer>(data.clone()) else {
        return refused("the answer needs a callId and a decision of type allow or refuse");
    };
    if let Decision::Refuse {
        reason: Some(reason),
    } = &answer.decision
        && reason.chars().count() > MAX_REASON_CHARS
    {
        return refused("the reason is longer than 500 characters");
    }
    Ok(Some(answer))
}

/// `message` with words in the place of its answer, for the inbound function, which refuses a
/// message with none: everything else the message says of its sender is read as usual.
pub(crate) fn worded(message: &Message) -> Message {
    let mut worded = message.clone();
    worded.parts = vec![Part::text(ANSWER_TEXT)];
    worded
}

/// Put what the request says of approvals in `inbound`'s payload, and take out whatever the inbound
/// function left under the two keys: only a checked answer reaches the loop.
pub(crate) fn put(caller: &Caller, answer: Option<&Answer>, inbound: &mut Inbound) {
    if let Some(payload) = inbound.payload.as_object_mut() {
        payload.remove(PAYLOAD_APPROVAL_ANSWER);
        payload.remove(PAYLOAD_APPROVALS_ACTIVE);
    }
    if !caller.has_extension(APPROVALS_EXTENSION) {
        return;
    }
    if let Value::String(text) = &inbound.payload {
        inbound.payload = json!({ "text": text });
    }
    if let Some(payload) = inbound.payload.as_object_mut() {
        payload.insert(PAYLOAD_APPROVALS_ACTIVE.to_owned(), json!(true));
        if let Some(answer) = answer {
            payload.insert(PAYLOAD_APPROVAL_ANSWER.to_owned(), answer.payload());
        }
    }
}

/// Whether the message was sent for an agent another agent asked: no person is behind it.
pub(crate) fn sent_for_an_agent(inbound: &Inbound) -> bool {
    asked_by_an_agent(
        inbound
            .payload
            .get("context")
            .and_then(|context| context.get(CONTEXT_CALLER)),
    )
}

/// The call the run holds for the person and can show: its id and the approval in its record. A run
/// that was just handed an answer still holds it until a worker reads it.
fn held(view: &RunView) -> Option<(&str, &Value)> {
    if view.status.is_terminal() {
        return None;
    }
    let approval = view.state.get("approval")?;
    let call_id = approval.get("call_id")?.as_str()?;
    let waits = view
        .state
        .pointer("/pending_wait/call_id")
        .and_then(Value::as_str)
        == Some(call_id);
    let approved = approval.get("approved") == Some(&Value::Bool(true));
    let shown = approval.get("shown").is_some_and(Value::is_object);
    let agent = asked_by_an_agent(
        view.state
            .get("context")
            .and_then(|context| context.get(CONTEXT_CALLER)),
    );
    (waits && !approved && shown && !agent).then_some((call_id, approval))
}

/// Whether the run holds the call `call_id` for an answer.
pub(crate) fn holds(view: &RunView, context_id: &str, call_id: &str) -> bool {
    is_root(context_id) && held(view).is_some_and(|(held, _)| held == call_id)
}

/// Whether the run has read the message `id`: an answer sent twice is one answer.
pub(crate) fn has_read(view: &RunView, id: &str) -> bool {
    !id.is_empty()
        && view
            .state
            .get("read_ids")
            .and_then(Value::as_array)
            .is_some_and(|read| read.iter().any(|r| r.as_str() == Some(id)))
}

/// Whether the task is parked on a call the client is shown: words are refused then.
pub(crate) fn is_offered(caller: &Caller, view: &RunView, context_id: &str) -> bool {
    caller.has_extension(APPROVALS_EXTENSION) && offered(view, context_id).is_some()
}

/// The helpers' own calls are asked about in words (version 1).
fn is_root(context_id: &str) -> bool {
    matches!(kind_of(context_id), ContextKind::Root)
}

/// The ask of a parked run as the contract writes it.
fn offered(view: &RunView, context_id: &str) -> Option<Value> {
    if view.status != RunStatus::Parked || !view.waiting || !is_root(context_id) {
        return None;
    }
    let (call_id, approval) = held(view)?;
    let shown = approval.get("shown")?;
    let mut ask = json!({
        "callId": call_id,
        "tool": approval.get("tool")?,
        "question": shown.get("question")?,
        "argumentsCut": shown.get("cut").and_then(Value::as_bool).unwrap_or(true),
    });
    if let Some(arguments) = shown.get("arguments") {
        ask["arguments"] = arguments.clone();
    }
    if let Some(expires) = approval.get("expires_at").filter(|at| at.is_string()) {
        ask["expiresAt"] = expires.clone();
    }
    Some(ask)
}

/// Add the ask to `status`, beside its words. The caller activated the extension.
pub(crate) fn offer(view: &RunView, context_id: &str, status: &mut TaskStatus) {
    if status.state != TaskState::InputRequired {
        return;
    }
    let Some(ask) = offered(view, context_id) else {
        return;
    };
    let Some(message) = &mut status.message else {
        return;
    };
    // The status says more than its words, so its message is another one than a client without the
    // extension reads. The id follows the call: every read of the same ask has the same one.
    message.message_id = crate::ids::status_message_id(
        &view.id.to_string(),
        "input-required",
        &format!(
            "{}\u{0}approval:{}",
            message.text().unwrap_or_default(),
            ask["callId"].as_str().unwrap_or_default()
        ),
    );
    message
        .parts
        .push(Part::data(ask).with_media_type(APPROVAL_MEDIA_TYPE));
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use a2a::Role;

    use super::*;

    fn active() -> Caller {
        Caller::new("alice").with_extensions([APPROVALS_EXTENSION])
    }

    fn message(parts: Vec<Part>) -> Message {
        Message::new(Role::User, parts)
    }

    fn part(data: Value) -> Part {
        Part::data(data).with_media_type(APPROVAL_ANSWER_MEDIA_TYPE)
    }

    #[test]
    fn the_keys_are_the_loops() {
        assert_eq!(PAYLOAD_APPROVAL_ANSWER, adam_llm_agent::APPROVAL_ANSWER_KEY);
        assert_eq!(
            PAYLOAD_APPROVALS_ACTIVE,
            adam_llm_agent::APPROVALS_ACTIVE_KEY
        );
    }

    #[test]
    fn a_well_formed_answer_is_read() {
        for decision in [
            json!({"type": "allow"}),
            json!({"type": "refuse"}),
            json!({"type": "refuse", "reason": "x".repeat(500)}),
        ] {
            let data = json!({"callId": "c1", "decision": decision});
            let answer = answer_of(&active(), &message(vec![part(data.clone())]))
                .unwrap()
                .unwrap();
            assert_eq!(answer.payload(), data);
        }
        assert_eq!(
            answer_of(&active(), &message(vec![Part::text("yes")])).unwrap(),
            None
        );
    }

    #[test]
    fn a_malformed_answer_is_refused_and_never_read_as_words() {
        let good = json!({"callId": "c1", "decision": {"type": "allow"}});
        let refused = |caller: &Caller, parts: Vec<Part>| {
            matches!(
                answer_of(caller, &message(parts)),
                Err(BackendError::InvalidParams(_))
            )
        };
        assert!(refused(&Caller::new("alice"), vec![part(good.clone())]));
        assert!(refused(
            &active(),
            vec![part(good.clone()), part(good.clone())]
        ));
        assert!(refused(
            &active(),
            vec![Part::text("and hurry"), part(good)]
        ));
        for bad in [
            json!({"decision": {"type": "allow"}}),
            json!({"callId": "c1"}),
            json!({"callId": "c1", "decision": "allow"}),
            json!({"callId": "c1", "decision": {"type": "always"}}),
            json!({"callId": 1, "decision": {"type": "allow"}}),
            json!({"callId": "c1", "decision": {"type": "refuse", "reason": "x".repeat(501)}}),
            json!("yes"),
        ] {
            assert!(refused(&active(), vec![part(bad.clone())]), "{bad}");
        }
        assert!(refused(
            &active(),
            vec![Part::text("yes").with_media_type(APPROVAL_ANSWER_MEDIA_TYPE)]
        ));
    }

    #[test]
    fn what_an_inbound_function_left_under_the_keys_is_taken_out() {
        let forged = json!({
            "text": "hi",
            PAYLOAD_APPROVAL_ANSWER: {"callId": "c1", "decision": {"type": "allow"}},
            PAYLOAD_APPROVALS_ACTIVE: true,
        });
        let mut inbound = Inbound::new("message", forged.clone());
        put(&Caller::new("alice"), None, &mut inbound);
        assert_eq!(inbound.payload, json!({"text": "hi"}));
        let mut inbound = Inbound::new("message", forged);
        put(&active(), None, &mut inbound);
        assert_eq!(
            inbound.payload,
            json!({"text": "hi", PAYLOAD_APPROVALS_ACTIVE: true})
        );
    }
}
