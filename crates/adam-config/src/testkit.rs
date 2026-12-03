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
use std::path::{Path, PathBuf};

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

// ---- Slice C3: the schema, its golden and the examples ----

/// The reference page of the variables as one text: `docs/reference/environment.md` under `repo`, then each
/// page of `docs/reference/environment/`, in file-name order, which is the order of its sections.
///
/// # Panics
///
/// When a page cannot be read.
pub fn reference_page(repo: &Path) -> String {
    let read = |path: &Path| {
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    };
    let dir = repo.join("docs/reference/environment");
    let mut pages: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "md"))
                .collect()
        })
        .unwrap_or_default();
    pages.sort();
    std::iter::once(repo.join("docs/reference/environment.md"))
        .chain(pages)
        .map(|p| read(&p))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The one-sentence meaning of each variable on the reference page, from `## Both binaries` to
/// `## The run signer` (the tables of the two agents; the first row that names a variable wins):
/// the first sentence of the second cell of every table row whose first cell names variables in backticks. Markdown links
/// become their text and backticks stay.
pub fn reference_meanings(page: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let from = page.find("\n## Both binaries").unwrap_or(0);
    let to = page.find("\n## The run signer").unwrap_or(page.len());
    for line in page[from..to].lines() {
        let Some(row) = line.strip_prefix("| ") else {
            continue;
        };
        let mut cells = row.splitn(3, " | ");
        let (Some(names), Some(meaning)) = (cells.next(), cells.next()) else {
            continue;
        };
        let vars: Vec<&str> = names
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|v| {
                !v.is_empty()
                    && v.chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            })
            .collect();
        if vars.is_empty() {
            continue;
        }
        let text = first_sentence(&strip_links(meaning));
        for v in vars {
            out.entry(v.to_owned()).or_insert_with(|| text.clone());
        }
    }
    out
}

fn strip_links(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        match (after.find("]("), after.find(')')) {
            (Some(mid), Some(end)) if mid < end => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..mid]);
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Up to the first `. ` outside backticks, at most 240 characters.
fn first_sentence(text: &str) -> String {
    let mut in_code = false;
    let mut end = text.len();
    let bytes: Vec<(usize, char)> = text.char_indices().collect();
    for (i, (at, c)) in bytes.iter().enumerate() {
        if *c == '`' {
            in_code = !in_code;
        }
        if !in_code && *c == '.' && bytes.get(i + 1).is_some_and(|(_, n)| *n == ' ') {
            end = *at;
            break;
        }
    }
    let mut s: String = text[..end].trim().to_owned();
    if s.chars().count() > 240 {
        s = s.chars().take(237).collect::<String>() + "...";
    }
    if !s.is_empty() && !s.ends_with(['.', ':', ')', '`']) {
        s.push('.');
    }
    s
}

/// Compile `schema` and answer every way `instance` breaks it, one line each.
///
/// # Panics
///
/// When the schema does not compile.
pub fn schema_errors(schema: &Value, instance: &Value) -> Vec<String> {
    let validator = jsonschema::draft202012::new(schema).expect("the schema compiles");
    validator
        .iter_errors(instance)
        .map(|e| format!("{}: {e}", e.instance_path()))
        .collect()
}

/// A YAML or JSON configuration file (by `name`'s extension) as a JSON value.
///
/// # Panics
///
/// When the text does not parse.
pub fn parse_example(name: &str, text: &str) -> Value {
    if name.ends_with(".json") {
        serde_json::from_str(text).expect("JSON")
    } else {
        serde_saphyr::from_str(text).expect("YAML")
    }
}

/// The committed schema at `path` equals the generated one; with `ADAM_UPDATE_GOLDEN=1` it is
/// written instead.
///
/// # Panics
///
/// When the two differ.
pub fn assert_schema_golden(path: &std::path::Path, schema: &Value) {
    let generated = crate::schema::render(schema);
    if std::env::var_os("ADAM_UPDATE_GOLDEN").is_some_and(|v| v == "1") {
        std::fs::write(path, &generated).expect("write the schema");
        return;
    }
    let committed = std::fs::read_to_string(path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; regenerate with ADAM_UPDATE_GOLDEN=1",
            path.display()
        )
    });
    assert!(
        committed == generated,
        "{} is not the generated schema: regenerate with ADAM_UPDATE_GOLDEN=1",
        path.display()
    );
}

/// `{"a": {"b": value}}` for the key `a.b`.
fn nest(key: &str, value: Value) -> Value {
    key.rsplit('.')
        .fold(value, |inner, part| serde_json::json!({ part: inner }))
}

/// The planted text of a secret in a test: any output that holds it leaked.
fn planted(key: &Key) -> String {
    format!("PLANTED-{}-9f3a", key.var)
}

/// The environment variable a sample of `key` takes: a planted value for a secret (a URL with a
/// planted password for a URL key), else a sample of its kind.
fn env_sample(key: &Key) -> String {
    match key.secret {
        Secret::Always => planted(key),
        Secret::UrlPassword => format!("postgres://user:{}@db.example/adam", planted(key)),
        Secret::No => default_sample(key).to_owned(),
    }
}

/// The text of the effective configuration for `settings`, as `config print` shows it.
fn printed(table: &[Key], settings: &Settings, sources: bool) -> String {
    crate::effective(table, settings, sources)
}

/// Every secret key, set in the environment and again as a `${VAR}` reference in a file, is
/// printed as `"<redacted>"` and its value is nowhere in the output (with or without `--sources`).
/// A non-secret key that holds a reference is redacted too: what a reference resolves to is never
/// printed.
///
/// # Panics
///
/// Naming the key that leaks.
pub fn assert_print_redacts_every_secret(table: &[Key]) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let none = dir.path().join("none.yaml");
    for key in table.iter().filter(|k| k.secret != Secret::No) {
        let value = env_sample(key);
        let secret = planted(key);
        // From the environment.
        let env: Env = [(key.var.to_owned(), value.clone())].into();
        let settings = Loader::new(table, &env)
            .default_path(&none)
            .load()
            .unwrap_or_else(|e| panic!("{}: {e}", key.key));
        for sources in [false, true] {
            let text = printed(table, &settings, sources);
            assert!(
                !text.contains(&secret),
                "{}: the environment's value is printed",
                key.key
            );
            assert!(
                text.contains(&format!(
                    "{}: \"<redacted>\"",
                    key.key.rsplit('.').next().unwrap_or("")
                )),
                "{}: not shown as redacted:\n{text}",
                key.key
            );
        }
        // From a file, through a reference.
        let carrier: Env = [(SECRET_CARRIER.to_owned(), value)].into();
        let reference = Value::String(format!("${{{SECRET_CARRIER}}}"));
        let reference = if key.kind == Kind::List {
            Value::Array(vec![reference])
        } else {
            reference
        };
        let path = dir.path().join("adam.json");
        std::fs::write(&path, nest(key.key, reference).to_string()).expect("a file");
        let settings = Loader::new(table, &carrier)
            .config_flag(path.to_str())
            .load()
            .unwrap_or_else(|e| panic!("{}: {e}", key.key));
        let text = printed(table, &settings, true);
        assert!(
            !text.contains(&secret),
            "{}: the file's reference is printed",
            key.key
        );
        assert!(
            text.contains("<redacted>"),
            "{}: not redacted:\n{text}",
            key.key
        );
    }
    // A plain key given by a reference is redacted as well.
    if let Some(key) = table
        .iter()
        .find(|k| k.secret == Secret::No && k.kind == Kind::String && k.default.is_none())
    {
        let env: Env = [(SECRET_CARRIER.to_owned(), "PLANTED-plain-7c1".to_owned())].into();
        let path = dir.path().join("plain.json");
        let body = nest(key.key, Value::String(format!("${{{SECRET_CARRIER}}}")));
        std::fs::write(&path, body.to_string()).expect("a file");
        let settings = Loader::new(table, &env)
            .config_flag(path.to_str())
            .load()
            .expect("loads");
        assert!(!printed(table, &settings, false).contains("PLANTED-plain-7c1"));
    }
}

/// A value from the default, one from a file and one from the environment are printed with
/// `# default`, `# file` and `# env`, and without `sources` no layer is named.
///
/// # Panics
///
/// When a line is missing.
pub fn assert_sources_name_the_layer(table: &[Key]) {
    let plain = |k: &&Key| k.secret == Secret::No && k.kind == Kind::String && k.default.is_none();
    let defaulted = table
        .iter()
        .find(|k| k.secret == Secret::No && k.kind == Kind::Int && k.default.is_some())
        .expect("an integer row with a default");
    let mut free = table.iter().filter(plain);
    let (from_file, from_env) = (
        free.next().expect("a string row"),
        free.next().expect("a second string row"),
    );
    let dir = tempfile::tempdir().expect("a temporary directory");
    let path = dir.path().join("adam.yaml");
    std::fs::write(
        &path,
        nest(from_file.key, Value::String("in-the-file".into())).to_string(),
    )
    .expect("a file");
    let env: Env = [(from_env.var.to_owned(), "in-the-env".to_owned())].into();
    let settings = Loader::new(table, &env)
        .config_flag(path.to_str())
        .load()
        .expect("loads");
    let line = |k: &Key, value: &str, layer: &str| {
        format!(
            "{}: {value}  # {layer}",
            k.key.rsplit('.').next().unwrap_or_default()
        )
    };
    let with = printed(table, &settings, true);
    let default = defaulted.default.unwrap_or_default();
    for expected in [
        line(defaulted, default, "default"),
        line(from_file, "\"in-the-file\"", "file"),
        line(from_env, "\"in-the-env\"", "env"),
    ] {
        assert!(
            with.lines().any(|l| l.trim() == expected),
            "missing `{expected}` in:\n{with}"
        );
    }
    let without = printed(table, &settings, false);
    assert!(
        !without.contains("  # "),
        "layers named without --sources:\n{without}"
    );
    assert!(without.contains("\"in-the-file\"") && without.contains("\"in-the-env\""));
}

/// `emit_file` over an environment that sets every key: no secret value in the output, a `${VAR}`
/// for each secret, and the file, loaded with only the secrets in the environment, gives the same
/// text for every variable as the environment did.
///
/// # Panics
///
/// Naming the key that differs.
pub fn assert_emit_file_writes_references(table: &[Key], schema_url: &str) {
    let all: Env = table
        .iter()
        .map(|k| (k.var.to_owned(), env_sample(k)))
        .collect();
    let text = crate::emit_file(table, &all, schema_url);
    assert!(
        text.starts_with(&format!("# yaml-language-server: $schema={schema_url}\n")),
        "no schema line:\n{text}"
    );
    for key in table.iter().filter(|k| k.secret != Secret::No) {
        assert!(
            !text.contains(&planted(key)),
            "{}: its value is in the file",
            key.key
        );
        assert!(
            text.contains(&format!("${{{}}}", key.var)),
            "{}: no reference to {} in the file",
            key.key,
            key.var
        );
    }
    let dir = tempfile::tempdir().expect("a temporary directory");
    let path = dir.path().join("adopted.yaml");
    std::fs::write(&path, &text).expect("a file");
    let secrets_only: Env = table
        .iter()
        .filter(|k| k.secret != Secret::No)
        .map(|k| (k.var.to_owned(), env_sample(k)))
        .collect();
    let from_file = Loader::new(table, &secrets_only)
        .config_flag(path.to_str())
        .load()
        .unwrap_or_else(|e| panic!("the emitted file does not load: {e}\n{text}"));
    let from_env = Loader::new(table, &all)
        .default_path(&dir.path().join("none.yaml"))
        .load()
        .expect("loads");
    for key in table {
        assert_eq!(
            from_env.get(key.var),
            from_file.get(key.var),
            "{}: the adopted file differs from the environment",
            key.key
        );
    }
}

/// A literal `${` in the environment is written as `$${` and reads back as itself.
///
/// # Panics
///
/// When it does not round trip.
pub fn assert_emit_file_escapes_a_literal_brace(table: &[Key]) {
    let key = table
        .iter()
        .find(|k| k.secret == Secret::No && k.kind == Kind::String)
        .expect("a string row");
    let env: Env = [(key.var.to_owned(), "a${b}c".to_owned())].into();
    let text = crate::emit_file(table, &env, "https://example.invalid/s.json");
    assert!(text.contains("a$${b}c"), "{text}");
    let dir = tempfile::tempdir().expect("a temporary directory");
    let path = dir.path().join("adopted.yaml");
    std::fs::write(&path, &text).expect("a file");
    let settings = Loader::new(table, &Env::new())
        .config_flag(path.to_str())
        .load()
        .expect("loads");
    assert_eq!(settings.get(key.var).as_deref(), Some("a${b}c"));
}

/// The schema and the loader agree on every key: a value of the key's kind validates, a value of
/// the wrong kind does not, a literal in a secret key does not, and an unknown key does not.
///
/// # Panics
///
/// Naming the key where they disagree.
pub fn assert_schema_agrees_with_the_loader(table: &[Key], schema: &Value) {
    for key in table {
        let good = match key.secret {
            Secret::Always if key.kind == Kind::List => serde_json::json!(["${SOME_VAR}"]),
            Secret::Always => Value::String("${file:/run/secrets/x}".into()),
            _ => sample_for(key, default_sample(key)),
        };
        let errors = schema_errors(schema, &nest(key.key, good.clone()));
        assert!(
            errors.is_empty(),
            "{}: {good} is refused: {errors:?}",
            key.key
        );
        let bad = match (key.secret, key.kind) {
            (Secret::Always, Kind::List) => serde_json::json!(["literal"]),
            (Secret::Always, _) => Value::String("a-literal".into()),
            (_, Kind::Int | Kind::Float | Kind::Bool) => Value::String("not-a-number".into()),
            (_, Kind::String) => Value::Bool(true),
            (_, Kind::List) => Value::String("a,b".into()),
            (_, Kind::Json) => continue,
        };
        assert!(
            !schema_errors(schema, &nest(key.key, bad.clone())).is_empty(),
            "{}: {bad} is accepted",
            key.key
        );
    }
    let unknown = serde_json::json!({ "no_such_section": { "x": 1 } });
    assert!(
        !schema_errors(schema, &unknown).is_empty(),
        "an unknown key is accepted"
    );
    let first = table
        .first()
        .expect("a row")
        .key
        .split('.')
        .next()
        .unwrap_or("");
    let nested_unknown = serde_json::json!({ first: { "no_such_key": 1 } });
    if table
        .iter()
        .any(|k| k.key.starts_with(&format!("{first}.")))
    {
        assert!(
            !schema_errors(schema, &nested_unknown).is_empty(),
            "an unknown nested key is accepted"
        );
    }
}

/// Every `${NAME}` and `${file:...}` reference in `text`: the variable names, so a test can give
/// them values.
pub fn referenced_variables(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        let after = &rest[at + 2..];
        if at > 0 && rest.as_bytes()[at - 1] == b'$' {
            rest = after;
            continue;
        }
        let end = after.find('}').unwrap_or(after.len());
        let inner = &after[..end];
        if !inner.starts_with("file:") {
            let name = inner.split(":-").next().unwrap_or(inner);
            out.insert(name.to_owned());
        }
        rest = &after[end..];
    }
    out
}

/// Every example file in `dir` whose name starts with `prefix` (`adam-coder.`) validates against
/// `schema`, loads with every variable it references set, and the `.full.` one sets every key of
/// the table. There must be a `.minimal.` and a `.full.` example.
///
/// # Panics
///
/// Naming the file and the problem.
pub fn assert_examples_are_valid(
    table: &[Key],
    schema: &Value,
    dir: &std::path::Path,
    prefix: &str,
) {
    let mut seen = BTreeSet::new();
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let scratch = tempfile::tempdir().expect("a temporary directory");
    for entry in entries {
        let path = entry.expect("an entry").path();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        if !name.starts_with(prefix) {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("an example");
        let errors = schema_errors(schema, &parse_example(&name, &text));
        assert!(errors.is_empty(), "{name} breaks the schema: {errors:#?}");
        let env: Env = referenced_variables(&text)
            .into_iter()
            .map(|v| (v, "placeholder".to_owned()))
            .collect();
        let settings = Loader::new(table, &env)
            .config_flag(path.to_str())
            .default_path(&scratch.path().join("none.yaml"))
            .load()
            .unwrap_or_else(|e| panic!("{name} does not load: {e}"));
        if name.contains(".full.") {
            // The environment gives a reference's variable the same name as the key's own, so the
            // layer of a secret is the environment: count what the file set.
            assert_eq!(
                settings.file_keys(),
                table.len(),
                "{name} does not set every key of the table"
            );
        }
        seen.insert(name);
    }
    for kind in [".minimal.", ".full."] {
        assert!(
            seen.iter().any(|n| n.contains(kind)),
            "no {prefix}*{kind}* example in {}",
            dir.display()
        );
    }
}
