//! Sets `image.tag` in a values file to a new tag and shows the change.
//!
//! The tag is `sha-<7 hex>`, the image of a commit of main (coder.yml's bump), or `X.Y.Z`, a release (release.yml sets
//! it in the chart it packages, never in the repository: ADR 0084).
//!
//! It prints `unchanged` (and leaves the file alone) when the tag is already current, so a second run does nothing and
//! the workflow never commits twice. Only the `tag:` key inside the top-level `image:` block is touched; every other
//! line is kept byte for byte. The real bump job and the dry run on pull requests both use it, so the dry run proves
//! the logic that runs on main.

use std::path::Path;

use anyhow::{Context, Result, bail};
use regex::Regex;

/// Whether the tag is one of a commit or of a release.
fn accepted(tag: &str) -> bool {
    let number = "(0|[1-9][0-9]*)";
    // `\z` and not `$`: a tag that ends in a line break is refused.
    Regex::new(&format!(
        r"\A(sha-[0-9a-f]{{7}}|{number}\.{number}\.{number})\z"
    ))
    .expect("fixed")
    .is_match(tag)
}

/// Where the value of `image.tag` is: the byte range of its whole line, without the line break.
fn tag_line(text: &str) -> Option<std::ops::Range<usize>> {
    let mut in_image = false;
    let mut at = 0;
    for full in text.split_inclusive('\n') {
        let line = full.strip_suffix('\n').unwrap_or(full);
        if line.starts_with("image:") {
            in_image = true;
        } else if in_image && line.starts_with(|c| c != ' ' && c != '#') {
            in_image = false;
        } else if in_image && line.starts_with("  tag:") {
            return Some(at..at + line.len());
        }
        at += full.len();
    }
    None
}

/// The tag of a `  tag: value # comment` line, without its quotes.
fn value(line: &str) -> String {
    let value = line.trim_start_matches("  tag:");
    let value = value.split('#').next().unwrap_or(value);
    value.trim_matches(' ').replace('"', "")
}

#[derive(Debug, PartialEq, Eq)]
enum Bump {
    Unchanged,
    /// The tag before, and the new text.
    Changed(String, String),
}

fn bump(text: &str, tag: &str) -> Option<Bump> {
    let line = tag_line(text)?;
    let current = value(&text[line.clone()]);
    if current.is_empty() {
        return None;
    }
    if current == tag {
        return Some(Bump::Unchanged);
    }
    let new = format!("{}  tag: {tag}{}", &text[..line.start], &text[line.end..]);
    Some(Bump::Changed(current, new))
}

pub fn run(file: &Path, tag: &str) -> Result<()> {
    if !accepted(tag) {
        eprintln!("refusing tag '{tag}': expected sha-<7 hex digits> or a release X.Y.Z");
        std::process::exit(2);
    }
    let text = std::fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
    match bump(&text, tag) {
        None => bail!("no image.tag found in {}", file.display()),
        Some(Bump::Unchanged) => println!("unchanged: image.tag is already {tag}"),
        Some(Bump::Changed(current, new)) => {
            std::fs::write(file, new).with_context(|| format!("write {}", file.display()))?;
            println!("changed: image.tag {current} -> {tag}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::{TempDir, read};

    const VALUES: &str = "\
# A comment mentioning image: and tag: must not confuse the edit.
replicaCount: 1
image:
  repository: ghcr.io/vymalo/another-adam-rs/coder
  tag: sha-0000000 # bumped by CI
  pullPolicy: IfNotPresent
sidecar:
  image:
    tag: keep-me
  tag: also-keep-me
tag: top-level-keep-me
";

    fn changed(text: &str, tag: &str) -> (String, String) {
        match bump(text, tag) {
            Some(Bump::Changed(from, new)) => (from, new),
            other => panic!("{tag}: {other:?}"),
        }
    }

    #[test]
    fn a_new_tag_replaces_image_tag_and_nothing_else() {
        for tag in ["sha-abc1234", "0.6.0"] {
            let (from, new) = changed(VALUES, tag);
            assert_eq!(from, "sha-0000000");
            assert_eq!(
                new,
                VALUES.replace(
                    "  tag: sha-0000000 # bumped by CI\n",
                    &format!("  tag: {tag}\n")
                )
            );
            assert_eq!(
                bump(&new, tag),
                Some(Bump::Unchanged),
                "the second run does nothing"
            );
        }
    }

    #[test]
    fn a_quoted_current_tag_is_current() {
        let quoted = VALUES.replace("sha-0000000 #", "\"sha-1111111\" #");
        assert_eq!(bump(&quoted, "sha-1111111"), Some(Bump::Unchanged));
    }

    #[test]
    fn a_tag_it_does_not_understand_is_refused() {
        for tag in ["sha-abc1234", "0.6.0", "10.20.30"] {
            assert!(accepted(tag), "{tag}");
        }
        for tag in [
            "latest",
            "sha-abc123",
            "sha-abc12345",
            "sha-ABCDEF1",
            "sha-abcdefg",
            "v1.2.3",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.2.3-rc.1",
            "1.2.3 ",
            "1.2.3\nx",
            "1.2.3\n",
            "",
        ] {
            assert!(!accepted(tag), "{tag:?}");
        }
    }

    #[test]
    fn values_without_an_image_tag_are_refused_and_left_alone() {
        let text = "replicaCount: 1\nimage:\n  repository: x\n";
        assert_eq!(bump(text, "sha-abc1234"), None);
        assert_eq!(bump("image:\n  tag: \"\"\n", "sha-abc1234"), None);
        let dir = TempDir::new("bump").unwrap();
        let file = dir.path().join("values.yaml");
        std::fs::write(&file, text).unwrap();
        assert!(run(&file, "sha-abc1234").is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        assert!(run(&dir.path().join("none.yaml"), "sha-abc1234").is_err());
    }

    #[test]
    fn the_chart_s_values_can_be_bumped() {
        let real = read("deploy/coder/values.yaml").unwrap();
        let dir = TempDir::new("bump").unwrap();
        let file = dir.path().join("values.yaml");
        std::fs::write(&file, &real).unwrap();
        run(&file, "sha-1234567").unwrap();
        let new = std::fs::read_to_string(&file).unwrap();
        assert_eq!(value(&new[tag_line(&new).unwrap()]), "sha-1234567");
        let kept = real
            .lines()
            .zip(new.lines())
            .filter(|(a, b)| a == b)
            .count();
        assert_eq!(new.lines().count(), real.lines().count());
        assert_eq!(kept + 1, real.lines().count(), "one line moved");
    }
}
