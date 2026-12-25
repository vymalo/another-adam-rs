//! The painter folder (dev/agents/painter/agent) on the general agent and the scripted model `mock-painter`
//! (dev/wiremock/mock-openai/mappings/painter-script.json). Its `mcp.json` names an image MCP server, `mock-image-mcp`.
//!
//! 0. The service `agent` restarts on a copy of the folder, with plain http to the image server allowed. The default is
//!    put back at the end.
//! 1. The card is the painter's and lists the image server's prompt as the command `images__scene`.
//! 2. `[mock:paint] a red dot`: the model draws only if the image server's instructions are in its prompt (ADR 0044), so
//!    a shared `image/png` file whose name is in the words proves that they were, and that the call went to the server.
//! 3. `/images__scene a red dot`: the server's prompt is expanded when the message arrives. Without that, the model
//!    would read plain text and draw nothing.
//!
//! Variables: `AGENT_URL` or `AGENT_PORT` (8084), `AGENT_TOKEN`, `PAINTER_DIR`, `FILE_NAME` (the name of the picture, with
//! the first 8 hex digits of its SHA-256), `TIMEOUT` (120), `NO_RESTART` (the agent serves the painter already).

use anyhow::Result;
use serde_json::json;

use super::super::a2a::{
    Agent, COMPLETED, Events, check_card, check_says, check_state, extension, fresh_id, message,
    text, uri,
};
use super::super::folder::{Folder, Restarted, may_restart};
use super::step;
use crate::afterwards::up;
use crate::util::{Report, env_or};

pub fn run(report: &mut Report) -> Result<()> {
    let agent = Agent::general()?;
    let folder = Folder::named("PAINTER_DIR", "dev/agents/painter/agent")?;
    let file_name = env_or("FILE_NAME", "draw-b1ff9c8e.png");
    let restarted = if may_restart()? {
        step("the painter folder and the model mock-painter, in place of the default");
        up("mock-image-mcp", &[])?;
        let copy = folder.copy(|_| Ok(()))?;
        let vars = [
            ("AGENT_MODEL", "mock-painter"),
            ("AGENT_MCP_ALLOW_INSECURE", "true"),
        ];
        Some(Restarted::on("agent", "AGENT_FOLDER", copy, &vars)?)
    } else {
        None
    };

    step("the card");
    let card = check_card(report, &agent, "Painter")?;
    let commands = extension(&card, uri::COMMANDS).map(|e| &e["params"]["commands"]);
    let mut commands = commands.and_then(|c| c.as_array()).into_iter().flatten();
    let hint = commands
        .find(|c| c["name"] == "images__scene")
        .map(|c| text(&c["argumentHint"]));
    report.check(
        hint == Some("<subject>"),
        "the card lists the prompt of the image server as the command images__scene (<subject>)",
        format!("the card's command images__scene has the hint {hint:?}, want <subject>"),
    );

    for text in ["[mock:paint] a red dot", "/images__scene a red dot"] {
        step(text);
        let mut message = message("painter-e2e", text);
        message["contextId"] = json!(fresh_id("painter-ctx"));
        let events = agent.say(report, &message)?;
        check_picture(report, &events, &file_name);
    }
    restarted.map_or(Ok(()), |r| r.put_back(report))
}

/// The task drew the picture, shared it as one file and says its name.
fn check_picture(report: &mut Report, events: &Events, file_name: &str) {
    check_state(report, events, COMPLETED);
    let parts = events
        .artifacts()
        .filter_map(|a| a["parts"].as_array())
        .flatten();
    let images: Vec<_> = parts.filter(|p| p["mediaType"] == "image/png").collect();
    let mut names: Vec<_> = images.iter().map(|p| text(&p["filename"])).collect();
    names.dedup();
    report.check(
        names == [file_name],
        format!("one image/png file was shared, named {file_name}"),
        format!("the shared image files are {names:?}, want {file_name}"),
    );
    let has_bytes = |member: &str| images.iter().any(|p| !text(&p[member]).is_empty());
    report.check(
        has_bytes("raw") || has_bytes("url"),
        "the image part carries the bytes",
        "the image part carries no bytes",
    );
    check_says(report, "the answer", &events.words(COMPLETED), file_name);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passes(name: &str, raw: &str, words: &str) -> bool {
        let part = json!({"mediaType": "image/png", "filename": name, "raw": raw});
        let events = Events(vec![
            json!({"result": {"artifactUpdate": {"artifact": {"parts": [part]}}}}),
            json!({"result": {"statusUpdate": {"status": {"state": COMPLETED, "message": {"parts": [{"text": words}]}}}}}),
        ]);
        let mut report = Report::default();
        check_picture(&mut report, &events, "a.png");
        !report.failed()
    }

    #[test]
    fn a_picture_needs_its_name_its_bytes_and_a_word_of_it() {
        assert!(passes("a.png", "aGk=", "see a.png"));
        assert!(!passes("b.png", "aGk=", "see a.png"));
        assert!(!passes("a.png", "", "see a.png"));
        assert!(!passes("a.png", "aGk=", "done"));
    }
}
