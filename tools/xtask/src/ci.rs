//! `cargo xtask ci <job>`: the CI jobs that are more than one rule. A workflow runs the command and
//! nothing else, so a person runs the same thing.

mod dashboards;
mod macos_test;
mod pooler;
mod rustdoc;
mod scan_image;
mod scenarios;
mod stronger;
mod windows_test;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// Broken or redundant intra-doc links, built twice: with every feature on and with the default features
    Rustdoc,
    /// Regenerate every dashboard of deploy/dashboards from its script; with --check, fail on a difference
    Dashboards {
        /// Also fail when the committed JSON differs from the regenerated one, or a new file is untracked
        #[arg(long)]
        check: bool,
    },
    /// Trivy on an image saved with `docker save` (IMAGE.tar) or on a reference: a fixable HIGH or CRITICAL finding fails
    ScanImage {
        /// IMAGE.tar, or a reference Trivy can pull anonymously
        target: String,
    },
    /// The Postgres store behind PgBouncer in transaction mode (ADR 0092): starts PgBouncer, runs the pooler test
    Pooler,
    /// The property and race suites of every store crate, behind the `stronger` feature (ADR 0095, T5)
    Stronger(stronger::Opts),
    /// The Gherkin scenarios of adam-scenarios, one nextest test each
    Scenarios,
    /// The tests that run on a Mac: the limits and the sandbox of a command; run it there
    MacosTest,
    /// The tests that run on a Windows runner (ADR 0114); run it there
    WindowsTest,
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Rustdoc => rustdoc::run(),
        Cmd::Dashboards { check } => dashboards::run(check),
        Cmd::ScanImage { target } => scan_image::run(&target),
        Cmd::Pooler => pooler::run(),
        Cmd::Stronger(opts) => stronger::run(opts),
        Cmd::Scenarios => scenarios::run(),
        Cmd::MacosTest => macos_test::run(),
        Cmd::WindowsTest => windows_test::run(),
    }
}
