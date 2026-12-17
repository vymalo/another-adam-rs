//! The release's version lines (ADR 0084). release-please rewrites, in each file that
//! `release-please-config.json` lists under `extra-files`, the first version on every line marked
//! `x-release-please-version`, and nothing else. This check proves the marks are where a release
//! needs them. With a tag (`vX.Y.Z`, as `release.yml` passes) every marked line is also that version.
//!
//! It fails when:
//!   * a listed file is missing, or has no marked line;
//!   * a tracked Cargo.toml or Chart.yaml has a marked line but is not listed (release-please would skip it);
//!   * a path dependency of the workspace carries a `version` and no mark: a release would move the crate and
//!     not the requirement, and a 0.x caret range does not cross a minor, so the workspace would stop resolving;
//!   * the marked lines of the Cargo manifests disagree;
//!   * with a tag: a marked line, Chart.yaml's `version` and `appVersion` included, is not the tag's version.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use regex::Regex;

use crate::util::{Cmd, root};

const CONFIG: &str = "release-please-config.json";
const MARK: &str = "x-release-please-version";

/// What the check found: the problems, how many files are listed, and the Cargo versions seen.
pub struct Report {
    pub bad: Vec<String>,
    pub listed: usize,
    pub cargo_versions: BTreeSet<String>,
}

/// The files of `extra-files`: each entry is a path or an object with a `path`.
pub fn listed_files(config: &str) -> Result<Vec<String>> {
    let v: serde_json::Value =
        serde_json::from_str(config).context("parse the release-please config")?;
    let extra = v["packages"]["."]["extra-files"]
        .as_array()
        .context("the config has no packages['.']['extra-files'] list")?;
    Ok(extra
        .iter()
        .filter_map(|e| match e {
            serde_json::Value::String(s) => Some(s.clone()),
            other => other["path"].as_str().map(str::to_string),
        })
        .collect())
}

/// The first X.Y.Z of each marked line, which is the one release-please replaces.
fn first_versions(text: &str, version: &Regex) -> Vec<String> {
    text.lines()
        .filter(|l| l.contains(MARK))
        .filter_map(|l| version.find(l).map(|m| m.as_str().to_string()))
        .collect()
}

/// Checks the tree under `base`. `tracked` is the list of tracked files (`git ls-files`).
pub fn check(base: &Path, config: &str, tracked: &[String], want: Option<&str>) -> Result<Report> {
    let listed = listed_files(config)?;
    let version = Regex::new(r"[0-9]+\.[0-9]+\.[0-9]+").expect("fixed");
    let mut bad = Vec::new();
    let text_of = |f: &str| std::fs::read_to_string(base.join(f)).ok();

    for f in &listed {
        let Some(text) = text_of(f) else {
            bad.push(format!("{f} is listed in {CONFIG} but does not exist"));
            continue;
        };
        if !text.lines().any(|l| l.contains(MARK)) {
            bad.push(format!(
                "{f} is listed in {CONFIG} but has no line marked {MARK}"
            ));
        }
        if text
            .lines()
            .filter(|l| l.contains(MARK))
            .any(|l| !version.is_match(l))
        {
            bad.push(format!("{f} has a line marked {MARK} with no X.Y.Z on it"));
        }
    }

    for f in tracked {
        let is_manifest =
            f == "Cargo.toml" || f.ends_with("/Cargo.toml") || f.ends_with("/Chart.yaml");
        if !is_manifest || f.starts_with(".agents/") {
            continue;
        }
        let Some(text) = text_of(f) else { continue };
        if text.lines().any(|l| l.contains(MARK)) && !listed.contains(f) {
            bad.push(format!(
                "{f} has lines marked {MARK} but is not in {CONFIG}'s extra-files"
            ));
        }
    }

    let dep =
        Regex::new(r#"path = "[^"]*".*version = "|version = "[^"]*".*path = ""#).expect("fixed");
    let mut manifests = vec!["Cargo.toml".to_string()];
    for parent in ["crates", "bin"] {
        if let Ok(rd) = std::fs::read_dir(base.join(parent)) {
            let mut names: Vec<String> = rd
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            manifests.extend(
                names
                    .into_iter()
                    .map(|n| format!("{parent}/{n}/Cargo.toml")),
            );
        }
    }
    for f in &manifests {
        let Some(text) = text_of(f) else { continue };
        let unmarked: Vec<String> = text
            .lines()
            .enumerate()
            .filter(|(_, l)| dep.is_match(l) && !l.contains(MARK))
            .map(|(i, _)| (i + 1).to_string())
            .collect();
        if !unmarked.is_empty() {
            bad.push(format!(
                "{f}, lines {}: a path dependency with a version and no {MARK} mark",
                unmarked.join(" ")
            ));
        }
    }

    let mut cargo_versions = BTreeSet::new();
    for f in listed.iter().filter(|f| f.ends_with("Cargo.toml")) {
        if let Some(text) = text_of(f) {
            cargo_versions.extend(first_versions(&text, &version));
        }
    }
    if cargo_versions.len() != 1 {
        bad.push(format!(
            "the marked lines of the Cargo manifests disagree: {}",
            cargo_versions.iter().cloned().collect::<Vec<_>>().join(" ")
        ));
    }

    if let Some(want) = want {
        for f in &listed {
            let Some(text) = text_of(f) else { continue };
            for v in first_versions(&text, &version) {
                if v != want {
                    bad.push(format!("{f} has a marked line at {v}, the tag is v{want}"));
                }
            }
        }
    }
    Ok(Report {
        bad,
        listed: listed.len(),
        cargo_versions,
    })
}

/// A release tag `vX.Y.Z` as `X.Y.Z`, or `None` when it is not one.
pub fn tag_version(tag: &str) -> Option<String> {
    let v = tag.strip_prefix('v').unwrap_or(tag);
    Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+$")
        .expect("fixed")
        .is_match(v)
        .then(|| v.to_string())
}

pub fn run(tag: Option<String>) -> Result<()> {
    let want = match &tag {
        Some(t) => match tag_version(t) {
            Some(v) => Some(v),
            None => {
                eprintln!("check-versions: '{t}' is not a release tag vX.Y.Z");
                std::process::exit(2);
            }
        },
        None => None,
    };
    let base = root();
    let config =
        std::fs::read_to_string(base.join(CONFIG)).with_context(|| format!("read {CONFIG}"))?;
    let out = Cmd::new("git")
        .args([
            "ls-files",
            "--",
            "Cargo.toml",
            "*/Cargo.toml",
            "*/Chart.yaml",
        ])
        .output()?;
    let tracked: Vec<String> = out.lines().map(str::to_string).collect();
    let report = check(&base, &config, &tracked, want.as_deref())?;
    if !report.bad.is_empty() {
        for b in &report.bad {
            eprintln!("check-versions: {b}");
        }
        bail!("check-versions: {} problem(s)", report.bad.len());
    }
    let at = report
        .cargo_versions
        .iter()
        .next()
        .cloned()
        .unwrap_or_default();
    match want {
        Some(w) => println!(
            "check-versions: {} files, the Cargo lines at {at}, every line at {w}",
            report.listed
        ),
        None => println!(
            "check-versions: {} files, the Cargo lines at {at}",
            report.listed
        ),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    fn tree(config: &str, files: &[(&str, &str)]) -> TempDir {
        let t = TempDir::new("versions").unwrap();
        std::fs::write(t.path().join(CONFIG), config).unwrap();
        for (p, c) in files {
            let full = t.path().join(p);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, c).unwrap();
        }
        t
    }

    const CONFIG_ONE: &str =
        r#"{"packages":{".":{"extra-files":["Cargo.toml",{"path":"chart/Chart.yaml"}]}}}"#;

    #[test]
    fn a_config_lists_strings_and_objects() {
        assert_eq!(
            listed_files(CONFIG_ONE).unwrap(),
            vec!["Cargo.toml", "chart/Chart.yaml"]
        );
    }

    #[test]
    fn a_consistent_tree_passes_and_a_tag_must_agree() {
        let t = tree(
            CONFIG_ONE,
            &[
                (
                    "Cargo.toml",
                    "version = \"1.2.3\" # x-release-please-version\n",
                ),
                (
                    "chart/Chart.yaml",
                    "version: 1.2.3 # x-release-please-version\n",
                ),
            ],
        );
        let tracked = vec!["Cargo.toml".to_string(), "chart/Chart.yaml".to_string()];
        assert!(
            check(t.path(), CONFIG_ONE, &tracked, None)
                .unwrap()
                .bad
                .is_empty()
        );
        assert!(
            check(t.path(), CONFIG_ONE, &tracked, Some("1.2.3"))
                .unwrap()
                .bad
                .is_empty()
        );
        let r = check(t.path(), CONFIG_ONE, &tracked, Some("1.2.4")).unwrap();
        assert_eq!(r.bad.len(), 2, "{:?}", r.bad);
        assert_eq!(
            r.bad[0],
            "Cargo.toml has a marked line at 1.2.3, the tag is v1.2.4"
        );
    }

    #[test]
    fn a_missing_mark_a_missing_file_and_an_unlisted_file_fail() {
        let t = tree(
            CONFIG_ONE,
            &[
                ("Cargo.toml", "version = \"1.2.3\"\n"),
                (
                    "other/Cargo.toml",
                    "version = \"1.2.3\" # x-release-please-version\n",
                ),
            ],
        );
        let tracked = vec!["Cargo.toml".to_string(), "other/Cargo.toml".to_string()];
        let r = check(t.path(), CONFIG_ONE, &tracked, None).unwrap();
        assert!(r.bad.iter().any(|b| b == "Cargo.toml is listed in release-please-config.json but has no line marked x-release-please-version"), "{:?}", r.bad);
        assert!(
            r.bad.iter().any(|b| b
                == "chart/Chart.yaml is listed in release-please-config.json but does not exist")
        );
        assert!(
            r.bad
                .iter()
                .any(|b| b.starts_with("other/Cargo.toml has lines marked"))
        );
    }

    #[test]
    fn a_path_dependency_with_a_version_needs_the_mark() {
        let t = tree(
            CONFIG_ONE,
            &[
                (
                    "Cargo.toml",
                    "version = \"1.0.0\" # x-release-please-version\n",
                ),
                (
                    "chart/Chart.yaml",
                    "version: 1.0.0 # x-release-please-version\n",
                ),
                (
                    "crates/a/Cargo.toml",
                    "[dependencies]\nb = { path = \"../b\", version = \"1.0.0\" }\nc = { path = \"../c\", version = \"1.0.0\" } # x-release-please-version\n",
                ),
            ],
        );
        let r = check(t.path(), CONFIG_ONE, &[], None).unwrap();
        assert_eq!(
            r.bad,
            vec![
                "crates/a/Cargo.toml, lines 2: a path dependency with a version and no x-release-please-version mark"
            ]
        );
    }

    #[test]
    fn disagreeing_cargo_lines_fail() {
        let cfg = r#"{"packages":{".":{"extra-files":["a/Cargo.toml","b/Cargo.toml"]}}}"#;
        let t = tree(
            cfg,
            &[
                (
                    "a/Cargo.toml",
                    "version = \"1.0.0\" # x-release-please-version\n",
                ),
                (
                    "b/Cargo.toml",
                    "version = \"1.0.1\" # x-release-please-version\n",
                ),
            ],
        );
        let r = check(t.path(), cfg, &[], None).unwrap();
        assert_eq!(
            r.bad,
            vec!["the marked lines of the Cargo manifests disagree: 1.0.0 1.0.1"]
        );
    }

    #[test]
    fn a_tag_is_vx_y_z() {
        assert_eq!(tag_version("v1.2.3").as_deref(), Some("1.2.3"));
        assert_eq!(tag_version("1.2.3").as_deref(), Some("1.2.3"));
        assert_eq!(tag_version("v1.2"), None);
        assert_eq!(tag_version("v1.2.3\nx"), None);
    }
}
