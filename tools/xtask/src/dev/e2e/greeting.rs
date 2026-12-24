//! The coder's name, its greeting and its mounted folder. Its model, `mock-coder`
//! (dev/wiremock/mock-openai/mappings/coder-script.json), greets from the first two lines of the coder's instructions.
//!
//! 1. "Hi" ends INPUT_REQUIRED: the coder waits for the person, with a greeting that says the name and the summary of the
//!    folder the stack mounts. No tool ran. The greeting came as it was written (`text-stream/v1`), and its one model
//!    call was reported once (`usage/v1`) with the tokens of the mapping, which are also the task's totals.
//! 2. An answer on the same task names a repository: the run goes on, to a branch and a pull request.
//! 3. The service restarts on a copy of the folder with another name, and "Hi" says it: the same image, no rebuild. Then
//!    the default folder is put back.
//!
//! Variables: `CODER_URL` or `CODER_PORT` (8080), `CODER_TOKEN`, `AGENT_DIR` (the folder the stack mounts),
//! `CODER_AGENT_DIR` (what the caller started the stack with), `TIMEOUT` (300), `NO_RESTART`.

use anyhow::{Context, Result};
use serde_json::{Value, json};

use super::super::a2a::{
    Agent, COMPLETED, Events, INPUT_REQUIRED, check_says, check_state, message, uri,
};
use super::super::folder::{Folder, Persona, Restarted, may_restart};
use super::{chunks, step};
use crate::util::Report;

pub fn run(report: &mut Report) -> Result<()> {
    let restart = may_restart()?;
    let coder = Agent::coder(300)?.activating(&[uri::TEXT_STREAM, uri::USAGE]);
    let folder = Folder::named("AGENT_DIR", "crates/adam-coder/agent")?;
    let persona = folder.persona()?;

    step(&format!("\"Hi\" gets a greeting from {}", persona.name));
    let greeting = greets(report, &coder, &persona)?;

    step("the same task goes on when a repository is named");
    let text = "In http://git-server:8080/local/sandbox.git (base branch main), add hello.txt containing hello.";
    let mut answer = message("greeting-e2e", text);
    answer["taskId"] = json!(greeting.task_id()?);
    answer["contextId"] = json!(greeting.context_id());
    let events = coder.say(report, &answer)?;
    check_state(report, &events, COMPLETED);
    let names = events.artifact_names();
    for want in ["branch", "pull_request"] {
        report.check(
            names.contains(&want),
            format!("the {want} artifact is there"),
            format!("no {want} artifact (artifacts: {names:?})"),
        );
    }

    if !restart {
        return Ok(());
    }
    step("a copy of the folder with another name, in its place");
    let cody = Persona {
        name: "Cody".into(),
        ..persona.clone()
    };
    let edited = persona.replace(&folder.instructions()?, &cody);
    let copy = folder.copy(|dir| {
        std::fs::write(dir.join("instructions.md"), edited).context("edit the instructions")
    })?;
    let restarted = Restarted::on("coder", "CODER_AGENT_DIR", copy, &[])?;
    greets(report, &coder, &cody)?;
    restarted.put_back(report)?;
    greets(report, &coder, &persona).map(drop)
}

/// "Hi" gets the greeting of this persona.
fn greets(report: &mut Report, coder: &Agent, persona: &Persona) -> Result<Events> {
    let events = coder.say(report, &message("greeting-e2e", "Hi"))?;
    check_state(report, &events, INPUT_REQUIRED);
    let said = events.words(INPUT_REQUIRED);
    for want in [
        &format!("I'm {}", persona.name),
        &persona.summary,
        "What can I help with",
    ] {
        check_says(report, "the greeting", &said, want);
    }
    let names = events.artifact_names();
    report.check(
        names.is_empty(),
        "no tool ran: no artifact",
        format!("a greeting produced artifacts: {names:?}"),
    );
    chunks::check(report, &events, INPUT_REQUIRED);

    let usage = events.reports(uri::USAGE);
    let shown = json!(usage);
    report.check(
        matches!(usage[..], [(update, call)] if is_the_greetings(call)
            && update["status"]["state"] == "TASK_STATE_WORKING" && update["status"]["message"].is_null()),
        "its one model call was reported once, on a working status with no message, with its tokens",
        format!("the usage reports are not the greeting's one call: {shown}"),
    );
    let request = json!({"jsonrpc": "2.0", "id": "t", "method": "GetTask", "params": {"id": events.task_id()?}});
    let task = coder.call(&request)?.json();
    let totals = &task["result"]["metadata"][uri::USAGE]["totals"];
    report.check(
        totals
            .as_array()
            .is_some_and(|t| t.len() == 1 && has_tokens(&t[0])),
        "the task's totals are the greeting's tokens",
        format!("the task's totals are not the greeting's tokens: {totals}"),
    );
    Ok(events)
}

/// The tokens the mapping of the greeting says. A number of metadata is a float: 100.0 is 100.
fn has_tokens(usage: &Value) -> bool {
    let tokens = [
        ("inputTokens", 100.0),
        ("outputTokens", 20.0),
        ("totalTokens", 120.0),
        ("cachedInputTokens", 64.0),
        ("reasoningTokens", 5.0),
    ];
    usage["provider"] == "openai"
        && usage["model"] == "mock-coder"
        && tokens
            .iter()
            .all(|(name, n)| usage[*name].as_f64() == Some(*n))
}

/// The report of that call: also the window of compose.yaml (`DEFAULT_MODEL_CONTEXT_WINDOW`), a call id and no step.
fn is_the_greetings(call: &Value) -> bool {
    has_tokens(call)
        && call["contextWindow"].as_f64() == Some(131_072.0)
        && call["stepId"].is_null()
        && call["call"].as_str().is_some_and(|id| !id.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_needs_every_token_the_window_and_a_call() {
        let good = json!({"provider": "openai", "model": "mock-coder", "inputTokens": 100.0, "outputTokens": 20,
            "totalTokens": 120, "cachedInputTokens": 64, "reasoningTokens": 5, "contextWindow": 131072.0, "call": "c"});
        assert!(is_the_greetings(&good));
        for name in good.as_object().unwrap().keys() {
            let mut bad = good.clone();
            bad[name] = json!(null);
            assert!(!is_the_greetings(&bad), "without {name}");
        }
    }
}
