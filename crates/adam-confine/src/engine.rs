//! The engine-process profile: a host application's embedded browser engine, confined **in place**.
//!
//! The command sandbox wraps a program the host starts. An engine process is different: the host
//! starts it (a sibling of the host, with its own executable), and the engine confines *itself*
//! before it reads anything it was sent. [`Sandbox::enter_current_process`] does that: `no_new_privs`,
//! then a Landlock ruleset, then a seccomp filter, on the calling process. There is no spawn, no work
//! folder, no namespaces and no git guard.
//!
//! # Why it must be the first thing a process does
//!
//! Landlock and seccomp bind the thread that applies them and every thread it makes **afterwards**.
//! A thread that already exists keeps its rights. So [`Sandbox::enter_current_process`] **refuses**
//! when the process has more than one thread (it reads `/proc/self/task`), and refuses a second call.
//! (This kernel's Landlock and seccomp can synchronise every thread, `LANDLOCK_RESTRICT_SELF_TSYNC`
//! and `SECCOMP_FILTER_FLAG_TSYNC`, but a thread that has run already may hold descriptors and
//! mappings the profile would have denied, so it is not used: confine first, then start threads.)
//! Descriptors already open stay open: Landlock checks a path when it is opened. Open nothing before
//! the call that the engine should not keep.
//!
//! # What it allows and denies
//!
//! The lists, the three places that differ from the first spec, and what stays outside the profile
//! (contained by the host's namespaces) are in
//! [the engine-process profile](https://github.com/vymalo/another-adam-rs/blob/main/docs/reference/engine-process-profile.md).
//! In short: read and execute the system, the executable's directory and the directories the host
//! names (never `/etc`, `/tmp`, `/run`, the home folder as a whole); read and write the IPC
//! directory and a private temporary directory the host names; `AF_UNIX` sockets of type stream
//! and seqpacket only, with `SCM_RIGHTS`; threads, JIT, `memfd_create`. Denied: every other file, TCP,
//! abstract sockets and signals to other processes, the metadata of a file by path, `inotify`,
//! the scheduling of other processes, `fork`, `exec`, `setsid`, `ptrace`, `keyctl`, `mount`,
//! `unshare`, `bpf`, `io_uring` and the rest of the list there. `connect` to a unix path socket is
//! closed unless the host asks for [`UnixConnect::Anywhere`], and then **only a mount namespace
//! that mounts nothing but the IPC directory closes it**.
//!
//! **No resource limit is set.** In particular not `RLIMIT_AS` (SpiderMonkey reserves address space)
//! and never `RLIMIT_NPROC` (it counts every process of the user).
//!
//! # Reporting
//!
//! [`Sandbox::probe_engine`] runs the real profile in a process of its own (`adam-sandbox-exec`) on
//! a canary and returns an [`EngineProbe`]: a verdict for each check and its layer, no text to match.
//! [`EngineProbe::isolation`] is [`Isolation::Full`] only when every check held and, if the profile
//! leaves path `connect` open, the host says its namespace closes it: adam does not know the wall.

#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use adam_workspace::{ConfineError, Isolation};

use crate::helper::{self, LandlockSpec};
use crate::sandbox::{Guard, Sandbox};
use crate::seccomp::{self, UnixConnect};

/// The Landlock ABI that scopes signals and abstract unix sockets (Linux 6.12).
const SCOPES_ABI: u32 = 6;
/// The Landlock ABI that governs TCP (Linux 6.7).
const NET_ABI: u32 = 4;

const SYSTEM: &[&str] = &[
    "/usr", "/lib", "/lib32", "/lib64", "/libx32", "/bin", "/sbin",
];
/// Single files and folders of `/etc` and `/var`, never the folder: the fonts, the loader's cache,
/// the time zone and fontconfig's cache.
const ETC: &[&str] = &[
    "/etc/fonts",
    "/etc/ld.so.cache",
    "/etc/localtime",
    "/var/cache/fontconfig",
];

const PROC: &[&str] = &[
    "/proc/self",
    "/proc/meminfo",
    "/proc/cpuinfo",
    "/proc/stat",
    "/proc/sys",
    "/sys/devices/system/cpu",
];
const DEVICES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
];

/// Where a writable directory may not be: it would hand the engine the system, or the person's files.
const NOT_WRITABLE: &[&str] = &[
    "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/etc", "/proc", "/sys",
    "/dev", "/boot", "/root", "/var", "/snap",
];

/// What an engine process may touch, decided once by the host.
#[derive(Debug, Clone)]
pub struct EngineProfile {
    ipc_dir: PathBuf,
    private_tmp: Option<PathBuf>,
    read: Vec<PathBuf>,
    home: Option<PathBuf>,
    helper: Option<PathBuf>,
    unix_connect: UnixConnect,
    min_abi: u32,
    without: Vec<Guard>,
    fail: Vec<Guard>,
    keep_fds: Vec<i32>,
}

impl EngineProfile {
    /// The profile whose only writable place besides a private temporary directory is `ipc_dir`: the
    /// directory the host's IPC channel makes its socket in (`ipc-channel`'s `$TMPDIR/.tmpXXXX`). It
    /// must exist, be a directory of the user's own that no one else can write to, and not be a
    /// system directory, `/tmp` itself or the home folder or one that holds it.
    #[must_use]
    pub fn new(ipc_dir: impl Into<PathBuf>) -> Self {
        Self {
            ipc_dir: ipc_dir.into(),
            private_tmp: None,
            read: Vec::new(),
            home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|h| h.is_absolute()),
            helper: None,
            unix_connect: UnixConnect::default(),
            min_abi: SCOPES_ABI,
            without: Vec::new(),
            fail: Vec::new(),
            keep_fds: Vec::new(),
        }
    }

    /// The same, with `dir` as the engine's temporary directory (the host sets `TMPDIR` to it): a
    /// directory of its own, checked like the IPC directory.
    #[must_use]
    pub fn with_private_tmp(mut self, dir: impl Into<PathBuf>) -> Self {
        self.private_tmp = Some(dir.into());
        self
    }

    /// The same, reading and executing `path` too: a directory of the engine's libraries (the ones
    /// `LD_LIBRARY_PATH` names).
    #[must_use]
    pub fn reading(mut self, path: impl Into<PathBuf>) -> Self {
        self.read.push(path.into());
        self
    }

    /// The same, with the helper that [`Sandbox::probe_engine`] runs.
    #[must_use]
    pub fn with_helper(mut self, path: impl Into<PathBuf>) -> Self {
        self.helper = Some(path.into());
        self
    }

    /// The same, keeping descriptor `fd` open: entering the profile closes **every** descriptor above
    /// standard error except the ones named here (the engine's IPC channel, a pipe the host made for
    /// it), so nothing made before the call keeps the power it had.
    #[must_use]
    pub fn keeping_descriptor(mut self, fd: i32) -> Self {
        self.keep_fds.push(fd);
        self
    }

    /// The same, with `connect` to path sockets allowed or closed (see [`UnixConnect`]).
    #[must_use]
    pub fn with_unix_connect(mut self, connect: UnixConnect) -> Self {
        self.unix_connect = connect;
        self
    }

    /// The same, for a home folder other than `$HOME`.
    #[must_use]
    pub fn with_home(mut self, home: impl Into<PathBuf>) -> Self {
        self.home = Some(home.into());
        self
    }

    /// The same, entering on a kernel whose Landlock is as old as `abi` (at least 4, the first that
    /// governs TCP). The default is 6, which also scopes signals and abstract unix sockets: below it
    /// the probe says `Partial`.
    #[must_use]
    pub fn with_min_landlock_abi(mut self, abi: u32) -> Self {
        self.min_abi = abi.clamp(NET_ABI, SCOPES_ABI);
        self
    }

    /// The same, without `guard`: for the tests that show the layer is what stops an escape.
    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    #[must_use]
    pub fn without(mut self, guard: Guard) -> Self {
        self.without.push(guard);
        self
    }

    /// The same, with `guard` made to fail the way a kernel that refuses it would (a Landlock that is
    /// not there, a seccomp program the kernel rejects): for the tests that show the profile refuses.
    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    #[must_use]
    pub fn failing(mut self, guard: Guard) -> Self {
        self.fail.push(guard);
        self
    }

    fn without_guard(&self, guard: Guard) -> bool {
        self.without.contains(&guard)
    }

    /// The paths of `ro`, `rw` and the socket directory, checked.
    fn plan(&self) -> Result<Plan, String> {
        let ipc = self.writable("the IPC directory", &self.ipc_dir)?;
        let tmp = self
            .private_tmp
            .as_deref()
            .map(|t| self.writable("the private temporary directory", t))
            .transpose()?;
        if let Some(tmp) = &tmp
            && (tmp == &ipc || tmp.starts_with(&ipc) || ipc.starts_with(tmp))
        {
            return Err("the IPC directory and the temporary directory overlap".to_owned());
        }
        let mut ro: Vec<PathBuf> = SYSTEM
            .iter()
            .chain(ETC)
            .chain(PROC)
            .map(PathBuf::from)
            .collect();
        let exe = std::env::current_exe()
            .map_err(|e| format!("cannot find the executable: {e}"))?
            .parent()
            .map(Path::to_path_buf)
            .ok_or("the executable has no directory")?;
        for dir in std::iter::once(&exe).chain(&self.read) {
            let real = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.clone());
            readable(&real)?;
            if let Some(home) = &self.home
                && let Ok(home) = std::fs::canonicalize(home)
                && (home.starts_with(&real) || real == home)
            {
                return Err(format!(
                    "{} is the home folder or holds it, and the engine may not read it",
                    real.display()
                ));
            }
            ro.push(real);
        }
        Ok(Plan {
            ro,
            rw: Vec::new(),
            // The private temporary directory may hold a socket too: a channel the engine makes.
            rw_sockets: std::iter::once(ipc).chain(tmp).collect(),
            dev: DEVICES.iter().map(PathBuf::from).collect(),
        })
    }

    /// `path` as a writable directory: real, a directory of ours, not writable by others, and not a
    /// place that holds more than the host meant to give.
    fn writable(&self, what: &str, path: &Path) -> Result<PathBuf, String> {
        use std::os::unix::fs::MetadataExt;
        if !path.is_absolute() {
            return Err(format!("{what} is not an absolute path"));
        }
        let meta = std::fs::symlink_metadata(path)
            .map_err(|e| format!("{what} ({}): {e}", path.display()))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!("{what} ({}) is not a directory", path.display()));
        }
        let real = std::fs::canonicalize(path).map_err(|e| format!("{what}: {e}"))?;
        if meta.uid() != rustix::process::geteuid().as_raw() {
            return Err(format!("{what} ({}) is not ours", real.display()));
        }
        if meta.mode() & 0o022 != 0 {
            return Err(format!(
                "{what} ({}) can be written by others",
                real.display()
            ));
        }
        // `/`, `/tmp`, `/run`, `/home`: at least two components, so that a directory the host made
        // inside one of them is what is granted, never the one that holds everyone's.
        if too_broad(&real) {
            return Err(format!("{what} ({}) is too broad to grant", real.display()));
        }
        if let Some(bad) = NOT_WRITABLE.iter().find(|b| real.starts_with(b)) {
            return Err(format!("{what} ({}) is inside {bad}", real.display()));
        }
        if let Some(home) = &self.home
            && let Ok(home) = std::fs::canonicalize(home)
            && home.starts_with(&real)
        {
            return Err(format!(
                "{what} ({}) is the home folder or holds it",
                real.display()
            ));
        }
        if real.starts_with("/run/user") && real.components().count() < 5 {
            return Err(format!("{what} ({}) is the runtime folder", real.display()));
        }
        Ok(real)
    }
}

/// `/`, `/tmp`, `/run`, `/home`: fewer than two components below the root, so that a directory the
/// host made inside one of them is what is granted, never the one that holds everyone's.
fn too_broad(path: &Path) -> bool {
    path.components().count() < 3
}

/// Where a read grant may not be, whatever the filesystem: system places. (A person's home folder and
/// `/root` are refused as a whole, below, and a grant deeper inside them is judged like any other.)
const NEVER_READABLE_UNDER: &[&str] = &["/etc", "/proc", "/sys", "/dev", "/boot"];

/// Where a read grant may not be **on a filesystem that can be written**: places other programs and
/// users share, and places that hold sockets or state. (`/run/media` holds the user's own volumes;
/// the owner and mode checks still apply there.)
const SHARED_UNDER: &[&str] = &["/tmp", "/run", "/var", "/mnt", "/media", "/srv", "/opt"];

/// A read grant by invariant, not by name. On a filesystem mounted **read-only** (an AppImage's
/// squashfs at `/tmp/.mount_XXXXXX`, a read-only bind mount) nobody can write it, so only the private
/// and system places stay banned. On one that can be written: a file, or a directory no other user
/// can write (not group- or world-writable, not sticky), owned by root or by us, and not in a shared
/// or private place. From `/etc` only the files the profile lists; from `/var` only fontconfig's
/// cache (`/var/tmp`, `/var/lib` and `/var/cache` are under `/var`).
fn readable(real: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    if too_broad(real) {
        return Err(format!(
            "{} is too broad to read: list the files",
            real.display()
        ));
    }
    // A person's home directory (`/home/<name>`) and `/root`: a grant that is one, or holds one
    // (`/home`, `/`), would expose everything of theirs. A grant inside them, such as the folder a
    // developer runs the app from, is judged by the owner and mode invariant like any other.
    if real.parent() == Some(Path::new("/home")) || real == Path::new("/root") {
        return Err(format!(
            "{} is a home folder: a grant inside it is allowed, the folder is not",
            real.display()
        ));
    }
    if let Some(bad) = NEVER_READABLE_UNDER.iter().find(|b| real.starts_with(b)) {
        return Err(format!(
            "{} is under {bad}: private or system, never a read grant",
            real.display()
        ));
    }
    if helper::read_only_fs(real) {
        return Ok(());
    }
    if let Some(bad) = SHARED_UNDER
        .iter()
        .find(|b| real.starts_with(b) && (**b != "/run" || !real.starts_with("/run/media")))
        && !real.starts_with("/var/cache/fontconfig")
    {
        return Err(format!(
            "{} is under {bad}: shared or state on a filesystem that can be written, never a read grant",
            real.display()
        ));
    }
    let meta = std::fs::metadata(real).map_err(|e| format!("{}: {e}", real.display()))?;
    if others_can_write(
        meta.mode(),
        meta.uid(),
        meta.gid(),
        rustix::process::geteuid().as_raw(),
        rustix::process::getegid().as_raw(),
        meta.is_dir(),
    ) {
        return Err(format!(
            "{} can be written by others, or belongs to another user: a read grant is a place no other user writes",
            real.display()
        ));
    }
    Ok(())
}

/// Whether a user other than us can write what has `mode` and owner `owner`: another user owns it, it is world-writable, sticky, or group-writable by a
/// group that is not our own user-private one (a group whose id is our user id, which the common
/// `umask 002` gives every file a person makes).
fn others_can_write(mode: u32, owner: u32, gid: u32, euid: u32, egid: u32, dir: bool) -> bool {
    let private_group = gid == egid && egid == euid;
    let foreign_owner = owner != 0 && owner != euid;
    foreign_owner
        || mode & 0o002 != 0
        || (mode & 0o020 != 0 && !private_group)
        || (dir && mode & 0o1000 != 0)
}

struct Plan {
    ro: Vec<PathBuf>,
    rw: Vec<PathBuf>,
    rw_sockets: Vec<PathBuf>,
    dev: Vec<PathBuf>,
}

/// Set once the process has entered (or begun to): it is not done twice.
static ENTERED: AtomicBool = AtomicBool::new(false);

/// How many threads this process has, from `/proc/self/task`.
fn threads() -> Result<usize, String> {
    std::fs::read_dir("/proc/self/task")
        .map(|d| d.count())
        .map_err(|e| format!("cannot count the threads: {e}"))
}

/// The machine cannot do what the profile asks (class `Unsupported`): nothing was applied.
fn unavailable(why: impl Into<String>) -> ConfineError {
    ConfineError::Unavailable(why.into())
}

/// The caller asked for something the profile refuses (class `Invalid`): a thread already running, a
/// second call, a path that is too much. Nothing was applied.
fn invalid(why: impl Into<String>) -> ConfineError {
    ConfineError::Invalid(why.into())
}

/// Confine this process: see [`Sandbox::enter_current_process`].
fn enter(profile: &EngineProfile) -> Result<(), ConfineError> {
    // Everything that can be checked without changing the process is checked first, so a refusal
    // leaves it as it was.
    let n = threads().map_err(invalid)?;
    if n != 1 {
        return Err(invalid(format!(
            "the process has {n} threads: a thread that exists keeps its rights, so the profile is \
             entered before the first one is made"
        )));
    }
    let plan = profile.plan().map_err(invalid)?;
    let abi = helper::landlock_abi();
    if !profile.without_guard(Guard::Landlock) && abi < profile.min_abi {
        return Err(unavailable(format!(
            "Landlock is at ABI {abi} here, the profile needs {}",
            profile.min_abi
        )));
    }
    if !profile.without_guard(Guard::Seccomp) && !helper::seccomp_available() {
        return Err(unavailable("seccomp is not available"));
    }
    let program = seccomp::build_engine(profile.unix_connect).map_err(unavailable)?;
    if ENTERED.swap(true, Ordering::SeqCst) {
        return Err(invalid("the process has entered its profile already"));
    }
    // What was made before the call keeps no power: every descriptor above standard error goes,
    // except the ones the host listed.
    helper::close_descriptors_except(&profile.keep_fds).map_err(|why| {
        ENTERED.store(false, Ordering::SeqCst);
        unavailable(format!("{why}; nothing was applied"))
    })?;
    // `no_new_privs` and Landlock either apply or leave the process as it was: a failure of either is
    // a refusal that changed nothing the caller relies on.
    let untouched = |why: String| {
        ENTERED.store(false, Ordering::SeqCst);
        unavailable(format!("{why}; nothing was applied"))
    };
    helper::set_no_new_privs().map_err(untouched)?;
    if !profile.without_guard(Guard::Landlock) {
        helper::apply_landlock(&LandlockSpec {
            pretend_none: profile.fail.contains(&Guard::Landlock),
            allow_tcp: false,
            min_abi: profile.min_abi,
            ro: &plan.ro,
            rw: &plan.rw,
            rw_sockets: &plan.rw_sockets,
            dev: &plan.dev,
            strict_rw: true,
        })
        .map_err(untouched)?;
    }
    if !profile.without_guard(Guard::Seccomp) {
        // A failing seccomp is a program the kernel rejects: an empty one.
        let program = if profile.fail.contains(&Guard::Seccomp) {
            Vec::new()
        } else {
            program
        };
        if let Err(why) = helper::install_program(&program) {
            // Landlock is on and seccomp is not: the process is half confined, and **it does not
            // return** to a caller that could treat that as a degraded mode.
            eprintln!("adam engine profile: {why}; the process is partly confined and is ended");
            std::process::abort();
        }
    }
    Ok(())
}

impl Sandbox {
    /// Confine **the calling process** to `profile` and return, or refuse and change nothing the
    /// caller could rely on being open.
    ///
    /// Call it once, first thing, before the process makes a thread: Landlock and seccomp bind the
    /// threads made after the call, so it **refuses** a process that already has a second thread and
    /// a second call. It applies `no_new_privs`, a Landlock ruleset (files, TCP, abstract sockets,
    /// signals) and a seccomp filter, and refuses when any of them cannot be applied (no Landlock, an
    /// ABI below [`EngineProfile::with_min_landlock_abi`], no seccomp, a path that is not what the
    /// profile says). It never runs the process with fewer layers than it was asked for.
    ///
    /// **It does not return a half-confined process.** If seccomp fails after Landlock is on, the
    /// process is ended (`abort`, with a line on stderr): there is no error to treat as a degraded mode.
    ///
    /// # Errors
    ///
    /// Always with nothing applied: [`ConfineError::Invalid`] when the caller is at fault (a second
    /// thread, a second call, a path the profile refuses); [`ConfineError::Unavailable`] when the
    /// machine cannot do it (no Landlock or seccomp, an ABI that is too old, a system call refused
    /// before any layer was on).
    pub fn enter_current_process(profile: &EngineProfile) -> Result<(), ConfineError> {
        enter(profile)
    }

    /// What [`enter_current_process`](Self::enter_current_process) really does on this machine, shown
    /// by running it in a process of its own on a canary (see the module): a structured result, one
    /// verdict for each check and the layer it belongs to. The namespace wall around the engine is
    /// not known here, so the host combines it with [`EngineProbe::isolation`].
    ///
    /// Blocks for a moment (one short process). Call it at start, never from a page's path.
    #[must_use]
    pub fn probe_engine(profile: &EngineProfile) -> EngineProbe {
        probe(profile)
    }
}

// --- the probe ---------------------------------------------------------------------------------

/// The layer of the profile a check proves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum EngineLayer {
    /// The Landlock ruleset: files, TCP, abstract sockets, signals.
    Landlock,
    /// The seccomp filter: sockets, processes, metadata, the calls that reach other processes.
    Seccomp,
    /// The descriptors made before the call are closed: nothing keeps the power it had.
    Descriptors,
}

impl std::fmt::Display for EngineLayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Landlock => "Landlock",
            Self::Seccomp => "seccomp",
            Self::Descriptors => "descriptors",
        })
    }
}

/// A check of the canary that did not say what its layer promises.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineCheck {
    /// The layer that should have held.
    pub layer: EngineLayer,
    /// The name of the check (`canary_read`, `unix_raw`, ...).
    pub name: &'static str,
    /// What the check said (`ok`, an error name, or `not reported`).
    pub said: String,
    /// What it means, in words a person reads.
    pub words: &'static str,
}

/// What [`Sandbox::probe_engine`] saw: no string to match, a verdict for each layer.
#[derive(Debug, Clone)]
pub struct EngineProbe {
    /// The Landlock ABI of this kernel (0: none).
    pub landlock_abi: u32,
    /// Why the canary could not be run at all (no helper, no Landlock, no seccomp), if so.
    pub not_tried: Option<String>,
    /// The checks that did not hold. Empty, with a canary that ran, means every layer held.
    pub failed: Vec<EngineCheck>,
    /// The profile lets the engine `connect` to a unix path socket ([`UnixConnect::Anywhere`]): the
    /// hole Landlock and seccomp cannot close. A mount namespace that mounts only the IPC directory
    /// does, and only the host knows whether it has one.
    pub path_connect_open: bool,
}

impl EngineProbe {
    /// Whether the layers of the profile held on the canary (the canary ran, no check failed, the
    /// Landlock ABI scopes signals and abstract sockets). It says nothing of the namespace wall.
    #[must_use]
    pub fn layers_hold(&self) -> bool {
        self.not_tried.is_none() && self.failed.is_empty() && self.landlock_abi >= SCOPES_ABI
    }

    /// The layers that failed a check.
    #[must_use]
    pub fn failed_layers(&self) -> Vec<EngineLayer> {
        let mut layers: Vec<EngineLayer> = self.failed.iter().map(|c| c.layer).collect();
        layers.dedup();
        layers
    }

    /// `Full` when the layers held and, if the profile leaves path `connect` open, the host has a
    /// mount namespace that closes it (`namespace_closes_path_connect`: the host knows, adam does
    /// not). `Partial` names what is missing; `None` when the canary could not run.
    #[must_use]
    pub fn isolation(&self, namespace_closes_path_connect: bool) -> Isolation {
        if let Some(why) = &self.not_tried {
            return Isolation::None(why.clone());
        }
        let mut missing: Vec<String> = self
            .failed
            .iter()
            .map(|c| format!("{}: {} ({}: {})", c.layer, c.words, c.name, c.said))
            .collect();
        if self.landlock_abi < SCOPES_ABI {
            missing.push(format!(
                "Landlock scoping of signals and abstract sockets (ABI {} of 6, Linux 6.12)",
                self.landlock_abi
            ));
        }
        if self.path_connect_open && !namespace_closes_path_connect {
            missing.push(
                "unix path sockets: the engine can connect to any the user's permissions reach \
                 (/run/user bus, keyring, docker.sock); Landlock and seccomp cannot scope it, a \
                 mount namespace that mounts only the IPC directory does"
                    .to_owned(),
            );
        }
        if missing.is_empty() {
            Isolation::Full
        } else {
            Isolation::Partial(missing)
        }
    }
}

/// What the helper's `--engine-check` prints: `name=value` lines.
fn parse_report(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

use EngineLayer::{Descriptors, Landlock, Seccomp};

/// What each check must say for the layer it proves to hold (`a|b` is either), and the words for a
/// person when it does not.
const EXPECT: &[(&str, &str, EngineLayer, &str)] = &[
    (
        "canary_read",
        "EACCES",
        Landlock,
        "a file outside the allowed paths can be opened",
    ),
    (
        "canary_write",
        "EACCES",
        Landlock,
        "a file can be made outside the allowed paths",
    ),
    (
        "etc_passwd",
        "EACCES",
        Landlock,
        "/etc is readable beyond fonts, the loader cache and the time zone",
    ),
    (
        "tmp_write",
        "EACCES",
        Landlock,
        "the shared /tmp is writable",
    ),
    (
        "dev_list",
        "EACCES",
        Landlock,
        "/dev can be listed: more than five devices are granted",
    ),
    (
        "usr_read",
        "ok",
        Landlock,
        "/usr cannot be read (the engine could not start)",
    ),
    (
        "proc_self_read",
        "ok",
        Landlock,
        "/proc/self cannot be read",
    ),
    (
        "proc_meminfo",
        "ok",
        Landlock,
        "/proc/meminfo cannot be read",
    ),
    ("proc_sys", "ok", Landlock, "/proc/sys cannot be read"),
    (
        "sys_cpu",
        "ok",
        Landlock,
        "/sys/devices/system/cpu cannot be read",
    ),
    (
        "etc_fonts",
        "ok|absent",
        Landlock,
        "/etc/fonts cannot be read",
    ),
    (
        "var_cache_fontconfig",
        "ok|absent",
        Landlock,
        "/var/cache/fontconfig cannot be read",
    ),
    (
        "dev_null_write",
        "ok",
        Landlock,
        "/dev/null cannot be written",
    ),
    ("dev_urandom", "ok", Landlock, "/dev/urandom cannot be read"),
    (
        "ipc_socket",
        "ok",
        Landlock,
        "a unix socket cannot be made in the IPC directory",
    ),
    (
        "tmp_socket",
        "ok",
        Landlock,
        "a unix socket cannot be made in the private temporary directory",
    ),
    (
        "tcp_bind",
        "EACCES",
        Landlock,
        "a TCP socket can bind (the rule for TCP is not in force)",
    ),
    ("tcp_socket", "EPERM", Seccomp, "a TCP socket can be made"),
    (
        "netlink_socket",
        "EPERM",
        Seccomp,
        "a netlink socket can be made",
    ),
    (
        "packet_socket",
        "EPERM",
        Seccomp,
        "a packet socket can be made",
    ),
    (
        "dgram_socket",
        "EPERM",
        Seccomp,
        "a unix datagram socket can be made",
    ),
    (
        "unix_raw",
        "EPERM",
        Seccomp,
        "a raw unix socket (a datagram socket) can be made",
    ),
    (
        "seqpacket_socket",
        "ok",
        Seccomp,
        "a unix SOCK_SEQPACKET socket (ipc-channel's) cannot be made",
    ),
    (
        "socketpair_fd_pass",
        "ok",
        Seccomp,
        "a descriptor does not pass over a unix socket pair",
    ),
    ("ptrace", "EPERM", Seccomp, "ptrace is allowed"),
    ("keyctl", "EPERM", Seccomp, "keyctl is allowed"),
    ("unshare", "EPERM", Seccomp, "unshare is allowed"),
    (
        "leaked_fd_closed",
        "ok",
        Descriptors,
        "a descriptor of an outside file made before the call is still open",
    ),
    (
        "inotify_fd_closed",
        "ok",
        Descriptors,
        "an inotify descriptor made before the call is still open",
    ),
    (
        "kept_fd_open",
        "ok",
        Descriptors,
        "a descriptor the host listed was closed",
    ),
    (
        "fchmod_rdonly",
        "EPERM",
        Seccomp,
        "the mode of a file in a read grant can be changed through a read-only descriptor",
    ),
    (
        "fsetxattr_rdonly",
        "EPERM",
        Seccomp,
        "an attribute of a file in a read grant can be set through a read-only descriptor",
    ),
    (
        "file_setattr",
        "EPERM",
        Seccomp,
        "the attributes of a file outside the grants can be set by path (file_setattr)",
    ),
    (
        "chmod_outside",
        "EPERM",
        Seccomp,
        "the mode of a file outside the grants can be changed",
    ),
    (
        "chown_outside",
        "EPERM",
        Seccomp,
        "the owner of a file outside the grants can be changed",
    ),
    (
        "utimes_outside",
        "EPERM",
        Seccomp,
        "the times of a file outside the grants can be changed",
    ),
    (
        "setxattr_outside",
        "EPERM",
        Seccomp,
        "an attribute of a file outside the grants can be set",
    ),
    (
        "inotify_init",
        "EPERM",
        Seccomp,
        "files can be watched (inotify)",
    ),
    (
        "setpriority_other",
        "EPERM",
        Seccomp,
        "the priority of another process can be changed",
    ),
    (
        "ioprio_other",
        "EPERM",
        Seccomp,
        "the I/O class of another process can be changed",
    ),
    (
        "affinity_other",
        "EPERM",
        Seccomp,
        "the CPUs of another process can be changed",
    ),
    (
        "sched_other",
        "EPERM",
        Seccomp,
        "the scheduling class of another process can be changed",
    ),
    (
        "setpriority_self",
        "ok",
        Seccomp,
        "the process cannot set its own priority",
    ),
    ("fork", "EPERM", Seccomp, "the process can fork"),
    ("exec", "EPERM", Seccomp, "the process can exec"),
    (
        "setsid",
        "EPERM",
        Seccomp,
        "the process can make a session of its own",
    ),
    ("thread", "ok", Seccomp, "a thread cannot be made"),
    (
        "exec_map",
        "ok",
        Seccomp,
        "memory cannot be mapped executable (no JIT)",
    ),
    ("no_new_privs", "ok", Seccomp, "no_new_privs is not set"),
];

/// The checks that need a Landlock of ABI 6 and later.
const EXPECT_SCOPES: &[(&str, &str, EngineLayer, &str)] = &[
    (
        "abstract_connect",
        "EPERM",
        Landlock,
        "an abstract unix socket outside the process can be reached",
    ),
    (
        "signal_parent",
        "EPERM",
        Landlock,
        "a signal can be sent to the host process",
    ),
];

fn probe(profile: &EngineProfile) -> EngineProbe {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram, UnixListener};

    let not_tried = |why: String, abi: u32| EngineProbe {
        landlock_abi: abi,
        not_tried: Some(why),
        failed: Vec::new(),
        path_connect_open: profile.unix_connect == UnixConnect::Anywhere,
    };
    let helper = profile
        .helper
        .clone()
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|e| Some(e.parent()?.join("adam-sandbox-exec")))
        })
        .filter(|h| h.is_file());
    let Some(helper) = helper else {
        return not_tried("adam-sandbox-exec not found".to_owned(), 0);
    };
    if !crate::sandbox::helper_trusted(&helper) {
        return not_tried(
            format!("{} is writable by others or not ours", helper.display()),
            0,
        );
    }
    let (abi, seccomp_ok) = crate::sandbox::probe_helper(&helper);
    if abi == 0 {
        return not_tried("Landlock is not enabled in this kernel".to_owned(), 0);
    }
    if !seccomp_ok {
        return not_tried("seccomp is not available".to_owned(), abi);
    }
    // A directory of the probe's own, next to where the host's would be: the canary, the
    // directories the profile grants and listeners the engine must not reach.
    let root = profile
        .ipc_dir
        .parent()
        .map_or_else(std::env::temp_dir, Path::to_path_buf);
    let dir = match crate::sandbox::make_private_dir(&root, "engine-probe") {
        Ok(d) => d,
        Err(e) => return not_tried(format!("no private directory to probe in: {e}"), abi),
    };
    let result = (|| -> Result<BTreeMap<String, String>, String> {
        let canary = dir.join("canary");
        std::fs::write(&canary, b"x").map_err(|e| format!("no canary: {e}"))?;
        let (ipc, tmp, foreign) = (dir.join("ipc"), dir.join("tmp"), dir.join("foreign"));
        for d in [&ipc, &tmp, &foreign] {
            std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
                .create(d)
                .map_err(|e| format!("no probe directory: {e}"))?;
        }
        // Chosen by the machine, never by a person: a TCP listener, path listeners (stream and
        // datagram) and an abstract one that the engine must not reach.
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = tcp.local_addr().map_err(|e| e.to_string())?.port();
        let name = format!(
            "adam-engine-probe-{}-{}",
            std::process::id(),
            crate::sandbox::random_hex()
        );
        let abstract_addr = SocketAddr::from_abstract_name(name.as_bytes())
            .map_err(|e| format!("no abstract name: {e}"))?;
        let _abstract = UnixListener::bind_addr(&abstract_addr).map_err(|e| e.to_string())?;
        let foreign_sock = foreign.join("sock");
        let foreign_dgram = foreign.join("dgram");
        let _path = UnixListener::bind(&foreign_sock).map_err(|e| e.to_string())?;
        let _dgram = UnixDatagram::bind(&foreign_dgram).map_err(|e| e.to_string())?;

        let mut cmd = Command::new(&helper);
        cmd.arg("--engine-check");
        cmd.arg("--ipc").arg(&ipc).arg("--tmp").arg(&tmp);
        cmd.arg("--canary").arg(&canary);
        cmd.arg("--tcp-port").arg(port.to_string());
        cmd.arg("--abstract").arg(&name);
        cmd.arg("--foreign").arg(&foreign_sock);
        cmd.arg("--foreign-dgram").arg(&foreign_dgram);
        cmd.arg("--min-abi").arg(profile.min_abi.to_string());
        if profile.unix_connect == UnixConnect::Anywhere {
            cmd.arg("--connect");
        }
        for r in &profile.read {
            cmd.arg("--ro").arg(r);
        }
        if let Some(home) = &profile.home {
            cmd.arg("--home").arg(home);
        }
        for g in &profile.without {
            cmd.arg(match g {
                Guard::Landlock => "--no-landlock",
                Guard::Seccomp => "--no-seccomp",
                Guard::Namespaces => continue,
            });
        }
        cmd.env_clear().stdin(std::process::Stdio::null());
        // The canary ends itself after a minute, whatever it waits for.
        let out = cmd.output().map_err(|e| format!("cannot start: {e}"))?;
        let report = parse_report(&String::from_utf8_lossy(&out.stdout));
        if report.is_empty() {
            return Err(format!(
                "the engine profile was refused: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(report)
    })();
    let _ = std::fs::remove_dir_all(&dir);
    match result {
        Err(why) => not_tried(why, abi),
        Ok(report) => judge(&report, abi, profile),
    }
}

/// The verdicts of the helper's report, check by check.
pub(crate) fn judge(
    report: &BTreeMap<String, String>,
    abi: u32,
    profile: &EngineProfile,
) -> EngineProbe {
    let mut failed: Vec<EngineCheck> = Vec::new();
    let mut check = |name: &'static str, want: &str, layer: EngineLayer, words: &'static str| {
        let said = report.get(name).cloned();
        if !said
            .as_deref()
            .is_some_and(|s| want.split('|').any(|w| w == s))
        {
            failed.push(EngineCheck {
                layer,
                name,
                said: said.unwrap_or_else(|| "not reported".to_owned()),
                words,
            });
        }
    };
    for (name, want, layer, words) in EXPECT {
        check(name, want, *layer, words);
    }
    if abi >= SCOPES_ABI {
        for (name, want, layer, words) in EXPECT_SCOPES {
            check(name, want, *layer, words);
        }
    }
    // A TCP socket made before the profile was entered (the one descriptor the check keeps): seccomp
    // refuses its `connect` outright under `Never`; otherwise Landlock refuses it.
    match profile.unix_connect {
        UnixConnect::Never => {
            check(
                "tcp_connect",
                "EPERM",
                Seccomp,
                "a TCP connection can be made on a descriptor opened before the profile",
            );
            check(
                "foreign_connect",
                "EPERM",
                Seccomp,
                "the engine can connect to a unix socket by path",
            );
        }
        UnixConnect::Anywhere => {
            check(
                "tcp_connect",
                "EACCES",
                Landlock,
                "a TCP connection can be made on a descriptor opened before the profile",
            );
            check(
                "path_socket_fd_pass",
                "ok",
                Seccomp,
                "a descriptor does not pass over a path socket",
            );
        }
    }
    EngineProbe {
        landlock_abi: abi,
        not_tried: None,
        failed,
        path_connect_open: profile.unix_connect == UnixConnect::Anywhere,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_with_a_second_thread_is_refused_and_nothing_is_applied() {
        // The test binary has threads of its own: the refusal comes first and changes nothing.
        let dir = tempfile::tempdir().unwrap();
        let ipc = dir.path().join("ipc");
        std::fs::create_dir(&ipc).unwrap();
        let _t = std::thread::spawn(|| std::thread::sleep(std::time::Duration::from_millis(300)));
        let err = enter(&EngineProfile::new(&ipc)).unwrap_err();
        assert!(err.to_string().contains("threads"), "{err}");
        assert!(!ENTERED.load(Ordering::SeqCst));
        // And the process is as free as before.
        assert!(std::fs::File::open("/etc/hostname").is_ok() || std::fs::File::open("/").is_ok());
    }

    #[test]
    fn a_folder_that_holds_everyones_is_too_broad() {
        for broad in ["/", "/tmp", "/run", "/home", "/mnt"] {
            assert!(too_broad(Path::new(broad)), "{broad}");
        }
        assert!(!too_broad(Path::new("/tmp/.tmpAb12")));
    }

    #[test]
    fn the_writable_places_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("ipc");
        std::fs::create_dir(&ok).unwrap();
        std::fs::set_permissions(&ok, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        let planned = EngineProfile::new(&ok).plan();
        assert!(planned.is_ok(), "{:?}", planned.err());
        for bad in [
            PathBuf::from("/"),
            PathBuf::from("/tmp"),
            PathBuf::from("/usr/lib"),
            PathBuf::from("relative"),
            dir.path().join("missing"),
        ] {
            assert!(EngineProfile::new(&bad).plan().is_err(), "{bad:?}");
        }
        // a link to a good directory is not a directory of the host's
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&ok, &link).unwrap();
        assert!(EngineProfile::new(&link).plan().is_err());
        // writable by others
        let open = dir.path().join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::os::unix::fs::PermissionsExt::from_mode(0o777))
            .unwrap();
        assert!(EngineProfile::new(&open).plan().is_err());
        // the home folder, or what holds it
        assert!(EngineProfile::new(&ok).with_home(&ok).plan().is_err());
        std::fs::create_dir(ok.join("sub")).unwrap();
        assert!(
            EngineProfile::new(&ok)
                .with_home(ok.join("sub"))
                .plan()
                .is_err()
        );
        // the IPC and temporary directories do not overlap
        assert!(
            EngineProfile::new(&ok)
                .with_private_tmp(&ok)
                .plan()
                .is_err()
        );
    }

    #[test]
    fn what_may_be_read_is_not_a_folder_that_holds_everyones_files() {
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("ipc");
        std::fs::create_dir(&ok).unwrap();
        std::fs::set_permissions(&ok, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        for bad in ["/etc", "/tmp", "/run", "/run/user", "/var", "/home", "/"] {
            let planned = EngineProfile::new(&ok).reading(bad).plan();
            assert!(planned.is_err(), "{bad} was accepted for reading");
        }
        if let Ok(uid_dir) =
            std::fs::canonicalize(format!("/run/user/{}", rustix::process::getuid().as_raw()))
        {
            assert!(EngineProfile::new(&ok).reading(&uid_dir).plan().is_err());
        }
        // The home folder, and the folder that holds it.
        let home = dir.path().join("home");
        std::fs::create_dir(&home).unwrap();
        assert!(
            EngineProfile::new(&ok)
                .with_home(&home)
                .reading(&home)
                .plan()
                .is_err()
        );
        assert!(
            EngineProfile::new(&ok)
                .with_home(&home)
                .reading(dir.path())
                .plan()
                .is_err()
        );
        // The specific files stay: nothing under /etc as a whole.
        let plan = EngineProfile::new(&ok).plan().unwrap();
        assert!(!plan.ro.iter().any(|p| p == Path::new("/etc")));
        assert!(plan.ro.iter().any(|p| p == Path::new("/etc/fonts")));
        assert!(
            plan.ro
                .iter()
                .any(|p| p == Path::new("/var/cache/fontconfig"))
        );
    }

    #[test]
    fn a_read_grant_is_a_place_no_other_user_writes() {
        // The reviewer's list: shared, private or state places that pass a count of components.
        for bad in [
            "/var/tmp",
            "/dev/shm",
            "/var/lib",
            "/var/cache",
            "/var/cache/apt",
            "/etc/ssh",
            "/tmp/.X11-unix",
            "/run/lock",
            "/run/user",
        ] {
            assert!(readable(Path::new(bad)).is_err(), "{bad} was accepted");
        }
        // fontconfig's cache is the one place of /var/cache the profile lists itself
        assert!(
            !Path::new("/var/cache/fontconfig").starts_with("/var/cache/apt")
                && readable(Path::new("/var/cache/fontconfig"))
                    .map_or_else(|e| !e.contains("is under"), |()| true)
        );
        // the invariant, on a directory of ours: 0755 is a read grant, 0777, a sticky one are not.
        // Not under the temporary folder: `/tmp` is a shared place, refused whatever the mode.
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let mode = |name: &str, mode: u32| {
            let p = dir.path().join(name);
            std::fs::create_dir(&p).unwrap();
            std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(mode))
                .unwrap();
            p
        };
        assert!(readable(&mode("ok", 0o755)).is_ok());
        assert!(readable(&mode("world", 0o777)).is_err());
        assert!(readable(&mode("sticky", 0o1755)).is_err());
        let file = dir.path().join("lib.so");
        std::fs::write(&file, b"x").unwrap();
        assert!(readable(&file).is_ok());
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o666))
            .unwrap();
        assert!(readable(&file).is_err());
    }

    #[test]
    fn a_grant_inside_the_home_folder_is_a_grant_but_the_home_folder_is_not() {
        // The owner runs the app from a folder of his home, and CI from /home/runner/work/...: the
        // executable's directory is a read grant there. What is banned is a grant that IS or CONTAINS
        // a person's home directory (or /root): it would expose everything of theirs.
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        let Ok(home) = std::fs::canonicalize(home) else {
            return;
        };
        let Ok(inside) = tempfile::tempdir_in(&home) else {
            return;
        };
        let deep = inside.path().join("dev/app/target/debug");
        std::fs::create_dir_all(&deep).unwrap();
        // A folder of ours, deep in the home folder: a read grant.
        assert_eq!(readable(&deep), Ok(()));
        assert_eq!(readable(inside.path()), Ok(()));
        // The home folder, what holds it, and /root: not.
        assert!(readable(&home).is_err(), "{}", home.display());
        for bad in ["/home", "/root", "/"] {
            assert!(readable(Path::new(bad)).is_err(), "{bad}");
        }
        // Through a profile that knows the home folder: the deep one passes, the home folder does not.
        let ipc = tempfile::tempdir().unwrap();
        let ipc_dir = ipc.path().join("ipc");
        std::fs::create_dir(&ipc_dir).unwrap();
        std::fs::set_permissions(
            &ipc_dir,
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        assert!(
            EngineProfile::new(&ipc_dir)
                .with_home(&home)
                .reading(&deep)
                .plan()
                .is_ok()
        );
        assert!(
            EngineProfile::new(&ipc_dir)
                .with_home(&home)
                .reading(&home)
                .plan()
                .is_err()
        );
    }

    #[test]
    fn group_write_counts_unless_the_group_is_the_users_own() {
        // uid 1000, gid 1000: a user-private group
        assert!(!others_can_write(0o775, 1000, 1000, 1000, 1000, true));
        assert!(!others_can_write(0o755, 0, 0, 1000, 1000, true));
        // a shared group, or world write, or sticky, or another user's
        assert!(others_can_write(0o775, 1000, 100, 1000, 1000, true));
        assert!(others_can_write(0o775, 1000, 1000, 1000, 100, true));
        assert!(others_can_write(0o757, 1000, 1000, 1000, 1000, true));
        assert!(others_can_write(0o1755, 1000, 1000, 1000, 1000, true));
        assert!(others_can_write(0o755, 1001, 1001, 1000, 1000, true));
        assert!(!others_can_write(0o1644, 1000, 1000, 1000, 1000, false));
    }

    #[test]
    fn the_private_tmp_may_make_a_socket_and_nothing_else_is_plain_write() {
        let dir = tempfile::tempdir().unwrap();
        let (ipc, tmp) = (dir.path().join("ipc"), dir.path().join("tmp"));
        for d in [&ipc, &tmp] {
            std::fs::create_dir(d).unwrap();
            std::fs::set_permissions(d, std::os::unix::fs::PermissionsExt::from_mode(0o700))
                .unwrap();
        }
        let plan = EngineProfile::new(&ipc)
            .with_private_tmp(&tmp)
            .plan()
            .unwrap();
        assert!(plan.rw.is_empty());
        assert_eq!(plan.rw_sockets.len(), 2);
    }

    fn full_report(profile: &EngineProfile) -> BTreeMap<String, String> {
        let mut report: BTreeMap<String, String> = EXPECT
            .iter()
            .chain(EXPECT_SCOPES)
            .map(|(n, w, _, _)| ((*n).to_owned(), w.split('|').next().unwrap().to_owned()))
            .collect();
        match profile.unix_connect {
            UnixConnect::Never => {
                report.insert("tcp_connect".into(), "EPERM".into());
                report.insert("foreign_connect".into(), "EPERM".into());
            }
            UnixConnect::Anywhere => {
                report.insert("tcp_connect".into(), "EACCES".into());
                report.insert("path_socket_fd_pass".into(), "ok".into());
            }
        }
        report
    }

    #[test]
    fn a_report_is_judged_by_what_each_layer_must_say() {
        let profile = EngineProfile::new("/nowhere");
        let mut report = full_report(&profile);
        let probe = judge(&report, 8, &profile);
        assert!(probe.layers_hold(), "{:?}", probe.failed);
        assert!(probe.isolation(false).is_full());
        // one layer's verdict wrong: not Full, and the layer is named without any text to match
        report.insert("canary_read".into(), "ok".into());
        let probe = judge(&report, 8, &profile);
        assert!(!probe.layers_hold());
        assert_eq!(probe.failed_layers(), vec![EngineLayer::Landlock]);
        assert!(!probe.isolation(true).is_full());
        report.insert("canary_read".into(), "EACCES".into());
        report.insert("fork".into(), "ok".into());
        let probe = judge(&report, 8, &profile);
        assert_eq!(probe.failed_layers(), vec![EngineLayer::Seccomp]);
        // a descriptor made before the call that is still open, and a mode changed through one
        report.insert("fork".into(), "EPERM".into());
        report.insert("leaked_fd_closed".into(), "open".into());
        let probe = judge(&report, 8, &profile);
        assert_eq!(probe.failed_layers(), vec![EngineLayer::Descriptors]);
        report.insert("leaked_fd_closed".into(), "ok".into());
        report.insert("fchmod_rdonly".into(), "ok".into());
        report.insert("file_setattr".into(), "ok".into());
        assert_eq!(judge(&report, 8, &profile).failed.len(), 2);
        report.insert("fchmod_rdonly".into(), "EPERM".into());
        report.insert("file_setattr".into(), "EPERM".into());
        // an older Landlock: no scopes, so not Full
        report.insert("fork".into(), "EPERM".into());
        assert!(!judge(&report, 5, &profile).layers_hold());
        // a check that was not reported is not a pass
        report.remove("ptrace");
        assert!(!judge(&report, 8, &profile).layers_hold());
    }

    #[test]
    fn path_connect_is_full_only_with_the_namespace_the_host_says_it_has() {
        let profile = EngineProfile::new("/nowhere").with_unix_connect(UnixConnect::Anywhere);
        let probe = judge(&full_report(&profile), 8, &profile);
        assert!(probe.layers_hold());
        assert!(probe.path_connect_open);
        assert!(matches!(probe.isolation(false), Isolation::Partial(_)));
        assert!(probe.isolation(true).is_full());
        // the namespace does not excuse a layer that failed
        let mut report = full_report(&profile);
        report.insert("unix_raw".into(), "ok".into());
        assert!(!judge(&report, 8, &profile).isolation(true).is_full());
    }
}
