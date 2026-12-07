//! The effective configuration as text, and the file that would adopt an environment (ADR 0099,
//! slice C3, `config print` and `config print --emit-file`).
//!
//! Both write YAML, and both keep a secret out of the output: [`effective`] prints
//! `"<redacted>"` for every value held as a secret, and [`emit_file`] writes a `${VAR}` reference
//! for it, never the value.

use serde_json::Value;

use crate::{Key, Kind, Layer, Lookup, Secret, Settings};

/// What a redacted value is printed as.
pub const REDACTED: &str = "<redacted>";

enum Node {
    Leaf(String, Option<String>),
    Map(Vec<(String, Node)>),
}

fn insert(map: &mut Vec<(String, Node)>, path: &[&str], leaf: Node) {
    let [head, rest @ ..] = path else { return };
    if rest.is_empty() {
        map.push(((*head).to_owned(), leaf));
        return;
    }
    let at = match map.iter().position(|(k, _)| k == head) {
        Some(at) => at,
        None => {
            map.push(((*head).to_owned(), Node::Map(Vec::new())));
            map.len() - 1
        }
    };
    if let (_, Node::Map(children)) = &mut map[at] {
        insert(children, rest, leaf);
    }
}

fn write(map: &[(String, Node)], indent: usize, out: &mut String) {
    for (key, node) in map {
        out.push_str(&" ".repeat(indent));
        out.push_str(key);
        match node {
            Node::Leaf(scalar, comment) => {
                out.push_str(": ");
                out.push_str(scalar);
                if let Some(c) = comment {
                    out.push_str("  # ");
                    out.push_str(c);
                }
                out.push('\n');
            }
            Node::Map(children) => {
                out.push_str(":\n");
                write(children, indent + 2, out);
            }
        }
    }
}

/// A scalar or a flow collection in the file's own type. JSON text is valid YAML 1.2.
fn render(v: &Value) -> String {
    v.to_string()
}

fn typed(kind: Kind, text: &str) -> Value {
    let t = text.trim();
    match kind {
        Kind::Int => t
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| t.parse::<u64>().map(Value::from))
            .unwrap_or_else(|_| Value::String(text.to_owned())),
        Kind::Float => t
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or_else(|| Value::String(text.to_owned()), Value::Number),
        Kind::Bool => match t {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(text.to_owned()),
        },
        Kind::List => Value::Array(
            text.split(',')
                .map(str::trim)
                .filter(|e| !e.is_empty())
                .map(|e| Value::String(e.to_owned()))
                .collect(),
        ),
        Kind::Json => serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned())),
        _ => Value::String(text.to_owned()),
    }
}

fn layer_name(layer: Layer) -> &'static str {
    match layer {
        Layer::Default => "default",
        Layer::File => "file",
        Layer::Env => "env",
    }
}

/// The configuration in force as a YAML document of its keys, in the table's order, for every key
/// some layer gave a value. A value held as a secret is `"<redacted>"`; with `sources`, each line
/// ends with a comment naming its layer (`default`, `file` or `env`).
pub fn effective(table: &[Key], settings: &Settings, sources: bool) -> String {
    let mut tree = Vec::new();
    for key in table {
        let Some(text) = settings.get(key.var) else {
            continue;
        };
        let scalar = if settings.is_secret(key.var) {
            render(&Value::String(REDACTED.to_owned()))
        } else {
            render(&typed(key.kind, &text))
        };
        let comment = sources
            .then(|| settings.layer(key.var).map(layer_name).map(str::to_owned))
            .flatten();
        let path: Vec<&str> = key.key.split('.').collect();
        insert(&mut tree, &path, Node::Leaf(scalar, comment));
    }
    let mut out = String::new();
    write(&tree, 0, &mut out);
    out
}

/// `${` in a literal would be read back as a reference: write it as `$${`.
fn escape(text: &str) -> String {
    text.replace("${", "$${")
}

/// A configuration file that gives the settings `env` holds: each key set in the environment, a
/// secret as a `${VAR}` reference to the variable itself (so the file runs with the same
/// environment and holds no value), a URL with a password the same. `schema` is the URL of the
/// binary's JSON Schema, named in the first line for editors.
pub fn emit_file(table: &[Key], env: &dyn Lookup, schema: &str) -> String {
    let mut tree = Vec::new();
    for key in table {
        let Some(text) = env.get(key.var) else {
            continue;
        };
        if text.trim().is_empty() && !key.allow_empty {
            continue;
        }
        let reference = format!("${{{}}}", key.var);
        let value = match key.secret {
            Secret::Always if key.kind == Kind::List => {
                Value::Array(vec![Value::String(reference)])
            }
            Secret::Always => Value::String(reference),
            Secret::UrlPassword if !crate::url_passwords(&text).is_empty() => {
                Value::String(reference)
            }
            _ => match typed(key.kind, &text) {
                Value::String(s) if key.kind != Kind::Json => Value::String(escape(&s)),
                Value::Array(items) => Value::Array(
                    items
                        .into_iter()
                        .map(|i| match i {
                            Value::String(s) => Value::String(escape(&s)),
                            other => other,
                        })
                        .collect(),
                ),
                other => other,
            },
        };
        let path: Vec<&str> = key.key.split('.').collect();
        insert(&mut tree, &path, Node::Leaf(render(&value), None));
    }
    let mut out = format!(
        "# yaml-language-server: $schema={schema}\n\
         # Written by `config print --emit-file` from the environment. A secret is a reference to the\n\
         # variable that holds it, never its value: keep that variable set. The environment still wins.\n"
    );
    write(&tree, 0, &mut out);
    out
}
