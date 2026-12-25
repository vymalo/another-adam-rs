//! The coder asks a set of questions (`questions/v1`) and takes the answers. Its model reads
//! dev/wiremock/mock-openai/mappings/coder-choices.json; no repository is needed.
//!
//! 1. The card lists `questions/v1`, A2UI v1.0 (taking the catalog inline), `ui-catalog/v2` and `thread-tools/v1`.
//! 2. `[mock:choices]` ends INPUT_REQUIRED with the questions as numbered lines, and beside them one set of three (db,
//!    auth, deploy) in a part of `application/vnd.vymalo.questions+json`.
//! 3. The answers go back as a data part on the same task, and the coder's next words name them. The mock says those only
//!    when the tool result it was given holds the choice.
//! 4. The same from a screen whose catalog the coder does not hold and cannot read: the set needs no catalog.
//!
//! Variables: `CODER_URL` or `CODER_PORT` (8080), `CODER_TOKEN`, `CATALOG_FILE`, `CATALOG_LOCK`, `TIMEOUT` (120).

use anyhow::Result;
use serde_json::{Value, json};

use super::super::a2a::{
    Agent, COMPLETED, Events, INPUT_REQUIRED, add_part, check_extensions, check_says, check_state,
    extension, fresh_id, message, text, uri, words_of,
};
use super::{Catalog, step};
use crate::util::Report;

pub fn run(report: &mut Report) -> Result<()> {
    let coder = Agent::coder(120)?;
    let catalog = Catalog::current()?;

    step("the card");
    let card = coder.card()?.json();
    let uris = [
        uri::QUESTIONS,
        uri::UI_CATALOG,
        uri::THREAD_TOOLS,
        uri::A2UI,
    ];
    check_extensions(report, &card, &uris);
    let inline = extension(&card, uri::A2UI).map(|e| &e["params"]["acceptsInlineCatalogs"]);
    report.check(
        inline == Some(&json!(true)),
        "the A2UI entry accepts inline catalogs",
        "the A2UI entry does not say acceptsInlineCatalogs: true",
    );

    let ask = |report: &mut Report, digest: &Value, inline: bool| -> Result<Events> {
        let mut message = message("choices-e2e", "[mock:choices] set up the project");
        message["contextId"] = json!(fresh_id("choices-ctx"));
        catalog.describe(&mut message, catalog.id(), digest, inline);
        let events = coder.say(report, &message)?;
        check_state(report, &events, INPUT_REQUIRED);
        check_questions(
            report,
            events.status_in(INPUT_REQUIRED).unwrap_or(&Value::Null),
        );
        Ok(events)
    };

    step("three questions at once, with the catalog inline");
    let events = ask(report, &catalog.lock["digest"], true)?;
    let status = events.status_in(INPUT_REQUIRED);
    let ask_id = status
        .and_then(question_set)
        .map_or(&Value::Null, |set| &set["askId"]);

    step("the answers, as one data part");
    let mut answer = message("choices-e2e-answer", "Postgres, Keycloak and Compose");
    answer["taskId"] = json!(events.task_id()?);
    answer["contextId"] = json!(events.context_id());
    let choices = [("db", "pg"), ("auth", "keycloak"), ("deploy", "compose")];
    add_part(&mut answer, answer_part(ask_id, &choices));
    let events = coder.say(report, &answer)?;
    check_state(report, &events, COMPLETED);
    let want = "Going with Postgres, Keycloak and Compose.";
    check_says(report, "the coder", &events.words(COMPLETED), want);

    step("a screen on a catalog the coder does not hold");
    let unknown = json!(format!("sha256:{}", "0".repeat(64)));
    ask(report, &unknown, false).map(drop)
}

/// The answers to the set `ask_id`, as a screen sends them.
pub fn answer_part(ask_id: &Value, choices: &[(&str, &str)]) -> Value {
    let choice = |(id, value): &(&str, &str)| json!({"id": id, "choices": [value]});
    let answers: Vec<_> = choices.iter().map(choice).collect();
    json!({
        "data": {"askId": ask_id, "answers": answers},
        "mediaType": "application/vnd.vymalo.questions-answer+json",
    })
}

fn question_set(status: &Value) -> Option<&Value> {
    let mut parts = status["message"]["parts"].as_array()?.iter();
    let set = parts.find(|p| p["mediaType"] == "application/vnd.vymalo.questions+json")?;
    Some(&set["data"])
}

/// The questions are lines of text with their options, and one set of three beside them.
fn check_questions(report: &mut Report, status: &Value) {
    let said = words_of(status);
    let wants = [
        "Before I start",
        "1. Which database?",
        "Postgres",
        "SQLite",
        "2. Which login?",
        "3. Where does it run?",
    ];
    let mut rest = said.as_str();
    let in_order = wants.iter().all(|want| match rest.split_once(want) {
        Some((_, after)) => {
            rest = after;
            true
        }
        None => false,
    });
    report.check(
        in_order && said.starts_with(wants[0]),
        "the text is the questions as numbered lines, with their options",
        format!("the text is '{said}'"),
    );
    let set = question_set(status).unwrap_or(&Value::Null);
    let questions = set["questions"].as_array().into_iter().flatten();
    let ids: Vec<_> = questions.map(|q| text(&q["id"])).collect();
    report.check(
        set["v"].as_f64() == Some(1.0)
            && ids == ["db", "auth", "deploy"]
            && text(&set["askId"]).starts_with("ask-"),
        "beside it is one set of three questions (db, auth, deploy)",
        format!("the set is not one of db, auth, deploy: {set}"),
    );
    let parts = status["message"]["parts"].as_array().map_or(0, Vec::len);
    report.check(
        parts == 2,
        "the status is the text and the set",
        format!("the status has {parts} parts, want 2"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passes(words: &str, ids: [&str; 3]) -> bool {
        let questions = ids.map(|id| json!({"id": id}));
        let status = json!({"message": {"parts": [{"text": words}, {
            "mediaType": "application/vnd.vymalo.questions+json",
            "data": {"v": 1, "askId": "ask-1", "questions": questions}}]}});
        let mut report = Report::default();
        check_questions(&mut report, &status);
        !report.failed()
    }

    #[test]
    fn the_questions_need_their_order_their_options_and_their_set() {
        let good = "Before I start:\n1. Which database? Postgres, SQLite\n2. Which login?\n3. Where does it run?";
        assert!(passes(good, ["db", "auth", "deploy"]));
        assert!(!passes(good, ["auth", "db", "deploy"]));
        assert!(!passes(
            &good.replace("SQLite", "x"),
            ["db", "auth", "deploy"]
        ));
        assert!(!passes(&good.replace("1. ", ""), ["db", "auth", "deploy"]));
    }
}
