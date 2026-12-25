//! The dev stack and CI carry no container engine, and the four end-to-end scenarios that ran on
//! one (`devcontainer`, `default-env`, `broken-env`, `no-runtime`) are gone with it. A later
//! change can bring them back by habit (a copied workflow, a reverted file), so the rule is a scan
//! and not a convention. It reads the working tree, tracked and untracked files alike. The
//! decision records are not scanned: they are the history.
//!
//! A scan that has been narrowed (a dropped `(?i)`, a name dropped from the pattern, a dropped
//! root) passes everything and says nothing. Each scan is run on a probe first, so weakening it
//! fails here.

use std::path::Path;

use anyhow::{Result, bail};
use regex::Regex;

use crate::util::{TempDir, root};

/// What drives the dev stack.
const SCENARIOS: &str = "tools/xtask/src/dev";
/// The coder's scenario: it names every variant.
const CODER_E2E: &str = "tools/xtask/src/dev/e2e/coder.rs";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Scan {
    Engine,
    Scenarios,
    Override,
    E2eScript,
}

impl Scan {
    fn name(self) -> &'static str {
        match self {
            Scan::Engine => "engine",
            Scan::Scenarios => "scenario",
            Scan::Override => "override",
            Scan::E2eScript => "e2e script",
        }
    }

    fn pattern(self) -> Regex {
        let p = match self {
            Scan::Engine => "(?i)podman",
            Scan::Scenarios => {
                r"default-env|broken-env|no-runtime|SCENARIO=devcontainer|\[mock:devcontainer\]"
            }
            Scan::Override => r"compose\.devcontainer",
            Scan::E2eScript => "devcontainer",
        };
        Regex::new(p).expect("a fixed pattern")
    }

    /// The roots the scan must read. A call narrowed by hand would pass everything under the
    /// dropped root, so a root list that lacks one is refused.
    fn required(self) -> &'static [&'static str] {
        match self {
            Scan::Engine | Scan::Override => &["dev", ".github", SCENARIOS],
            Scan::Scenarios => &[
                "dev",
                SCENARIOS,
                ".github",
                "docs/reference",
                "docs/how-to",
                "docs/tutorials",
            ],
            Scan::E2eScript => &[CODER_E2E],
        }
    }
}

/// Every `path:line:text` of the files under `roots` that the scan matches. A root that is
/// missing is an error: the scan did not read it.
fn scan_over(scan: Scan, roots: &[&str], base: &Path) -> Result<Vec<String>> {
    for need in scan.required() {
        if !roots.contains(need) {
            bail!(
                "the {} scan was narrowed: it no longer reads {need}",
                scan.name()
            );
        }
    }
    let re = scan.pattern();
    let mut hits = Vec::new();
    for r in roots {
        let p = base.join(r);
        if !p.exists() {
            bail!(
                "the {} scan did not read every root ({r} is missing)",
                scan.name()
            );
        }
        walk(&p, r, &re, &mut hits);
    }
    Ok(hits)
}

fn walk(path: &Path, shown: &str, re: &Regex, hits: &mut Vec<String>) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        let Ok(rd) = std::fs::read_dir(path) else {
            return;
        };
        let mut names: Vec<_> = rd.flatten().map(|e| e.file_name()).collect();
        names.sort();
        for n in names {
            let n = n.to_string_lossy().into_owned();
            walk(&path.join(&n), &format!("{shown}/{n}"), re, hits);
        }
    } else if meta.is_file()
        && let Ok(bytes) = std::fs::read(path)
    {
        let text = String::from_utf8_lossy(&bytes);
        for (i, line) in text.lines().enumerate() {
            if re.is_match(line) {
                hits.push(format!("{shown}:{}:{line}", i + 1));
            }
        }
    }
}

/// The probes: one line per form, so dropping any one alternative of a pattern fails.
const PROBES: &[(Scan, &str, &str)] = &[
    (Scan::Engine, "engine", "a line that names Podman"),
    (
        Scan::Scenarios,
        "scenario-devcontainer",
        "SCENARIO=devcontainer",
    ),
    (Scan::Scenarios, "scenario-default-env", "default-env"),
    (Scan::Scenarios, "scenario-broken-env", "broken-env"),
    (Scan::Scenarios, "scenario-no-runtime", "no-runtime"),
    (Scan::Scenarios, "scenario-mock", "[mock:devcontainer]"),
    (
        Scan::Override,
        "override",
        "docker compose -f compose.yaml -f dev/compose.devcontainer.yaml up",
    ),
    (Scan::E2eScript, "e2e-script", "the devcontainer scenario"),
];

fn probe_failures() -> Vec<String> {
    let mut failed = Vec::new();
    for (scan, label, line) in PROBES {
        if !scan.pattern().is_match(line) {
            failed.push(match scan {
                Scan::Engine => {
                    "the engine scan no longer matches its probe: it was narrowed".to_string()
                }
                Scan::Scenarios => {
                    format!("the scenario scan no longer matches {label}: it was narrowed")
                }
                Scan::Override => {
                    "the override scan no longer matches its probe: it was narrowed".to_string()
                }
                Scan::E2eScript => {
                    "the e2e script scan no longer matches its probe: it was narrowed".to_string()
                }
            });
        }
    }
    failed
}

/// The path check: whether the path is back.
fn present(base: &Path, rel: &str) -> bool {
    base.join(rel).exists()
}

/// The problems of a tree rooted at `base`.
fn problems(base: &Path) -> Vec<String> {
    let mut failed = probe_failures();
    // The path check itself must notice a path that is back.
    let probe = TempDir::new("dev-stack");
    if let Ok(probe) = probe {
        let _ = std::fs::write(probe.path().join("present"), "x");
        if !present(probe.path(), "present") {
            failed.push(
                "the path check no longer notices a path that is back: it was narrowed".into(),
            );
        }
    }
    for path in ["dev/podman", "dev/compose.devcontainer.yaml"] {
        if present(base, path) {
            failed.push(format!(
                "{path} is back: ADR 0052 removes the container engine of the dev stack"
            ));
        }
    }
    let trees: [(&str, Scan, &[&str]); 4] = [
        (
            "the dev stack and CI name a container engine: ADR 0052 removes it (the lines above)",
            Scan::Engine,
            &["dev", ".github", SCENARIOS],
        ),
        (
            "a removed e2e scenario is named again: ADR 0052 removes devcontainer, default-env, broken-env and no-runtime",
            Scan::Scenarios,
            &[
                "dev",
                SCENARIOS,
                ".github",
                "docs/reference",
                "docs/how-to",
                "docs/tutorials",
            ],
        ),
        // The override has no "podman" in its name, so the engine scan does not see a workflow that starts it.
        (
            "a script or workflow names the removed devcontainer override: ADR 0052 removes dev/compose.devcontainer.yaml",
            Scan::Override,
            &["dev", ".github", SCENARIOS],
        ),
        // The coder's scenario ran the four; it reads no devcontainer configuration itself, so the word has
        // no place there at all (a case alternative is enough to accept a scenario again).
        (
            "the coder's end-to-end scenario names devcontainer again",
            Scan::E2eScript,
            &[CODER_E2E],
        ),
    ];
    for (message, scan, roots) in trees {
        match scan_over(scan, roots, base) {
            Ok(hits) if hits.is_empty() => {}
            Ok(hits) => {
                eprintln!("{}", hits.join("\n"));
                failed.push(message.to_string());
            }
            Err(e) => failed.push(format!("{e}")),
        }
    }
    failed
}

pub fn run() -> Result<()> {
    let failed = problems(&root());
    if failed.is_empty() {
        println!(
            "the dev stack and CI carry no container engine, and none of the four removed scenarios"
        );
        return Ok(());
    }
    for f in &failed {
        eprintln!("{f}");
    }
    bail!("dev-stack: {} problem(s)", failed.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[(&str, &str)]) -> TempDir {
        let t = TempDir::new("tree").unwrap();
        for d in [
            "dev",
            ".github",
            "docs/reference",
            "docs/how-to",
            "docs/tutorials",
            "tools/xtask/src/dev/e2e",
        ] {
            std::fs::create_dir_all(t.path().join(d)).unwrap();
        }
        std::fs::write(t.path().join(CODER_E2E), "// ok\n").unwrap();
        for (p, c) in files {
            let full = t.path().join(p);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, c).unwrap();
        }
        t
    }

    #[test]
    fn every_probe_matches_its_scan() {
        assert!(probe_failures().is_empty(), "{:?}", probe_failures());
    }

    #[test]
    fn a_clean_tree_passes() {
        let t = tree(&[(".github/ci.yml", "run: docker compose up\n")]);
        assert!(problems(t.path()).is_empty());
    }

    #[test]
    fn the_engine_is_found_in_any_case() {
        let t = tree(&[("dev/run.txt", "use PODMAN here\n")]);
        let p = problems(t.path());
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("the dev stack and CI name a container engine"));
    }

    #[test]
    fn a_removed_scenario_is_found_in_the_docs() {
        let t = tree(&[("docs/how-to/x.md", "run no-runtime\n")]);
        let p = problems(t.path());
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("a removed e2e scenario"));
    }

    #[test]
    fn the_override_is_found_in_a_workflow() {
        let t = tree(&[(".github/w.yml", "-f dev/compose.devcontainer.yaml\n")]);
        let p = problems(t.path());
        assert!(
            p.iter()
                .any(|m| m.starts_with("a script or workflow names the removed")),
            "{p:?}"
        );
    }

    #[test]
    fn the_scenarios_are_scanned() {
        for word in ["podman", "compose.devcontainer.yaml", "no-runtime"] {
            let t = tree(&[("tools/xtask/src/dev/e2e/new.rs", word)]);
            assert_eq!(problems(t.path()).len(), 1, "{word}");
        }
        let t = tree(&[(CODER_E2E, "enum Variant { Devcontainer } // devcontainer")]);
        let p = problems(t.path());
        assert!(
            p.iter().any(|m| m.contains("names devcontainer again")),
            "{p:?}"
        );
    }

    #[test]
    fn a_returned_path_fails() {
        let t = tree(&[("dev/podman/x", "y\n")]);
        let p = problems(t.path());
        assert!(
            p.iter().any(|m| m.starts_with("dev/podman is back")),
            "{p:?}"
        );
    }

    #[test]
    fn a_narrowed_root_list_is_refused() {
        let t = tree(&[]);
        let e = scan_over(Scan::Engine, &["dev", SCENARIOS], t.path()).unwrap_err();
        assert!(e.to_string().contains("no longer reads .github"));
    }

    #[test]
    fn a_missing_root_is_refused() {
        let t = TempDir::new("empty").unwrap();
        let e = scan_over(Scan::Engine, &["dev", ".github", SCENARIOS], t.path()).unwrap_err();
        assert!(e.to_string().contains("did not read every root"));
    }
}
