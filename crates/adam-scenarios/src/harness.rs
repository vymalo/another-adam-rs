//! Lists one libtest-mimic trial per scenario and runs each through cucumber's filtered run.
//!
//! nextest lists tests with `--list` and runs each in its own process with `--exact`. cucumber
//! does neither, so this module parses the `.feature` files to list the scenarios and then asks
//! cucumber to run exactly one of them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cucumber::gherkin::{Feature, GherkinEnv, Scenario};
use cucumber::{Cucumber, parser, runner, writer, writer::Normalize, writer::Stats as _};

use crate::world::ScenarioWorld;

/// The OS tags. A scenario that carries one or more of them runs only on those systems.
const OS_TAGS: [&str; 3] = ["linux", "macos", "windows"];

/// cucumber's default parser, runner and writer, spelled out: the `World::cucumber()` shortcut needs the `macros` feature.
type Defaults = Cucumber<
    ScenarioWorld,
    parser::Basic,
    PathBuf,
    runner::Basic<ScenarioWorld>,
    writer::Summarize<Normalize<ScenarioWorld, writer::Basic>>,
>;

/// One scenario found in a `.feature` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The directory under `features/`.
    pub area: String,
    /// The feature file's name without `.feature`.
    pub file: String,
    /// The scenario's name as written.
    pub scenario: String,
    /// The feature file.
    pub path: PathBuf,
    /// The tags of the scenario and of its feature, without `@`.
    pub tags: Vec<String>,
}

impl Found {
    /// `area::feature::scenario`, the name nextest shows and `--exact` selects.
    pub fn trial_name(&self) -> String {
        trial_name(&self.area, &self.file, &self.scenario)
    }

    /// Whether the scenario runs on this system.
    pub fn runs_here(&self) -> bool {
        runs_on(&self.tags, std::env::consts::OS)
    }
}

/// `area::feature::scenario`; the scenario's name is lower-cased, and every run of characters that is not a
/// letter or digit becomes one `_`.
pub fn trial_name(area: &str, file: &str, scenario: &str) -> String {
    format!("{area}::{file}::{}", slug(scenario))
}

fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_owned()
}

/// Whether tags allow `os` (`std::env::consts::OS`). No OS tag means every system.
pub fn runs_on(tags: &[String], os: &str) -> bool {
    let wanted: Vec<&str> = tags
        .iter()
        .map(String::as_str)
        .filter(|t| OS_TAGS.contains(t))
        .collect();
    wanted.is_empty() || wanted.contains(&os)
}

/// Where the features are: `features/` beside this crate's `Cargo.toml`.
pub fn features_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("features")
}

fn parse(path: &Path) -> Result<Feature, String> {
    Feature::parse_path(path, GherkinEnv::default())
        .map_err(|e| format!("cannot parse {}: {e}", path.display()))
}

fn scenarios_of(feature: &Feature) -> impl Iterator<Item = &Scenario> {
    feature
        .scenarios
        .iter()
        .chain(feature.rules.iter().flat_map(|r| r.scenarios.iter()))
}

/// Every scenario under `dir/<area>/*.feature`, in name order. A scenario outline is one entry: its
/// rows run together, so a row cannot fail unseen. Two scenarios with one trial name are an error.
pub fn discover(dir: &Path) -> Result<Vec<Found>, String> {
    let mut files = Vec::new();
    for area in read_dir_sorted(dir)? {
        if !area.is_dir() {
            continue;
        }
        for file in read_dir_sorted(&area)? {
            if file.extension().is_some_and(|e| e == "feature") {
                files.push((area.clone(), file));
            }
        }
    }
    let mut by_name: BTreeMap<String, Found> = BTreeMap::new();
    for (area, path) in files {
        let feature = parse(&path)?;
        let area_name = file_name(&area);
        let file = path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        for scenario in scenarios_of(&feature) {
            let tags = feature
                .tags
                .iter()
                .chain(&scenario.tags)
                .cloned()
                .collect::<Vec<_>>();
            let found = Found {
                area: area_name.clone(),
                file: file.clone(),
                scenario: scenario.name.clone(),
                path: path.clone(),
                tags,
            };
            let name = found.trial_name();
            if let Some(first) = by_name.insert(name.clone(), found) {
                return Err(format!(
                    "two scenarios are named {name} ({} and {})",
                    first.path.display(),
                    path.display()
                ));
            }
        }
    }
    Ok(by_name.into_values().collect())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}

fn read_dir_sorted(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = std::fs::read_dir(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    out.sort();
    Ok(out)
}

/// Runs exactly this scenario. It fails when a step fails, is skipped or has no definition, and when
/// no scenario matched, so a renamed scenario cannot pass by running nothing.
pub fn run_one(found: &Found) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the runtime: {e}"))?;
    let (area, file, name) = (found.area.clone(), found.file.clone(), found.trial_name());
    let writer = runtime.block_on(
        Defaults::new()
            // Never read `argv`: it holds libtest's flags (`--exact`, `--nocapture`), not cucumber's.
            .with_default_cli()
            .steps(crate::steps::collection())
            .fail_on_skipped()
            .filter_run(found.path.clone(), move |_feature, _rule, scenario| {
                trial_name(&area, &file, &scenario.name) == name
            }),
    );
    let ran = writer.passed_steps() + writer.skipped_steps() + writer.failed_steps();
    if writer.execution_has_failed() {
        Err(format!(
            "{}: {} step(s) failed, {} skipped or undefined, {} parsing error(s)",
            found.trial_name(),
            writer.failed_steps(),
            writer.skipped_steps(),
            writer.parsing_errors()
        ))
    } else if ran == 0 {
        Err(format!(
            "{}: no scenario matched; nothing ran",
            found.trial_name()
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_name_is_area_file_and_a_slug() {
        assert_eq!(
            trial_name("mode", "say", "A declared mode: narrows the tools!"),
            "mode::say::a_declared_mode_narrows_the_tools"
        );
    }

    #[test]
    fn no_os_tag_runs_everywhere_and_a_tag_limits() {
        assert!(runs_on(&tags(&["slow"]), "linux"));
        assert!(runs_on(&tags(&["linux"]), "linux"));
        assert!(!runs_on(&tags(&["linux"]), "macos"));
        assert!(runs_on(&tags(&["macos", "windows"]), "windows"));
        assert!(!runs_on(&tags(&["macos", "windows"]), "linux"));
    }
}
