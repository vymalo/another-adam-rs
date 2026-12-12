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
//! # What the profile allows
//!
//! | | |
//! |---|---|
//! | read and execute | `/usr`, `/lib*`, `/bin`, `/sbin`, `/etc/fonts`, `/etc/ld.so.cache`, `/etc/localtime`, the executable's directory, and the directories the host names ([`EngineProfile::reading`]) |
//! | read | `/proc/self`, `/proc/meminfo`, `/proc/cpuinfo`, `/proc/stat`, `/proc/sys`, `/sys/devices/system/cpu` |
//! | devices | `/dev/null`, `zero`, `full`, `random`, `urandom` |
//! | read and write | the IPC directory the host names (it may make a unix socket there) and a private temporary directory the host names ([`EngineProfile::with_private_tmp`]) |
//! | sockets | `AF_UNIX` only: `socket`, `socketpair`, `bind` in the IPC directory, `sendmsg` and `recvmsg` with `SCM_RIGHTS`; no datagram sockets; `connect` only under [`UnixConnect::Anywhere`] |
//! | threads, JIT | `clone` with `CLONE_THREAD`, `futex`, `epoll`, `eventfd`, `timerfd`, `mprotect` and `mmap` with `PROT_EXEC`, `memfd_create`, shared `mmap` |
//!
//! Denied: every file outside the list (the home folder, `/run/user`, `/tmp` itself, the rest of
//! `/etc`), TCP (Landlock ABI 4 and later: bind and connect; seccomp: no `AF_INET`, `AF_INET6`,
//! `AF_NETLINK`, `AF_PACKET`), abstract unix sockets and signals to other processes (Landlock ABI 6
//! scopes), and `ptrace`, `keyctl`, `add_key`, `mount`, `unshare`, `setns`, `bpf`, `perf_event_open`,
//! `io_uring`, `userfaultfd`, `process_vm_*`, `open_by_handle_at`, `TIOCSTI`, `kexec`, SysV and
//! POSIX IPC, and every other architecture's calls.
//!
//! **No resource limit is set.** In particular not `RLIMIT_AS` (SpiderMonkey reserves address space)
//! and never `RLIMIT_NPROC` (it counts every process of the user).
//!
//! # Where the spec could not be followed as written
//!
//! * **A private `/tmp`.** Without a mount namespace `/tmp` cannot be made private. The host makes a
//!   directory of its own (`0700`) and points the engine's `TMPDIR` at it; the profile grants that
//!   directory, and `/tmp` itself stays denied.
//! * **`connect` to the IPC path.** Landlock (ABI 8) does not govern `connect` to a path socket, and
//!   seccomp cannot read the address, so allowing `connect` allows it to *every* path socket the
//!   user's permissions reach (`/run/user/<uid>/bus`, the keyring, `docker.sock`). [`UnixConnect`]
//!   says so: the default closes `connect`, and the host passes a descriptor or has the engine
//!   `bind` and `accept`. `Anywhere` is there for a channel that connects by name (`ipc-channel`,
//!   which uses `SOCK_SEQPACKET`, kept allowed), and the probe then reports `Partial`: **this profile
//!   alone cannot close it**. A mount namespace that mounts only the IPC directory does (no other
//!   path exists to connect to), so a host that runs the engine inside one may report the engine
//!   isolated; one that does not, may not.
//!
//! # Reporting
//!
//! [`Sandbox::probe_engine`] runs the real profile in a process of its own (`adam-sandbox-exec`),
//! on a canary: a file outside the allowed paths cannot be opened, TCP is refused, a descriptor
//! passes over a unix socket pair and over a path socket, `ptrace` is refused, and more. It says
//! [`Isolation::Full`] only when every one holds; a host never reports the engine as isolated from
//! a kernel version alone.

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
const ETC: &[&str] = &["/etc/fonts", "/etc/ld.so.cache", "/etc/localtime"];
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
            if real == Path::new("/") {
                return Err("a read path is the root".to_owned());
            }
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
            rw: tmp.into_iter().collect(),
            rw_sockets: vec![ipc],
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

fn unavailable(why: impl Into<String>) -> ConfineError {
    ConfineError::Unavailable(why.into())
}

/// Confine this process: see [`Sandbox::enter_current_process`].
fn enter(profile: &EngineProfile) -> Result<(), ConfineError> {
    // Everything that can be checked without changing the process is checked first, so a refusal
    // that is not about the kernel leaves it as it was.
    let n = threads().map_err(unavailable)?;
    if n != 1 {
        return Err(unavailable(format!(
            "the process has {n} threads: a thread that exists keeps its rights, so the profile is \
             entered before the first one is made"
        )));
    }
    let plan = profile.plan().map_err(unavailable)?;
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
        return Err(unavailable("the process has entered its profile already"));
    }
    // From here the process changes, and a failure leaves it **more** confined than it was, never
    // less: the host must end the process (it is not an engine that can be trusted with a page).
    let partly = |why: String| {
        unavailable(format!(
            "{why}; the process is partly confined and must be ended"
        ))
    };
    helper::set_no_new_privs().map_err(partly)?;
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
        .map_err(partly)?;
    }
    if !profile.without_guard(Guard::Seccomp) {
        // A failing seccomp is a program the kernel rejects: an empty one.
        let program = if profile.fail.contains(&Guard::Seccomp) {
            Vec::new()
        } else {
            program
        };
        helper::install_program(&program).map_err(partly)?;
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
    /// profile says). It never runs the process with fewer layers than it was asked for. An error
    /// that says the process is *partly confined* means a system call failed after the first layer
    /// was on: end the process.
    ///
    /// # Errors
    ///
    /// [`ConfineError::Unavailable`] with the reason.
    pub fn enter_current_process(profile: &EngineProfile) -> Result<(), ConfineError> {
        enter(profile)
    }

    /// What [`enter_current_process`](Self::enter_current_process) really does on this machine, shown
    /// by running it in a process of its own on a canary (see the module). `Full` only when every
    /// layer held; `Partial` names what did not; `None` when it cannot be tried at all.
    ///
    /// Blocks for a moment (one short process). Call it at start, never from a page's path.
    #[must_use]
    pub fn probe_engine(profile: &EngineProfile) -> Isolation {
        probe(profile)
    }
}

// --- the probe ---------------------------------------------------------------------------------

/// What the helper's `--engine-check` prints: `name=value` lines.
fn parse_report(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

/// What each check must say for the layer it proves to hold, and the words for a person when it does
/// not.
const EXPECT: &[(&str, &str, &str)] = &[
    (
        "canary_read",
        "EACCES",
        "Landlock: a file outside the allowed paths can be opened",
    ),
    (
        "canary_write",
        "EACCES",
        "Landlock: a file can be made outside the allowed paths",
    ),
    (
        "etc_passwd",
        "EACCES",
        "Landlock: /etc is readable beyond fonts, the loader cache and the time zone",
    ),
    (
        "tmp_write",
        "EACCES",
        "Landlock: the shared /tmp is writable",
    ),
    (
        "usr_read",
        "ok",
        "Landlock: /usr cannot be read (the engine could not start)",
    ),
    (
        "proc_self_read",
        "ok",
        "Landlock: /proc/self cannot be read",
    ),
    (
        "ipc_socket",
        "ok",
        "Landlock: a unix socket cannot be made in the IPC directory",
    ),
    ("tcp_socket", "EPERM", "seccomp: a TCP socket can be made"),
    (
        "tcp_bind",
        "EACCES",
        "Landlock: a TCP socket can bind (the rule for TCP is not in force)",
    ),
    (
        "netlink_socket",
        "EPERM",
        "seccomp: a netlink socket can be made",
    ),
    (
        "packet_socket",
        "EPERM",
        "seccomp: a packet socket can be made",
    ),
    (
        "seqpacket_socket",
        "ok",
        "a unix SOCK_SEQPACKET socket (ipc-channel's) cannot be made",
    ),
    (
        "dgram_socket",
        "EPERM",
        "seccomp: a unix datagram socket can be made",
    ),
    ("ptrace", "EPERM", "seccomp: ptrace is allowed"),
    ("keyctl", "EPERM", "seccomp: keyctl is allowed"),
    ("unshare", "EPERM", "seccomp: unshare is allowed"),
    (
        "socketpair_fd_pass",
        "ok",
        "a descriptor does not pass over a unix socket pair",
    ),
    ("thread", "ok", "a thread cannot be made"),
    (
        "exec_map",
        "ok",
        "memory cannot be mapped executable (no JIT)",
    ),
    ("no_new_privs", "ok", "no_new_privs is not set"),
];

/// The checks that need a Landlock of ABI 6 and later.
const EXPECT_SCOPES: &[(&str, &str, &str)] = &[
    (
        "abstract_connect",
        "EPERM",
        "Landlock scope: an abstract unix socket outside the process can be reached",
    ),
    (
        "signal_parent",
        "EPERM",
        "Landlock scope: a signal can be sent to the host process",
    ),
];

fn probe(profile: &EngineProfile) -> Isolation {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener};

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
        return Isolation::None("adam-sandbox-exec not found".to_owned());
    };
    if !crate::sandbox::helper_trusted(&helper) {
        return Isolation::None(format!(
            "{} is writable by others or not ours",
            helper.display()
        ));
    }
    let (abi, seccomp_ok) = crate::sandbox::probe_helper(&helper);
    if abi == 0 {
        return Isolation::None("Landlock is not enabled in this kernel".to_owned());
    }
    if !seccomp_ok {
        return Isolation::None("seccomp is not available".to_owned());
    }
    // A directory of the probe's own, next to where the host's would be: the canary, the
    // directories the profile grants and a listener the engine must not reach.
    let root = profile
        .ipc_dir
        .parent()
        .map_or_else(std::env::temp_dir, Path::to_path_buf);
    let dir = match crate::sandbox::make_private_dir(&root, "engine-probe") {
        Ok(d) => d,
        Err(e) => return Isolation::None(format!("no private directory to probe in: {e}")),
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
        // Chosen by the machine, never by a person: a TCP listener, a path listener and an abstract
        // one that the engine must not reach (and a path one it may reach under `Anywhere`).
        let tcp = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = tcp.local_addr().map_err(|e| e.to_string())?.port();
        let name = format!("adam-engine-probe-{}", std::process::id());
        let abstract_addr = SocketAddr::from_abstract_name(name.as_bytes())
            .map_err(|e| format!("no abstract name: {e}"))?;
        let _abstract = UnixListener::bind_addr(&abstract_addr).map_err(|e| e.to_string())?;
        let foreign_sock = foreign.join("sock");
        let _path = UnixListener::bind(&foreign_sock).map_err(|e| e.to_string())?;

        let mut cmd = Command::new(&helper);
        cmd.arg("--engine-check");
        cmd.arg("--ipc").arg(&ipc).arg("--tmp").arg(&tmp);
        cmd.arg("--canary").arg(&canary);
        cmd.arg("--tcp-port").arg(port.to_string());
        cmd.arg("--abstract").arg(&name);
        cmd.arg("--foreign").arg(&foreign_sock);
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
        cmd.env_clear();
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
        Err(why) => Isolation::None(why),
        Ok(report) => judge(&report, abi, profile),
    }
}

/// `Full` or what is missing, from the helper's report.
pub(crate) fn judge(
    report: &BTreeMap<String, String>,
    abi: u32,
    profile: &EngineProfile,
) -> Isolation {
    let mut missing: Vec<String> = Vec::new();
    fn check(
        missing: &mut Vec<String>,
        report: &BTreeMap<String, String>,
        name: &str,
        want: &str,
        words: &str,
    ) {
        match report.get(name) {
            Some(got) if got == want => {}
            Some(got) => missing.push(format!("{words} ({name}: {got})")),
            None => missing.push(format!("{words} ({name}: not reported)")),
        }
    }

    for (name, want, words) in EXPECT {
        check(&mut missing, report, name, want, words);
    }
    if abi >= SCOPES_ABI {
        for (name, want, words) in EXPECT_SCOPES {
            check(&mut missing, report, name, want, words);
        }
    } else {
        missing.push(format!(
            "Landlock scoping of signals and abstract sockets (ABI {abi} of 6, Linux 6.12)"
        ));
    }
    // A TCP socket made before the profile was entered (the one descriptor the check keeps): seccomp
    // refuses its `connect` outright under `Never`; otherwise Landlock refuses it.
    let tcp_connect = match profile.unix_connect {
        UnixConnect::Never => "EPERM",
        UnixConnect::Anywhere => "EACCES",
    };
    check(
        &mut missing,
        report,
        "tcp_connect",
        tcp_connect,
        "a TCP connection can be made on a descriptor opened before the profile",
    );
    // The descriptor that goes over a path socket the engine made, and whether `connect` is closed.
    match profile.unix_connect {
        UnixConnect::Never => {
            check(
                &mut missing,
                report,
                "foreign_connect",
                "EPERM",
                "seccomp: the engine can connect to a unix socket by path",
            );
        }
        UnixConnect::Anywhere => {
            check(
                &mut missing,
                report,
                "path_socket_fd_pass",
                "ok",
                "a descriptor does not pass over a path socket",
            );
            // Said, not hidden: this is the hole the profile cannot close.
            if report.get("foreign_connect").map(String::as_str) == Some("ok") {
                missing.push(
                    "unix path sockets: the engine can connect to any the user's permissions reach \
                     (/run/user bus, keyring, docker.sock): Landlock cannot scope it. A mount \
                     namespace that mounts only the IPC directory closes it; a host that has \
                     that layer on reports Full, one that has not reports this"
                        .to_owned(),
                );
            } else {
                missing.push("unix path sockets: connect is allowed".to_owned());
            }
        }
    }
    if missing.is_empty() {
        Isolation::Full
    } else {
        Isolation::Partial(missing)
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
    fn a_report_is_judged_by_what_each_layer_must_say() {
        let profile = EngineProfile::new("/nowhere");
        let mut full: BTreeMap<String, String> = EXPECT
            .iter()
            .chain(EXPECT_SCOPES)
            .map(|(n, w, _)| ((*n).to_owned(), (*w).to_owned()))
            .collect();
        full.insert("foreign_connect".into(), "EPERM".into());
        full.insert("tcp_connect".into(), "EPERM".into());
        full.insert("path_socket_fd_pass".into(), "skipped".into());
        assert!(judge(&full, 8, &profile).is_full());
        // one layer's verdict wrong: not Full, and the words name it
        full.insert("canary_read".into(), "ok".into());
        let Isolation::Partial(m) = judge(&full, 8, &profile) else {
            panic!("expected partial")
        };
        assert!(m.iter().any(|w| w.contains("Landlock: a file outside")));
        // an older Landlock: partial, naming the scopes
        full.insert("canary_read".into(), "EACCES".into());
        assert!(!judge(&full, 5, &profile).is_full());
        // a check that was not reported is not a pass
        full.remove("ptrace");
        assert!(!judge(&full, 8, &profile).is_full());
    }
}
