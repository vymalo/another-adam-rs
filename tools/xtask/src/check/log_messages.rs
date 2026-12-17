//! A log record's body is the message its macro wrote, and the collector's allowlist
//! (`adam_otel::logs::ALLOWED`) cannot drop it: only fields are filtered. A message that
//! interpolates a value therefore puts that value in every exported record: a startup warning's
//! path, a provider's reason, a panic payload, an agent program's stderr. The value belongs in a
//! field, where the allowlist decides, and the message stays static.
//!
//! The scan reads the macro's **top-level string arguments**, so it sees a bare `warn!` from
//! `use tracing::warn`, a message after fields, and a message continued over several lines. It does
//! not mistake a field's own `format!` for the message. Test modules and `tests/` folders are skipped:
//! a fixture renders a message on purpose.

use std::path::Path;

use anyhow::{Result, bail};
use regex::Regex;

use crate::util::{files_with_ext, root};

const LEVELS: [&str; 5] = ["trace", "debug", "info", "warn", "error"];

/// Every message of a macro call in `text` that contains a `{` (an interpolation), with its line.
pub fn messages(text: &str) -> Vec<(usize, String)> {
    let call = Regex::new(&format!(r"(?:tracing::)?(?:{})!\(", LEVELS.join("|"))).expect("fixed");
    // Cut at a top-level `#[cfg(test)] mod`, not at the first `#[cfg(test)]`: a file may gate a
    // *field* or a helper with it near the top and keep production code after it.
    let test_module = Regex::new(r"(?m)^#\[cfg\(test\)\]\s*\n(?:pub )?mod ").expect("fixed");
    let text = match test_module.find(text) {
        Some(m) => &text[..m.start()],
        None => text,
    };
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for m in call.find_iter(text) {
        let mut i = m.end();
        let mut depth = 0usize;
        let mut strings: Vec<String> = Vec::new();
        while i < bytes.len() {
            match bytes[i] {
                b'"' => {
                    let mut j = i + 1;
                    let mut buf: Vec<u8> = Vec::new();
                    while j < bytes.len() {
                        if bytes[j] == b'\\' {
                            buf.extend_from_slice(&bytes[j..(j + 2).min(bytes.len())]);
                            j += 2;
                            continue;
                        }
                        if bytes[j] == b'"' {
                            break;
                        }
                        buf.push(bytes[j]);
                        j += 1;
                    }
                    if depth == 0 {
                        strings.push(String::from_utf8_lossy(&buf).into_owned());
                    }
                    i = j + 1;
                    continue;
                }
                b'(' => depth += 1,
                b')' => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            i += 1;
        }
        let line = text[..m.start()].matches('\n').count() + 1;
        // `{{` is a literal brace, not an interpolation.
        if let Some(message) = strings
            .into_iter()
            .find(|s| s.replace("{{", "").contains('{'))
        {
            found.push((line, message));
        }
    }
    found
}

/// The hits under the roots, as `path:line: ...` lines. A path with a `tests` folder is skipped.
fn scan(roots: &[&str]) -> Vec<String> {
    let mut hits = Vec::new();
    for r in roots {
        for path in files_with_ext(r, "rs") {
            if Path::new(&path)
                .components()
                .any(|c| c.as_os_str() == "tests")
            {
                continue;
            }
            let Ok(bytes) = std::fs::read(root().join(&path)) else {
                continue;
            };
            for (line, message) in messages(&String::from_utf8_lossy(&bytes)) {
                hits.push(format!(
                    "{path}:{line}: the message interpolates a value: {message:?}"
                ));
            }
        }
    }
    hits
}

/// A guard that has been narrowed passes everything and says nothing, so each shape is proven on a
/// fixture before the tree is read: an inline interpolation, a message after fields, a bare import,
/// a message followed by its values, a field's own format string (which is not the message), a
/// literal brace, and a test module (which is not scanned).
fn probe_failures() -> Vec<String> {
    let mut failed = Vec::new();
    let mut must_flag = |what: &str, text: &str| {
        if messages(text).is_empty() {
            failed.push(format!(
                "the log-message scan no longer sees {what}: it was narrowed"
            ));
        }
    };
    for level in LEVELS {
        must_flag(
            &format!("an interpolated {level}"),
            &format!("tracing::{level}!(\"a value: {{value}}\");"),
        );
        must_flag(
            &format!("an interpolated {level} after fields"),
            &format!("tracing::{level}!(run = %r, \"a value: {{value}}\");"),
        );
    }
    must_flag(
        "a message followed by its values",
        "tracing::warn!(\"{}\", value);",
    );
    must_flag("a bare import", "warn!(program = %p, \"{}\", text);");
    must_flag(
        "a message continued over two lines",
        "tracing::warn!(\"a value: \\\n    {value}\");",
    );
    must_flag(
        "a message after a cfg(test) field",
        "struct S {\n    #[cfg(test)]\n    slot: u8,\n}\nfn x() { tracing::warn!(\"a value: {v}\"); }",
    );
    let mut must_pass = |what: &str, text: &str| {
        if !messages(text).is_empty() {
            failed.push(format!(
                "the log-message scan now refuses {what}, which it must allow: it was narrowed"
            ));
        }
    };
    must_pass("a static message", "tracing::warn!(\"a static message\");");
    must_pass(
        "a static message with a field",
        "tracing::warn!(warning = %warning, \"a static message\");",
    );
    must_pass(
        "a field's own format string",
        "tracing::error!(error = %format!(\"{e:#}\"), code, \"a static message\");",
    );
    must_pass(
        "a literal brace",
        "tracing::warn!(\"a {{literal}} brace\");",
    );
    must_pass(
        "a test module",
        "fn x() { tracing::warn!(\"a static message\"); }\n#[cfg(test)]\nmod tests { fn y() { tracing::warn!(\"{v}\"); } }",
    );
    failed
}

pub fn run() -> Result<()> {
    let mut failed = probe_failures();
    let hits = scan(&["crates", "bin"]);
    if !hits.is_empty() {
        eprintln!("{}", hits.join("\n"));
        failed.push(
            "a tracing message interpolates a value: log a static message and put the value in a field".into(),
        );
    }
    if failed.is_empty() {
        println!(
            "every tracing message is static; a value goes in a field, where the logs allowlist decides"
        );
        return Ok(());
    }
    for f in &failed {
        eprintln!("{f}");
    }
    bail!("log-messages: {} problem(s)", failed.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_probes_hold() {
        assert!(probe_failures().is_empty(), "{:?}", probe_failures());
    }

    #[test]
    fn the_line_of_a_hit_is_counted_from_one() {
        let hits = messages("fn x() {\n    tracing::info!(\"a {v}\");\n}\n");
        assert_eq!(hits, vec![(2, "a {v}".to_string())]);
    }

    #[test]
    fn a_nested_string_is_not_the_message() {
        assert!(messages("tracing::warn!(path = %p.join(\"{x}\"), \"static\");").is_empty());
    }
}
