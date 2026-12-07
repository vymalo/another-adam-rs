//! The configuration loader of adam-rs ([ADR 0099](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md)).
//!
//! An optional YAML or JSON file, the environment over it, and `${VAR}` / `${file:/path}`
//! references so a secret is never in the file. The result, [`Settings`], is a lookup
//! (`name -> Option<String>`, the seam every parser in the workspace already takes) over the
//! layers *default < file < environment*; the location comes from `--config`, then `ADAM_CONFIG`,
//! then `/etc/adam/adam.yaml`.
//!
//! This crate knows no setting: the caller gives it a table of [`Key`]s.
//!
//! ```
//! use std::collections::HashMap;
//! use adam_config::{Key, Kind, Loader, Lookup};
//!
//! const TABLE: &[Key] = &[Key::new("limits.max_processes", "MAX_PROCESSES", Kind::Int)];
//! let env: HashMap<String, String> = [("MAX_PROCESSES".to_owned(), "8".to_owned())].into();
//! let settings = Loader::new(TABLE, &env).load().unwrap();
//! assert_eq!(settings.get("MAX_PROCESSES").as_deref(), Some("8"));
//! ```

#![warn(missing_docs)]

mod error;
mod interp;
mod key;
mod print;
pub mod schema;
mod source;
#[cfg(feature = "testkit")]
pub mod testkit;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;

pub use error::{ConfigErrors, Problem, RefFileReason};
pub use key::{Key, Kind, Secret};
pub use print::{effective, emit_file};

/// The most a configuration file may hold.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
/// The most a `${file:...}` reference may read.
pub const MAX_REF_FILE_BYTES: usize = 64 * 1024;
/// The variable that names the file.
pub const ENV_CONFIG: &str = "ADAM_CONFIG";
/// The file read when nothing names one, if it exists.
pub const DEFAULT_PATH: &str = "/etc/adam/adam.yaml";

/// Where a value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Layer {
    /// The built-in default of its [`Key`].
    Default,
    /// The configuration file.
    File,
    /// The environment.
    Env,
}

/// A source of named values: the process environment, or a map in a test.
pub trait Lookup {
    /// The value of `name`, if set (blank included: the loader decides what blank means).
    fn get(&self, name: &str) -> Option<String>;
}

impl<F: Fn(&str) -> Option<String>> Lookup for F {
    fn get(&self, name: &str) -> Option<String> {
        self(name)
    }
}

impl Lookup for HashMap<String, String> {
    fn get(&self, name: &str) -> Option<String> {
        HashMap::get(self, name).cloned()
    }
}

impl Lookup for BTreeMap<String, String> {
    fn get(&self, name: &str) -> Option<String> {
        BTreeMap::get(self, name).cloned()
    }
}

/// The process environment (a variable that is not valid Unicode is unset).
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessEnv;

impl Lookup for ProcessEnv {
    fn get(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

/// Reads the configuration. See the [crate docs](crate).
pub struct Loader<'a> {
    table: &'a [Key],
    env: &'a dyn Lookup,
    flag: Option<&'a str>,
    default_path: &'a Path,
}

impl<'a> Loader<'a> {
    /// A loader over `table`, reading variables from `env`.
    pub fn new(table: &'a [Key], env: &'a dyn Lookup) -> Self {
        Self {
            table,
            env,
            flag: None,
            default_path: Path::new(DEFAULT_PATH),
        }
    }

    /// The value of `--config`, which wins over `ADAM_CONFIG`.
    #[must_use]
    pub fn config_flag(mut self, flag: Option<&'a str>) -> Self {
        self.flag = flag;
        self
    }

    /// Where to look when nothing names a file (for tests; default [`DEFAULT_PATH`]).
    #[must_use]
    pub fn default_path(mut self, path: &'a Path) -> Self {
        self.default_path = path;
        self
    }

    /// Read the file, resolve the references, layer the environment, and say everything wrong at once.
    ///
    /// # Errors
    ///
    /// [`ConfigErrors`], class `Invalid` (exit 78), listing every problem found.
    pub fn load(&self) -> Result<Settings, ConfigErrors> {
        let mut problems = Vec::new();
        let mut entries: HashMap<&'static str, Entry> = HashMap::new();
        for k in self.table {
            if let Some(d) = k.default {
                entries.insert(k.var, Entry::plain(d.to_owned(), Layer::Default));
            }
        }
        let mut file = None;
        let mut file_keys = 0;
        if let Some((path, explicit)) = self.locate(&mut problems)
            && let Some(found) = self.read(&path, explicit, &mut problems)
        {
            for f in found {
                if let Some(entry) = self.convert(&f, &mut problems) {
                    entries.insert(f.key.var, entry);
                    file_keys += 1;
                }
            }
            file = Some(path);
        }
        for k in self.table {
            match self.env.get(k.var) {
                Some(v) if !v.trim().is_empty() => {
                    entries.insert(k.var, Entry::new(v, k.secret != Secret::No, Layer::Env));
                }
                Some(_) if k.allow_empty => {
                    entries.insert(k.var, Entry::new(String::new(), false, Layer::Env));
                }
                _ => {}
            }
        }
        if problems.is_empty() {
            Ok(Settings {
                entries,
                file,
                file_keys,
            })
        } else {
            Err(ConfigErrors::new(problems))
        }
    }

    /// The file to read and whether it was asked for. `None`: no file, or a problem was recorded.
    fn locate(&self, problems: &mut Vec<Problem>) -> Option<(PathBuf, bool)> {
        if let Some(flag) = self.flag {
            if flag.trim().is_empty() {
                problems.push(Problem::EmptyConfigPath);
                return None;
            }
            return Some((PathBuf::from(flag), true));
        }
        match self.env.get(ENV_CONFIG) {
            // Set and blank: discovery is off.
            Some(v) if v.trim().is_empty() => None,
            Some(v) => Some((PathBuf::from(v), true)),
            None => Some((self.default_path.to_owned(), false)),
        }
    }

    fn read<'k>(
        &'k self,
        path: &Path,
        explicit: bool,
        problems: &mut Vec<Problem>,
    ) -> Option<Vec<source::Found<'k>>> {
        let Some(format) = source::format_of(path) else {
            problems.push(Problem::BadExtension(path.to_owned()));
            return None;
        };
        let text = match source::read_file(path) {
            Ok(source::Read::Text(t)) => t,
            Ok(source::Read::Missing) => {
                if explicit {
                    problems.push(Problem::MissingFile(path.to_owned()));
                }
                return None;
            }
            Err(p) => {
                problems.push(p);
                return None;
            }
        };
        let root = match source::parse(path, &format, &text) {
            Ok(v) => v,
            Err(p) => {
                problems.push(p);
                return None;
            }
        };
        if !root.is_object() {
            problems.push(Problem::NotAMapping(path.to_owned()));
            return None;
        }
        Some(source::flatten(root, self.table, problems))
    }

    /// One file value to the text its variable would carry. `None` when unset or a problem.
    fn convert(&self, f: &source::Found<'_>, problems: &mut Vec<Problem>) -> Option<Entry> {
        let key = f.key;
        let name = key.key;
        let secret = key.secret != Secret::No;
        match (&f.value, key.kind) {
            (Value::Null, _) => None,
            (Value::String(s), Kind::String) => self
                .text(key, s, problems)
                .map(|(t, r)| Entry::new(t, secret || r, Layer::File)),
            (Value::String(s), Kind::Int | Kind::Float | Kind::Bool) => {
                // Only a reference may stand for a number or a flag.
                let (t, r) = self.text(key, s, problems)?;
                if !r {
                    problems.push(Problem::WrongKind {
                        key: name.to_owned(),
                        expected: key.kind,
                        found: "a string",
                    });
                    return None;
                }
                let ok = match key.kind {
                    Kind::Int => t.trim().parse::<i64>().is_ok() || t.trim().parse::<u64>().is_ok(),
                    Kind::Float => t.trim().parse::<f64>().is_ok(),
                    _ => matches!(t.trim(), "true" | "false"),
                };
                if !ok {
                    problems.push(Problem::BadValue {
                        key: name.to_owned(),
                        expected: key.kind,
                    });
                    return None;
                }
                Some(Entry::new(t.trim().to_owned(), true, Layer::File))
            }
            (Value::Number(n), Kind::Int) if n.is_i64() || n.is_u64() => {
                Some(Entry::plain(n.to_string(), Layer::File))
            }
            (Value::Number(n), Kind::Float) => Some(Entry::plain(n.to_string(), Layer::File)),
            (Value::Bool(b), Kind::Bool) => Some(Entry::plain(b.to_string(), Layer::File)),
            (Value::Array(items), Kind::List) => {
                let mut parts = Vec::new();
                let mut any_ref = false;
                for item in items {
                    let text = match item {
                        Value::String(s) => {
                            let (t, r) = self.text(key, s, problems)?;
                            any_ref |= r;
                            t
                        }
                        Value::Number(n) => n.to_string(),
                        Value::Bool(b) => b.to_string(),
                        other => {
                            problems.push(Problem::WrongKind {
                                key: name.to_owned(),
                                expected: key.kind,
                                found: describe(other),
                            });
                            return None;
                        }
                    };
                    if text.contains(',') {
                        problems.push(Problem::ListElementComma(name.to_owned()));
                        return None;
                    }
                    parts.push(text);
                }
                if parts.is_empty() {
                    return None;
                }
                Some(Entry::new(parts.join(","), secret || any_ref, Layer::File))
            }
            (v, Kind::Json) => Some(Entry::plain(v.to_string(), Layer::File)),
            (other, expected) => {
                problems.push(Problem::WrongKind {
                    key: name.to_owned(),
                    expected,
                    found: describe(other),
                });
                None
            }
        }
        .filter(|e| !e.is_blank() || key.allow_empty)
    }

    /// Interpolate a string value and apply the secret rules. Returns the text and whether it
    /// held a reference. `None` after recording a problem.
    fn text(&self, key: &Key, raw: &str, problems: &mut Vec<Problem>) -> Option<(String, bool)> {
        let name = key.key;
        if raw.trim().is_empty() {
            return Some((String::new(), false));
        }
        if key.secret == Secret::UrlPassword && url_has_literal_password(raw) {
            problems.push(Problem::LiteralSecret(name.to_owned()));
            return None;
        }
        let cx = interp::Cx {
            env: self.env,
            allow_defaults: key.secret == Secret::No
                || (key.secret == Secret::UrlPassword && !url_password_has_default(raw)),
            allow_empty: key.allow_empty,
        };
        match interp::interpolate(raw, &cx) {
            Ok(i) => {
                if key.secret == Secret::Always && !i.had_ref {
                    problems.push(Problem::LiteralSecret(name.to_owned()));
                    return None;
                }
                Some((i.text, i.had_ref))
            }
            Err(e) => {
                let key = name.to_owned();
                problems.push(match e {
                    interp::RefProblem::Malformed { offset } => Problem::Malformed { key, offset },
                    interp::RefProblem::VarUnset { name } => Problem::VarUnset { key, name },
                    interp::RefProblem::DefaultInSecret => Problem::DefaultInSecret(key),
                    interp::RefProblem::File { path, reason } => {
                        Problem::ReferenceFile { key, path, reason }
                    }
                });
                None
            }
        }
    }
}

fn describe(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "a mapping",
    }
}

/// The userinfo password and the `password=` query values of a URL, as written.
fn url_passwords(url: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let Some((_, rest)) = url.split_once("://") else {
        return out;
    };
    let (authority_path, query) = match rest.split_once('?') {
        Some((a, q)) => (a, Some(q)),
        None => (rest, None),
    };
    let authority = authority_path
        .split(['/', '#'])
        .next()
        .unwrap_or(authority_path);
    if let Some((userinfo, _)) = authority.rsplit_once('@')
        && let Some((_, password)) = userinfo.split_once(':')
        && !password.is_empty()
    {
        out.push(password);
    }
    if let Some(q) = query {
        let q = q.split('#').next().unwrap_or(q);
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=')
                && k.eq_ignore_ascii_case("password")
                && !v.is_empty()
            {
                out.push(v);
            }
        }
    }
    out
}
/// Whether `s` holds a real reference (`${`, not `$${`).
fn has_reference(s: &str) -> bool {
    s.replace("$${", "").contains("${")
}

fn url_has_literal_password(url: &str) -> bool {
    url_passwords(url).into_iter().any(|p| !has_reference(p))
}

fn url_password_has_default(url: &str) -> bool {
    url_passwords(url).into_iter().any(|p| p.contains(":-"))
}

#[derive(Clone)]
enum Stored {
    Plain(String),
    Secret(SecretString),
}

#[derive(Clone)]
struct Entry {
    value: Stored,
    layer: Layer,
}

impl Entry {
    fn plain(text: String, layer: Layer) -> Self {
        Self {
            value: Stored::Plain(text),
            layer,
        }
    }

    fn new(text: String, secret: bool, layer: Layer) -> Self {
        Self {
            value: if secret {
                Stored::Secret(SecretString::from(text))
            } else {
                Stored::Plain(text)
            },
            layer,
        }
    }

    fn text(&self) -> &str {
        match &self.value {
            Stored::Plain(s) => s,
            Stored::Secret(s) => s.expose_secret(),
        }
    }

    fn is_blank(&self) -> bool {
        self.text().trim().is_empty()
    }
}

/// The configuration in force: a lookup over *default < file < environment*.
///
/// `Debug` shows names and layers, never a value that came from a reference or a secret key.
#[derive(Clone)]
pub struct Settings {
    entries: HashMap<&'static str, Entry>,
    file: Option<PathBuf>,
    file_keys: usize,
}

impl Settings {
    /// The value of the variable `name`, if any layer gave one. This exposes a secret: it is what
    /// the parsers read, as they read the environment.
    pub fn get(&self, name: &str) -> Option<String> {
        self.entries.get(name).map(|e| e.text().to_owned())
    }

    /// The layer that gave `name`.
    pub fn layer(&self, name: &str) -> Option<Layer> {
        self.entries.get(name).map(|e| e.layer)
    }

    /// Whether the value of `name` is held as a secret: a secret key, a URL key, or anything that
    /// came from a `${...}` reference. Such a value is never printed.
    pub fn is_secret(&self, name: &str) -> bool {
        self.entries
            .get(name)
            .is_some_and(|e| matches!(e.value, Stored::Secret(_)))
    }

    /// The file that was read, if any.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// How many keys the file set (for the startup log; never their values).
    pub fn file_keys(&self) -> usize {
        self.file_keys
    }
}

impl Lookup for Settings {
    fn get(&self, name: &str) -> Option<String> {
        Settings::get(self, name)
    }
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names: Vec<_> = self.entries.iter().collect();
        names.sort_by_key(|(n, _)| **n);
        let mut m = f.debug_map();
        for (name, e) in names {
            let shown = match &e.value {
                Stored::Plain(s) => s.as_str(),
                Stored::Secret(_) => "<redacted>",
            };
            m.entry(name, &format_args!("{shown} ({:?})", e.layer));
        }
        m.finish()
    }
}
