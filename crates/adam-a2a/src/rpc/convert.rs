//! The conversion between the schema's values and the A2A SDK's (`a2a-lf`).
//!
//! The schema names the members of its objects as the A2A JSON binding does, so a value crosses in one `serde_json`
//! pass. What differs is how absence is written: the SDK leaves an absent member out, a schema value says `null` for an
//! optional member and `[]` for an empty list. These functions put that right in each direction, and leave the members
//! that hold A2A JSON as it is (parts, metadata, artifacts, history, the event objects, the card) untouched.
//!
//! The server uses them to read an input and write an answer; a caller that holds A2A SDK values (the orchestrator, an
//! agent that calls another) uses them to fill an input and read a result.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The members every input starts with (ADR 0110); what is left is the A2A request.
pub const CALL_MEMBERS: [&str; 5] = ["caller", "thread", "iat", "envelope", "extensions"];

/// The members of a typed object that hold A2A JSON as it is: nothing inside them is cleaned or filled.
const OPEN_MEMBERS: [&str; 7] = [
    "parts",
    "metadata",
    "artifacts",
    "history",
    "statusUpdate",
    "artifactUpdate",
    "card",
];

/// The list members of the typed objects that the A2A JSON omits when they are empty.
const OMITTED_WHEN_EMPTY: [&str; 3] = ["extensions", "referenceTaskIds", "acceptedOutputModes"];

/// A value that does not convert. The text names what is wrong and never quotes a value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ConvertError(String);

/// Take out of `value` every null member and every empty list the A2A JSON omits, in the typed objects.
fn clean(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|name, member| {
                !(member.is_null()
                    || OMITTED_WHEN_EMPTY.contains(&name.as_str())
                        && member.as_array().is_some_and(Vec::is_empty))
            });
            for (name, member) in map.iter_mut() {
                if !OPEN_MEMBERS.contains(&name.as_str()) {
                    clean(member);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(clean),
        _ => {}
    }
}

/// Give each typed `Message` object of `value` the lists the schema always has.
fn fill(value: &mut Value) {
    let Value::Object(map) = value else { return };
    if map.contains_key("messageId") && map.contains_key("role") {
        for name in ["extensions", "referenceTaskIds"] {
            map.entry(name).or_insert_with(|| Value::Array(Vec::new()));
        }
    }
    // The JSON binding writes no empty repeated member (ProtoJSON), so a task whose history was trimmed to nothing, or that
    // has no artifact yet, says neither: the same on every binding.
    for name in ["history", "artifacts"] {
        if map
            .get(name)
            .is_some_and(|m| m.as_array().is_some_and(Vec::is_empty))
        {
            map.remove(name);
        }
    }
    for (name, member) in map.iter_mut() {
        if !OPEN_MEMBERS.contains(&name.as_str()) {
            match member {
                Value::Object(configuration) if name == "configuration" => {
                    configuration
                        .entry("acceptedOutputModes")
                        .or_insert_with(|| Value::Array(Vec::new()));
                    fill(member);
                }
                Value::Object(_) => fill(member),
                Value::Array(items) => items.iter_mut().for_each(fill),
                _ => {}
            }
        }
    }
}

fn to_value(value: &impl Serialize) -> Result<Value, ConvertError> {
    serde_json::to_value(value).map_err(|_| ConvertError("the value cannot be written".to_owned()))
}

/// An A2A SDK value (a message, a push config) from a schema value.
///
/// # Errors
///
/// [`ConvertError`] when the value is not one of that A2A type.
pub fn to_a2a<R: DeserializeOwned>(value: &impl Serialize) -> Result<R, ConvertError> {
    let mut value = to_value(value)?;
    clean(&mut value);
    serde_json::from_value(value)
        .map_err(|e| ConvertError(format!("the value is not an A2A value: {e}")))
}

/// An A2A SDK request from a procedure's input: the five call members out, the rest as [`to_a2a`].
///
/// # Errors
///
/// [`ConvertError`] when what is left is not that A2A request.
pub fn request<R: DeserializeOwned>(input: &impl Serialize) -> Result<R, ConvertError> {
    let mut value = to_value(input)?;
    if let Value::Object(map) = &mut value {
        for name in CALL_MEMBERS {
            map.remove(name);
        }
    }
    clean(&mut value);
    serde_json::from_value(value)
        .map_err(|e| ConvertError(format!("the request is not an A2A request: {e}")))
}

/// A schema value from an A2A SDK value (a task, a stream response, a push config).
///
/// # Errors
///
/// [`ConvertError`] when the value is not one of that schema type.
pub fn from_a2a<S: DeserializeOwned>(value: &impl Serialize) -> Result<S, ConvertError> {
    let mut value = to_value(value)?;
    fill(&mut value);
    serde_json::from_value(value)
        .map_err(|e| ConvertError(format!("the value is not a schema value: {e}")))
}

/// The members every input starts with, as the JSON of a schema input: `caller`, `thread`, `iat`, `envelope` and
/// `extensions`, to be put into the A2A request's JSON (a caller that holds an A2A SDK request makes an input by
/// [`input`]).
///
/// # Errors
///
/// [`ConvertError`] when `request` is not a JSON object, or the result is not a schema input.
pub fn input<S: DeserializeOwned>(
    request: &impl Serialize,
    call: serde_json::Map<String, Value>,
) -> Result<S, ConvertError> {
    let mut value = to_value(request)?;
    let Value::Object(map) = &mut value else {
        return Err(ConvertError("the request is not an object".to_owned()));
    };
    for (name, member) in call {
        map.insert(name, member);
    }
    map.entry("extensions")
        .or_insert_with(|| Value::Array(Vec::new()));
    fill(&mut value);
    serde_json::from_value(value)
        .map_err(|e| ConvertError(format!("the request is not a schema input: {e}")))
}
