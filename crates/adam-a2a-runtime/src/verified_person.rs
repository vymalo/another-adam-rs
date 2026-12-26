//! `identity/v1`: who a message was sent for, checked before anything is written, and kept in the
//! run's context as facts (ADR 0072).
//!
//! With [`with_person_gate`](crate::RuntimeTaskBackend::with_person_gate) in a mode other than
//! `off`, every message to the agent goes through the gate of the `adam-person` crate first:
//!
//! * A message whose request **activated** the extension and carries a bad assertion is refused as
//!   `invalid params` before the run, the journal or the workspace is touched, whatever the mode.
//!   So is a message with no assertion when the mode is `required`. Keys that cannot be had are
//!   `unavailable` (retryable): the agent fails closed, never open.
//! * The facts of a good assertion, `{"sub", "links"?, "project"?}`, become the context key
//!   [`CONTEXT_VERIFIED_PERSON`]. The newest message wins. A message with no assertion, in mode
//!   `optional`, **clears** them (a `null`), so a run never goes on acting as a person an earlier
//!   message named. The assertion itself is never stored, logged or put in the context.
//! * A task's person never changes, and neither does its project: a message that names a task of
//!   another is refused, and a referenced task of another is not continued. The people of one
//!   project share its chats, so there a finished task of one is continued by the next.
//!
//! * A `schedules/v1` call goes through the same gate and is refused the same way
//!   (`crate::schedules`). A `create` records the verified person with the schedule; each firing
//!   carries them under [`CONTEXT_VERIFIED_PERSON`], with no assertion made when it fires.
//!
//! * With [`with_person_access`](crate::RuntimeTaskBackend::with_person_access) too, the assertion of a
//!   good message is also held **in this process's memory** for the lease of the person's GitHub
//!   token (`adam_person::PersonAccess`), until it ends. It is never in the context, the journal or a log.
//!
//! With mode `off`, or no gate, nothing here runs and the run's context is as it was.

use a2a::Message;
use adam_a2a::{BackendError, Caller, IDENTITY_EXTENSION, THREAD_TOOLS_EXTENSION};
use adam_person::{PersonAccess, PersonGate, Presented, Refusal, VerifiedPerson};
use adam_runtime::{Inbound, RunView};
use serde_json::Value;

/// The context key under which the facts of the verified person are kept:
/// `{"sub": "<pseudonym>", "links"?: {"github": {..}}, "project"?: {..}}`. A protected key of the loop
/// (`adam_llm_agent::PROTECTED_CONTEXT_KEYS`; a test keeps the two equal). [`verified_person`]
/// reads it.
pub const CONTEXT_VERIFIED_PERSON: &str = "vymalo.verifiedPerson";

/// What the gate made of a message: `None` when it did not look (no gate, or mode `off`), else the
/// person, or no person.
pub(crate) type Said = Option<Option<VerifiedPerson>>;

/// The person a run's context says its newest message was sent for. `None` when the context holds
/// no such entry, or one that is not the facts [`VerifiedPerson::facts`] writes (fail closed: an
/// unreadable entry is no person).
pub fn verified_person(context: &serde_json::Map<String, Value>) -> Option<VerifiedPerson> {
    VerifiedPerson::from_facts(context.get(CONTEXT_VERIFIED_PERSON)?)
}

/// Read the person of `message` through `gate`.
///
/// # Errors
///
/// The refusal, as the A2A error: `invalid params` for a person that is not verified,
/// `unavailable` for keys that cannot be had. Nothing has been written.
pub(crate) async fn read(
    gate: &PersonGate,
    access: Option<&PersonAccess>,
    caller: &Caller,
    message: &Message,
) -> Result<Said, BackendError> {
    if !gate.is_on() {
        return Ok(None);
    }
    let entry = message
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(IDENTITY_EXTENSION));
    let assertion = entry
        .and_then(|entry| entry.get("assertion"))
        .and_then(Value::as_str);
    let thread = match thread_of_grant(message) {
        Ok(thread) => thread,
        // A grant that cannot be read says no thread to compare with: the person cannot be tied to
        // the thread, so a message that carries an assertion is refused.
        Err(Unreadable) if assertion.is_some() => {
            return Err(refused(Refusal::NotThisMessage));
        }
        Err(Unreadable) => None,
    };
    let presented = Presented {
        activated: caller.has_extension(IDENTITY_EXTENSION),
        assertion,
        message_id: &message.message_id,
        thread: thread.as_deref(),
    };
    match access {
        // The assertion goes to the access check's memory and nowhere else: not the context, not
        // the journal, not a log. It lets the coder lease the person's token for this job.
        Some(access) => Ok(Some(
            gate.read_with_ticket(presented)
                .await
                .map_err(refused)?
                .map(|(person, ticket)| {
                    access.hold(ticket);
                    person
                }),
        )),
        None => gate.read(presented).await.map(Some).map_err(refused),
    }
}

fn refused(refusal: Refusal) -> BackendError {
    match refusal {
        Refusal::KeysUnavailable => BackendError::unavailable(refusal.to_string()),
        other => BackendError::InvalidParams(other.to_string()),
    }
}

/// Put the facts of `said` into the context `inbound` carries to the run: the person, or a `null`
/// that deletes an earlier one. Nothing when the gate did not look.
///
/// # Errors
///
/// The sentence for the A2A error when the payload cannot carry a context: the person is never
/// dropped silently, since a dropped clear would leave an earlier person acting.
pub(crate) fn put(inbound: &mut Inbound, said: &Said) -> Result<(), BackendError> {
    let Some(person) = said else {
        return Ok(());
    };
    if let Value::String(text) = &inbound.payload {
        inbound.payload = serde_json::json!({ "text": text });
    }
    let cannot = || {
        BackendError::InvalidParams(
            "the message cannot carry a verified person: its payload is not text".to_owned(),
        )
    };
    let payload = inbound.payload.as_object_mut().ok_or_else(cannot)?;
    let context = payload
        .entry("context")
        .or_insert_with(|| Value::Object(Default::default()))
        .as_object_mut()
        .ok_or_else(cannot)?;
    context.insert(
        CONTEXT_VERIFIED_PERSON.to_owned(),
        person.as_ref().map_or(Value::Null, VerifiedPerson::facts),
    );
    Ok(())
}

/// Whether the run `view` was sent for another person than `said` names, or for another project:
/// both name a person, and the pseudonyms or the projects differ. A run that had no person, or a
/// message that names none, is not in conflict.
pub(crate) fn is_another_person(view: &RunView, said: &Said) -> bool {
    held_and_new(view, said)
        .is_some_and(|(held, new)| held.sub != new.sub || project(&held) != project(new))
}

/// Whether the finished run `view` is not the past of a message `said` sends. As
/// [`is_another_person`], but the people of one project share its chats: what one asked is there
/// for the next, who gets a run of their own.
pub(crate) fn is_anothers_past(view: &RunView, said: &Said) -> bool {
    held_and_new(view, said).is_some_and(|(held, new)| {
        project(&held) != project(new) || (held.sub != new.sub && new.project.is_none())
    })
}

fn held_and_new<'a>(
    view: &RunView,
    said: &'a Said,
) -> Option<(VerifiedPerson, &'a VerifiedPerson)> {
    let new = said.as_ref()?.as_ref()?;
    let context = view.state.pointer("/context")?.as_object()?;
    Some((verified_person(context)?, new))
}

fn project(person: &VerifiedPerson) -> Option<&str> {
    person.project.as_ref().map(|project| project.id.as_str())
}

/// The refusal for [`is_another_person`].
pub(crate) fn other_person() -> BackendError {
    refused(Refusal::OtherPerson)
}

struct Unreadable;

/// The thread the message's thread-tools grant names, from the path of its `url`
/// (`…/thread-tools/<thread>/mcp`). `Ok(None)` when the message carries no grant.
fn thread_of_grant(message: &Message) -> Result<Option<String>, Unreadable> {
    let Some(entry) = message
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(THREAD_TOOLS_EXTENSION))
    else {
        return Ok(None);
    };
    let url = entry.get("url").and_then(Value::as_str).ok_or(Unreadable)?;
    let url = url::Url::parse(url).map_err(|_| Unreadable)?;
    let mut segments = url.path_segments().ok_or(Unreadable)?;
    let found = segments
        .by_ref()
        .skip_while(|segment| *segment != "thread-tools")
        .nth(1)
        .filter(|thread| !thread.is_empty());
    found
        .map(|thread| Some(thread.to_owned()))
        .ok_or(Unreadable)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use a2a::{Part, Role};
    use serde_json::json;

    use super::*;

    fn message_with(grant: Option<Value>) -> Message {
        let mut message = Message::new(Role::User, vec![Part::text("hi")]);
        message.metadata = grant.map(|g| HashMap::from([(THREAD_TOOLS_EXTENSION.to_owned(), g)]));
        message
    }

    #[test]
    fn the_thread_is_read_from_the_grants_url_and_a_grant_that_names_none_is_unreadable() {
        let thread = |grant| thread_of_grant(&message_with(grant)).ok();
        assert_eq!(thread(None), Some(None));
        assert_eq!(
            thread(Some(
                json!({"url": "https://o.example/thread-tools/abc-123/mcp", "token": "x"})
            )),
            Some(Some("abc-123".to_owned()))
        );
        assert_eq!(
            thread(Some(
                json!({"url": "https://o.example/base/thread-tools/t1/mcp"})
            )),
            Some(Some("t1".to_owned()))
        );
        for bad in [
            json!({}),
            json!({"url": 3}),
            json!({"url": "not a url"}),
            json!({"url": "https://o.example/other/abc/mcp"}),
            json!({"url": "https://o.example/thread-tools/"}),
        ] {
            assert!(thread(Some(bad.clone())).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_key_is_one_the_run_never_loses_to_a_large_context() {
        assert_eq!(
            CONTEXT_VERIFIED_PERSON,
            adam_llm_agent::VERIFIED_PERSON_CONTEXT_KEY
        );
        assert!(adam_llm_agent::PROTECTED_CONTEXT_KEYS.contains(&CONTEXT_VERIFIED_PERSON));
        // The scheduler writes the person under the same key.
        assert_eq!(CONTEXT_VERIFIED_PERSON, adam_schedule::PERSON_CONTEXT_KEY);
    }

    #[test]
    fn the_facts_go_into_the_context_and_a_null_takes_them_away() {
        let person = VerifiedPerson {
            sub: "s".into(),
            github: None,
            project: None,
            memory: None,
        };
        let mut inbound = Inbound::new("message", json!({"text": "hi", "context": {"a": 1}}));
        put(&mut inbound, &Some(Some(person))).unwrap();
        assert_eq!(
            inbound.payload["context"],
            json!({"a": 1, CONTEXT_VERIFIED_PERSON: {"sub": "s"}})
        );
        put(&mut inbound, &Some(None)).unwrap();
        assert_eq!(
            inbound.payload["context"][CONTEXT_VERIFIED_PERSON],
            Value::Null
        );
        // The gate did not look: the context is as it was.
        let mut untouched = Inbound::new("message", json!("hi"));
        put(&mut untouched, &None).unwrap();
        assert_eq!(untouched.payload, json!("hi"));
        // A bare text payload becomes an object.
        let mut bare = Inbound::new("message", json!("hi"));
        put(&mut bare, &Some(None)).unwrap();
        assert_eq!(bare.payload["text"], "hi");
    }

    #[test]
    fn a_payload_that_cannot_carry_the_person_is_an_error_and_never_a_silent_drop() {
        for payload in [json!(3), json!([1]), json!({"text": "hi", "context": "no"})] {
            let mut inbound = Inbound::new("message", payload);
            assert!(put(&mut inbound, &Some(None)).is_err());
        }
    }
}
