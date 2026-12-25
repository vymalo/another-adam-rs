//! `cargo xtask dev e2e <scenario>`: the end-to-end scenarios of the dev stack, one module each. A scenario talks to an
//! agent over A2A as a client does, reads what the mocks and the git server saw, and prints an ok or a FAIL line per
//! check. The header of its module says what it proves and which variables it reads.
//!
//! The ports and addresses come from the variables compose.yaml reads. `TIMEOUT` is the seconds to wait for one task to
//! stop. `NO_RESTART=1` leaves out the steps that restart a service with docker compose.

mod agent;
mod cards;
mod choices;
mod chunks;
mod coder;
mod greeting;
mod hooks;
mod painter;
mod promotion;
mod resume;
mod uploads;

pub use promotion::wait_for_card;

use anyhow::Result;
use clap::ValueEnum;
use serde_json::{Value, json};

use super::a2a::uri;
use crate::util::{Report, env_or, root};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Scenario {
    /// The general agent answers "hi" in role, and an edited folder changes the answer
    Agent,
    /// The researcher answers with source cards and a graph on a screen that draws them
    Cards,
    /// The coder asks three questions as one set and goes on with the answers
    Choices,
    /// A task becomes a branch and one pull request (SCENARIO, ANSWER and GITHUB_AUTH pick the variant)
    Coder,
    /// "Hi" gets the coder's greeting, and an edited folder changes it
    Greeting,
    /// A hook program of the deployment denies the push (needs dev/compose.hooks.yaml)
    Hooks,
    /// The painter shares a picture an image MCP server drew
    Painter,
    /// A promotion pass judged by a delegate (needs cargo, and no stack)
    Promotion,
    /// A fresh coder is ready, and claims a waiting run, under the ceilings
    Resume,
    /// A file over the inline cap goes to the bucket by reference
    Uploads,
}

pub fn run(scenario: Scenario) -> Result<()> {
    let mut report = Report::default();
    let r = &mut report;
    match scenario {
        Scenario::Agent => agent::run(r),
        Scenario::Cards => cards::run(r),
        Scenario::Choices => choices::run(r),
        Scenario::Coder => coder::run(r),
        Scenario::Greeting => greeting::run(r),
        Scenario::Hooks => hooks::run(r),
        Scenario::Painter => painter::run(r),
        Scenario::Promotion => promotion::run(r),
        Scenario::Resume => resume::run(r),
        Scenario::Uploads => uploads::run(r),
    }?;
    let name = scenario.to_possible_value().expect("no scenario is hidden");
    report.verdict(&format!("{} e2e", name.get_name()))
}

fn step(what: &str) {
    println!("== {what}");
}

/// The UI catalog of a screen, as the orchestrator tells an agent about it.
struct Catalog {
    document: Value,
    lock: Value,
}

impl Catalog {
    /// A `ui-catalog/v2` document and its `{version, digest}`, in the files these variables name.
    fn named(file: (&str, &str), lock: (&str, &str)) -> Result<Self> {
        let read = |(var, default): (&str, &str)| -> Result<Value> {
            let path = root().join(env_or(var, default));
            let text = std::fs::read_to_string(&path)
                .map_err(|e| anyhow::anyhow!("read {}: {e}", path.display()))?;
            Ok(serde_json::from_str(&text)?)
        };
        Ok(Self {
            document: read(file)?,
            lock: read(lock)?,
        })
    }

    /// The catalog most of the scenarios use.
    fn current() -> Result<Self> {
        const FIXTURES: [&str; 2] = [
            "crates/adam-ui/tests/fixtures/catalog-v9.json",
            "crates/adam-ui/tests/fixtures/catalog-v9.lock.json",
        ];
        Self::named(("CATALOG_FILE", FIXTURES[0]), ("CATALOG_LOCK", FIXTURES[1]))
    }

    fn id(&self) -> &Value {
        &self.document["catalogId"]
    }

    /// Adds to a message that the person's screen draws `id`, with the whole catalog or with its digest alone.
    fn describe(&self, message: &mut Value, id: &Value, digest: &Value, inline: bool) {
        let mut capabilities = json!({"supportedCatalogIds": [id]});
        if inline {
            capabilities["inlineCatalogs"] = json!([self.document]);
        }
        message["extensions"] = json!([uri::A2UI, uri::UI_CATALOG]);
        message["metadata"] = json!({
            uri::UI_CATALOG: {"catalogId": id, "version": self.lock["version"], "digest": digest, "inline": inline},
            "a2uiRendererCapabilities": {"1.0": capabilities},
        });
    }
}
