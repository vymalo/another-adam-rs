//! The JSON Schema of the answers of a set: the `responseSchema` the orchestrator puts on the interrupt.

use serde_json::{Map, Value, json};

use crate::limits::{MAX_NOTE_CHARS, MAX_TEXT_CHARS};
use crate::set::{ExploreMode, Question, QuestionSet, Spec};

impl QuestionSet {
    /// The JSON Schema (draft 2020-12) of the answers to this set.
    ///
    /// Each entry's schema takes the question's `prompt` as its `title` and its `description` as its `description`,
    /// and declares the optional `description` member, the person's note, with its 2,000-character limit. The schema
    /// is a guide for a client and a model; what it cannot say (a number's range and step, a day's range, a file's
    /// type and thread) [`validate_answers`](crate::validate_answers) decides.
    pub fn response_schema(&self) -> Value {
        let entries: Vec<Value> = self.questions.iter().map(entry_schema).collect();
        let required = self.questions.iter().filter(|q| q.required).count();
        let ask_id = json!({ "const": self.ask_id });
        let mut one_of = vec![
            json!({
                "title": "Answered",
                "type": "object",
                "additionalProperties": false,
                "required": ["askId", "answers"],
                "properties": {
                    "askId": ask_id,
                    "answers": {
                        "type": "array",
                        "minItems": required,
                        "maxItems": self.questions.len(),
                        "items": { "oneOf": entries },
                    },
                },
            }),
            json!({
                "title": "Not now",
                "type": "object",
                "additionalProperties": false,
                "required": ["askId", "skipped"],
                "properties": { "askId": ask_id, "skipped": { "const": true } },
            }),
        ];
        let digs: Vec<Value> = self
            .questions
            .iter()
            .flat_map(|q| {
                q.options().iter().filter_map(move |o| {
                    let e = o.explore.as_ref()?;
                    (e.mode == ExploreMode::Investigate).then(|| {
                        json!({
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["question", "option"],
                            "properties": { "question": { "const": q.id }, "option": { "const": o.id } },
                        })
                    })
                })
            })
            .collect();
        if !digs.is_empty() {
            one_of.push(json!({
                "title": "Dig deeper",
                "type": "object",
                "additionalProperties": false,
                "required": ["askId", "investigate"],
                "properties": {
                    "askId": ask_id,
                    "investigate": { "oneOf": digs },
                    "answers": {
                        "type": "array",
                        "maxItems": self.questions.len(),
                        "items": { "oneOf": entry_list(self) },
                    },
                },
            }));
        }
        let mut schema = Map::new();
        schema.insert(
            "$schema".into(),
            json!("https://json-schema.org/draft/2020-12/schema"),
        );
        schema.insert(
            "title".into(),
            json!(self.title.clone().unwrap_or_else(|| "Answers".to_owned())),
        );
        schema.insert("oneOf".into(), Value::Array(one_of));
        Value::Object(schema)
    }
}

fn entry_list(set: &QuestionSet) -> Vec<Value> {
    set.questions.iter().map(entry_schema).collect()
}

fn entry_schema(q: &Question) -> Value {
    let note = json!({ "type": "string", "minLength": 1, "maxLength": MAX_NOTE_CHARS });
    let mut props = Map::new();
    props.insert("id".into(), json!({ "const": q.id }));
    props.insert("description".into(), note);
    let mut needs: Vec<Value> = Vec::new();
    match &q.spec {
        Spec::Single { options } | Spec::Multiple { options, .. } => {
            let ids: Vec<&str> = options.iter().map(|o| o.id.as_str()).collect();
            let max = q.multiple_bounds().map_or(1, |(_, max)| max);
            props.insert(
                "choices".into(),
                json!({ "type": "array", "items": { "enum": ids }, "uniqueItems": true, "maxItems": max }),
            );
            props.insert(
                "other".into(),
                json!({ "type": "string", "minLength": 1, "maxLength": MAX_TEXT_CHARS }),
            );
            props.insert(
                "explored".into(),
                json!({ "type": "array", "items": { "type": "string", "minLength": 1 } }),
            );
            if q.required {
                needs.push(json!({ "required": ["choices"] }));
                needs.push(json!({ "required": ["other"] }));
            }
        }
        Spec::Text { max_length, .. } => {
            let max = max_length.map_or(MAX_TEXT_CHARS, |n| n as usize);
            props.insert(
                "value".into(),
                json!({ "type": "string", "minLength": 1, "maxLength": max }),
            );
            if q.required {
                needs.push(json!({ "required": ["value"] }));
            }
        }
        Spec::Number { .. } => {
            props.insert(
                "value".into(),
                json!({ "type": "string", "pattern": "^-?[0-9]+(\\.[0-9]+)?$", "maxLength": 30 }),
            );
            if q.required {
                needs.push(json!({ "required": ["value"] }));
            }
        }
        Spec::Date { .. } => {
            props.insert(
                "value".into(),
                json!({ "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}-[0-9]{2}$" }),
            );
            if q.required {
                needs.push(json!({ "required": ["value"] }));
            }
        }
        Spec::File { max_files, .. } => {
            let max = max_files.map_or(1, |n| n as usize);
            props.insert(
                "files".into(),
                json!({ "type": "array", "items": { "type": "string", "minLength": 1 }, "uniqueItems": true, "minItems": 1, "maxItems": max }),
            );
            if q.required {
                needs.push(json!({ "required": ["files"] }));
            }
        }
    }
    let mut answered = Map::new();
    answered.insert("type".into(), json!("object"));
    answered.insert("additionalProperties".into(), json!(false));
    answered.insert("required".into(), json!(["id"]));
    answered.insert("properties".into(), Value::Object(props));
    if !needs.is_empty() {
        answered.insert("anyOf".into(), Value::Array(needs));
    }
    let mut alternatives = vec![Value::Object(answered)];
    if !q.required {
        alternatives.push(json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["id", "skipped"],
            "properties": { "id": { "const": q.id }, "skipped": { "const": true } },
        }));
    }
    let mut entry = Map::new();
    entry.insert("title".into(), json!(q.prompt));
    if let Some(d) = &q.description {
        entry.insert("description".into(), json!(d));
    }
    entry.insert("oneOf".into(), Value::Array(alternatives));
    Value::Object(entry)
}
