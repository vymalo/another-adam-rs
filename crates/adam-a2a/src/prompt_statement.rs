//! `prompt-statement/v1`: the person's envelope and its binding, which a message carries.
//!
//! A client that signs what a person asked sends, in the message's metadata under
//! [`PROMPT_STATEMENT_EXTENSION`], `{"user": "<envelope>", "binding": "<binding>"}`: `user` is the
//! person's `COSE_Sign1` envelope as base64url, `binding` the base64url CBOR preimage of the
//! envelope's payload `p` (ADR 0104). The agent keeps the pair with the run and every model call of
//! the run carries it, byte for byte, as the headers `Prompt-User-Signature` and `Prompt-Binding`.
//! The agent checks the shape and size of each value and nothing more: whoever verifies a
//! signature sits in front of the model.
//!
//! In a project whose owner pays, the entry also has [`PROMPT_PLEDGE_MEMBER`]: the statement the owner's
//! device signed, which goes with the pair as the header `Project-Pledge`. The card says that the agent
//! carries it ([`crate::ExtensionConfig::prompt_statement`]).
//!
//! * **Only an activated extension is read** ([`statement_of_request`]): a message whose request did
//!   not name the extension carries nothing, whatever its metadata says.
//! * **A malformed entry refuses the message**, and so does an entry of the old shape (one with a
//!   `statement` member, or without a `binding`): the cutover is hard, nothing is read as "no
//!   pair". The error names the member and never its value.

use std::collections::HashMap;

use a2a::Message;
use adam_model::PromptStatement;
use serde_json::Value;

use crate::Caller;
use crate::extensions::PROMPT_STATEMENT_EXTENSION;

/// The member of the entry that carries the person's envelope: `{"user": "<COSE envelope>"}`. Part
/// of the wire.
pub const PROMPT_USER_MEMBER: &str = "user";

/// The member of the entry that carries the binding: `{"binding": "<base64url CBOR preimage of p>"}`.
/// Part of the wire.
pub const PROMPT_BINDING_MEMBER: &str = "binding";

/// The member of the entry that carries the message's `content` that the binding covers, verbatim: only a call on `/rpc` writes it
/// (ADR 0110), so that the run can pass the person's envelope on to another agent. Part of the wire.
pub const PROMPT_CONTENT_MEMBER: &str = "content";

/// The member of the entry that carries the run's `forwardedProps` that the binding covers, verbatim. Part of the wire.
pub const PROMPT_FORWARDED_PROPS_MEMBER: &str = "forwardedProps";

/// The member of the entry that carries the thread the binding names, so that a call passing the envelope on can name it. Only a call on
/// `/rpc` writes it. Part of the wire.
pub const PROMPT_THREAD_MEMBER: &str = "thread";

/// The member of the entry that carries the pledge of the project's owner, exactly as their device signed it:
/// `{"pledge": "<COSE envelope>"}`. Only a message of a project whose owner pays has it. Part of the wire.
pub const PROMPT_PLEDGE_MEMBER: &str = "pledge";

/// The pair `metadata` carries under [`PROMPT_STATEMENT_EXTENSION`].
///
/// `Ok(None)` for no entry under the URI. Activation is the caller's to check, as for every
/// extension: see [`statement_of_request`].
///
/// # Errors
///
/// A sentence naming what is wrong, for `InvalidParams`: an entry that is not an object, a
/// [`PROMPT_USER_MEMBER`] or [`PROMPT_BINDING_MEMBER`] that is absent or not a string, the removed
/// `statement` member (an entry of the old shape is refused, never read as "no pair": a message that
/// brings no pair keeps the run's current one, so taking a broken entry as none would send the new
/// prompt with the old envelope), a value of the wrong form or size, or any other member. It never
/// quotes a value.
pub fn statement_of(metadata: &HashMap<String, Value>) -> Result<Option<PromptStatement>, String> {
    let Some(entry) = metadata.get(PROMPT_STATEMENT_EXTENSION) else {
        return Ok(None);
    };
    let Some(entry) = entry.as_object() else {
        return Err("prompt-statement/v1: the entry is not an object".to_owned());
    };
    if entry.contains_key("statement") {
        return Err(
            "prompt-statement/v1: the `statement` member is gone; the entry is `user` and `binding`"
                .to_owned(),
        );
    }
    if let Some(other) = entry.keys().find(|k| {
        ![
            PROMPT_USER_MEMBER,
            PROMPT_BINDING_MEMBER,
            PROMPT_CONTENT_MEMBER,
            PROMPT_FORWARDED_PROPS_MEMBER,
            PROMPT_THREAD_MEMBER,
            PROMPT_PLEDGE_MEMBER,
        ]
        .contains(&k.as_str())
    }) {
        return Err(format!("prompt-statement/v1: unknown member `{other}`"));
    }
    let text = |member: &str| match entry.get(member) {
        Some(Value::String(value)) => Ok(value.clone()),
        None | Some(Value::Null) => Err(format!("prompt-statement/v1: `{member}` is missing")),
        Some(_) => Err(format!("prompt-statement/v1: `{member}` is not a string")),
    };
    let (user, binding) = (text(PROMPT_USER_MEMBER)?, text(PROMPT_BINDING_MEMBER)?);
    let mut pair =
        PromptStatement::new(user, binding).map_err(|why| format!("prompt-statement/v1: {why}"))?;
    // A present member that is no pledge refuses the message, null too: read as "none", the work would be
    // charged to the sender.
    if entry.contains_key(PROMPT_PLEDGE_MEMBER) {
        pair = pair
            .with_pledge(text(PROMPT_PLEDGE_MEMBER)?)
            .map_err(|why| format!("prompt-statement/v1: {why}"))?;
    }
    // What the binding covers, when the call carried it: `forwardedProps` only beside `content`.
    match (
        entry.get(PROMPT_CONTENT_MEMBER),
        entry.get(PROMPT_FORWARDED_PROPS_MEMBER),
    ) {
        (None, None) => Ok(Some(pair)),
        (Some(content), props) => {
            let source = adam_model::PromptSource::new(
                content.clone(),
                props.filter(|p| !p.is_null()).cloned(),
            )
            .map_err(|why| format!("prompt-statement/v1: {why}"))?;
            let source = match entry.get(PROMPT_THREAD_MEMBER) {
                None | Some(Value::Null) => source,
                Some(Value::String(thread)) if thread.len() <= 256 => source.with_thread(thread),
                Some(_) => {
                    return Err(format!(
                        "prompt-statement/v1: `{PROMPT_THREAD_MEMBER}` is not a string of at most 256 bytes"
                    ));
                }
            };
            Ok(Some(pair.with_source(source)))
        }
        (None, Some(_)) => Err(
            "prompt-statement/v1: `forwardedProps` comes with `content`, which the binding covers"
                .to_owned(),
        ),
    }
}

/// The values a request carries: those of `message`, when the request **activated**
/// [`PROMPT_STATEMENT_EXTENSION`] ([`Caller::has_extension`]). `Ok(None)` when it did not, or the
/// message carries no entry.
///
/// # Errors
///
/// As [`statement_of`], only for a request that activated the extension.
pub fn statement_of_request(
    caller: &Caller,
    message: &Message,
) -> Result<Option<PromptStatement>, String> {
    if !caller.has_extension(PROMPT_STATEMENT_EXTENSION) {
        return Ok(None);
    }
    match &message.metadata {
        Some(metadata) => statement_of(metadata),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use a2a::{Part, Role};
    use serde_json::json;

    fn user() -> String {
        adam_core::turn::testkit::prompt_signature([1; 8], Some(b"p"))
    }
    const B: &str = "hGFhYWJj";

    fn with(entry: Value) -> Message {
        let mut m = Message::new(Role::User, vec![Part::text("hi")]);
        m.metadata = Some(HashMap::from([(
            PROMPT_STATEMENT_EXTENSION.to_owned(),
            entry,
        )]));
        m
    }

    fn activated() -> Caller {
        Caller::new("t").with_extensions([PROMPT_STATEMENT_EXTENSION])
    }

    #[test]
    fn an_activated_request_reads_the_pair() {
        let read = statement_of_request(&activated(), &with(json!({"user": user(), "binding": B})))
            .unwrap()
            .unwrap();
        assert_eq!((read.user(), read.binding()), (user().as_str(), B));
        let bare = Message::new(Role::User, vec![Part::text("hi")]);
        assert_eq!(statement_of_request(&activated(), &bare), Ok(None));
    }

    #[test]
    fn the_source_a_call_carries_is_read_with_the_pair_and_only_in_whole() {
        // what a call on `/rpc` writes: the pair and what its binding covers
        let entry = json!({
            "user": user(), "binding": B,
            "content": "my words", "forwardedProps": {"mode": "plan"}, "thread": "t-1"
        });
        let read = statement_of_request(&activated(), &with(entry))
            .unwrap()
            .unwrap();
        let source = read.source().expect("the source is kept");
        assert_eq!(source.content(), &json!("my words"));
        assert_eq!(source.forwarded_props(), Some(&json!({"mode": "plan"})));
        assert_eq!(source.thread(), Some("t-1"));
        // a thread that is not a string is refused
        let bad = json!({"user": user(), "binding": B, "content": "w", "thread": 7});
        assert!(statement_of_request(&activated(), &with(bad)).is_err());
        // no `forwardedProps` is no props, and a null one too
        for entry in [
            json!({"user": user(), "binding": B, "content": "w"}),
            json!({"user": user(), "binding": B, "content": "w", "forwardedProps": null}),
        ] {
            let read = statement_of_request(&activated(), &with(entry))
                .unwrap()
                .unwrap();
            assert_eq!(read.source().unwrap().forwarded_props(), None);
        }
        // the pair alone has none (the orchestrator's calls)
        let bare = statement_of_request(&activated(), &with(json!({"user": user(), "binding": B})))
            .unwrap()
            .unwrap();
        assert!(bare.source().is_none());
        // props without the content they go with, and a source over the bound, are refused without their value
        let err = statement_of_request(
            &activated(),
            &with(json!({"user": user(), "binding": B, "forwardedProps": {"secret": 1}})),
        )
        .unwrap_err();
        assert!(
            err.contains("comes with `content`") && !err.contains("secret"),
            "{err}"
        );
        let big = "x".repeat(adam_model::MAX_PROMPT_SOURCE_BYTES);
        let err = statement_of_request(
            &activated(),
            &with(json!({"user": user(), "binding": B, "content": big})),
        )
        .unwrap_err();
        assert!(err.contains("over") && !err.contains("xxxx"), "{err}");
    }

    #[test]
    fn the_owners_pledge_is_read_with_the_pair_and_a_broken_one_refuses_the_message() {
        let pledge = adam_core::turn::testkit::prompt_signature([9; 8], Some(b"pledge"));
        let read = statement_of_request(
            &activated(),
            &with(json!({"user": user(), "binding": B, "pledge": pledge})),
        )
        .unwrap()
        .unwrap();
        assert_eq!(read.pledge(), Some(pledge.as_str()));
        for bad in [json!(null), json!(7), json!(""), json!("leaky pledge")] {
            let err = statement_of_request(
                &activated(),
                &with(json!({"user": user(), "binding": B, "pledge": bad})),
            )
            .unwrap_err();
            assert!(err.contains("pledge") && !err.contains("leaky"), "{err}");
        }
        // The pledge alone is no entry: it pays for a person's message, and there is none.
        assert!(statement_of_request(&activated(), &with(json!({"pledge": pledge}))).is_err());
    }

    #[test]
    fn a_request_that_did_not_activate_it_reads_nothing() {
        let plain = Caller::new("t");
        assert_eq!(
            statement_of_request(&plain, &with(json!({"user": user(), "binding": B}))),
            Ok(None)
        );
        // Not even a malformed entry is read.
        assert_eq!(statement_of_request(&plain, &with(json!(7))), Ok(None));
    }

    #[test]
    fn the_old_shape_is_refused() {
        for entry in [
            json!({"statement": "a.b.c", "user": user()}),
            json!({"statement": "a.b.c"}),
            // The pair without its binding is the old envelope-only shape.
            json!({"user": user()}),
            json!({"user": user(), "binding": B, "statement": "a.b.c"}),
        ] {
            let err = statement_of_request(&activated(), &with(entry.clone())).unwrap_err();
            assert!(
                err.contains("`statement` member is gone") || err.contains("`binding` is missing"),
                "{entry}: {err}"
            );
            assert!(!err.contains("a.b.c") && !err.contains(&user()), "{err}");
        }
    }

    #[test]
    fn a_malformed_entry_is_refused_without_its_value() {
        for (entry, wanted) in [
            (json!("x.y.z"), "not an object"),
            (json!({}), "`user` is missing"),
            (json!({"user": 3, "binding": B}), "`user` is not a string"),
            (
                json!({"user": user(), "binding": 4}),
                "`binding` is not a string",
            ),
            (json!({"user": "not-cose", "binding": B}), "envelope"),
            (
                json!({"user": user(), "binding": "leaky value!"}),
                "binding",
            ),
            (json!({"user": user(), "binding": ""}), "binding"),
            (
                json!({"user": user(), "binding": "A".repeat(2000)}),
                "binding",
            ),
            (
                json!({"user": user(), "binding": B, "extra": 1}),
                "unknown member",
            ),
        ] {
            let err = statement_of_request(&activated(), &with(entry.clone())).unwrap_err();
            assert!(err.contains(wanted), "{entry}: {err}");
            assert!(
                !err.contains("not-cose") && !err.contains("leaky value"),
                "{err}"
            );
        }
    }
}
