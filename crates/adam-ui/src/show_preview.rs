//! `show` while the model writes it: each block is drawn as soon as it can be, and a table, a set of
//! cards or a plan grows entry by entry.
//!
//! ```mermaid
//! sequenceDiagram
//!     participant M as Model
//!     participant L as Loop (Drawing)
//!     participant P as ShowPreview
//!     participant S as Screen
//!     M->>L: ToolCallStarted(show)
//!     loop every 200 ms while arguments arrive
//!         L->>P: read(arguments so far)
//!         P-->>L: updateComponents, what is new
//!         L->>S: SurfaceDelta
//!     end
//!     M->>L: ToolCallComplete
//!     L->>P: end(arguments)
//!     P-->>L: what is left, or None when show would refuse
//!     L->>S: SurfaceDelta (last, or abandoned)
//!     Note over S: the artifact of the call takes its place
//! ```
//!
//! ```mermaid
//! stateDiagram-v2
//!     [*] --> Waiting
//!     Waiting --> Drawing: a first block fits its schema
//!     Drawing --> Drawing: a block grew or ended
//!     Drawing --> Done: the arguments are whole and valid
//!     Drawing --> Erased: show refuses the call
//!     Waiting --> [*]: nothing was drawn
//!     Done --> [*]
//!     Erased --> [*]
//! ```
//!
//! It changes nothing and decides nothing: the same rules as the call's ([`components`]) say what a
//! block is, and what is not certain yet is not drawn.

use std::sync::Arc;

use adam_llm_agent::ReadArguments;
use serde_json::{Map, Value, json};

use crate::catalog::Catalog;
use crate::partial;
use crate::show::{Root, components};
use crate::surface::A2UI_VERSION;

/// The most text one drawing may send before its call is whole. A relay keeps 64 KiB of a stream for
/// a screen that joins late.
const MAX_BYTES: usize = 48 * 1024;

pub(crate) struct ShowPreview {
    catalog: Arc<Catalog>,
    surface: String,
    /// The components the screen has, as they were last sent.
    sent: Map<String, Value>,
    /// How many blocks it shows.
    blocks: usize,
    /// How much was sent, in bytes.
    bytes: usize,
}

impl ShowPreview {
    pub(crate) fn new(catalog: Arc<Catalog>, surface: String) -> Self {
        Self {
            catalog,
            surface,
            sent: Map::new(),
            blocks: 0,
            bytes: 0,
        }
    }

    /// The components of `blocks`, when they can be drawn.
    fn draw(&self, blocks: &[Value], title: Option<&str>) -> Option<Vec<Value>> {
        components(&self.catalog, blocks, title, Root::Column).ok()
    }

    /// The messages that bring the screen to `made`. A component is sent whole each time, so one of
    /// the block that is still being written (`writing`, counted from 1) waits when it only grew a
    /// little. Every other block is over, and is sent as it ended.
    fn change(&mut self, made: Vec<Value>, writing: Option<usize>) -> Vec<Value> {
        let writing = writing.map(|n| format!("b{n}"));
        let grows = |id: &str| {
            let rest = writing.as_deref().and_then(|block| id.strip_prefix(block));
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
        };
        let mut changed = Vec::new();
        for component in made {
            let id = component["id"].as_str().unwrap_or_default().to_owned();
            let size = component.to_string().len();
            if let Some(before) = self.sent.get(&id) {
                let had = before.to_string().len();
                let little = size > had && size - had < (had / 8).max(40);
                if *before == component || (little && grows(&id)) {
                    continue;
                }
            }
            self.sent.insert(id, component.clone());
            changed.push(component);
        }
        if changed.is_empty() {
            return Vec::new();
        }
        let mut messages = Vec::new();
        if self.bytes == 0 {
            messages.push(json!({"version": A2UI_VERSION, "createSurface":
                {"surfaceId": self.surface, "catalogId": self.catalog.catalog_id()}}));
        }
        messages.push(json!({"version": A2UI_VERSION, "updateComponents":
            {"surfaceId": self.surface, "components": changed}}));
        self.bytes += messages
            .iter()
            .map(|m| m.to_string().len() + 1)
            .sum::<usize>();
        messages
    }
}

impl ReadArguments for ShowPreview {
    fn read(&mut self, arguments: &str) -> Vec<Value> {
        if self.bytes >= MAX_BYTES {
            return Vec::new();
        }
        let Some(read) = partial::read(arguments) else {
            return Vec::new();
        };
        let Some(blocks) = read.value.get("blocks").and_then(Value::as_array) else {
            return Vec::new();
        };
        let title = read.value.get("title").and_then(Value::as_str);
        // The last block may not be one yet: then the ones before it are drawn without it.
        let all = blocks.len();
        for count in [all, all.saturating_sub(1)] {
            // What is on the screen stays: a block that cannot be drawn for a moment is not taken away.
            if count < self.blocks.max(1) {
                break;
            }
            if let Some(made) = self.draw(&blocks[..count], title) {
                self.blocks = count;
                return self.change(made, (count == all).then_some(count));
            }
        }
        Vec::new()
    }

    fn end(&mut self, arguments: &Value) -> Option<Vec<Value>> {
        let blocks = arguments.get("blocks")?.as_array()?;
        let title = arguments.get("title").and_then(Value::as_str);
        let made = self.draw(blocks, title)?;
        // Nothing was drawn early: the artifact is about to say it all.
        if self.bytes == 0 {
            return Some(Vec::new());
        }
        if self.bytes >= MAX_BYTES {
            return Some(Vec::new());
        }
        Some(self.change(made, None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Claimed, catalog_digest};

    fn catalog() -> Arc<Catalog> {
        let text = json!({"type": "string", "minLength": 1});
        let object = |properties: Value, required: Value| {
            json!({"type": "object", "properties": properties, "required": required,
                   "additionalProperties": false})
        };
        let component = |name: &str, mut properties: Value, required: &[&str]| {
            properties["id"] = text.clone();
            properties["component"] = json!({"const": name});
            let mut all = vec!["id", "component"];
            all.extend(required);
            object(properties, json!(all))
        };
        let document = json!({
            "catalogId": "https://c.example/v1", "protocolVersion": "1.0",
            "components": {
                "Text": component("Text", json!({"text": text, "variant": text}), &["text"]),
                "Column": component("Column", json!({"children": {"type": "array", "items": text}}), &["children"]),
                "Table": component("Table", json!({
                    "columns": {"type": "array", "minItems": 1, "items": object(json!({"key": text, "label": text}), json!(["key", "label"]))},
                    "rows": {"type": "array", "items": {"type": "object"}}}), &["columns", "rows"]),
                "Chart": component("Chart", json!({
                    "labels": {"type": "array", "minItems": 1, "items": text},
                    "values": {"type": "array", "minItems": 1, "items": {"type": "number"}}}), &["labels", "values"]),
                "Tabs": component("Tabs", json!({
                    "tabs": {"type": "array", "minItems": 1, "items": object(json!({"label": text, "child": text}), json!(["label", "child"]))}}), &["tabs"]),
            }
        });
        let claimed = Claimed {
            catalog_id: "https://c.example/v1".into(),
            version: 1,
            digest: catalog_digest(&document).unwrap(),
        };
        Arc::new(Catalog::from_document(document, &claimed).unwrap())
    }

    fn call() -> Value {
        json!({"blocks": [
            {"component": "Text", "text": "Three places \"by the sea\""},
            {"component": "Table", "columns": [{"key": "n", "label": "Name"}, {"key": "p", "label": "Price"}],
             "rows": (1..=6).map(|n| json!({"n": format!("House number {n}, with a garden"), "p": n * 1000})).collect::<Vec<_>>()},
            {"component": "Chart", "labels": ["a", "b", "c"], "values": [1, 2, 3]},
            {"component": "Tabs", "tabs": [
                {"label": "Stay", "child": {"component": "Text", "text": "Quiet"}},
                {"label": "Eat", "child": [{"component": "Text", "text": "Fish"}, {"component": "Text", "text": "Rice"}]}]}
        ]})
    }

    /// What a screen holds after `messages`.
    fn apply(screen: &mut Map<String, Value>, messages: &[Value]) {
        for message in messages {
            for component in message["updateComponents"]["components"]
                .as_array()
                .into_iter()
                .flatten()
            {
                screen.insert(component["id"].as_str().unwrap().into(), component.clone());
            }
        }
    }

    fn shown(screen: &Map<String, Value>) -> usize {
        screen
            .get("root")
            .map_or(0, |root| root["children"].as_array().unwrap().len())
    }

    /// Reads `arguments` character by character; gives what the screen held after each change, and
    /// how much was sent.
    fn play(arguments: &str) -> (Vec<Map<String, Value>>, usize, ShowPreview) {
        let mut preview = ShowPreview::new(catalog(), "show-c1".into());
        let mut screen = Map::new();
        let mut states = Vec::new();
        for (end, _) in arguments.char_indices() {
            let messages = preview.read(&arguments[..end]);
            if !messages.is_empty() {
                apply(&mut screen, &messages);
                states.push(screen.clone());
            }
        }
        let bytes = preview.bytes;
        (states, bytes, preview)
    }

    #[test]
    fn blocks_come_one_by_one_and_a_table_grows() {
        let call = call();
        let (states, bytes, mut preview) = play(&call.to_string());
        let counts: Vec<usize> = states.iter().map(shown).collect();
        assert_eq!(counts.first(), Some(&1));
        assert!(counts.is_sorted(), "a block never goes away: {counts:?}");
        let rows: Vec<usize> = states
            .iter()
            .filter_map(|s| s.get("b2")?["rows"].as_array().map(Vec::len))
            .collect();
        assert!(
            rows.is_sorted() && rows.iter().any(|n| (1..6).contains(n)),
            "{rows:?}"
        );
        // Half a series is another series: the chart comes whole or not at all.
        assert!(
            states
                .iter()
                .filter_map(|s| s.get("b3"))
                .all(|c| c["values"] == json!([1, 2, 3]))
        );
        assert!(bytes < call.to_string().len() * 12, "{bytes}");

        // In the end the screen holds what the call itself would draw.
        let mut screen = states.last().unwrap().clone();
        apply(&mut screen, &preview.end(&call).unwrap());
        for component in components(
            &catalog(),
            call["blocks"].as_array().unwrap(),
            None,
            Root::Column,
        )
        .unwrap()
        {
            assert_eq!(screen[component["id"].as_str().unwrap()], component);
        }
    }

    #[test]
    fn every_state_hangs_together() {
        let (states, _, _) = play(&call().to_string());
        for state in states {
            for component in state.values() {
                assert!(catalog().validate(component).is_ok(), "{component}");
                let children = component["children"].as_array().into_iter().flatten();
                let tabs = component["tabs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|t| &t["child"]);
                for id in children.chain(tabs) {
                    assert!(state.contains_key(id.as_str().unwrap()), "{id} is missing");
                }
            }
        }
    }

    #[test]
    fn the_first_message_creates_the_surface_the_artifact_will_have() {
        let mut preview = ShowPreview::new(catalog(), "show-c1".into());
        let first = preview.read(r#"{"blocks":[{"component":"Text","text":"Hi"},"#);
        assert_eq!(first[0]["createSurface"]["surfaceId"], "show-c1");
        assert_eq!(first[1]["updateComponents"]["surfaceId"], "show-c1");
        assert!(
            preview
                .read(r#"{"blocks":[{"component":"Text","text":"Hi"},"#)
                .is_empty()
        );
    }

    #[test]
    fn a_call_show_would_refuse_is_taken_back() {
        let mut preview = ShowPreview::new(catalog(), "s".into());
        let text = r#"{"blocks":[{"component":"Text","text":"Hi"},{"component":"Nope"}]}"#;
        assert!(!preview.read(&text[..45]).is_empty());
        assert!(preview.read(text).is_empty());
        assert_eq!(preview.end(&serde_json::from_str(text).unwrap()), None);
    }

    #[test]
    fn a_long_drawing_stops_early_and_the_artifact_brings_the_rest() {
        let rows: Vec<Value> = (0..1500)
            .map(|n| json!({"n": format!("row {n} {}", "x".repeat(40))}))
            .collect();
        let call = json!({"blocks": [{"component": "Table", "columns": [{"key": "n", "label": "N"}], "rows": rows}]});
        let text = call.to_string();
        let mut preview = ShowPreview::new(catalog(), "s".into());
        for end in (0..text.len()).step_by(500) {
            preview.read(&text[..end]);
        }
        assert!(preview.bytes < MAX_BYTES * 2, "{}", preview.bytes);
        assert_eq!(preview.end(&call), Some(Vec::new()));
    }

    /// Its last words may be few: they must not wait for the end of the answer.
    #[test]
    fn a_block_is_sent_as_it_ended_once_the_next_one_begins() {
        let mut preview = ShowPreview::new(catalog(), "s".into());
        let mut screen = Map::new();
        let row = |n: usize| format!("{{\"n\": \"House number {n}\"}}");
        let table = "{\"blocks\": [{\"component\": \"Table\", \"columns\": [{\"key\": \"n\", \"label\": \"Name\"}], \"rows\": [";
        let one = format!("{table}{}", row(1));
        apply(&mut screen, &preview.read(&one));
        let two = format!("{one}, {}", row(2));
        assert!(preview.read(&two).is_empty(), "it only grew a little");
        apply(
            &mut screen,
            &preview.read(&format!("{two}]}}, {{\"component\": \"Text\"")),
        );
        assert_eq!(screen["b1"]["rows"].as_array().unwrap().len(), 2);
    }
}
