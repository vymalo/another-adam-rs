//! What the three tools ask and how an answer is read: the limits of a call, the checks of the model's
//! arguments, the project root of a file, and the places a server names.
//!
//! Nothing here needs a run, a workspace or a server: the coder's tools call these and add what
//! they know (the slots, the access tier, the redactor).

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::server::INITIALIZE_TIMEOUT;
use crate::table::Language;

/// `text` trimmed, unless nothing is left: what the model wrote in a required argument.
fn non_empty(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|s| !s.is_empty())
}

/// What `wait` is when it is left out, and the most it may be, in seconds.
pub const DEFAULT_WAIT_SECS: i64 = 30;
/// The most `wait` may be, in seconds.
pub const MAX_WAIT_SECS: i64 = 120;
/// What a call has besides `wait` and `initialize`: the probe of the program (20 s), the sync of the
/// files, the check of a reference and the formatting.
pub const EXTRA: Duration = Duration::from_secs(60);
/// What the time limit of a tool is, beyond the environment's start and the margin every tool has:
/// the longest `wait`, `initialize` and [`EXTRA`].
pub const BEYOND_ENVIRONMENT: Duration = Duration::from_secs(MAX_WAIT_SECS.unsigned_abs())
    .saturating_add(INITIALIZE_TIMEOUT)
    .saturating_add(EXTRA);

/// The most diagnostics, definitions and references a page holds.
pub const PAGE: u32 = 100;
/// The most locations a `find_definition` answer lists.
pub const MAX_DEFINITIONS: usize = 20;
/// The most references collected from one answer; the rest is counted.
pub const MAX_COLLECTED: usize = 2000;
/// The longest source line shown, and the longest diagnostic message, in characters.
pub const MAX_SOURCE_CHARS: usize = 200;
pub const MAX_MESSAGE_CHARS: usize = 1000;
/// The most files read for the source lines of one answer.
pub const MAX_SOURCE_FILES: usize = 200;
/// The longest symbol, in characters.
pub const MAX_SYMBOL_CHARS: usize = 200;

pub fn wait_of(wait: Option<i64>) -> Result<Duration, String> {
    match wait {
        None => Ok(Duration::from_secs(DEFAULT_WAIT_SECS.unsigned_abs())),
        Some(secs) if (1..=MAX_WAIT_SECS).contains(&secs) => {
            Ok(Duration::from_secs(secs.unsigned_abs()))
        }
        Some(secs) => Err(format!(
            "wait is {secs}: it is from 1 to {MAX_WAIT_SECS} seconds; leave it out for {DEFAULT_WAIT_SECS}"
        )),
    }
}

pub fn position_of(
    line: i64,
    symbol: &str,
    occurrence: Option<i64>,
) -> Result<(i64, String, usize), String> {
    if line < 1 {
        return Err("line counts from 1".to_owned());
    }
    let Some(symbol) = non_empty(symbol) else {
        return Err("symbol is required: the text on that line the position is at".to_owned());
    };
    if symbol.contains('\n') || symbol.chars().count() > MAX_SYMBOL_CHARS {
        return Err(format!(
            "symbol is text on one line, at most {MAX_SYMBOL_CHARS} characters"
        ));
    }
    let occurrence = occurrence.unwrap_or(1);
    if occurrence < 1 {
        return Err("occurrence counts from 1".to_owned());
    }
    Ok((
        line,
        symbol.to_owned(),
        usize::try_from(occurrence).unwrap_or(1),
    ))
}

/// The project root of `rel` for `language`: the nearest directory, from the file's own up to the
/// slot's root, that holds one of the language's marker files; the slot's root when none does.
pub fn project_root(slot: &Path, rel: &Path, language: Language) -> PathBuf {
    let mut dir = rel.parent().map(Path::to_path_buf).unwrap_or_default();
    loop {
        let abs = slot.join(&dir);
        let marked = language.markers().iter().any(|marker| {
            std::fs::symlink_metadata(abs.join(marker)).is_ok_and(|meta| meta.is_file())
        });
        if marked {
            return abs;
        }
        match dir.parent() {
            Some(up) if !dir.as_os_str().is_empty() => dir = up.to_path_buf(),
            _ => return slot.to_path_buf(),
        }
    }
}

/// The program as the model reads it: its name, never a path of this machine.
pub fn shown(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// `text` as one shell word.
pub fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// What to do instead when there is no server, for each language.
pub fn instead(language: Language) -> &'static str {
    match language {
        Language::Rust => "`cargo check`",
        Language::TypeScript => "`tsc --noEmit`",
        Language::Python => "a type checker or the tests",
        Language::Go => "`go vet ./...` or `go build ./...`",
        Language::Dart => "`dart analyze`",
        Language::Toml => "the tool that reads the file (`cargo metadata` for a `Cargo.toml`)",
        Language::Yaml => "the tool that reads the file",
        Language::Json => "`jq empty <file>` or `python3 -m json.tool <file>`",
        Language::Shell => "`bash -n <file>` or `shellcheck <file>`",
        Language::Dockerfile => "`hadolint <file>` or a build of the image",
        Language::C => "the project's build (`make`, `cmake --build`)",
    }
}

/// `text` with every path of another place (a run of non-space characters that starts with `/` and
/// has two names in it: `/usr/local/go/src/fmt/print.go:12:3`) written as `(outside the workspace)
/// <its last three names>`, as locations are. **Best effort**: a path a server writes in another way
/// (with a space in it, or without its first `/`) is not found.
pub fn hide_foreign_paths(text: &str) -> String {
    let starts = |c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '(' | '[' | '{' | '<' | '"' | '\'' | '`' | ',' | ';' | '='
            )
    };
    let ends = |c: char| {
        c.is_whitespace() || matches!(c, ')' | ']' | '}' | '>' | '"' | '\'' | '`' | ',' | ';')
    };
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        if chars[at] == '/' && (at == 0 || starts(chars[at - 1])) {
            let mut end = at;
            while end < chars.len() && !ends(chars[end]) {
                end += 1;
            }
            let token: String = chars[at..end].iter().collect();
            let names = Path::new(&token)
                .components()
                .filter(|c| matches!(c, Component::Normal(_)))
                .count();
            if names >= 2 {
                out.push_str("(outside the workspace) ");
                out.push_str(&last_components(Path::new(&token)));
                at = end;
                continue;
            }
        }
        out.push(chars[at]);
        at += 1;
    }
    out
}

/// The last `max` characters of `text`, with an ellipsis before them when it was longer.
pub fn last_chars(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_owned();
    }
    let kept: String = text.chars().skip(count - max).collect();
    format!("…{kept}")
}

/// `text` cut at `max` characters, with an ellipsis.
pub fn cut_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(max).collect();
    cut.push('…');
    cut
}

/// The last three components of `path`, for a place that is not in the workspace.
pub fn last_components(path: &Path) -> String {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let from = parts.len().saturating_sub(3);
    parts[from..].join("/")
}

/// A place the server named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loc {
    /// The document's URI.
    pub uri: String,
    /// The line, from 0.
    pub line: u32,
    /// The column, from 0, in the server's encoding.
    pub character: u32,
}

/// The locations an answer holds: a `Location`, a list of them, or a list of `LocationLink`s.
pub fn locations_of(value: &Value) -> Vec<Loc> {
    let one = |v: &Value| -> Option<Loc> {
        let (uri, position) = match v.get("targetUri") {
            Some(uri) => (
                uri.as_str()?,
                v.pointer("/targetSelectionRange/start")
                    .or_else(|| v.pointer("/targetRange/start"))?,
            ),
            None => (v.get("uri")?.as_str()?, v.pointer("/range/start")?),
        };
        Some(Loc {
            uri: uri.to_owned(),
            line: u32::try_from(position.get("line")?.as_u64()?).ok()?,
            character: u32::try_from(position.get("character")?.as_u64()?).ok()?,
        })
    };
    match value {
        Value::Array(items) => items.iter().filter_map(one).collect(),
        Value::Object(_) => one(value).into_iter().collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_project_root_is_the_nearest_marked_directory_below_the_slot() {
        let dir = tempfile::tempdir().unwrap();
        let slot = dir.path();
        std::fs::create_dir_all(slot.join("crates/a/src")).unwrap();
        std::fs::write(slot.join("Cargo.toml"), "[workspace]").unwrap();
        std::fs::write(slot.join("crates/a/Cargo.toml"), "[package]").unwrap();
        let root = |rel: &str, l| project_root(slot, Path::new(rel), l);
        assert_eq!(
            root("crates/a/src/lib.rs", Language::Rust),
            slot.join("crates/a")
        );
        assert_eq!(root("top.rs", Language::Rust), slot);
        // No marker of the language: the slot's root.
        assert_eq!(root("crates/a/src/x.go", Language::Go), slot);
        std::fs::write(slot.join("crates/a/go.mod"), "module a").unwrap();
        assert_eq!(
            root("crates/a/src/x.go", Language::Go),
            slot.join("crates/a")
        );
        assert_eq!(root("crates/a/lib/main.dart", Language::Dart), slot);
        std::fs::write(slot.join("crates/a/pubspec.yaml"), "name: a").unwrap();
        assert_eq!(
            root("crates/a/lib/main.dart", Language::Dart),
            slot.join("crates/a")
        );
        // The languages with no marker have the slot's root, whatever is beside the file.
        std::fs::write(slot.join("crates/a/compile_flags.txt"), "-std=c11").unwrap();
        for (rel, language) in [
            ("crates/a/ci.yml", Language::Yaml),
            ("crates/a/package.json", Language::Json),
            ("crates/a/run.sh", Language::Shell),
            ("crates/a/Dockerfile", Language::Dockerfile),
            ("crates/a/Cargo.toml", Language::Toml),
        ] {
            assert_eq!(root(rel, language), slot, "{rel}");
        }
        // clangd's markers, nearest first: a compile_flags.txt, a .clangd, a compilation database.
        assert_eq!(root("crates/a/src/x.c", Language::C), slot.join("crates/a"));
        std::fs::write(slot.join("crates/a/src/.clangd"), "").unwrap();
        assert_eq!(
            root("crates/a/src/x.hpp", Language::C),
            slot.join("crates/a/src")
        );
        std::fs::create_dir_all(slot.join("tools/src")).unwrap();
        std::fs::write(slot.join("tools/compile_commands.json"), "[]").unwrap();
        assert_eq!(root("tools/src/y.cc", Language::C), slot.join("tools"));
        assert_eq!(root("lib/y.cc", Language::C), slot);
        std::fs::write(slot.join("crates/a/taplo.toml"), "").unwrap();
        assert_eq!(
            root("crates/a/Cargo.toml", Language::Toml),
            slot.join("crates/a")
        );
    }

    #[test]
    fn wait_and_position_are_checked() {
        assert_eq!(wait_of(None).unwrap(), Duration::from_secs(30));
        assert_eq!(wait_of(Some(120)).unwrap(), Duration::from_secs(120));
        assert!(wait_of(Some(0)).unwrap_err().contains("1 to 120"));
        assert!(wait_of(Some(121)).is_err());
        assert!(position_of(0, "x", None).is_err());
        assert!(position_of(1, "  ", None).is_err());
        assert!(position_of(1, "a\nb", None).is_err());
        assert!(position_of(1, "x", Some(0)).is_err());
        assert_eq!(
            position_of(3, " name ", Some(2)).unwrap(),
            (3, "name".to_owned(), 2)
        );
    }

    #[test]
    fn locations_come_as_one_a_list_or_links() {
        let at = |line, character| json!({"start": {"line": line, "character": character}});
        let one = json!({"uri": "file:///a.rs", "range": at(1, 2)});
        assert_eq!(locations_of(&one).len(), 1);
        let link = json!([{"targetUri": "file:///b.rs", "targetRange": at(0, 0), "targetSelectionRange": at(4, 5)}]);
        assert_eq!(
            locations_of(&link),
            vec![Loc {
                uri: "file:///b.rs".into(),
                line: 4,
                character: 5
            }]
        );
        assert!(locations_of(&Value::Null).is_empty());
        assert!(locations_of(&json!([{"bad": 1}])).is_empty());
    }

    #[test]
    fn a_text_is_cut_on_a_character_and_marked() {
        assert_eq!(cut_chars("abc", 3), "abc");
        assert_eq!(cut_chars("éééé", 2), "éé…");
    }

    #[test]
    fn a_program_is_quoted_for_the_shell() {
        assert_eq!(sh_quote("rust-analyzer"), "'rust-analyzer'");
        assert_eq!(sh_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn the_time_limit_beyond_the_environment_is_wait_initialize_and_the_rest() {
        assert_eq!(BEYOND_ENVIRONMENT, Duration::from_secs(120 + 60 + 60));
    }
}
