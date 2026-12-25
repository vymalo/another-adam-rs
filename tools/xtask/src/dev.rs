//! `cargo xtask dev <job>`: what drives the dev stack of compose.yaml. Add a variant to `Cmd` and a line to `run`; a job
//! with real code gets its own file under `dev/`. They need curl, and most need the stack:
//! `docker compose --profile app up -d --build --wait`.

mod a2a;
mod chat;
mod e2e;
mod folder;
mod gateway_usage;
mod journal;
mod live_probe;
mod p2_measure;
mod usage;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// Chat with an agent from the terminal, or send it one message (TOKEN and TIMEOUT say how)
    Chat {
        /// Where it listens. The default is the Assistant of the stack; Adam, the coder, is at http://127.0.0.1:8080
        url: Option<String>,
        /// Send this one message, print the answer and leave
        text: Option<String>,
    },
    /// One scenario against the running stack: an ok or a FAIL line per check
    E2e {
        #[arg(value_enum)]
        scenario: e2e::Scenario,
    },
    /// What adam reports for each model call, beside what the model gateway reports (GATEWAY_URL, GATEWAY_KEY, MODEL)
    GatewayUsage,
    /// Each model wire against a real model, from PROBE_* variables: a text, a tool and an image turn
    LiveProbe,
    /// What a run of 50 commits writes to the databases of ADAM_TEST_POSTGRES_URL and ADAM_TEST_MONGODB_URI
    P2Measure {
        #[arg(value_enum, default_value = "both")]
        store: p2_measure::Stores,
    },
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Chat { url, text } => chat::run(url, text),
        Cmd::E2e { scenario } => e2e::run(scenario),
        Cmd::GatewayUsage => gateway_usage::run(),
        Cmd::LiveProbe => live_probe::run(),
        Cmd::P2Measure { store } => p2_measure::run(store),
    }
}
