//! `cargo xtask check <job>`: the small checks that guard one rule. Add a variant to `Cmd` and a
//! line to `run`; a check with real code gets its own file next to this one.

mod no_shell;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// No bash script that tools/xtask/shell.allow does not list; no listed script that is gone
    NoShell,
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::NoShell => no_shell::run(),
    }
}
