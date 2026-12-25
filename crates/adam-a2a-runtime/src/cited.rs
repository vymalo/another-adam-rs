//! The `sources` artifact of `steps/v1`: the links an answer cites, beside the answer.
//!
//! The agent names them in its output ([`OUTPUT_SOURCES`]); here they get the id of the message the
//! answer is served as, which only this crate knows. Said to a client that activated `steps/v1`
//! only: an A2A client that reads a task's artifacts in place of its words would otherwise take the
//! list for the answer.

use std::collections::HashMap;

use a2a::{Artifact, Part, PartContent, TaskState, TaskStatus};
use adam_a2a::REPLACEABLE_ARTIFACT;
use adam_runtime::{OUTPUT_SOURCES, RunView};
use serde_json::{Value, json};

/// The artifact's name, by which a client reads it, and its id: a task has one, the newest.
const NAME: &str = "sources";

/// The sources of the answer that `status` says, when the run ended with one that cites some.
pub(crate) fn artifact(view: &RunView, status: &TaskStatus) -> Option<Artifact> {
    if status.state != TaskState::Completed {
        return None;
    }
    let message = status.message.as_ref()?;
    let sources = view
        .output
        .as_ref()?
        .get(OUTPUT_SOURCES)?
        .as_array()
        .filter(|sources| !sources.is_empty())?;
    let mut part = Part::data(json!({"messageId": message.message_id, "sources": sources}));
    part.media_type = Some("application/json".to_owned());
    Some(Artifact {
        artifact_id: NAME.to_owned(),
        name: Some(NAME.to_owned()),
        description: None,
        parts: vec![part],
        // The newest replaces the one before it, as every artifact with an id of its own.
        metadata: Some(HashMap::from([(
            REPLACEABLE_ARTIFACT.to_owned(),
            json!(true),
        )])),
        extensions: None,
    })
}

/// The id of the message a `sources` artifact is for; `None` for any other artifact.
pub(crate) fn message_of(artifact: &Artifact) -> Option<String> {
    if artifact.name.as_deref() != Some(NAME) {
        return None;
    }
    match &artifact.parts.first()?.content {
        PartContent::Data(data) => data
            .get("messageId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => None,
    }
}
