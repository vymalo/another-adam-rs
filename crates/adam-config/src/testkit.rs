//! The checks every binary's table must pass (ADR 0099, slice C2), generic over the binary's parser.
//!
//! A binary calls these from its own tests with a closure that parses its configuration and answers
//! a string (the `Debug` of the result, or of its error): the checks then hold the table and the
//! parsers together.
//!
//! | Function | Proves |
//! |---|---|
//! | [`check_table`] | the keys and variables are well formed and each appears once |
//! | [`asked_names`] + [`assert_complete`] | every variable a parser asks for is in the table once, and every row is asked for |
//! | [`each_key_alone_equals_its_variable_alone`] | a value in a file alone gives what the same value in its variable alone gives |
//! | [`defaults_equal_the_parsers`] | with no file, a parser reads what it read from the bare environment |

#![allow(clippy::expect_used)]

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use serde_json::Value;

use crate::{Key, Kind, Loader, Secret, Settings};

/// The environment of a test: variable to value.
pub type Env = HashMap<String, String>;

/// Every well-formedness rule of a table. Panics, naming the row.
///
/// # Panics
///
/// When a key is not dotted snake_case, a variable is not upper snake case, a key or a variable
/// appears twice, a key is also the prefix of another (a value and a section), or a default is not
/// text of its kind.
pub fn check_table(table: &[Key]) {
    let mut keys = BTreeSet::new();
    let mut vars = BTreeSet::new();
    for k in table {
        assert!(
            !k.key.is_empty()
                && k.key.split('.').all(|part| {
                    !part.is_empty()
                        && part.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                        && part
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                }),
            "key {:?} is not dotted snake_case",
            k.key
        );
        assert!(
            k.var.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && k.var
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'),
            "variable {:?} is not upper snake case",
            k.var
        );
        assert!(keys.insert(k.key), "key {} appears twice", k.key);
        assert!(vars.insert(k.var), "variable {} appears twice", k.var);
        if let Some(d) = k.default {
            let ok = match k.kind {
                Kind::Int => d.parse::<i64>().is_ok(),
                Kind::Float => d.parse::<f64>().is_ok(),
                Kind::Bool => matches!(d, "true" | "false"),
                Kind::Json => serde_json::from_str::<Value>(d).is_ok(),
                _ => true,
            };
            assert!(ok, "the default of {} is not {}", k.key, k.kind);
            assert_ne!(
                k.secret,
                Secret::Always,
                "{} is a secret and has a default",
                k.key
            );
        }
    }
    for a in &keys {
        for b in &keys {
            assert!(
                !b.starts_with(&format!("{a}.")),
                "{a} is a value and the section of {b}"
            );
        }
    }
}

/// The names `parse` asks for while it reads each scenario: every call of the lookup it is given,
/// whatever it answers. Scenarios vary the answers so that a parser's conditional reads (a role, a
/// mode) are asked at least once.
pub fn asked_names(
    scenarios: &[Env],
    parse: impl Fn(&dyn Fn(&str) -> Option<String>),
) -> BTreeSet<String> {
    let asked = RefCell::new(BTreeSet::new());
    for env in scenarios {
        parse(&|name: &str| {
            asked.borrow_mut().insert(name.to_owned());
            env.get(name).cloned()
        });
    }
    asked.into_inner()
}

/// The table and the parser agree: every name in `asked`, but those in `not_keyed`, is a row, every
/// row is asked for or is in `read_elsewhere` (a variable a binary reads outside its parser, such as
/// `RUST_LOG`), and no `not_keyed` name is a row.
///
/// # Panics
///
/// With the names that disagree.
pub fn assert_complete(
    table: &[Key],
    asked: &BTreeSet<String>,
    not_keyed: &[&str],
    read_elsewhere: &[&str],
) {
    let vars: BTreeSet<&str> = table.iter().map(|k| k.var).collect();
    let missing: Vec<&String> = asked
        .iter()
        .filter(|n| !vars.contains(n.as_str()) && !not_keyed.contains(&n.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "read by a parser and not in the table: {missing:?}"
    );
    let unread: Vec<&&str> = vars
        .iter()
        .filter(|v| !asked.contains(**v) && !read_elsewhere.contains(*v))
        .collect();
    assert!(
        unread.is_empty(),
        "in the table and read by no parser: {unread:?}"
    );
    let keyed: Vec<&&str> = not_keyed.iter().filter(|n| vars.contains(**n)).collect();
    assert!(
        keyed.is_empty(),
        "an alias or removed name has a key: {keyed:?}"
    );
    let stale: Vec<&&str> = read_elsewhere
        .iter()
        .filter(|n| !vars.contains(**n))
        .collect();
    assert!(stale.is_empty(), "read elsewhere and not a row: {stale:?}");
}

/// The text an environment variable carries for one key's sample, and the value the file writes for
/// it.
fn sample_for(key: &Key, text: &str) -> Value {
    match key.kind {
        Kind::String => Value::String(text.to_owned()),
        Kind::Int => text.parse::<i64>().map_or(Value::Null, Value::from),
        Kind::Float => text.parse::<f64>().map_or(Value::Null, Value::from),
        Kind::Bool => Value::Bool(text == "true"),
        Kind::List => Value::Array(
            text.split(',')
                .map(|e| Value::String(e.to_owned()))
                .collect(),
        ),
        Kind::Json => serde_json::from_str(text).unwrap_or(Value::Null),
    }
}

/// The text a kind's sample takes when the test gives none.
fn default_sample(key: &Key) -> &'static str {
    match key.kind {
        Kind::Int => "7",
        Kind::Float => "1.5",
        Kind::Bool => "true",
        Kind::List => "alpha,beta",
        Kind::Json => r#"{"k":"v"}"#,
        _ => "sample",
    }
}

/// The variable that carries a secret sample into the file's `${...}` reference.
const SECRET_CARRIER: &str = "ADAM_TESTKIT_SAMPLE_SECRET";

/// For each row, a sample of its kind (or `samples`' text for its variable) once as the variable
/// alone and once as the key alone in a JSON file, over the environment `base`: `parse` must answer
/// the same string, and the loader the same text for every variable. A secret sample is a
/// `${...}` reference in the file (one element of a list, so its sample holds no comma).
///
/// # Panics
///
/// Naming the row that disagrees.
pub fn each_key_alone_equals_its_variable_alone(
    table: &[Key],
    base: &Env,
    samples: &[(&str, &str)],
    parse: impl Fn(&Settings, &Env) -> String,
) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    for key in table {
        let text = samples
            .iter()
            .find(|(var, _)| *var == key.var)
            .map_or_else(|| default_sample(key), |(_, text)| *text);
        // The variable alone.
        let mut env = base.clone();
        env.insert(key.var.to_owned(), text.to_owned());
        let from_env = Loader::new(table, &env)
            .default_path(&dir.path().join("none.yaml"))
            .load()
            .unwrap_or_else(|e| panic!("{}: the variable alone: {e}", key.var));
        // The key alone.
        let mut env = base.clone();
        env.remove(key.var);
        let value = if key.secret == Secret::Always {
            env.insert(SECRET_CARRIER.to_owned(), text.to_owned());
            let reference = Value::String(format!("${{{SECRET_CARRIER}}}"));
            // A list is written as one reference (an element cannot hold a comma).
            if key.kind == Kind::List {
                Value::Array(vec![reference])
            } else {
                reference
            }
        } else {
            sample_for(key, text)
        };
        let path = dir.path().join("adam.json");
        let body = serde_json::json!({ key.key: value });
        std::fs::write(&path, body.to_string()).expect("a configuration file");
        let from_file = Loader::new(table, &env)
            .config_flag(path.to_str())
            .load()
            .unwrap_or_else(|e| panic!("{}: the key alone: {e}", key.key));
        for k in table {
            assert_eq!(
                from_env.get(k.var),
                from_file.get(k.var),
                "{}: the loader gives {} different texts",
                key.key,
                k.var
            );
        }
        let mut env_of_env = base.clone();
        env_of_env.insert(key.var.to_owned(), text.to_owned());
        assert_eq!(
            parse(&from_env, &env_of_env),
            parse(&from_file, &env),
            "{}: the file alone does not give what {} alone gives",
            key.key,
            key.var
        );
    }
}

/// With no file, the parser over [`Settings`] reads what it read from the bare environment:
/// `plain` parses an environment as a lookup of the map alone (today's behaviour) and `parse` over
/// the loader's settings of the same environment (the defaults of the table applied), and both must
/// answer the same string for each scenario.
///
/// # Panics
///
/// Naming the scenario that disagrees.
pub fn defaults_equal_the_parsers(
    table: &[Key],
    scenarios: &[Env],
    plain: impl Fn(&Env) -> String,
    parse: impl Fn(&Settings, &Env) -> String,
) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    for (n, env) in scenarios.iter().enumerate() {
        let settings = Loader::new(table, env)
            .default_path(&dir.path().join("none.yaml"))
            .load()
            .unwrap_or_else(|e| panic!("scenario {n}: {e}"));
        assert_eq!(
            plain(env),
            parse(&settings, env),
            "scenario {n}: the table's defaults change what the parser reads"
        );
    }
}
