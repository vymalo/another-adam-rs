//! `cargo xtask check <job>`: the small checks that guard one rule. Add a variant to `Cmd` and a
//! line to `run`; a check with real code gets its own file next to this one.

mod crate_readmes;
mod dev_stack;
mod log_messages;
mod no_shell;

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
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::NoShell => no_shell::run(),
        Cmd::DevStack => dev_stack::run(),
        Cmd::LogMessages => log_messages::run(),
        Cmd::CrateReadmes => crate_readmes::run(),
    }
}
