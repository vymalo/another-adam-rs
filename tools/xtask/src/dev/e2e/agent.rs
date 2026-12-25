//! The general agent (`adam-agent`, service `agent`) against the mocks. Its model, `mock-assistant`
//! (dev/wiremock/mock-openai/mappings/agent-script.json), greets from the first two lines of the agent's instructions.
//!
//! 1. The card is public and is the folder's, and a call without the token is refused.
//! 2. "hi" ends COMPLETED (a chat agent answers, it does not wait) with the name and the summary of the folder the stack
//!    mounts. No tool ran.
//! 3. The service restarts on a copy of the folder with another persona, and the card and "hi" say the new words: the
//!    same image, no rebuild. Then the default folder is put back.
//!
//! Variables: `AGENT_URL` or `AGENT_PORT` (8084), `AGENT_TOKEN`, `AGENT_DIR` (the folder the stack mounts), `AGENT_FOLDER`
//! (what the caller started the stack with), `TIMEOUT` (120), `NO_RESTART`.

use anyhow::{Context, Result};

use super::super::a2a::{Agent, COMPLETED, check_card, check_says, check_state, message};
use super::super::folder::{Folder, Persona, Restarted, may_restart};
use super::step;
use crate::util::Report;

pub fn run(report: &mut Report) -> Result<()> {
    let restart = may_restart()?;
    let agent = Agent::general()?;
    let folder = Folder::named("AGENT_DIR", "dev/agents/assistant/agent")?;
    let persona = folder.persona()?;

    step(&format!(
        "the card of {}, and a call without a token",
        persona.name
    ));
    let card = check_card(report, &agent, &persona.name)?;
    let skills = card["skills"].as_array();
    report.check(
        skills.is_some_and(|all| all.iter().any(|s| s["id"] == "conversation")),
        "the agent card lists the conversation skill",
        "the agent card lacks the conversation skill",
    );
    let code = agent.code_without_token()?;
    report.check(
        code == 401,
        "a call without a token is 401",
        format!("a call without a token is {code}, want 401"),
    );

    step("\"hi\" is answered in role");
    greets(report, &agent, &persona)?;

    if !restart {
        return Ok(());
    }
    step("a copy of the folder with another persona, in its place");
    let cody = Persona {
        name: "Cody".into(),
        summary: "I only fix typos".into(),
    };
    let edited = persona.replace(&folder.instructions()?, &cody);
    let copy = folder.copy(|dir| {
        std::fs::write(dir.join("instructions.md"), edited).context("edit the instructions")
    })?;
    let restarted = Restarted::on("agent", "AGENT_FOLDER", copy, &[])?;
    check_card(report, &agent, &cody.name)?;
    greets(report, &agent, &cody)?;
    restarted.put_back(report)?;
    check_card(report, &agent, &persona.name)?;
    greets(report, &agent, &persona)
}

/// "hi" gets the greeting of this persona.
fn greets(report: &mut Report, agent: &Agent, persona: &Persona) -> Result<()> {
    let events = agent.say(report, &message("agent-e2e", "hi"))?;
    check_state(report, &events, COMPLETED);
    let said = events.words(COMPLETED);
    check_says(
        report,
        "the answer",
        &said,
        &format!("I'm {}", persona.name),
    );
    check_says(report, "the answer", &said, &persona.summary);
    let names = events.artifact_names();
    report.check(
        names.is_empty(),
        "no tool ran: no artifact",
        format!("a greeting produced artifacts: {names:?}"),
    );
    Ok(())
}
