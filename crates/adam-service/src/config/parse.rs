//! Reading variables: the shared parsers and the problem list.

use super::*;

/// `lookup(name)` with a blank value counting as unset (every variable but `MODEL_API_KEY`, which
/// may be empty on purpose).
pub(crate) fn not_blank(lookup: &impl Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    lookup(name).filter(|v| !v.trim().is_empty())
}

/// The path in the variable `name`, which must be an existing file: `None` when it is unset (or
/// blank), and also, after adding a problem naming the variable, when it is not a file (a path
/// that does not exist, or a directory). Reads the file system, not the file.
/// Read a variable that names an **existing directory**, or report a problem and answer `None`.
///
/// The counterpart of [`parse_file`] for a setting that is a folder rather than a file (the L1
/// memory's `SI_MEMORY_DIR`, ADR 0081 decision 2). Unset or blank is `None`: a setting with no
/// default is absent, not an error.
pub fn parse_dir(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    problems: &mut Vec<String>,
) -> Option<std::path::PathBuf> {
    let raw = get(name)?;
    let path = std::path::PathBuf::from(raw.trim());
    if path.is_dir() {
        Some(path)
    } else {
        problems.push(format!(
            "{name} {:?} is not a directory (name an existing directory, or unset it)",
            path.display().to_string()
        ));
        None
    }
}

/// The folder L1 keeps its problems in when `SI_MEMORY_DIR` names none (ADR 0081 decision 2, as
/// amended for on-by-default memory): a `memory` folder inside the process's state directory.
///
/// The state directory is the first of, read through `get` (blank is unset):
///
/// 1. `STATE_DIRECTORY`, which systemd sets for a unit with `StateDirectory=` (the first of its
///    colon-separated list when there are several, and only an absolute path);
/// 2. `$XDG_STATE_HOME/adam`, when `XDG_STATE_HOME` is an absolute path;
/// 3. `.adam` under `agent_dir`, the folder the agent's files are read from, and `.adam` in the
///    working directory when the process has none (the coder runs the files embedded in its binary).
///
/// Pure: it reads no file system and creates nothing. The folder adapter creates the directory when
/// it opens it, and a directory it cannot create is a warning there, not a refusal to serve.
#[must_use]
pub fn default_si_memory_dir(
    get: &impl Fn(&str) -> Option<String>,
    agent_dir: Option<&std::path::Path>,
) -> std::path::PathBuf {
    let absolute = |name: &str| {
        get(name)
            .map(|raw| raw.trim().to_owned())
            .filter(|raw| !raw.is_empty())
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let state = get("STATE_DIRECTORY")
        .and_then(|raw| raw.split(':').next().map(|first| first.trim().to_owned()))
        .filter(|first| !first.is_empty())
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| absolute("XDG_STATE_HOME").map(|home| home.join("adam")))
        .unwrap_or_else(|| {
            agent_dir
                .unwrap_or_else(|| std::path::Path::new(""))
                .join(".adam")
        });
    state.join("memory")
}

/// Read a variable that names an **existing file**, or report a problem and answer `None`.
///
/// Unset or blank is `None`: a setting with no default is absent, not an error.
pub fn parse_file(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    problems: &mut Vec<String>,
) -> Option<std::path::PathBuf> {
    let raw = get(name)?;
    let path = std::path::PathBuf::from(raw.trim());
    if path.is_file() {
        Some(path)
    } else {
        problems.push(format!(
            "{name} {:?} is not a file (name an existing file, or unset it)",
            path.display().to_string()
        ));
        None
    }
}

/// The value of the variable `name` parsed as a `T`, or `default` when it is unset (or blank).
/// A value that does not parse adds a problem and also gives `default`.
pub fn parse_or<T: FromStr>(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    default: T,
    problems: &mut Vec<String>,
) -> T
where
    T::Err: std::fmt::Display,
{
    match get(name) {
        None => default,
        Some(raw) => raw.trim().parse().unwrap_or_else(|e| {
            problems.push(format!("{name} is invalid ({raw:?}): {e}"));
            default
        }),
    }
}

/// A boolean variable: `true`/`1` or `false`/`0` (ASCII case ignored), `false` when it is unset.
/// Anything else adds a problem naming the variable.
pub fn parse_flag(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    problems: &mut Vec<String>,
) -> bool {
    match get(name).as_deref() {
        None => false,
        Some(v) if v.eq_ignore_ascii_case("true") || v == "1" => true,
        Some(v) if v.eq_ignore_ascii_case("false") || v == "0" => false,
        Some(v) => {
            problems.push(format!("{name} must be true or false, got {v:?}"));
            false
        }
    }
}

/// `A2A_BINDINGS`: a comma-separated list of `signed` and `standard`, each at most once, in any order; empty or unset is none.
/// Returns `(signed, standard)`. Any other word is a problem naming the variable and the two words.
pub fn parse_bindings(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> (bool, bool) {
    let (mut signed, mut standard) = (false, false);
    let Some(raw) = get("A2A_BINDINGS") else {
        return (false, false);
    };
    for word in raw.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        let seen = match word {
            "signed" => &mut signed,
            "standard" => &mut standard,
            other => {
                problems.push(format!(
                    "A2A_BINDINGS names {other:?}: the words are `signed` (the agent's own API on /rpc) and `standard` (the standard A2A bindings)"
                ));
                continue;
            }
        };
        if *seen {
            problems.push(format!("A2A_BINDINGS names `{word}` twice"));
        }
        *seen = true;
    }
    (signed, standard)
}

/// `MAX_ACCESS_TIER` and the like: the highest `access-tier/v1` tier a deployment lets a message
/// name, exactly one of `plan`, `edits`, `auto` or `bypass` in lower case. `default` when it is
/// unset or blank; anything else adds a problem naming the variable.
pub fn parse_access_tier(
    get: &impl Fn(&str) -> Option<String>,
    name: &str,
    default: adam_a2a::AccessTier,
    problems: &mut Vec<String>,
) -> adam_a2a::AccessTier {
    match get(name) {
        None => default,
        Some(raw) => raw
            .trim()
            .parse::<adam_a2a::AccessTier>()
            .unwrap_or_else(|_| {
                problems.push(format!(
                    "{name} {:?} is not an access tier (plan, edits, auto or bypass, in lower case)",
                    raw.trim()
                ));
                default
            }),
    }
}

/// A worker id is a lease identity and, for a binary that gives each worker a folder, a folder
/// name: no separator, no `..`.
pub fn is_worker_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}
