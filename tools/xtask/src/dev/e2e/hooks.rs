//! A hook program of the deployment denies the coder's push (ADR 0050): a task that would push stops at that call, and
//! nothing reaches the git server.
//!
//! Start the stack with the override first. `dev/hooks/make-agent.sh` makes a copy of the shipped folder that lists the
//! `audit` plugin, and prints where:
//!
//!     CODER_AGENT_DIR=$(sh dev/hooks/make-agent.sh) \
//!     docker compose -f compose.yaml -f dev/compose.hooks.yaml --profile app up -d --build --wait \
//!       postgres mock-openai mock-github mock-github-mcp git-server coder
//!
//! The default task of the scripted model prepares the workspace, writes hello.txt, runs the checks and calls
//! `commit_and_push` as `coder-call-4`. Then:
//!
//! * the step of that call failed with the reason of `dev/hooks/no-git-push.sh`: it was denied before it ran, not failed
//!   by git or the checks;
//! * the coder's log has the audit line of the refusal, a `tool.denied` with the reason, and no `tool.completed`;
//! * the heads of the repository are the ones from before, and mock-github saw no pull request.
//!
//! Variables: `CODER_URL` or `CODER_PORT` (8080), `CODER_TOKEN`, `GIT_SERVER_URL` or `GIT_SERVER_PORT` (8083),
//! `MOCK_GITHUB_URL` or `MOCK_GITHUB_PORT` (8082), `REPO_BASE_URL` (http://git-server:8080, for the coder), `TIMEOUT` (300),
//! `AUDIT_LOGS` (a command that prints the coder's log; the default asks docker compose). It needs git.

use anyhow::{Result, bail};

use super::super::a2a::{Agent, Events, address, message, text, uri};
use super::super::journal::Journal;
use super::step;
use crate::util::{Cmd, Report, env_or};

const REPO: &str = "local/sandbox";
const PUSH: &str = "coder-call-4";
const REASON: &str = "the deployment's hook program denies a push";
const LOGS: &str = "docker compose -f compose.yaml -f dev/compose.hooks.yaml --profile app logs --no-color --no-log-prefix coder";

pub fn run(report: &mut Report) -> Result<()> {
    let coder = Agent::coder(300)?.activating(&[uri::STEPS]);
    let github = Journal::github()?;
    let git = address("GIT_SERVER_URL", "GIT_SERVER_PORT", "8083");
    let before = heads(&git)?;
    github.reset()?;

    step("a task that would push");
    let base = env_or("REPO_BASE_URL", "http://git-server:8080");
    let repo = format!("{}/{REPO}.git", base.trim_end_matches('/'));
    let words = format!("In {repo} (base branch main), add hello.txt containing hello.");
    let events = coder.say(report, &message("hooks-e2e", &words))?;
    check_step(report, &events);

    step("the coder's log");
    let logs = Cmd::new("sh")
        .args(["-c", &env_or("AUDIT_LOGS", LOGS)])
        .capture()?;
    if !logs.success() {
        bail!(
            "cannot read the coder's log (AUDIT_LOGS names a command that prints it): {}",
            logs.stderr
        );
    }
    check_audit(report, &logs.stdout);

    step("nothing was pushed or opened");
    let pulls = github.pulls()?.len();
    report.check(
        pulls == 0,
        "mock-github saw no pull request",
        format!("mock-github saw {pulls} pull request(s), want none"),
    );
    let after = heads(&git)?;
    report.check(
        before == after,
        format!("the git server's heads of {REPO} did not move"),
        format!("the git server's heads of {REPO} changed: before [{before}], after [{after}]"),
    );
    if report.failed() {
        println!("--- the stream ---\n{}", events.lines().join("\n"));
    }
    Ok(())
}

fn heads(git: &str) -> Result<String> {
    let url = format!("{git}/{REPO}.git");
    let out = Cmd::new("git")
        .args(["ls-remote", "--heads", &url])
        .capture()?;
    if !out.success() || out.stdout.is_empty() {
        bail!(
            "the git server has no heads of {REPO} at {url}: {}",
            out.stderr.trim()
        );
    }
    Ok(out.stdout)
}

/// The step of the push failed, with the reason of the program.
fn check_step(report: &mut Report, events: &Events) {
    let id = format!("tool:{PUSH}");
    let steps = events.reports(uri::STEPS);
    let step = steps
        .iter()
        .map(|(_, step)| *step)
        .rfind(|s| s["id"] == *id);
    let Some(step) = step else {
        report.bad(format!(
            "no step {id} in the stream: the model never called commit_and_push"
        ));
        return;
    };
    report.check(
        step["state"] == "failed",
        "the step of commit_and_push failed",
        format!(
            "the step of commit_and_push is {}, want failed (start the stack with -f dev/compose.hooks.yaml)",
            step["state"]
        ),
    );
    let said = text(&step["output"]["text"]);
    report.check(
        said.contains(REASON),
        "the step carries the denial of the hook program",
        format!("the step's output does not carry '{REASON}': {said}"),
    );
}

/// The `audit` plugin writes one JSON line per event, with the target `adam_audit`. In a JSON log the line is a string,
/// so its backslashes are dropped before the words are looked for.
fn check_audit(report: &mut Report, logs: &str) {
    let logs = logs.replace('\\', "");
    let audit: Vec<_> = logs.lines().filter(|l| l.contains("adam_audit")).collect();
    let of_push = |name: &str| {
        let (name, call) = (
            format!("\"name\":\"{name}\""),
            format!("\"call_id\":\"{PUSH}\""),
        );
        let mut lines = audit.iter().rev();
        lines
            .find(|l| l.contains(&name) && l.contains(&call))
            .copied()
    };
    let denied = of_push("tool.denied");
    report.check(
        denied.is_some_and(|l| l.contains(REASON)),
        format!("the audit plugin recorded the refusal of {PUSH}, with the reason"),
        format!(
            "of {} audit lines, the tool.denied of {PUSH} is {denied:?} (the coder's folder must list the plugin: CODER_AGENT_DIR=$(sh dev/hooks/make-agent.sh))",
            audit.len()
        ),
    );
    report.check(
        of_push("tool.completed").is_none(),
        format!("the audit plugin saw no tool.completed of {PUSH}"),
        format!("the audit plugin saw {PUSH} complete"),
    );
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn failed(check: impl FnOnce(&mut Report)) -> bool {
        let mut report = Report::default();
        check(&mut report);
        report.failed()
    }

    fn step_event(id: &str, state: &str, words: &str) -> Events {
        let step = json!({"id": id, "state": state, "output": {"text": words}});
        Events(vec![
            json!({"result": {"statusUpdate": {"status": {"message": {"metadata": {uri::STEPS: step}}}}}}),
        ])
    }

    #[test]
    fn only_a_denied_push_passes() {
        let check = |events: Events| failed(|r| check_step(r, &events));
        assert!(!check(step_event("tool:coder-call-4", "failed", REASON)));
        assert!(check(step_event("tool:coder-call-4", "done", REASON)));
        assert!(check(step_event(
            "tool:coder-call-4",
            "failed",
            "no remote"
        )));
        assert!(check(step_event("tool:coder-call-3", "failed", REASON)));
    }

    #[test]
    fn the_audit_line_is_found_in_a_json_log() {
        let line = |name: &str, why: &str| {
            let event = json!({"name": name, "call_id": PUSH, "why": why}).to_string();
            json!({"target": "adam_audit", "message": event}).to_string()
        };
        let check = |logs: String| failed(|r| check_audit(r, &logs));
        assert!(!check(line("tool.denied", REASON)));
        assert!(check(line("tool.denied", "other")));
        assert!(check(String::new()));
        let both = [line("tool.denied", REASON), line("tool.completed", "")].join("\n");
        assert!(check(both));
    }

    #[test]
    fn the_last_report_of_the_step_counts() {
        let events = step_event("tool:coder-call-4", "running", "").and(&step_event(
            "tool:coder-call-4",
            "failed",
            REASON,
        ));
        assert!(!failed(|r| check_step(r, &events)));
    }
}
