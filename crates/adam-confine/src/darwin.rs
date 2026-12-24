//! The limits of a command on macOS (ADR 0065): what the child sets for itself, background priority, and a
//! watchdog for memory.
//!
//! macOS does not enforce a memory rlimit, so nothing in the kernel stops a command that takes too much. The
//! watchdog reads the memory of the command's processes once a second and kills them when the sum is over
//! the limit. A command that takes a lot and ends between two checks is not stopped, and
//! [`describe`](Confine::describe) says so.
//!
//! # `unsafe`
//!
//! Two calls of `libproc`, which has no safe wrapper here: `proc_listpids` (the processes of a group, and the
//! children of a process) and `proc_pid_rusage` (a process's memory). Both fill a buffer this module owns.

#![allow(unsafe_code)]

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use adam_workspace::{
    Confine, ConfineError, Confined, Confinement, Ended, Enforcement, ProcessLimits, Stopped,
};
use async_trait::async_trait;
use rustix::process::{Pid, Signal, kill_process, kill_process_group};
use tokio::process::{Child, Command};

use crate::child::{self, Plan};
use crate::rlimits;

/// How often the watchdog reads the memory of a command.
const EVERY: Duration = Duration::from_secs(1);

// `sys/proc_info.h`; the `libc` crate has the function and not these.
const PROC_PGRP_ONLY: u32 = 2;
const PROC_PPID_ONLY: u32 = 6;

/// The limits of a command on macOS: file size, open files and CPU time as rlimits, background priority
/// (less CPU, disk and network than what the person is using), a process group of its own, and a watchdog
/// that reads the command's memory once a second and stops it over the limit.
///
/// Start the command through [`Confined::spawn`]: the watchdog begins there.
#[derive(Debug, Clone, Copy, Default)]
pub struct DarwinBackground {
    _private: (),
}

impl DarwinBackground {
    /// The macOS backend.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

/// What the child sets for itself.
pub(crate) fn plan(limits: &ProcessLimits) -> Plan {
    Plan {
        background: true,
        ..rlimits::plan(limits, false)
    }
}

impl Confine for DarwinBackground {
    fn confine(&self, cmd: &mut Command, limits: &ProcessLimits) -> Result<Confined, ConfineError> {
        let via_shell = rlimits::is_shell(cmd.as_std().get_program());
        child::install(cmd, plan(limits));
        let held = Held {
            via_shell,
            watch: Watch::new(limits.memory),
        };
        Ok(Confined::held(*limits, Arc::new(held)))
    }

    fn describe(&self) -> Enforcement {
        Enforcement::Partial(vec![
            "cpu share",
            "process count",
            "memory between two checks (it is read once a second)",
        ])
    }
}

struct Held {
    via_shell: bool,
    watch: Watch,
}

#[async_trait]
impl Confinement for Held {
    async fn stop(&self) {
        self.watch.stop();
    }

    async fn finish(&self, limits: &ProcessLimits, ended: Ended) -> Option<Stopped> {
        self.watch
            .finish()
            .or_else(|| rlimits::stopped_by_rlimit(limits, ended, self.via_shell))
    }

    fn spawn(&self, cmd: &mut Command) -> Option<io::Result<Child>> {
        Some(self.watch.spawn(cmd))
    }
}

/// The memory watchdog of one command. Dropping it ends the watch and kills nothing.
pub(crate) struct Watch {
    limit: Option<u64>,
    state: Arc<State>,
}

#[derive(Default)]
struct State {
    /// The command's process id, which is its group's too; 0 before it starts.
    root: AtomicI32,
    /// The command ended: its process id may be another's from here on.
    ended: AtomicBool,
    /// The watchdog stopped it.
    over: AtomicBool,
}

impl Watch {
    pub(crate) fn new(limit: Option<u64>) -> Self {
        Self {
            limit,
            state: Arc::new(State::default()),
        }
    }

    /// Start `cmd`, which [`child::install`] gave a process group of its own, and watch it.
    pub(crate) fn spawn(&self, cmd: &mut Command) -> io::Result<Child> {
        let child = cmd.spawn()?;
        let Some(root) = child.id().and_then(|id| i32::try_from(id).ok()) else {
            return Ok(child);
        };
        self.state.root.store(root, Ordering::SeqCst);
        if let Some(limit) = self.limit {
            let state = Arc::clone(&self.state);
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(EVERY).await;
                    if state.ended.load(Ordering::SeqCst) {
                        return;
                    }
                    let pids = tree(root);
                    if pids.is_empty() {
                        return;
                    }
                    let used = pids.iter().copied().map(footprint).sum::<u64>();
                    if used > limit {
                        state.over.store(true, Ordering::SeqCst);
                        kill_tree(root, &pids);
                        tracing::info!(used, limit, "a command was stopped for its memory");
                        return;
                    }
                }
            });
        }
        Ok(child)
    }

    /// Kill what the command started, unless it ended already.
    pub(crate) fn stop(&self) {
        let root = self.state.root.load(Ordering::SeqCst);
        if root > 0 && !self.state.ended.swap(true, Ordering::SeqCst) {
            kill_tree(root, &tree(root));
        }
    }

    /// The command ended: whether the watchdog did it.
    pub(crate) fn finish(&self) -> Option<Stopped> {
        self.state.ended.store(true, Ordering::SeqCst);
        let limit = self.limit?;
        self.state
            .over
            .load(Ordering::SeqCst)
            .then_some(Stopped::Memory { limit })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.state.ended.store(true, Ordering::SeqCst);
    }
}

/// Kill the group of `root`, then each of `pids` that left the group.
fn kill_tree(root: i32, pids: &[i32]) {
    if let Some(group) = Pid::from_raw(root) {
        let _ = kill_process_group(group, Signal::KILL);
    }
    for pid in pids.iter().copied().filter_map(Pid::from_raw) {
        let _ = kill_process(pid, Signal::KILL);
    }
}

/// The processes of the group `root`, and every descendant of one of them: a child that made a group or a
/// session of its own is still found, while its parent lives.
fn tree(root: i32) -> Vec<i32> {
    let mut found = list(PROC_PGRP_ONLY, root);
    let mut next = 0;
    while let Some(pid) = found.get(next).copied() {
        next += 1;
        for child in list(PROC_PPID_ONLY, pid) {
            if !found.contains(&child) {
                found.push(child);
            }
        }
    }
    found
}

/// The process ids `proc_listpids` gives for `kind` and `of`.
fn list(kind: u32, of: i32) -> Vec<i32> {
    let Ok(of) = u32::try_from(of) else {
        return Vec::new();
    };
    let mut room = 256usize;
    loop {
        let mut pids = vec![0i32; room];
        let bytes = i32::try_from(std::mem::size_of_val(pids.as_slice())).unwrap_or(i32::MAX);
        // SAFETY: `pids` is a buffer of `bytes` bytes that the call fills, and no more than that.
        let got = unsafe { libc::proc_listpids(kind, of, pids.as_mut_ptr().cast(), bytes) };
        let count = usize::try_from(got).unwrap_or(0) / std::mem::size_of::<i32>();
        // A full buffer may have cut the list.
        if count < room || room >= 1 << 16 {
            pids.truncate(count);
            pids.retain(|pid| *pid > 0);
            return pids;
        }
        room *= 4;
    }
}

/// The physical memory of `pid` in bytes, as Activity Monitor counts it; 0 for one that is gone.
fn footprint(pid: i32) -> u64 {
    // SAFETY: the structure is plain integers, for which all zeroes is a value.
    let mut usage: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: the flavor names the structure that `usage` is, and the call fills it.
    let r = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&raw mut usage).cast()) };
    if r == 0 { usage.ri_phys_footprint } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_has_memory_and_one_that_is_not_there_has_none() {
        let me = i32::try_from(std::process::id()).expect("a process id");
        assert!(footprint(me) > 100_000);
        assert_eq!(footprint(i32::MAX), 0);
        assert!(tree(i32::MAX).is_empty());
    }
}
