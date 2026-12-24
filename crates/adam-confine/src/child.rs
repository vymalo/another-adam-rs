//! What the child does between `fork` and `exec`.

#![allow(unsafe_code)]

use std::io;

use rustix::process::{
    Resource, Rlimit, getpriority_process, getrlimit, setpriority_process, setrlimit,
};
use tokio::process::Command;

/// The nice value commands start with: low, so a build never competes with the person's screen.
pub(crate) const NICE: i32 = 10;

/// The most files a command may have open, when its own ceiling is higher.
pub(crate) const NOFILE: u64 = 8192;

/// What the child sets before its program runs.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Plan {
    pub(crate) file_size: Option<u64>,
    pub(crate) cpu_seconds: Option<u64>,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) address_space: Option<u64>,
    pub(crate) nofile: Option<u64>,
    pub(crate) nice: Option<i32>,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) idle_io: bool,
    /// Background priority of macOS: less CPU, disk and network than what the person is using.
    #[cfg(target_os = "macos")]
    pub(crate) background: bool,
    /// Close what the host left open above standard error when the program starts.
    #[cfg(target_os = "macos")]
    pub(crate) close_inherited: bool,
}

/// The most descriptors looked at to close: more than a process may open on macOS by default.
#[cfg(target_os = "macos")]
const MAX_DESCRIPTORS: u64 = 1 << 18;

/// Lower `resource` to at most `wanted`, never raising a ceiling the child already has.
fn lower(resource: Resource, wanted: u64) -> io::Result<()> {
    set(resource, wanted, wanted)
}

/// Set the soft ceiling to at most `soft` and the hard one to at most `hard`, never raising a
/// ceiling the child already has.
fn set(resource: Resource, soft: u64, hard: u64) -> io::Result<()> {
    let have = getrlimit(resource);
    let hard = have.maximum.map_or(hard, |max| max.min(hard));
    setrlimit(
        resource,
        Rlimit {
            current: Some(soft.min(hard)),
            maximum: Some(hard),
        },
    )
    .map_err(io::Error::from)
}

/// Seconds between the soft `RLIMIT_CPU` (`SIGXCPU`, which a command can be told by) and the hard
/// one (`SIGKILL`, when it ignores the first).
const CPU_GRACE: u64 = 5;

fn apply(plan: &Plan) -> io::Result<()> {
    // Before the ceiling on open files is lowered: a descriptor above the new one stays open.
    #[cfg(target_os = "macos")]
    if plan.close_inherited {
        let open = getrlimit(Resource::Nofile).current;
        let end = open.unwrap_or(MAX_DESCRIPTORS).min(MAX_DESCRIPTORS);
        for fd in 3..i32::try_from(end).unwrap_or(i32::MAX) {
            // SAFETY: a system call with integer arguments; a number that is no descriptor is an error that
            // changes nothing. Marked and not closed: the standard library's own pipe is still in use.
            unsafe {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
    }
    #[cfg(target_os = "macos")]
    if plan.background {
        // SAFETY: a system call with integer arguments, for this process (0). Best effort: the niceness
        // below holds without it.
        unsafe {
            libc::setpriority(libc::PRIO_DARWIN_PROCESS, 0, libc::PRIO_DARWIN_BG);
        }
    }
    if let Some(n) = plan.file_size {
        lower(Resource::Fsize, n)?;
    }
    if let Some(n) = plan.cpu_seconds {
        set(Resource::Cpu, n, n.saturating_add(CPU_GRACE))?;
    }
    #[cfg(target_os = "linux")]
    if let Some(n) = plan.address_space {
        lower(Resource::As, n)?;
    }
    if let Some(n) = plan.nofile {
        lower(Resource::Nofile, n)?;
    }
    if let Some(nice) = plan.nice {
        // Never a nicer value than the process already has: a process that is at nice 19 (a build run at
        // idle priority) may not lower its niceness to 10 (EACCES), and then no command could start.
        let current = getpriority_process(None).map_err(io::Error::from)?;
        setpriority_process(None, nice.max(current)).map_err(io::Error::from)?;
    }
    #[cfg(target_os = "linux")]
    if plan.idle_io {
        // The idle class (3) of `ioprio_set`, for this process (who 1, id 0). Best effort: a kernel
        // or a scheduler without it leaves the priority as it was.
        const IOPRIO_WHO_PROCESS: libc::c_long = 1;
        const IOPRIO_CLASS_IDLE_SHIFTED: libc::c_long = 3 << 13;
        // SAFETY: a plain system call with integer arguments, and no memory is read or written.
        unsafe {
            libc::syscall(
                libc::SYS_ioprio_set,
                IOPRIO_WHO_PROCESS,
                0 as libc::c_long,
                IOPRIO_CLASS_IDLE_SHIFTED,
            );
        }
    }
    Ok(())
}

/// Make `cmd` set `plan` in the child, and start it in a process group of its own.
pub(crate) fn install(cmd: &mut Command, plan: Plan) {
    cmd.process_group(0);
    // SAFETY: `apply` makes only system calls (`getrlimit`, `setrlimit`, `setpriority`,
    // `ioprio_set`, `fcntl`) on values it owns: no allocation, no lock and no panic, which is what `pre_exec`
    // requires of code that runs after `fork` in a process that has other threads.
    unsafe {
        cmd.pre_exec(move || apply(&plan));
    }
}
