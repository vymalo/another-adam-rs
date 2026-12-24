//! The researcher folder (dev/agents/researcher/agent) on the general agent and the scripted model `mock-researcher`
//! (dev/wiremock/mock-openai/mappings/researcher-cards.json): it answers with one A2UI surface beside its words.
//!
//! 0. The service `agent` restarts on a copy of the folder without its `mcp.json`, whose search server is not part of
//!    this stack. The default folder and model are put back at the end.
//! 1. The card is the researcher's and lists A2UI v1.0, `ui-catalog/v2` and `thread-tools/v1`.
//! 2. `[mock:cards]` from a screen on catalog version 9: one `ui` artifact creates a surface under the screen's own
//!    catalog, a Column of a Text, three Cards with https links and a Mermaid graph. The words name the three sources.
//! 3. The same from a screen without `Cards`, and from one without a catalog: the words, and no surface.
//!
//! Variables: `AGENT_URL` or `AGENT_PORT` (8084), `AGENT_TOKEN`, `RESEARCHER_DIR`, `CATALOG_FILE` and `CATALOG_LOCK`,
//! `OLD_CATALOG_FILE` and `OLD_CATALOG_LOCK` (a catalog without Cards), `TIMEOUT` (120), `NO_RESTART` (the agent serves
//! the researcher on `mock-researcher` already).

use anyhow::{Context, Result};
use serde_json::{Value, json};

use super::super::a2a::{
    Agent, COMPLETED, Events, check_card, check_extensions, check_says, check_state, fresh_id,
    message, text, uri,
};
use super::super::folder::{Folder, Restarted, may_restart};
use super::{Catalog, step};
use crate::util::Report;

const QUESTION: &str = "[mock:cards] what is async rust?";

pub fn run(report: &mut Report) -> Result<()> {
    let agent = Agent::general()?;
    let catalog = Catalog::current()?;
    let old = Catalog::named(
        (
            "OLD_CATALOG_FILE",
            "crates/adam-ui/tests/fixtures/checklist-subset-v8.json",
        ),
        (
            "OLD_CATALOG_LOCK",
            "crates/adam-ui/tests/fixtures/checklist-subset-v8.lock.json",
        ),
    )?;
    let folder = Folder::named("RESEARCHER_DIR", "dev/agents/researcher/agent")?;
    let restarted = if may_restart()? {
        step("the researcher folder and the model mock-researcher, in place of the default");
        let copy = folder.copy(|dir| match dir.join("mcp.json") {
            file if file.exists() => std::fs::remove_file(file).context("leave mcp.json out"),
            _ => Ok(()),
        })?;
        let model = [("AGENT_MODEL", "mock-researcher")];
        Some(Restarted::on("agent", "AGENT_FOLDER", copy, &model)?)
    } else {
        None
    };

    step("the card");
    let card = check_card(report, &agent, "Researcher")?;
    check_extensions(
        report,
        &card,
        &[uri::UI_CATALOG, uri::THREAD_TOOLS, uri::A2UI],
    );

    let id = catalog.id();
    let ask = |report: &mut Report, screen: Option<&Catalog>| -> Result<Events> {
        let mut message = message("cards-e2e", QUESTION);
        message["contextId"] = json!(fresh_id("cards-ctx"));
        if let Some(screen) = screen {
            screen.describe(&mut message, id, &screen.lock["digest"], true);
        }
        let events = agent.say(report, &message)?;
        check_state(report, &events, COMPLETED);
        Ok(events)
    };

    step(&format!(
        "a screen on catalog version {}",
        catalog.lock["version"]
    ));
    let events = ask(report, Some(&catalog))?;
    let surfaces = surfaces(&events);
    report.check(
        surfaces.len() == 1,
        "one ui artifact, with an application/a2ui+json part",
        format!("{} such ui artifacts, want 1", surfaces.len()),
    );
    check_surface(report, surfaces.last().copied().unwrap_or(&Value::Null), id);
    let said = events.words(COMPLETED);
    for i in 1..=3 {
        check_says(
            report,
            "the answer",
            &said,
            &format!("https://example.org/mock-search/{i}"),
        );
    }

    for (what, screen) in [("without Cards", Some(&old)), ("without a catalog", None)] {
        step(&format!("a screen {what}"));
        let events = ask(report, screen)?;
        let surfaces = self::surfaces(&events);
        report.check(
            surfaces.is_empty(),
            "no surface was sent",
            format!("a surface was sent to a screen {what}: {surfaces:?}"),
        );
        let said = events.words(COMPLETED);
        check_says(
            report,
            "the answer",
            &said,
            "https://example.org/mock-search/1",
        );
    }
    restarted.map_or(Ok(()), |r| r.put_back(report))
}

/// The A2UI messages of each `ui` artifact.
fn surfaces(events: &Events) -> Vec<&Value> {
    let mut seen = Vec::new();
    let mut surfaces = Vec::new();
    for artifact in events.artifacts().filter(|a| a["name"] == "ui") {
        let parts = artifact["parts"].as_array().into_iter().flatten();
        let id = &artifact["artifactId"];
        let mut a2ui = parts.filter(|p| p["mediaType"] == "application/a2ui+json");
        if let Some(part) = a2ui.next()
            && !seen.contains(&id)
        {
            seen.push(id);
            surfaces.push(&part["data"]);
        }
    }
    surfaces
}

fn check_surface(report: &mut Report, surface: &Value, catalog_id: &Value) {
    let got = &surface[0]["createSurface"]["catalogId"];
    report.check(
        got == catalog_id && got.is_string(),
        format!("createSurface names the screen's catalog, {catalog_id}"),
        format!("createSurface names {got}, want {catalog_id}"),
    );
    let components = surface[1]["updateComponents"]["components"].as_array();
    let components: Vec<_> = components.into_iter().flatten().collect();
    let kinds: Vec<_> = components.iter().map(|c| text(&c["component"])).collect();
    report.check(
        kinds == ["Column", "Text", "Cards", "Mermaid"],
        "the surface is a Column of a Text, Cards and a Mermaid",
        format!("the surface is {kinds:?}, want Column, Text, Cards, Mermaid"),
    );
    let member = |kind: &str, name: &str| {
        let found = components.iter().find(|c| c["component"] == kind);
        found.map_or(Value::Null, |c| c[name].clone())
    };
    let cards = member("Cards", "cards");
    let linked = |card: &Value| text(&card["url"]).starts_with("https://");
    report.check(
        cards
            .as_array()
            .is_some_and(|c| c.len() == 3 && c.iter().all(linked)),
        "the Cards holds three cards, each with an https link",
        format!("the Cards is not three cards with https links: {cards}"),
    );
    let code = member("Mermaid", "code");
    report.check(
        text(&code).starts_with("graph TD"),
        "the Mermaid is a graph TD",
        format!("the Mermaid is not a graph TD: {code}"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface() -> Value {
        let card = json!({"url": "https://example.org/1"});
        json!([{"createSurface": {"catalogId": "c"}}, {"updateComponents": {"components": [
            {"component": "Column"}, {"component": "Text"}, {"component": "Cards", "cards": [card, card, card]},
            {"component": "Mermaid", "code": "graph TD; a-->b"}]}}])
    }

    fn passes(surface: &Value) -> bool {
        let mut report = Report::default();
        check_surface(&mut report, surface, &json!("c"));
        !report.failed()
    }

    #[test]
    fn a_surface_needs_its_catalog_cards_and_graph() {
        assert!(passes(&surface()));
        assert!(!passes(&Value::Null));
        let of = |edit: fn(&mut Value)| {
            let mut surface = surface();
            edit(&mut surface);
            passes(&surface)
        };
        assert!(!of(|s| s[0]["createSurface"]["catalogId"] = json!("d")));
        assert!(!of(
            |s| s[1]["updateComponents"]["components"][2]["cards"][1]["url"] = json!("http://x")
        ));
        assert!(!of(
            |s| s[1]["updateComponents"]["components"][3]["code"] = json!("pie")
        ));
        assert!(!of(
            |s| s[1]["updateComponents"]["components"][0]["component"] = json!("Row")
        ));
    }

    #[test]
    fn an_artifact_sent_twice_is_one() {
        let ui = json!({"name": "ui", "artifactId": "a", "parts": [{"mediaType": "application/a2ui+json", "data": [1]}]});
        let event = json!({"result": {"artifactUpdate": {"artifact": ui}}});
        assert_eq!(surfaces(&Events(vec![event.clone(), event])).len(), 1);
    }
}
