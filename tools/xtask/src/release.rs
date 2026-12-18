//! `cargo xtask release <job>`: what a release does that is more than one rule. The workflows
//! (`release.yml`, `release-please.yml`) run the command and nothing else, so a person runs the same
//! thing.

mod homebrew_smoke;
mod registry_digest;
mod sync;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// What a release moves that cannot carry a release-please mark: every tracked Cargo.lock, and the chart's goldens (ADR 0084)
    Sync,
    /// The digest a ghcr.io reference resolves to, read without pulling. Exit 0 and the digest; 3 for no such tag or package; 1 otherwise
    RegistryDigest {
        /// ghcr.io/OWNER/NAME
        reference: String,
        /// A tag or a version
        tag: String,
    },
    /// Install adam-agent through Homebrew from a formula built out of a published release's checksums, and run it
    HomebrewSmoke {
        /// The release's version, X.Y.Z
        version: String,
        /// The release's SHA256SUMS file
        sums: String,
        /// The Cargo.toml the formula's metadata is read from
        cargo_toml: String,
    },
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Sync => sync::run(),
        Cmd::RegistryDigest { reference, tag } => registry_digest::run(&reference, &tag),
        Cmd::HomebrewSmoke {
            version,
            sums,
            cargo_toml,
        } => homebrew_smoke::run(&version, &sums, &cargo_toml),
    }
}
