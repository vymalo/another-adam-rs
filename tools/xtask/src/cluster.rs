//! `cargo xtask cluster <job>`: tests against a real cluster, the one kubectl points at (a kind cluster in CI), and what
//! git does in the mounts of a run pod. Add a variant to `Cmd` and a line to `run`; each job is a file under `cluster/`.
//!
//! `run-pods` comes first: it builds and loads the image and applies the objects that `cache-isolation` and
//! `person-mirrors` use. From the repository root:
//!
//! ```text
//! kind create cluster --image kindest/node:v1.37.0@sha256:a1ed56cfb0e7b93589bdf97c8cd566405a265939e3620fc4f5de89adff580ae5
//! cargo xtask cluster run-pods
//! cargo xtask cluster cache-isolation
//! cargo xtask cluster person-mirrors
//! ```
//!
//! They need docker, kubectl, helm and cargo, and Kubernetes 1.37 or later. `NAMESPACE` (`coder-ns`), `KIND_NAME`
//! (`kind`), `IMAGE` (`adam-run-test`) and `TAG` (`ci`) can be set.

mod cache_isolation;
mod egress;
mod git_in_run_pod;
mod kube;
mod person_mirrors;
mod run_pods;
mod sandbox;
mod template;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum Cmd {
    /// The chart's run pods, network policies, egress proxy and git sandbox, on a kind cluster
    RunPods,
    /// Two runs share no writable cache (after `run-pods`, on the same cluster)
    CacheIsolation,
    /// Two people on one repository see only their own mirror (after `run-pods`, on the same cluster)
    PersonMirrors,
    /// What git can and cannot do in the mounts of a run pod, with real mounts and no cluster
    GitInRunPod {
        /// Make the mounts through sudo (they need root)
        #[arg(long)]
        sudo: bool,
    },
}

pub fn run(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::RunPods => run_pods::run(),
        Cmd::CacheIsolation => cache_isolation::run(),
        Cmd::PersonMirrors => person_mirrors::run(),
        Cmd::GitInRunPod { sudo } => git_in_run_pod::run(sudo),
    }
}
