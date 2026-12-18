//! `cargo xtask check <job>`: the small checks that guard one rule. Add a variant to `Cmd` and a
//! line to `run`; a check with real code gets its own file next to this one.

mod compose_project;
mod crate_readmes;
mod dev_stack;
mod embedded_deps;
mod gate_job;
mod log_messages;
mod no_shell;
mod postgres_pin;
mod tls_provider;
pub(crate) mod trivyignore;
mod vendored_catalogs;
mod versions;
mod windows_check;
mod workflow_pins;
mod workspace_signature;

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
    /// Every entry of .trivyignore has an exp: date; one that expires within 30 days warns, an expired one fails
    Trivyignore {
        /// The file to read (default: .trivyignore at the repository root)
        file: Option<String>,
    },
    /// Two checkouts get two compose project names (needs docker compose)
    ComposeProject,
    /// The vendored UI catalogs and A2UI schemas equal the published files at their recorded commits (needs curl and the network)
    VendoredCatalogs,
    /// The workspace image the coder pins is signed by the workflow that built it (needs cosign and the network)
    WorkspaceSignature {
        /// The values file (default: deploy/coder/values.yaml)
        values: Option<String>,
        /// The Dockerfile (default: docker/coder/Dockerfile)
        dockerfile: Option<String>,
    },
    /// The embedded feature set (ADR 0047): each split crate with its defaults off, and adam-engine's tree free of forbidden crates
    EmbeddedDeps {
        #[arg(value_enum, default_value_t)]
        mode: embedded_deps::Mode,
    },
    /// A host with its own TLS provider links no aws-lc-rs in the model crates built without their defaults
    TlsProvider {
        #[arg(value_enum, default_value_t)]
        mode: tls_provider::Mode,
    },
    /// Every ported crate type-checks, with its tests, for x86_64-pc-windows-gnu (ADR 0114)
    WindowsCheck {
        #[arg(value_enum, default_value_t)]
        mode: windows_check::Mode,
    },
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
        Cmd::Trivyignore { file } => trivyignore::run(file),
        Cmd::ComposeProject => compose_project::run(),
        Cmd::VendoredCatalogs => vendored_catalogs::run(),
        Cmd::WorkspaceSignature { values, dockerfile } => {
            workspace_signature::run(values, dockerfile)
        }
        Cmd::EmbeddedDeps { mode } => embedded_deps::run(mode),
        Cmd::TlsProvider { mode } => tls_provider::run(mode),
        Cmd::WindowsCheck { mode } => windows_check::run(mode),
    }
}
