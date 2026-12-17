//! Every PostgreSQL a workflow or the compose file runs is the same image, pinned by tag and digest.
//!
//! The store refuses a server older than PostgreSQL 18 (ADR 0082, decision 11). `release.yml` kept
//! `postgres:17` for its container smoke test after `coder.yml` and `ci.yml` moved, and the first
//! release failed on it, in a workflow that runs from the tag's own copy and so could not be fixed
//! after the tag. The reference is `compose.yaml`'s image; every `image: postgres...` line of
//! `.github/workflows/*.yml` and `compose.yaml` must be that exact line.

use std::collections::BTreeSet;

use anyhow::{Result, bail};
use regex::Regex;

use crate::util::{files_with_ext, read};

/// The `(line number, image)` of every `image: postgres...` line.
pub fn pins(text: &str) -> Vec<(usize, String)> {
    let re = Regex::new(r#"^\s*image:\s*"?postgres([:@"\s]|$)"#).expect("fixed");
    let strip = Regex::new(r"^\s*image:\s*").expect("fixed");
    text.lines()
        .enumerate()
        .filter(|(_, l)| re.is_match(l))
        .map(|(i, l)| (i + 1, strip.replace(l, "").into_owned()))
        .collect()
}

/// Whether the reference names an image by tag and digest.
fn is_pinned(image: &str) -> bool {
    Regex::new(r"^postgres:.*@sha256:.{64}$")
        .expect("fixed")
        .is_match(image)
}

/// The problems, and how many images were read. `files` are `(name, text)`.
pub fn check(compose: &str, files: &[(String, String)]) -> (Vec<String>, usize, String) {
    let refs: BTreeSet<String> = pins(compose).into_iter().map(|(_, i)| i).collect();
    let reference = if refs.len() == 1 {
        refs.iter().next().cloned().unwrap_or_default()
    } else {
        String::new()
    };
    if !is_pinned(&reference) {
        let found = if refs.is_empty() {
            "none".to_string()
        } else {
            refs.iter().cloned().collect::<Vec<_>>().join(" ")
        };
        return (
            vec![format!(
                "compose.yaml must name one postgres image, by tag and digest; found: {found}"
            )],
            0,
            reference,
        );
    }
    let mut bad = Vec::new();
    let mut count = 0;
    for (name, text) in files {
        let found = pins(text);
        count += found.len();
        // The first image that differs in a file is the one named.
        if let Some((line, image)) = found.iter().find(|(_, i)| *i != reference) {
            bad.push(format!(
                "{name}:{line}: postgres image '{image}' is not '{reference}'"
            ));
        }
    }
    if count < 5 {
        bad.push(format!(
            "found only {count} postgres images (want ci.yml twice, coder.yml, release.yml, compose.yaml): the scan has lost its pattern"
        ));
    }
    (bad, count, reference)
}

pub fn run() -> Result<()> {
    let compose = read("compose.yaml")?;
    let mut files = Vec::new();
    for f in files_with_ext(".github/workflows", "yml") {
        let text = read(&f)?;
        files.push((f, text));
    }
    files.push(("compose.yaml".to_string(), compose.clone()));
    let (bad, count, reference) = check(&compose, &files);
    if bad.is_empty() {
        println!("{count} postgres images, all {reference}");
        return Ok(());
    }
    for b in &bad {
        eprintln!("{b}");
    }
    bail!("postgres-pin: {} problem(s)", bad.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: &str =
        "postgres:18.7@sha256:64c8b0d31e4ab6ea665e8426ea406a94bf52de3c05b3a4a8bf713704eefa9328";

    fn file(n: usize) -> String {
        (0..n).map(|_| format!("    image: {D}\n")).collect()
    }

    #[test]
    fn the_pattern_takes_each_form_and_not_a_longer_name() {
        let t = "image: postgres:18\n image: \"postgres:18\"\nimage: postgres\nimage: postgresql\nimage: other/postgres:1\n";
        let lines: Vec<usize> = pins(t).iter().map(|(n, _)| *n).collect();
        assert_eq!(lines, vec![1, 2, 3]);
    }

    #[test]
    fn matching_images_pass() {
        let compose = file(1);
        let files = vec![
            ("a.yml".to_string(), file(4)),
            ("compose.yaml".to_string(), compose.clone()),
        ];
        let (bad, count, r) = check(&compose, &files);
        assert!(bad.is_empty(), "{bad:?}");
        assert_eq!(count, 5);
        assert_eq!(r, D);
    }

    #[test]
    fn a_differing_image_is_named_with_its_line() {
        let compose = file(1);
        let a = format!("x: 1\n    image: postgres:17\n{}", file(3));
        let files = vec![
            ("a.yml".to_string(), a),
            ("compose.yaml".to_string(), compose.clone()),
        ];
        let (bad, _, _) = check(&compose, &files);
        assert_eq!(
            bad,
            vec![format!(
                "a.yml:2: postgres image 'postgres:17' is not '{D}'"
            )]
        );
    }

    #[test]
    fn an_unpinned_reference_and_a_lost_pattern_fail() {
        let (bad, _, _) = check("    image: postgres:18\n", &[]);
        assert!(
            bad[0].starts_with("compose.yaml must name one postgres image"),
            "{bad:?}"
        );
        let compose = file(1);
        let (bad, count, _) = check(&compose, &[("compose.yaml".to_string(), compose.clone())]);
        assert_eq!(count, 1);
        assert!(bad[0].starts_with("found only 1 postgres images"));
    }
}
