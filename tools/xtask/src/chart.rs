//! `cargo xtask chart <job>`: the coder's Helm chart, `deploy/coder`. Add a variant to `Cmd` and a line to `run`; a job
//! with real code gets its own file under `chart/`.

mod bump_tag;
mod config_check;
pub mod goldens;
mod render_check;
pub mod values;

use std::path::PathBuf;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// Sets `image.tag` in a values file. Prints `changed` or `unchanged`; exit 2 for a tag it refuses
    BumpTag {
        /// The values file, from the current directory
        file: PathBuf,
        /// `sha-<7 hex digits>`, or a release X.Y.Z
        tag: String,
    },
    /// The binary of an image accepts every adam.yaml the chart renders (needs helm 4, docker and openssl)
    ConfigCheck {
        /// The coder's image; ADAM_CHECK_BIN=<path to adam-agent> checks with a local binary instead
        image: Option<String>,
    },
    /// Writes the five goldens of deploy/coder/tests/golden from the chart (needs helm 4)
    RenderGoldens,
    /// The assertions on the rendered chart (needs helm 4)
    RenderCheck {
        /// Only this section
        section: Option<render_check::Section>,
    },
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::BumpTag { file, tag } => bump_tag::run(&file, &tag),
        Cmd::ConfigCheck { image } => config_check::run(image.as_deref()),
        Cmd::RenderGoldens => goldens::run(),
        Cmd::RenderCheck { section } => render_check::run(section),
    }
}
