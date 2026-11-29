//! The binding of a provider's turn (ADR 0097, slice W1): the wire joins the model and the endpoint,
//! the provider's typed items ride the turn in order, a request to the same binding replays them and
//! any other renders the neutral fields, and a journal written before the wire existed decodes and
//! writes the same bytes.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_model::{ContentPart, Message, ProviderTurn, ToolCall, Wire};
use proptest::prelude::*;
use serde_json::{Value, json};

/// A turn as a journal of the release before the wire recorded it: the bytes are the contract, so
/// this literal is never regenerated from the types.
const OLD_TURN_JSON: &str = r#"{"model":"gw-model","endpoint":"openai:0123456789abcdef","members":{"extra_content":{"google":{"thought_signature":"msg-sig"}}},"reasoning":{"blocks":[{"text":"thought"}]}}"#;

/// A whole assistant message of that journal, the turn inside it, a call with its opaque members.
const OLD_MESSAGE_JSON: &str = r#"{"role":"assistant","content":[{"type":"text","text":"on it"}],"tool_calls":[{"id":"c1","name":"weather","arguments":{"city":"Paris"},"opaque":{"extra_content":{"google":{"thought_signature":"call-sig"}}}}],"provider":{"model":"gw-model","endpoint":"openai:0123456789abcdef","members":{"extra_content":{"google":{"thought_signature":"msg-sig"}}}}}"#;

#[test]
fn a_turn_written_before_the_wire_decodes_as_chat_and_writes_the_same_bytes() {
    let turn: ProviderTurn = serde_json::from_str(OLD_TURN_JSON).unwrap();
    assert_eq!(turn.wire, Wire::Chat, "the only wire there was");
    assert!(turn.items.is_empty());
    assert_eq!(turn.model, "gw-model");
    assert_eq!(
        turn.reasoning,
        Some(json!({"blocks": [{"text": "thought"}]}))
    );
    // The same bytes out: neither new field is written for a chat turn.
    assert_eq!(serde_json::to_string(&turn).unwrap(), OLD_TURN_JSON);
    // And it binds as it did: to its model and endpoint, over chat completions.
    assert!(turn.is_bound_to("gw-model", Wire::Chat, "openai:0123456789abcdef"));
    assert!(!turn.is_bound_to("gw-model", Wire::Responses, "openai:0123456789abcdef"));
}

#[test]
fn an_old_message_round_trips_byte_for_byte() {
    let message: Message = serde_json::from_str(OLD_MESSAGE_JSON).unwrap();
    assert_eq!(serde_json::to_string(&message).unwrap(), OLD_MESSAGE_JSON);
    let Message::Assistant {
        provider: Some(turn),
        tool_calls,
        content,
        ..
    } = &message
    else {
        panic!("an assistant turn with a provider");
    };
    assert_eq!(turn.wire, Wire::Chat);
    assert_eq!(content, &vec![ContentPart::text("on it")]);
    let mut call = ToolCall::new("c1", "weather", json!({"city": "Paris"}));
    call.opaque = Some(
        [(
            "extra_content".to_owned(),
            json!({"google": {"thought_signature": "call-sig"}}),
        )]
        .into(),
    );
    assert_eq!(tool_calls, &vec![call]);
}

#[test]
fn another_wire_and_its_items_are_written_and_read_back_in_order() {
    let items = vec![
        json!({"type": "reasoning", "id": "rs_1", "encrypted_content": "gAAAA=="}),
        json!({"type": "function_call", "id": "fc_1", "call_id": "call_1", "name": "weather", "arguments": "{}"}),
        json!({"type": "message", "id": "msg_1", "content": [{"type": "output_text", "text": "hi"}]}),
    ];
    let turn = ProviderTurn::new("gpt", "responses:0123456789abcdef")
        .with_wire(Wire::Responses)
        .with_items(items.clone());
    let json = serde_json::to_value(&turn).unwrap();
    assert_eq!(json["wire"], "responses");
    assert_eq!(json["items"], Value::Array(items.clone()));
    let back: ProviderTurn = serde_json::from_value(json).unwrap();
    assert_eq!(back, turn);
    assert_eq!(back.items, items, "the order the provider sent");
    assert_eq!(
        back.replay_items("gpt", Wire::Responses, "responses:0123456789abcdef"),
        Some(items.as_slice())
    );
}

#[test]
fn items_are_replayed_to_the_same_binding_only() {
    let turn = ProviderTurn::new("gpt", "responses:0123456789abcdef")
        .with_wire(Wire::Responses)
        .with_items(vec![json!({"type": "reasoning", "encrypted_content": "x"})]);
    let same = |model, wire, endpoint| turn.replay_items(model, wire, endpoint).is_some();
    assert!(same("gpt", Wire::Responses, "responses:0123456789abcdef"));
    assert!(
        !same("other", Wire::Responses, "responses:0123456789abcdef"),
        "another model"
    );
    assert!(
        !same("gpt", Wire::Chat, "responses:0123456789abcdef"),
        "another wire"
    );
    assert!(
        !same("gpt", Wire::Anthropic, "responses:0123456789abcdef"),
        "another wire"
    );
    assert!(
        !same("gpt", Wire::Responses, "responses:fedcba9876543210"),
        "another gateway"
    );
    assert!(
        !same("", Wire::Responses, "responses:0123456789abcdef"),
        "fail closed"
    );
    assert!(!same("gpt", Wire::Responses, ""), "fail closed");
    // The same URL on another wire is another endpoint id, so it is another binding even if a
    // client forgot to say its wire; and a turn with no items has nothing to replay.
    let bare = ProviderTurn::new("gpt", "responses:0123456789abcdef").with_wire(Wire::Responses);
    assert!(
        bare.replay_items("gpt", Wire::Responses, "responses:0123456789abcdef")
            .is_none()
    );
}

#[test]
fn a_wire_is_spelled_as_a_journal_and_a_setting_spell_it() {
    for (wire, name) in [
        (Wire::Chat, "chat"),
        (Wire::Responses, "responses"),
        (Wire::Anthropic, "anthropic"),
    ] {
        assert_eq!(wire.as_str(), name);
        assert_eq!(wire.to_string(), name);
        assert_eq!(serde_json::to_value(wire).unwrap(), json!(name));
        assert_eq!(serde_json::from_value::<Wire>(json!(name)).unwrap(), wire);
    }
    assert!(
        serde_json::from_value::<Wire>(json!("grpc")).is_err(),
        "closed"
    );
}

fn any_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i32>().prop_map(Value::from),
        "\\PC{0,12}".prop_map(Value::from),
    ];
    leaf.prop_recursive(3, 24, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            prop::collection::btree_map("[a-z_]{1,6}", inner, 0..4)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

fn any_wire() -> impl Strategy<Value = Wire> {
    prop_oneof![
        Just(Wire::Chat),
        Just(Wire::Responses),
        Just(Wire::Anthropic)
    ]
}

fn any_turn() -> impl Strategy<Value = ProviderTurn> {
    (
        "[a-z]{1,6}",
        "[a-z]{1,6}:[0-9a-f]{4}",
        any_wire(),
        prop::collection::vec(any_json(), 0..5),
        prop::collection::btree_map("[a-z_]{1,6}", any_json(), 0..3),
        // `Some(null)` reads back as `None` (serde's `Option`): a provider's block is never null.
        prop::option::of(any_json().prop_filter("not null", |v| !v.is_null())),
    )
        .prop_map(|(model, endpoint, wire, items, members, reasoning)| {
            let mut turn = ProviderTurn::new(model, endpoint)
                .with_wire(wire)
                .with_items(items);
            turn.members = members;
            turn.reasoning = reasoning;
            turn
        })
}

proptest! {
    /// Encode, decode, render: whatever a turn holds is read back equal, the items in order, and
    /// are replayed to exactly its own binding and to no other.
    #[test]
    fn encode_decode_render(
        turn in any_turn(),
        other_model in "[a-z]{1,6}",
        other_endpoint in "[a-z]{1,6}:[0-9a-f]{4}",
        other_wire in any_wire(),
    ) {
        let bytes = serde_json::to_string(&turn).unwrap();
        let back: ProviderTurn = serde_json::from_str(&bytes).unwrap();
        prop_assert_eq!(&back, &turn);
        // Writing it again is the same bytes: a replay of the journal is the same request.
        prop_assert_eq!(&serde_json::to_string(&back).unwrap(), &bytes);

        let own = back.replay_items(&turn.model, turn.wire, &turn.endpoint);
        if turn.items.is_empty() {
            prop_assert!(own.is_none());
        } else {
            prop_assert_eq!(own, Some(turn.items.as_slice()));
        }
        let same_binding = other_model == turn.model
            && other_wire == turn.wire
            && other_endpoint == turn.endpoint;
        let elsewhere = back.replay_items(&other_model, other_wire, &other_endpoint);
        if !same_binding {
            prop_assert!(elsewhere.is_none(), "items left their binding");
        }
        // The chat wire is not written, any other is.
        let json: Value = serde_json::from_str(&bytes).unwrap();
        prop_assert_eq!(json.get("wire").is_some(), turn.wire != Wire::Chat);
        prop_assert_eq!(json.get("items").is_some(), !turn.items.is_empty());
    }
}
