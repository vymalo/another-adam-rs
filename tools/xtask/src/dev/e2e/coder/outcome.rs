//! What the stream of a finished task says: its state, its answer, its steps and its artifacts.

use super::super::super::a2a::{COMPLETED, Events, check_state, text};
use super::super::chunks;
use super::{Run, Variant};
use crate::util::Report;

/// What the task says it pushed.
#[derive(Debug, Default, PartialEq)]
pub struct Pushed {
    pub branch: String,
    pub commit: String,
    /// The tree the last checks ran on.
    pub tree: String,
}

/// `last` is the turn that ended the task, `all` is every turn.
pub fn check(report: &mut Report, run: &Run, last: &Events, all: &Events) -> Pushed {
    check_state(report, last, COMPLETED);
    chunks::check(report, last, COMPLETED);
    check_lines(report, run, all);
    check_artifacts(report, all)
}

/// A client that did not activate `steps/v1` reads a tool's progress as lines of text.
fn check_lines(report: &mut Report, run: &Run, all: &Events) {
    let slot = &run.slot;
    let wants = match run.variant {
        Variant::Files => [
            format!("read README.md ({slot})"),
            format!("wrote hello.txt ({slot})"),
        ],
        // The project moves from the scratch slot `fib` to the slot of the repository, which is called after it.
        Variant::Scratch | Variant::CreateRepo => [
            format!("giving {} its first commit on main", run.repo_url),
            format!("copying fib into {slot} (.)"),
        ],
        _ => return,
    };
    let lines = all.lines();
    for want in wants {
        report.check(
            lines.contains(&want.as_str()),
            format!("the stream has the line '{want}'"),
            format!("the stream has no line '{want}'"),
        );
    }
}

fn is_hash(text: &str) -> bool {
    text.len() == 40 && text.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// The last `checks` passed on exactly the commit of the `branch`, and the pull request is for that branch.
fn check_artifacts(report: &mut Report, all: &Events) -> Pushed {
    let [checks, branch, pull] = ["checks", "branch", "pull_request"].map(|n| all.artifact_data(n));
    let pushed = Pushed {
        branch: text(&branch["branch"]).into(),
        commit: text(&branch["commit"]).into(),
        tree: text(&checks["tree"]).into(),
    };
    let name = &pushed.branch;
    report.check(
        !name.is_empty() && is_hash(&pushed.commit),
        format!("the branch artifact is {name} at {}", pushed.commit),
        format!("the branch artifact is {branch}, want a branch and a commit"),
    );
    report.check(
        checks["passed"] == true && is_hash(&pushed.tree) && checks["commit"] == *pushed.commit,
        "the last checks passed on the pushed commit, and name its tree",
        format!(
            "the last checks artifact is {checks}, want one that passed on {}",
            pushed.commit
        ),
    );
    report.check(
        !text(&pull["url"]).is_empty() && pull["branch"] == **name,
        format!(
            "the pull_request artifact is for that branch: {}",
            pull["url"]
        ),
        format!("the pull_request artifact is {pull}, want a url and the branch {name}"),
    );
    pushed
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn events(edit: impl FnOnce(&mut [Value; 3])) -> Events {
        let (commit, tree) = ("a".repeat(40), "b".repeat(40));
        let mut data = [
            json!({"passed": true, "commit": commit, "tree": tree}),
            json!({"branch": "adam/x", "commit": commit}),
            json!({"url": "http://pr/1", "branch": "adam/x"}),
        ];
        edit(&mut data);
        let artifact = |(name, data): (&str, &Value)| json!({"result": {"artifactUpdate": {"artifact": {"name": name, "parts": [{"data": data}]}}}});
        let names = ["checks", "branch", "pull_request"];
        Events(names.into_iter().zip(&data).map(artifact).collect())
    }

    fn passes(edit: impl FnOnce(&mut [Value; 3])) -> bool {
        let mut report = Report::default();
        check_artifacts(&mut report, &events(edit));
        !report.failed()
    }

    #[test]
    fn the_three_artifacts_must_agree() {
        assert!(passes(|_| ()));
        assert!(!passes(|d| d[0]["passed"] = json!(false)));
        assert!(!passes(|d| d[0]["commit"] = json!("c".repeat(40))));
        assert!(!passes(|d| d[0]["tree"] = json!("main")));
        assert!(!passes(|d| d[1]["commit"] = json!(null)));
        assert!(!passes(|d| d[2]["branch"] = json!("other")));
        assert!(!passes(|d| d[2]["url"] = json!("")));
    }
}
