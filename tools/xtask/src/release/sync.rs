//! What a release moves that cannot carry an x-release-please-version mark (ADR 0084).
//! release-please.yml runs it on the release branch, after release-please has rewritten the marked
//! lines:
//!
//! * every tracked Cargo.lock outside .agents/: `cargo metadata` records the workspace crates at
//!   their new version (it resolves and compiles nothing; a missed mark fails here, not at someone's
//!   next build);
//! * the chart's goldens (deploy/coder/tests/golden/*.yaml), rendered again by
//!   deploy/coder/tests/render-goldens.sh: a version moves two labels of every object and, through
//!   them, the checksum annotations of the ConfigMaps a pod reads, so rewriting the labels alone
//!   leaves the checksums stale. render-check.sh, run on the release pull request, proves them right.
//!
//! Run from anywhere in the checkout (`CARGO_NET_OFFLINE=true` works offline). Needs git, cargo and
//! helm 4.

use anyhow::{Result, bail};
use regex::Regex;

use crate::util::{Cmd, read};

const CHART: &str = "deploy/coder/Chart.yaml";

/// `(version, appVersion)` of a Chart.yaml. `[^ #]*` and not `.*`: both lines end in a comment.
fn chart_versions(chart: &str) -> Option<(String, String)> {
    let version = Regex::new(r"(?m)^version: *([0-9][^ #\n]*)").expect("fixed");
    let app = Regex::new(r#"(?m)^appVersion: *"([^"\n]*)""#).expect("fixed");
    Some((
        version.captures(chart)?[1].to_string(),
        app.captures(chart)?[1].to_string(),
    ))
}

/// The directories of the tracked lockfiles worth syncing: not the vendored skills under `.agents/`.
fn lock_dirs(ls_files: &str) -> Vec<String> {
    ls_files
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with(".agents/"))
        .map(|l| match l.rsplit_once('/') {
            Some((dir, _)) => dir.to_string(),
            None => ".".to_string(),
        })
        .collect()
}

pub fn run() -> Result<()> {
    let Some((version, app)) = chart_versions(&read(CHART)?) else {
        bail!("sync: cannot read version and appVersion from {CHART}");
    };
    let listing = Cmd::new("git")
        .args(["ls-files", "--", "Cargo.lock", "*/Cargo.lock"])
        .output()?;
    for dir in lock_dirs(&listing) {
        println!("sync: cargo metadata in {dir}");
        Cmd::new("cargo")
            .args(["metadata", "--format-version", "1"])
            .dir(&dir)
            .run_quiet()?;
    }
    Cmd::new("sh")
        .arg("deploy/coder/tests/render-goldens.sh")
        .run()?;
    println!("sync: the lockfiles, and the goldens at coder-{version} and \"{app}\"");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chart_versions_are_read_before_the_trailing_comment() {
        let chart = "apiVersion: v2\nname: coder\nversion: 0.6.0 # x-release-please-version\nappVersion: \"0.6.0\" # x-release-please-version\n";
        assert_eq!(
            chart_versions(chart),
            Some(("0.6.0".to_string(), "0.6.0".to_string()))
        );
        assert_eq!(
            chart_versions("version: 1.2.3\nappVersion: \"v9\"\n"),
            Some(("1.2.3".to_string(), "v9".to_string()))
        );
    }

    #[test]
    fn a_chart_without_either_line_is_refused() {
        assert_eq!(chart_versions("version: 1.0.0\n"), None);
        assert_eq!(chart_versions("appVersion: \"1\"\n"), None);
        // An unquoted appVersion is not the quoted form the mark sits on.
        assert_eq!(chart_versions("version: 1.0.0\nappVersion: 1.0.0\n"), None);
        // `version` must start with a digit.
        assert_eq!(chart_versions("version: latest\nappVersion: \"1\"\n"), None);
    }

    #[test]
    fn the_first_of_two_lines_wins() {
        let chart = "version: 1.0.0\nversion: 2.0.0\nappVersion: \"a\"\nappVersion: \"b\"\n";
        assert_eq!(chart_versions(chart), Some(("1.0.0".into(), "a".into())));
    }

    #[test]
    fn lockfiles_under_agents_are_skipped_and_the_root_is_dot() {
        let ls =
            "Cargo.lock\n.agents/skills/x/Cargo.lock\ntools/xtask/Cargo.lock\nbench/Cargo.lock\n";
        assert_eq!(lock_dirs(ls), [".", "tools/xtask", "bench"]);
        assert!(lock_dirs("").is_empty());
    }

    #[test]
    fn the_real_chart_is_readable() {
        assert!(chart_versions(&read(CHART).unwrap()).is_some());
    }
}
