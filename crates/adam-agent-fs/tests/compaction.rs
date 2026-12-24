//! `subagents/compaction.md` (ADR 0039, decision 5): the prompt that asks for the summary of an
//! agent's history. It is read into the manifest apart from the subagents, whatever its spelling,
//! what it cannot use is said, and a folder without one keeps its digest.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::path::Path;

use adam_agent_fs::{Diagnostic, Dir, ManifestSource, Report, Severity, Subagent};

const ROOT: &str = "---\nname: root\n---\nYou are root.\n";
const SUB: &str = "---\ndescription: Does one thing.\n---\nYou do one thing.\n";
const PROMPT: &str = "---\ndescription: Summarises.\n---\nKeep every invoice number.\n";

fn write(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, content) in files {
        let full = dir.path().join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, content).unwrap();
    }
    dir
}

fn load(dir: &Path) -> Report {
    Dir::new(dir).default_name("root").load().unwrap()
}

fn messages(report: &Report, severity: Severity) -> Vec<&Diagnostic> {
    report
        .diagnostics
        .iter()
        .filter(|d| d.severity == severity)
        .collect()
}

#[test]
fn it_is_the_agents_summary_prompt_and_not_a_subagent() {
    let dir = write(&[
        ("agent/instructions.md", ROOT),
        ("agent/subagents/compaction.md", PROMPT),
        ("agent/subagents/helper.md", SUB),
    ]);
    let report = load(dir.path());
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    let agent = &report.package.agents[0];
    let names: Vec<_> = agent.subagents.iter().map(Subagent::name).collect();
    assert_eq!(names, ["helper"]);
    let compaction = agent.compaction.as_ref().expect("the summary prompt");
    assert_eq!(
        compaction.instructions.prompt(),
        "Keep every invoice number."
    );
    assert_eq!(compaction.path, Path::new("agent/subagents/compaction.md"));
}

#[test]
fn a_directory_a_name_and_a_missing_description_are_taken_too() {
    for files in [
        vec![
            ("agent/subagents/compaction/instructions.md", "First.\n"),
            (
                "agent/subagents/compaction/instructions/10-more.md",
                "Second.\n",
            ),
        ],
        vec![(
            "agent/subagents/summary.agent.md",
            "---\nname: compaction\n---\nFirst.\n\nSecond.\n",
        )],
    ] {
        let mut all = vec![("agent/instructions.md", ROOT)];
        all.extend(files);
        let dir = write(&all);
        let report = load(dir.path());
        assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
        let agent = &report.package.agents[0];
        assert!(agent.subagents.is_empty());
        let compaction = agent.compaction.as_ref().expect("the summary prompt");
        assert_eq!(compaction.instructions.prompt(), "First.\n\nSecond.");
    }
}

#[test]
fn a_subagent_has_its_own_and_its_parent_does_not_get_it() {
    let dir = write(&[
        ("agent/instructions.md", ROOT),
        ("agent/subagents/helper/instructions.md", SUB),
        ("agent/subagents/helper/subagents/compaction.md", PROMPT),
    ]);
    let report = load(dir.path());
    assert!(report.diagnostics.is_empty(), "{:#?}", report.diagnostics);
    let agent = &report.package.agents[0];
    assert!(agent.compaction.is_none());
    let Subagent::Local(helper) = &agent.subagents[0] else {
        panic!("a local subagent");
    };
    assert!(helper.compaction.is_some());
}

/// The summary is asked of the agent's own model, with the agent's own request: a key that says
/// otherwise has no effect, and the author is told, on its line.
#[test]
fn a_key_or_a_folder_it_cannot_use_is_a_warning() {
    let dir = write(&[
        ("agent/instructions.md", ROOT),
        (
            "agent/subagents/compaction/instructions.md",
            "---\ndescription: d\nmodel: small\ntools: [read_file]\n---\nKeep it.\n",
        ),
        (
            "agent/subagents/compaction/skills/x.md",
            "---\nname: x\ndescription: d\n---\nBody.\n",
        ),
    ]);
    let report = load(dir.path());
    assert!(messages(&report, Severity::Error).is_empty());
    let warnings = messages(&report, Severity::Warning);
    let said = |word: &str| warnings.iter().find(|d| d.message.contains(word));
    assert_eq!(said("`model`").expect("model").line, Some(3));
    assert_eq!(said("`tools`").expect("tools").line, Some(4));
    assert!(said("`skills`").is_some(), "{warnings:#?}");
    assert_eq!(warnings.len(), 3, "{warnings:#?}");
    assert!(report.package.agents[0].compaction.is_some());
}

/// `model: inherit` says what happens anyway.
#[test]
fn model_inherit_is_no_warning() {
    let dir = write(&[
        ("agent/instructions.md", ROOT),
        (
            "agent/subagents/compaction.md",
            "---\nmodel: inherit\n---\nKeep it.\n",
        ),
    ]);
    assert!(load(dir.path()).diagnostics.is_empty());
}

/// The history never leaves for another agent, and an empty prompt asks for nothing.
#[test]
fn a_remote_or_an_empty_one_is_an_error() {
    for text in [
        "---\ndescription: d\na2a: https://example.com/card.json\n---\n",
        "---\ndescription: d\n---\n",
    ] {
        let dir = write(&[
            ("agent/instructions.md", ROOT),
            ("agent/subagents/compaction.md", text),
        ]);
        let report = load(dir.path());
        assert_eq!(
            messages(&report, Severity::Error).len(),
            1,
            "{:#?}",
            report.diagnostics
        );
        assert!(report.package.agents[0].subagents.is_empty());
    }
}

#[test]
fn a_folder_without_one_does_not_name_it_in_its_json() {
    let dir = write(&[("agent/instructions.md", ROOT)]);
    let report = load(dir.path());
    let json = serde_json::to_value(&report.package.agents[0]).unwrap();
    assert!(json.get("compaction").is_none(), "the digest is unchanged");
}
