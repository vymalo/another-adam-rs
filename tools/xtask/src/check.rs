//! `cargo xtask check <job>`: the small checks that guard one rule. Add a variant to `Cmd` and a
//! line to `run`; a check with real code gets its own file next to this one.

mod crate_readmes;
mod dev_stack;
mod gate_job;
mod log_messages;
mod no_shell;
mod postgres_pin;
mod versions;
mod workflow_pins;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// No bash script that tools/xtask/shell.allow does not list; no listed script that is gone
    NoShell,
    /// ADR 0052: the dev stack and CI carry no container engine and none of the four removed e2e scenarios
    DevStack,
    /// Every tracing message is static: a value goes in a field, where the logs allowlist decides
    LogMessages,
    /// Every crate under crates/ and bin/ has a README.md
    CrateReadmes,
    /// Every workflow action pin is at or above its recorded major, and mise.toml agrees with the workflows
    WorkflowPins,
    /// The release's version lines are marked for release-please and agree (ADR 0084); with a tag, every line is that version
    Versions {
        /// A release tag, `vX.Y.Z`
        tag: Option<String>,
    },
    /// The coder.yml job that release.yml waits for exists
    GateJob,
    /// Every postgres image of the workflows and compose.yaml is the same pinned one
    PostgresPin,
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::NoShell => no_shell::run(),
        Cmd::DevStack => dev_stack::run(),
        Cmd::LogMessages => log_messages::run(),
        Cmd::CrateReadmes => crate_readmes::run(),
        Cmd::WorkflowPins => workflow_pins::run(),
        Cmd::Versions { tag } => versions::run(tag),
        Cmd::GateJob => gate_job::run(),
        Cmd::PostgresPin => postgres_pin::run(),
    }
}
