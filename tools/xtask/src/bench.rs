//! `cargo xtask bench <job>`: the benchmark harness of bench/.

use std::path::Path;

use anyhow::{Context, Result, bail};
use clap::Subcommand;

use crate::afterwards::{Afterwards, Step, own_group};
use crate::util::{self, env_or, set_mode, which};

#[derive(Subcommand)]
pub enum Cmd {
    /// Both agents, three self-test tasks and a scripted model, without money (it needs Docker and BENCH_TEST_DOCKER=1)
    DryRun {
        /// Run one phase, not all of them
        #[arg(long, value_parser = ["all", "grades", "budget", "resume"])]
        phase: Option<String>,
    },
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::DryRun { phase } => dry_run(phase.as_deref()),
    }
}

const HARNESS: &str = "bench/bin/bench.mjs";

/// It proves, from the ledger it leaves: the grades are 1, 1 and 0; the cost is the scripted usage times the price; a run
/// over its budget ends `budget_hit`; and a harness killed in the middle of a run re-runs only that one
/// (bench/docs/dry-run.md).
///
/// It brings the stack of bench/compose.yaml up. When it ends, also when it is killed, the harness's whole process group
/// goes first: a child that outlives it rebuilds the self images under the next run. Then the stack goes, with its
/// volumes, and the directory this job made.
///
/// Variables: `BENCH_TEST_DOCKER` (1 runs it), `BENCH_TEST_REQUIRE_DOCKER` (1 makes a skip a failure), `BENCH_HOME` (a new
/// temporary directory), `BENCH_METER_BIND` (0.0.0.0: under rootless Docker the bridge gateway is not the host's address,
/// and the paths of the meter need a run token on every interface), and the ports of bench/compose.yaml.
fn dry_run(phase: Option<&str>) -> Result<()> {
    if env_or("BENCH_TEST_DOCKER", "") != "1" {
        if env_or("BENCH_TEST_REQUIRE_DOCKER", "") == "1" {
            bail!("BENCH_TEST_REQUIRE_DOCKER=1 needs BENCH_TEST_DOCKER=1");
        }
        println!("bench dry run: skipped (BENCH_TEST_DOCKER is not 1)");
        return Ok(());
    }
    check_tools()?;

    let made = std::env::temp_dir().join(format!("adam-bench-dryrun-{}", std::process::id()));
    let home = env_or("BENCH_HOME", &made.to_string_lossy());
    let vars = [
        ("BENCH_HOME", home.as_str()),
        ("BENCH_METER_BIND", &env_or("BENCH_METER_BIND", "0.0.0.0")),
    ];
    let mut after = Afterwards::with(&vars)?;
    if Path::new(&home) == made {
        std::fs::create_dir(&made).with_context(|| format!("create {home}"))?;
        after.then(&Step::Remove(made))?;
    }
    // The containers read it as other users.
    set_mode(Path::new(&home), 0o755)?;
    after.then(&Step::BenchDown)?;

    let harness = || {
        let node = util::Cmd::new("node").arg(HARNESS);
        vars.iter().fold(node, |cmd, (k, v)| cmd.env(k, v))
    };
    harness().arg("doctor").run()?;
    let phase = phase.map(|p| ["--phase", p]);
    let mut run = harness()
        .arg("dry-run")
        .args(phase.iter().flatten())
        .command();
    own_group(&mut run);
    let mut child = run.spawn().context("start the harness")?;
    after.then(&Step::StopGroup(child.id()))?;
    let status = child.wait().context("wait for the harness")?;
    if !status.success() {
        bail!("the dry run failed ({status})");
    }
    Ok(())
}

fn check_tools() -> Result<()> {
    for tool in ["node", "docker"] {
        if !which(tool) {
            bail!("{tool} is not installed");
        }
    }
    let docker = |args: &[&str]| -> Result<bool> {
        Ok(util::Cmd::new("docker").args(args).capture()?.success())
    };
    if !docker(&["compose", "version"])? {
        bail!("the docker compose plugin is not installed");
    }
    if !docker(&["info"])? {
        bail!("the Docker daemon does not answer");
    }
    Ok(())
}
