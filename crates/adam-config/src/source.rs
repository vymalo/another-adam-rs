//! Reading the file: bounded, parsed as YAML 1.2 or JSON, flattened to dotted keys.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{ErrorKind, Read as _};
use std::path::Path;

use serde_json::Value;

use crate::error::Problem;
use crate::{Key, MAX_FILE_BYTES};

pub(crate) enum Format {
    Yaml,
    Json,
}

pub(crate) fn format_of(path: &Path) -> Option<Format> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "yaml" | "yml" => Some(Format::Yaml),
        "json" => Some(Format::Json),
        _ => None,
    }
}

pub(crate) enum Read {
    Missing,
    Text(String),
}

/// Read at most [`MAX_FILE_BYTES`] of `path`.
pub(crate) fn read_file(path: &Path) -> Result<Read, Problem> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Read::Missing),
        Err(_) => return Err(Problem::UnreadableFile(path.to_owned())),
    };
    let mut buf = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|_| Problem::UnreadableFile(path.to_owned()))?;
    if buf.len() > MAX_FILE_BYTES {
        return Err(Problem::FileTooLarge {
            path: path.to_owned(),
            limit: MAX_FILE_BYTES,
        });
    }
    String::from_utf8(buf)
        .map(Read::Text)
        .map_err(|_| Problem::NotUtf8(path.to_owned()))
}

/// The parser bounds: few aliases, a small replay budget, no merge keys, no unknown tags, no
/// duplicate keys, YAML 1.2 booleans. Aliases are legal but cannot be used as a bomb.
pub(crate) fn parse(path: &Path, format: &Format, text: &str) -> Result<Value, Problem> {
    let syntax = |line| Problem::Syntax {
        path: path.to_owned(),
        line,
    };
    match format {
        Format::Json => serde_json::from_str::<Value>(text).map_err(|e| {
            // The message of a parse error may quote the text: keep the position only.
            syntax(Some(e.line()))
        }),
        Format::Yaml => {
            let blank = text.lines().all(|l| {
                let l = l.trim();
                l.is_empty() || l.starts_with('#')
            });
            if blank {
                return Ok(Value::Object(serde_json::Map::new()));
            }
            let mut options = serde_saphyr::Options::default();
            options.strict_booleans = true;
            options.reject_unsupported_tags = true;
            options.merge_keys = serde_saphyr::options::MergeKeyPolicy::Error;
            options.duplicate_keys = serde_saphyr::options::DuplicateKeyPolicy::Error;
            options.alias_limits.max_total_replayed_events = 10_000;
            options.alias_limits.max_replay_stack_depth = 16;
            if let Some(budget) = options.budget.as_mut() {
                budget.max_aliases = 256;
                budget.max_anchors = 256;
            }
            serde_saphyr::from_str_with_options::<Value>(text, options)
                .map_err(|e| syntax(e.location().map(|l| l.line() as usize)))
        }
    }
}

/// One key's value found in the file, with the table row it belongs to.
pub(crate) struct Found<'k> {
    pub key: &'k Key,
    pub value: Value,
}

/// Walk the document: every leaf must be a table key (or a JSON key's whole subtree).
pub(crate) fn flatten<'k>(
    root: Value,
    table: &'k [Key],
    problems: &mut Vec<Problem>,
) -> Vec<Found<'k>> {
    let by_key: HashMap<&str, &Key> = table.iter().map(|k| (k.key, k)).collect();
    let mut prefixes: HashSet<String> = HashSet::new();
    for k in table {
        let mut p = String::new();
        for part in k.key.split('.') {
            if !p.is_empty() {
                p.push('.');
            }
            p.push_str(part);
            prefixes.insert(p.clone());
        }
    }
    let mut out = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let Value::Object(map) = root else {
        return out;
    };
    let mut stack: Vec<(String, Value)> = map.into_iter().rev().collect();
    while let Some((path, value)) = stack.pop() {
        // `$schema` names the JSON Schema an editor validates the file against (the one key a JSON
        // file may carry for it, as a YAML file carries a comment); it sets nothing.
        if path == SCHEMA_KEY && matches!(value, Value::String(_)) {
            continue;
        }
        if let Some(key) = by_key.get(path.as_str()) {
            if !seen.insert(key.key) {
                problems.push(Problem::DuplicateKey(path));
            } else {
                out.push(Found { key, value });
            }
        } else if prefixes.contains(&path) {
            match value {
                Value::Object(m) => {
                    for (k, v) in m.into_iter().rev() {
                        stack.push((format!("{path}.{k}"), v));
                    }
                }
                Value::Null => {}
                _ => problems.push(unknown(&path, table)),
            }
        } else {
            problems.push(unknown(&path, table));
        }
    }
    out
}

/// The top-level key that names the file's JSON Schema; ignored.
pub(crate) const SCHEMA_KEY: &str = "$schema";

fn unknown(path: &str, table: &[Key]) -> Problem {
    let closest = table
        .iter()
        .map(|k| (distance(path, k.key), k.key))
        .min()
        .filter(|(d, _)| *d <= (path.len() / 2).max(3))
        .map(|(_, k)| k.to_owned());
    Problem::UnknownKey {
        key: path.to_owned(),
        closest,
    }
}

/// Levenshtein distance over chars.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != *cb);
            cur.push(sub.min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}
