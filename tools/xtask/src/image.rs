//! `cargo xtask image <job>`: smoke tests of a built image. Add a variant to `Cmd` and a line to `run`; a job with real
//! code gets its own file under `image/`.
//!
//! The tests of a running container need docker, python3 and curl, and a Postgres reachable from the host at
//! `DATABASE_URL` (default `postgres://postgres:postgres@127.0.0.1:5432/postgres`; CI provides a service container).
//! The container shares the host network, so 127.0.0.1 reaches the stub model, Postgres and the container's own port.
//! `MODEL_PORT` (18080), `CODER_PORT` or `AGENT_PORT` (8080) and `MCP_PORT` (8082) move the ports, and `MODEL_WIRE`
//! (`responses`) picks the wire of the stub model.

mod agent;
mod coder;
mod container;
mod http;
mod static_binaries;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// The coder image's binaries are static and start in debian and alpine
    #[command(name = "static-smoke")]
    Static { image: String },
    /// The coder image as the coder: its tools, its auth, one task, and SIGTERM
    #[command(name = "container-smoke")]
    Container { image: String },
    /// adam-agent in the coder image, with an example folder (AGENT_FOLDER names another)
    #[command(name = "agent-smoke")]
    Agent { image: String },
    /// The slim agent image, which has no shell, with an example folder (AGENT_FOLDER names another)
    #[command(name = "agent-image-smoke")]
    AgentImage { image: String },
    /// A running adam-agent, over HTTP. EXPECT_STANDARD, EXPECT_NAME, EXPECT_SKILL, EXPECT_STATE and EXPECT_REVISION say what it is
    #[command(name = "http-smoke")]
    Http {
        /// Where it listens, such as http://127.0.0.1:8080
        base: String,
        /// A bearer token it accepts
        token: String,
    },
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Static { image } => static_binaries::run(&image),
        Cmd::Container { image } => coder::run(&image),
        Cmd::Agent { image } => agent::run(&image, agent::Image::Coder),
        Cmd::AgentImage { image } => agent::run(&image, agent::Image::Slim),
        Cmd::Http { base, token } => {
            http::run(&base, &token, &http::Expect::from_env()?)?.verdict("http smoke")
        }
    }
}
