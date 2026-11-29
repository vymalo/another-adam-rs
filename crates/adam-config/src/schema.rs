//! The JSON Schema of a configuration file, generated from the table of [`Key`]s (ADR 0099, slice C3).
//!
//! The table is the one definition of a setting, so the schema is built from it and never written
//! by hand: nested objects from the dotted keys, a type from the [`Kind`], the built-in default, and
//! `additionalProperties: false` at every level (an unknown key is exit 78, and the schema says so
//! before the process starts). The one thing a table does not hold is a sentence of meaning; the
//! caller passes it (the binaries' tests read it from the reference page).
//!
//! What the schema says about values:
//!
//! * A number or a flag may also be a string that holds a `${VAR}` reference.
//! * A key whose kind is a string takes a **string**: a number or a word that looks like one is
//!   written quoted (`"30"`).
//! * A secret key takes a string that holds a reference, `${VAR}` or `${file:/path}`, and never a
//!   value (its `pattern`). A URL key takes any string, but the password in it must be a reference.
//! * `x-adam-env` names the variable that overrides the key; `x-adam-secret` marks a secret.

use serde_json::{Map, Value, json};

use crate::{Key, Kind, Secret};

/// What a binary adds to its schema.
pub struct Options<'a> {
    /// The schema's `$id`: the URL the committed file is published at.
    pub id: &'a str,
    /// The schema's title.
    pub title: &'a str,
    /// The one-sentence meaning of a key, if known.
    pub describe: &'a dyn Fn(&Key) -> Option<String>,
}

/// The pattern a reference matches: `${VAR}` or `${file:/path}`, inside a longer string if need be.
pub const REFERENCE_PATTERN: &str = r"\$\{[^}]+\}";

/// The JSON Schema (draft 2020-12) of the file `table` describes.
pub fn generate(table: &[Key], options: &Options<'_>) -> Value {
    let mut root = Map::new();
    root.insert(
        "$schema".into(),
        json!("https://json-schema.org/draft/2020-12/schema"),
    );
    root.insert("$id".into(), json!(options.id));
    root.insert("title".into(), json!(options.title));
    root.insert(
        "description".into(),
        json!(
            "The configuration file. Every key is also a variable (`x-adam-env`), and the variable wins \
             over the file. A key that is a string takes a string, so a number or a word that looks like \
             one is quoted (\"30\"). A secret is never written: it is a reference, ${VAR} or \
             ${file:/path}."
        ),
    );
    root.insert("type".into(), json!("object"));
    root.insert("additionalProperties".into(), json!(false));
    root.insert(
        "$defs".into(),
        json!({ "reference": {
            "type": "string",
            "pattern": REFERENCE_PATTERN,
            "description": "A reference to the environment (${VAR}) or to a file (${file:/path})."
        }}),
    );
    let mut properties = Map::new();
    properties.insert(
        crate::source::SCHEMA_KEY.into(),
        json!({ "type": "string", "description": "The schema an editor validates this file against; it sets nothing." }),
    );
    for key in table {
        let path: Vec<&str> = key.key.split('.').collect();
        insert(&mut properties, &path, leaf(key, (options.describe)(key)));
    }
    root.insert("properties".into(), Value::Object(properties));
    Value::Object(root)
}

/// The schema as committed: keys sorted at every level, two-space indent, a final newline. It does
/// not depend on how `serde_json` orders its maps, so the golden is the same in every build.
pub fn render(schema: &Value) -> String {
    let mut out = String::new();
    write_value(schema, 0, &mut out);
    out.push('\n');
    out
}

fn insert(map: &mut Map<String, Value>, path: &[&str], leaf: Value) {
    match path {
        [] => {}
        [last] => {
            map.insert((*last).to_owned(), leaf);
        }
        [head, rest @ ..] => {
            let section = map.entry((*head).to_owned()).or_insert_with(
                || json!({ "type": "object", "additionalProperties": false, "properties": {} }),
            );
            if let Some(Value::Object(props)) = section.get_mut("properties") {
                insert(props, rest, leaf);
            }
        }
    }
}

fn reference() -> Value {
    json!({ "$ref": "#/$defs/reference" })
}

fn leaf(key: &Key, meaning: Option<String>) -> Value {
    let secret = key.secret == Secret::Always;
    let mut s = match key.kind {
        Kind::String if secret => {
            json!({ "type": "string", "pattern": REFERENCE_PATTERN })
        }
        Kind::String => json!({ "type": "string" }),
        Kind::Int => json!({ "anyOf": [{ "type": "integer" }, reference()] }),
        Kind::Float => json!({ "anyOf": [{ "type": "number" }, reference()] }),
        Kind::Bool => json!({ "anyOf": [{ "type": "boolean" }, reference()] }),
        Kind::List if secret => json!({ "type": "array", "items": reference() }),
        Kind::List => json!({
            "type": "array",
            "items": { "type": ["string", "number", "boolean"] }
        }),
        Kind::Json => json!({}),
    };
    let mut description = meaning.unwrap_or_default();
    match key.secret {
        Secret::Always => push(
            &mut description,
            "A secret: write a reference, `${VAR}` or `${file:/path}`, never the value.",
        ),
        Secret::UrlPassword => push(
            &mut description,
            "A URL; a password in it must be a reference, `${VAR}` or `${file:/path}`.",
        ),
        Secret::No => {}
    }
    if key.kind == Kind::String
        && key
            .default
            .is_some_and(|d| d.parse::<f64>().is_ok() || matches!(d, "true" | "false"))
    {
        push(
            &mut description,
            &format!(
                "A string: write it quoted (\"{}\").",
                key.default.unwrap_or_default()
            ),
        );
    }
    if key.kind == Kind::Json {
        push(
            &mut description,
            "Any JSON value; references are not expanded inside it.",
        );
    }
    if let Value::Object(m) = &mut s {
        if !description.is_empty() {
            m.insert("description".into(), json!(description));
        }
        if let Some(d) = key.default {
            m.insert("default".into(), default_value(key.kind, d));
        }
        m.insert("x-adam-env".into(), json!(key.var));
        if key.secret != Secret::No {
            m.insert(
                "x-adam-secret".into(),
                json!(if secret { "reference" } else { "url-password" }),
            );
        }
    }
    s
}

fn push(description: &mut String, sentence: &str) {
    if !description.is_empty() {
        description.push(' ');
    }
    description.push_str(sentence);
}

/// A built-in default as the file would write it.
fn default_value(kind: Kind, text: &str) -> Value {
    match kind {
        Kind::Int => text
            .parse::<i64>()
            .map_or_else(|_| json!(text), |n| json!(n)),
        Kind::Float => text
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or_else(|| json!(text), Value::Number),
        Kind::Bool => json!(text == "true"),
        Kind::List => Value::Array(
            text.split(',')
                .map(str::trim)
                .filter(|e| !e.is_empty())
                .map(|e| json!(e))
                .collect(),
        ),
        Kind::Json => serde_json::from_str(text).unwrap_or_else(|_| json!(text)),
        _ => json!(text),
    }
}

fn write_value(v: &Value, depth: usize, out: &mut String) {
    let pad = |n: usize, out: &mut String| out.push_str(&"  ".repeat(n));
    match v {
        Value::Object(m) if m.is_empty() => out.push_str("{}"),
        Value::Object(m) => {
            let mut entries: Vec<(&String, &Value)> = m.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push_str("{\n");
            for (i, (k, val)) in entries.iter().enumerate() {
                pad(depth + 1, out);
                out.push_str(&Value::String((*k).clone()).to_string());
                out.push_str(": ");
                write_value(val, depth + 1, out);
                if i + 1 < entries.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            pad(depth, out);
            out.push('}');
        }
        Value::Array(a) if a.is_empty() => out.push_str("[]"),
        Value::Array(a) => {
            out.push_str("[\n");
            for (i, val) in a.iter().enumerate() {
                pad(depth + 1, out);
                write_value(val, depth + 1, out);
                if i + 1 < a.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            pad(depth, out);
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}
