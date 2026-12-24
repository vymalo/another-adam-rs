//! `cargo xtask <group> <job>`: the one entry point for people and CI.
//!
//! Each group is a module that owns its own subcommand enum, so porting a script means adding a
//! variant in that group's file (and its own file under the group's folder when it is long), and
//! nothing here. See docs/how-to/run-the-checks.md.

mod afterwards;
mod bench;
mod chart;
mod check;
mod ci;
mod cluster;
mod dev;
mod image;
mod release;
mod util;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "xtask",
    about = "The repository's checks and tools (docs/how-to/run-the-checks.md)",
    version
)]
struct Cli {
    #[command(subcommand)]
    group: Group,
}

#[derive(Subcommand)]
enum Group {
    /// Puts right what a job leaves, also when the job is killed (a job starts it, never a person)
    #[command(hide = true)]
    Afterwards,
    /// The benchmark harness of bench/
    Bench {
        #[command(subcommand)]
        job: bench::Cmd,
    },
    /// The coder's Helm chart: its render checks, its goldens, the image tag
    Chart {
        #[command(subcommand)]
        job: chart::Cmd,
    },
    /// Small checks that guard one rule
    Check {
        #[command(subcommand)]
        job: check::Cmd,
    },
    /// The jobs CI runs that are more than one rule: rustdoc, dashboards, the image scan, the pooler test
    Ci {
        #[command(subcommand)]
        job: ci::Cmd,
    },
    /// Tests against a kind cluster: run pods, the cache's isolation, a person's mirrors, git's ways in
    Cluster {
        #[command(subcommand)]
        job: cluster::Cmd,
    },
    /// The dev stack: its end-to-end scenarios, a chat in the terminal, probes and measurements
    Dev {
        #[command(subcommand)]
        job: dev::Cmd,
    },
    /// Smoke tests of a built image (they need docker)
    Image {
        #[command(subcommand)]
        job: image::Cmd,
    },
    /// What a release does: sync the lockfiles and goldens, read a registry digest, smoke-test Homebrew
    Release {
        #[command(subcommand)]
        job: release::Cmd,
    },
}

fn main() {
    let cli = Cli::parse();
    let result = match cli.group {
        Group::Afterwards => afterwards::run(),
        Group::Bench { job } => bench::run(job),
        Group::Chart { job } => chart::run(job),
        Group::Check { job } => check::run(job),
        Group::Ci { job } => ci::run(job),
        Group::Cluster { job } => cluster::run(job),
        Group::Dev { job } => dev::run(job),
        Group::Image { job } => image::run(job),
        Group::Release { job } => release::run(job),
    };
    if let Err(err) = result {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    #[test]
    fn the_command_line_is_well_formed() {
        super::Cli::command().debug_assert();
    }
}
