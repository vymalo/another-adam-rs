//! The backends of [`Confine`](adam_workspace::Confine)
//! (ADR 0065
//! decision 6), one set per operating system: the Unix backends below, and `JobLimits` on Windows.
//!
//! | Backend | System | What it enforces |
//! |---|---|---|
//! | `JobLimits` | Windows | one Job Object per command: memory of the whole tree, a hard CPU rate cap, user CPU time, the number of processes, kill on close, below-normal priority. Not file size |
//!
//! The rest of this page is the Unix set.
//!
//! | Backend | What it enforces | Needs |
//! |---|---|---|
//! | [`Rlimits`] | file size, open files, CPU time, address space (Linux), `nice` 10, idle I/O priority (Linux), a process group of its own | any Unix; no rights |
//! | [`SystemdScope`] | `Rlimits` minus the address space, plus one transient scope per command with `MemoryMax`, `CPUQuota` and `TasksMax` | a systemd user manager that delegates the `memory`, `cpu` and `pids` controllers |
//! | `DarwinBackground` (macOS) | `Rlimits` minus the address space, plus background priority and a watchdog that reads the command's memory once a second | the command starts through `Confined::spawn` |
//! | `Sandbox` (macOS) | what a command may read, write, reach and signal, through Seatbelt; at most `Partial` | `/usr/bin/sandbox-exec`, which macOS ships |
//! | [`Sandbox`] (Linux) | what a command may read, write, reach and signal: namespaces (the host's `bwrap`), Landlock and a seccomp filter, with the resource limits of `Rlimits` | `bwrap` at `/usr/bin/bwrap`, and the `adam-sandbox-exec` helper that the **host builds and ships** next to the app (`cargo build -p adam-confine --bin adam-sandbox-exec`); see [`sandbox`] |
//!
//! [`best_effort`] picks: on macOS `DarwinBackground`; elsewhere the scope where it works, else `Rlimits`. The `describe()` of what it
//! returns says what is not enforced. **Never `RLIMIT_NPROC`**: on Linux it counts every process of
//! the user, so a limit meant for one command would stop the person's desktop.
//!
//! # `unsafe`
//!
//! Each place is small:
//!
//! * `child::install`: setting a limit in the child takes `Command::pre_exec`, which is `unsafe`.
//!   The closure it installs makes nothing but system calls (`getrlimit`, `setrlimit`,
//!   `setpriority`, `ioprio_set`, and on macOS `fcntl`), with no allocation and no lock, as `pre_exec` requires.
//! * `helper` (Linux): the raw system calls of Landlock, seccomp, `prctl` and `close_range` in the
//!   `adam-sandbox-exec` program, which runs after `exec` in a process of its own, so it may allocate
//!   and lock freely. The seccomp program itself is built by safe code (`seccomp`).
//! * `darwin` (macOS): `proc_listpids` and `proc_pid_rusage`, which read the memory of a command's processes.
//! * `engine_check` (Linux): the canary of the engine profile, in the same helper: raw calls the
//!   profile must refuse (`ptrace`, `unshare`, `keyctl`) or allow (`sendmsg` with `SCM_RIGHTS`,
//!   `mmap`), made to see the verdict.

#![warn(missing_docs)]
#![deny(unsafe_code, unsafe_op_in_unsafe_fn)]

#[cfg(unix)]
mod cargo_env;
#[cfg(unix)]
mod child;
#[cfg(target_os = "macos")]
mod darwin;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub mod engine;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod engine_check;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod gitguard;
#[cfg(target_os = "linux")]
#[doc(hidden)]
pub mod helper;
#[cfg(unix)]
mod hostgit;
#[cfg(unix)]
mod rlimits;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod sandbox;
#[cfg(unix)]
mod scope;
#[cfg(target_os = "macos")]
mod seatbelt;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub mod seccomp;
#[cfg(windows)]
mod windows;

use std::sync::Arc;

use adam_workspace::DynConfine;

#[cfg(target_os = "macos")]
pub use darwin::DarwinBackground;
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub use engine::{EngineCheck, EngineLayer, EngineProbe, EngineProfile};
#[cfg(unix)]
pub use rlimits::Rlimits;
#[cfg(unix)]
pub use scope::SystemdScope;
#[cfg(windows)]
pub use windows::JobLimits;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use sandbox::{
    ENV_ALLOW, GIT_REFUSAL_NOTE, NETWORK_OFF_NOTE, Network, NetworkSwitch, Sandbox, SandboxPolicy,
    git_refusal_note, network_off_note, sandbox_best_effort,
};
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub use seccomp::UnixConnect;

/// The best backend this system has: [`SystemdScope`] when a user manager delegates the memory
/// controller, else [`Rlimits`]. Probes the system once (a command of a second or so), so call it
/// at start, not per command.
#[cfg(all(unix, not(target_os = "macos")))]
#[must_use]
pub fn best_effort() -> DynConfine {
    match SystemdScope::detect() {
        Some(scope) if scope.enforces_memory() => Arc::new(scope),
        Some(scope) => {
            tracing::info!(
                missing = scope.describe_missing(),
                "the systemd user manager does not delegate the memory controller; \
                 falling back to rlimits"
            );
            Arc::new(Rlimits::new())
        }
        None => {
            tracing::info!("no systemd user manager to make scopes in; falling back to rlimits");
            Arc::new(Rlimits::new())
        }
    }
}

/// The best backend this system has: [`DarwinBackground`]. It needs no probe.
#[cfg(target_os = "macos")]
#[must_use]
pub fn best_effort() -> DynConfine {
    Arc::new(DarwinBackground::new())
}

/// The best backend this system has: `JobLimits`, a Job Object per command. It needs no probe.
#[cfg(windows)]
#[must_use]
pub fn best_effort() -> DynConfine {
    Arc::new(JobLimits::new())
}
