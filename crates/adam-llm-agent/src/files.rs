//! Files named by id in an inbound message.
//!
//! A person's file reaches the agent as a reference: `{"fileId", "mediaType", "name"?}` under the
//! payload's [`FILES_KEY`], written by the A2A front from a `file-refs/v1` data part. No byte of
//! the file is here. The reference becomes a [`ContentPart::File`] of the user message that
//! carries it; the model client names the id to the gateway (the Responses client) or refuses the
//! request with a classed error (any other), and never drops it.
//!
//! The front checks the shape and says why it refuses a bad one. This reader is lenient and bounded:
//! an entry it cannot read, and every entry past [`MAX_INBOUND_FILES`], is not read.

use adam_model::{ContentPart, FileRef, Message};
use serde_json::Value;

/// The member of an inbound payload that holds the file references (`[{fileId, mediaType, name?}]`).
pub const FILES_KEY: &str = "files";

/// The most file references one inbound message carries into a run. The front refuses more.
pub const MAX_INBOUND_FILES: usize = 10;

/// The file references of `payload`, in order, at most [`MAX_INBOUND_FILES`].
pub(crate) fn parse_inbound_files(payload: &Value) -> Vec<FileRef> {
    let Some(list) = payload.get(FILES_KEY).and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            let id = entry.get("fileId")?.as_str().filter(|s| !s.is_empty())?;
            let kind = entry.get("mediaType")?.as_str().filter(|s| !s.is_empty())?;
            let file = FileRef::new(id, kind);
            Some(match entry.get("name").and_then(Value::as_str) {
                Some(name) if !name.is_empty() => file.named(name),
                _ => file,
            })
        })
        .take(MAX_INBOUND_FILES)
        .collect()
}

/// `files` as parts of `message`, after the parts it has (the words stay first). Only a user
/// message takes them.
pub(crate) fn attach_files(message: &mut Message, files: Vec<FileRef>) {
    if let Message::User { content } = message {
        content.extend(files.into_iter().map(ContentPart::File));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn references_are_read_in_order_and_bounded() {
        let one = json!({"fileId": "file-t-a", "mediaType": "application/pdf", "name": "a.pdf"});
        let payload = json!({"text": "", FILES_KEY: [one, {"nonsense": 1}, {"fileId": "", "mediaType": "x/y"}]});
        let files = parse_inbound_files(&payload);
        assert_eq!(
            files,
            vec![FileRef::new("file-t-a", "application/pdf").named("a.pdf")]
        );
        let many = json!({FILES_KEY: vec![one_file(); 25]});
        assert_eq!(parse_inbound_files(&many).len(), MAX_INBOUND_FILES);
        assert!(parse_inbound_files(&json!("text")).is_empty());
    }

    fn one_file() -> Value {
        json!({"fileId": "file-t-a", "mediaType": "image/png"})
    }

    #[test]
    fn a_message_of_only_a_file_starts_a_run_with_a_file_part() {
        let payload = json!({"text": "", FILES_KEY: [one_file()]});
        let conversation =
            crate::agent::start_conversation(adam_runtime::Inbound::new("message", payload))
                .expect("a message of only a file is a message");
        let message = &conversation.messages[0];
        assert_eq!(message.text(), "");
        assert_eq!(message.files().len(), 1);
        assert_eq!(message.files()[0].file_id, "file-t-a");
        // The reference is state: it reads back the same.
        let json = serde_json::to_value(&conversation).unwrap();
        let back: crate::Conversation = serde_json::from_value(json).unwrap();
        assert_eq!(back.messages[0].files().len(), 1);
    }

    #[test]
    fn a_file_follows_the_words_of_a_user_message() {
        let mut message = Message::user_text("look");
        attach_files(&mut message, vec![FileRef::new("f", "image/png")]);
        assert_eq!(message.text(), "look");
        assert_eq!(message.files().len(), 1);
        let mut other = Message::tool_result("c", "x");
        attach_files(&mut other, vec![FileRef::new("f", "image/png")]);
        assert!(other.files().is_empty());
    }
}
