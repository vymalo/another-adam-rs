//! The command sandbox of a local agent (ADR 0116): what a command may read, write, reach and
//! signal, chosen at start by what the machine supports and reported by
//! [`Confine::isolation`].
//!
//! Three layers, each closing what the others cannot:
//!
//! | Layer | Provided by | What it closes |
//! |---|---|---|
//! | mount, pid, ipc, uts and (network off) net namespaces | the host's `bwrap` (bubblewrap), at a fixed root-owned path, **probed** at start | the rest of the home folder does not exist (so no `chmod`, `stat` or listing of it either: Landlock cannot see metadata), a private `/tmp`, `/dev/shm` and `/proc`, no `/run/user`, no other process |
//! | Landlock | `adam-sandbox-exec` | files by path, TCP when the network is off, abstract sockets, signals to other processes |
//! | seccomp | `adam-sandbox-exec` | sockets, ptrace, keyrings, namespaces, `TIOCSTI`, other-architecture calls ([`seccomp`](crate::seccomp)) |
//!
//! [`Isolation::Full`] needs all three, **shown working** at start by running the real wrapper on a
//! canary, and the network off: a command with the network on can send what it reads anywhere, so
//! while the [`NetworkSwitch`] is on the sandbox says [`Partial`](Isolation::Partial). `Full` also
//! needs a Landlock of ABI 6 (Linux 6.12) for the signal and abstract-socket scopes. Without `bwrap`
//! the command still runs under Landlock and seccomp and the sandbox says `Partial`; a host never
//! offers a mode that does not ask on anything but `Full`. A sandbox that cannot be made at all
//! **refuses** the command ([`ConfineError::Unavailable`]): it never runs it bare.
//!
//! On macOS the walls are Seatbelt's, and the sandbox is at most `Partial`: see `seatbelt`. The policy, the
//! network switch, the environment and the rules about git are the same on both systems.
//!
//! The sandbox never writes to, restores or deletes anything of the person's: the folder's git is
//! mounted read-only, whole (see `gitguard`), and a command that needs to write to git is one the app
//! asks about. [`git_refusal_note`] explains git's refusal.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use adam_workspace::{
    Confine, ConfineError, Confined, Confinement, Ended, Enforcement, Isolation, ProcessLimits,
    Stopped,
};
use async_trait::async_trait;
use tokio::process::Command;

use crate::cargo_env;
use crate::child;
use crate::gitguard::GitPlan;
use crate::hostgit;
use crate::rlimits;

/// Whether a command may use the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// No network at all (not even loopback). The default.
    Off,
    /// TCP and UDP over IPv4 and IPv6, and nothing else. Loopback services and the local network are
    /// reachable: the person turns this on for a command that needs it (`npm install`). The sandbox
    /// is then only [`Partial`](Isolation::Partial): never unattended.
    On,
}

/// The network setting of a sandbox, which **the host** holds and flips (a settings switch, a button
/// on the approval): the model has no way to reach it. Cloning shares the setting. Read when each
/// command starts.
#[derive(Debug, Clone, Default)]
pub struct NetworkSwitch(Arc<AtomicBool>);

impl NetworkSwitch {
    /// A switch set to `network`.
    #[must_use]
    pub fn new(network: Network) -> Self {
        Self(Arc::new(AtomicBool::new(network == Network::On)))
    }

    /// The setting now.
    #[must_use]
    pub fn get(&self) -> Network {
        if self.0.load(Ordering::SeqCst) {
            Network::On
        } else {
            Network::Off
        }
    }

    /// Change the setting, for the commands that start after this.
    pub fn set(&self, network: Network) {
        self.0.store(network == Network::On, Ordering::SeqCst);
    }
}

/// A guard the tests of this crate remove, to show that it is what stops an escape. Only usable with
/// the `test-util` feature.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// The namespaces (`bwrap`).
    Namespaces,
    /// Landlock.
    Landlock,
    /// The seccomp filter.
    Seccomp,
}

/// What a command may touch. Decided once, when it is made: nothing in the folder is read again to
/// widen it.
#[derive(Debug, Clone)]
pub struct SandboxPolicy {
    pub(crate) work: PathBuf,
    pub(crate) temp_root: PathBuf,
    pub(crate) read: Vec<PathBuf>,
    network: NetworkSwitch,
    env_allow: Vec<String>,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    helper: Option<PathBuf>,
    home: Option<PathBuf>,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    tmp_size: u64,
    pub(crate) git: GitPlan,
    #[cfg(feature = "test-util")]
    without: Vec<Guard>,
    #[cfg(feature = "test-util")]
    bwrap: Option<PathBuf>,
}

/// The variables a command inherits unless the policy says more: locale and terminal, no secrets.
pub const ENV_ALLOW: &[&str] = &[
    "LANG",
    "LANGUAGE",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "LC_COLLATE",
    "LC_NUMERIC",
    "LC_TIME",
    "TERM",
    "TZ",
    "USER",
    "LOGNAME",
    "NO_COLOR",
    "COLORTERM",
    "SHELL",
];

/// The read-only system directories. Seatbelt's profile names its own; this list is what a folder may not
/// hold and what the cargo rules count as readable.
#[cfg(target_os = "macos")]
const SYSTEM: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/System",
    "/Library",
    "/private/etc",
];
/// The read-only system directories.
#[cfg(target_os = "linux")]
const SYSTEM: &[&str] = &[
    "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/etc",
];

/// Where a folder may not be: a system directory, or a place the system or an application keeps its state.
#[cfg(target_os = "macos")]
const NOT_A_WORK_FOLDER: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/System",
    "/Library",
    "/Applications",
    "/opt",
    "/dev",
    "/cores",
    "/private/etc",
    "/private/var/db",
    "/private/var/root",
    "/private/var/run",
];
/// Where a folder may not be: a system directory, or a place the desktop keeps live sockets.
#[cfg(target_os = "linux")]
const NOT_A_WORK_FOLDER: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/libx32",
    "/etc",
    "/proc",
    "/sys",
    "/dev",
    "/boot",
    "/var",
    "/root",
    "/run/user",
    "/run/systemd",
    "/run/dbus",
    "/run/docker",
    "/run/podman",
    "/snap",
];

/// The developer toolchains under the home folder, each read (and executed), none written: a
/// short, named list. Credentials (`~/.cargo/credentials.toml`, `~/.npmrc`, `~/.ssh`) are not in it.
const TOOLCHAINS: &[&str] = &[
    ".cargo/bin",
    ".cargo/config.toml",
    ".cargo/config",
    ".cargo/registry",
    ".cargo/git",
    ".rustup",
    ".nvm/versions",
    ".local/bin",
    ".volta",
    ".bun/bin",
    ".pyenv/versions",
    ".asdf/installs",
    ".local/share/mise/installs",
    ".sdkman/candidates",
    "go/bin",
    ".gitconfig",
    ".config/git/config",
];

/// Homebrew's programs, read-only. Not its `var` (databases) and not its `etc`, except the certificates and git's
/// configuration. `/usr/local` is in the profile of the system.
#[cfg(target_os = "macos")]
const HOMEBREW: &[&str] = &[
    "/opt/homebrew/bin",
    "/opt/homebrew/sbin",
    "/opt/homebrew/lib",
    "/opt/homebrew/libexec",
    "/opt/homebrew/include",
    "/opt/homebrew/share",
    "/opt/homebrew/opt",
    "/opt/homebrew/Cellar",
    "/opt/homebrew/Frameworks",
    "/opt/homebrew/etc/ca-certificates",
    "/opt/homebrew/etc/openssl@3",
    "/opt/homebrew/etc/gitconfig",
    "/usr/local/etc/ca-certificates",
    "/usr/local/etc/openssl@3",
    "/usr/local/etc/gitconfig",
];

/// The files of `/proc` that name no process, and `/sys` for the processor count: all a build asks.
#[cfg(target_os = "linux")]
const PROC_FILES: &[&str] = &[
    "/proc/meminfo",
    "/proc/cpuinfo",
    "/proc/stat",
    "/proc/loadavg",
    "/proc/uptime",
    "/proc/version",
    "/proc/filesystems",
    "/proc/sys",
    "/sys/devices/system/cpu",
];

#[cfg(target_os = "linux")]
const DEVICES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
];

/// The default size of a command's private `/tmp`.
pub const TMP_SIZE: u64 = 1 << 30;
/// The size of its private home folder.
#[cfg(target_os = "linux")]
const HOME_SIZE: u64 = 256 << 20;
/// The size of its private `/dev/shm`.
#[cfg(target_os = "linux")]
const SHM_SIZE: u64 = 64 << 20;

impl SandboxPolicy {
    /// The policy for a command in `work`, with `temp_root` for what the sandbox makes per command
    /// (a folder of the host's own, outside `work`, which the sandbox creates private to the user).
    #[must_use]
    pub fn new(work: impl Into<PathBuf>, temp_root: impl Into<PathBuf>) -> Self {
        let work = work.into();
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| h.is_absolute());
        #[cfg(target_os = "linux")]
        let mut read: Vec<PathBuf> = SYSTEM.iter().map(PathBuf::from).collect();
        #[cfg(target_os = "macos")]
        let mut read: Vec<PathBuf> = HOMEBREW.iter().map(PathBuf::from).collect();
        if let Some(home) = &home {
            read.extend(TOOLCHAINS.iter().map(|t| home.join(t)));
        }
        let git = GitPlan::decide(&work);
        Self {
            work,
            temp_root: temp_root.into(),
            read,
            network: NetworkSwitch::default(),
            env_allow: ENV_ALLOW.iter().map(|s| (*s).to_owned()).collect(),
            helper: None,
            home,
            tmp_size: TMP_SIZE,
            git,
            #[cfg(feature = "test-util")]
            without: Vec::new(),
            #[cfg(feature = "test-util")]
            bwrap: None,
        }
    }

    /// The work folder.
    #[must_use]
    pub fn work(&self) -> &Path {
        &self.work
    }

    /// The same, for a home folder other than `$HOME` (a test's, or an account the app runs as).
    /// The toolchain list is rebuilt under it.
    #[must_use]
    pub fn with_home(mut self, home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        self.read
            .retain(|p| !self.home.as_ref().is_some_and(|h| p.starts_with(h)));
        self.read.extend(TOOLCHAINS.iter().map(|t| home.join(t)));
        self.home = Some(home);
        self
    }

    /// The same, with the network switch the host holds.
    #[must_use]
    pub fn with_network(mut self, network: NetworkSwitch) -> Self {
        self.network = network;
        self
    }

    /// The same, reading `path` too.
    #[must_use]
    pub fn reading(mut self, path: impl Into<PathBuf>) -> Self {
        self.read.push(path.into());
        self
    }

    /// The same, inheriting the host's variable `name` too (a short list: no secrets).
    #[must_use]
    pub fn inheriting(mut self, name: impl Into<String>) -> Self {
        self.env_allow.push(name.into());
        self
    }

    /// The same, with the helper at `path`. Linux only: macOS needs no helper.
    #[must_use]
    pub fn with_helper(mut self, path: impl Into<PathBuf>) -> Self {
        self.helper = Some(path.into());
        self
    }

    /// The same, with a private `/tmp` of at most `bytes`. Not enforced on macOS, where the sandbox says so.
    #[must_use]
    pub fn with_tmp_size(mut self, bytes: u64) -> Self {
        self.tmp_size = bytes;
        self
    }

    /// The same, without `guard`.
    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    #[must_use]
    pub fn without(mut self, guard: Guard) -> Self {
        self.without.push(guard);
        self
    }

    /// The same, with `path` as the only `bwrap` (on macOS, `sandbox-exec`) to try.
    #[cfg(feature = "test-util")]
    #[doc(hidden)]
    #[must_use]
    pub fn with_bwrap(mut self, path: impl Into<PathBuf>) -> Self {
        self.bwrap = Some(path.into());
        self
    }

    /// The `sandbox-exec` a test gave.
    #[cfg(target_os = "macos")]
    pub(crate) fn wrapper(&self) -> Option<PathBuf> {
        #[cfg(feature = "test-util")]
        {
            self.bwrap.clone()
        }
        #[cfg(not(feature = "test-util"))]
        {
            None
        }
    }

    #[cfg(target_os = "linux")]
    fn without_guard(&self, _guard: Guard) -> bool {
        #[cfg(feature = "test-util")]
        {
            self.without.contains(&_guard)
        }
        #[cfg(not(feature = "test-util"))]
        {
            false
        }
    }

    /// Why the folder is too much to run unattended in, if it is.
    fn folder_problem(&self) -> Option<String> {
        let Ok(work) = std::fs::canonicalize(&self.work) else {
            return Some("the folder does not exist".to_owned());
        };
        if !work.is_dir() {
            return Some("the folder is not a directory".to_owned());
        }
        if work == Path::new("/") {
            return Some("the folder is the root".to_owned());
        }
        for bad in NOT_A_WORK_FOLDER {
            if work.starts_with(bad) {
                return Some(format!("the folder is inside {bad}"));
            }
        }
        for sys in SYSTEM {
            if Path::new(sys).starts_with(&work) {
                return Some("the folder holds system directories".to_owned());
            }
        }
        if let Some(home) = self
            .home
            .as_ref()
            .and_then(|h| std::fs::canonicalize(h).ok())
        {
            if home.starts_with(&work) {
                return Some("the folder is the home folder or holds it".to_owned());
            }
            // Hidden folders of the home (`~/.ssh`, `~/.mozilla`, `~/.config`, `~/.local/share/keyrings`)
            // are where a person keeps credentials and profiles: none is a work folder.
            if let Ok(rel) = work.strip_prefix(&home)
                && rel
                    .components()
                    .next()
                    .and_then(|c| c.as_os_str().to_str())
                    .is_some_and(|c| {
                        c.starts_with('.') || (cfg!(target_os = "macos") && c == "Library")
                    })
            {
                return Some("the folder is inside a hidden folder of the home folder".to_owned());
            }
        }
        if let Ok(root) = std::fs::canonicalize(&self.temp_root)
            && (root.starts_with(&work) || work.starts_with(&root))
        {
            return Some("the sandbox's temporary folder and the work folder overlap".to_owned());
        }
        None
    }
}

#[cfg(target_os = "macos")]
use crate::seatbelt::Found;

/// What the machine offers, found once.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
pub(crate) struct Found {
    bwrap: Option<PathBuf>,
    helper: Option<PathBuf>,
    landlock: u32,
    seccomp: bool,
    /// `bwrap` takes `--size` for a `tmpfs` (0.8 and later): else the private mounts are unlimited.
    size: bool,
    /// Why a layer is missing, in words a person reads.
    notes: Vec<String>,
}

/// The sandbox of a local agent's commands: a [`Confine`] that wraps the command in the layers the
/// machine supports.
#[derive(Debug)]
pub struct Sandbox {
    pub(crate) policy: SandboxPolicy,
    pub(crate) found: Found,
}

/// Where a trusted `bwrap` may be: fixed paths, never `PATH`.
#[cfg(target_os = "linux")]
const BWRAP: &[&str] = &["/usr/bin/bwrap"];

/// Whether `path` is a file only root may change: owned by root, not writable by group or others,
/// and so is every directory above it.
pub(crate) fn root_owned(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(real) = std::fs::canonicalize(path) else {
        return false;
    };
    let ok = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0);
    ok(&real) && real.ancestors().skip(1).all(ok)
}

/// Whether the helper may be trusted: ours or root's, and not writable by everyone (a group-writable
/// build output is the user's own group on a desktop; an installed one is root's, `0755`).
#[cfg(target_os = "linux")]
pub(crate) fn helper_trusted(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let me = rustix::process::geteuid().as_raw();
    std::fs::metadata(path)
        .is_ok_and(|m| m.is_file() && (m.uid() == 0 || m.uid() == me) && m.mode() & 0o002 == 0)
}

/// Pick the sandbox this machine supports for `policy`: probes once (a few commands), so call it at
/// start. Read [`isolation`](Confine::isolation) of the result before offering a mode that never
/// asks.
#[must_use]
pub fn sandbox_best_effort(policy: SandboxPolicy) -> Arc<Sandbox> {
    Arc::new(Sandbox::detect(policy))
}

/// A random suffix for a directory name.
pub(crate) fn random_hex() -> String {
    use std::io::Read as _;
    let mut b = [0u8; 8];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_err()
    {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        b = (n as u64).to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A new private directory `<root>/<prefix>-<pid>-<random>`: never one that exists. `root` is the sandbox's temporary
/// root, a folder of the host's own, and is given `0700`. One with the sticky bit is shared with others (`/tmp` is
/// one): it is refused and left as it is.
pub(crate) fn make_private_dir(root: &Path, prefix: &str) -> io::Result<PathBuf> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if own_dir(root)?.mode() & STICKY != 0 {
        return Err(refused(root, "is a folder others share"));
    }
    // Nobody else may list or enter what commands keep in it.
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))?;
    new_dir(root, prefix)
}

/// A new private directory beside what the host made, for the engine probe. `root` only holds it and is **never
/// changed**, so one where others could rename it away (writable by them, and not sticky) is refused.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn make_probe_dir(root: &Path) -> io::Result<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let mode = own_dir(root)?.mode();
    if mode & 0o022 != 0 && mode & STICKY == 0 {
        return Err(refused(root, "can be written by others"));
    }
    new_dir(root, "engine-probe")
}

/// The sticky bit: in a folder that has it, only an entry's owner may rename or remove the entry.
const STICKY: u32 = 0o1000;

fn refused(root: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!("{} {why}", root.display()),
    )
}

/// `root` as a real directory of ours (not a link, not another user's), made `0700` if nothing is there.
fn own_dir(root: &Path) -> io::Result<std::fs::Metadata> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    if std::fs::symlink_metadata(root).is_err() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(root)?;
    }
    let m = std::fs::symlink_metadata(root)?;
    if !m.is_dir() || m.uid() != rustix::process::geteuid().as_raw() {
        return Err(refused(root, "is not a directory of ours"));
    }
    Ok(m)
}

/// `<root>/<prefix>-<pid>-<random>`, `0700`, with the sandbox's marker in it.
pub(crate) fn new_dir(root: &Path, prefix: &str) -> io::Result<PathBuf> {
    for _ in 0..8 {
        let dir = root.join(format!("{prefix}-{}-{}", std::process::id(), random_hex()));
        match mark_new_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free name for a private directory",
    ))
}

/// Make `dir`, `0700` and with the sandbox's marker in it. Never one that exists.
pub(crate) fn mark_new_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(dir)?;
    // What marks a directory as one the sandbox made: the sweep removes nothing else.
    std::fs::write(dir.join(MARKER), std::process::id().to_string())
}

/// The first part of the name of a command's folders under macOS's `/var/folders`, which other programs share.
pub(crate) const USER_DIR_PREFIX: &str = "adam_sandbox";

/// The file inside a directory the sandbox made.
const MARKER: &str = ".adam-sandbox";

/// Remove what a process that is gone left in `root`: only directories **we made** (they hold the
/// marker), never one found by its name alone.
pub(crate) fn sweep(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        let mut parts = name.splitn(3, '-');
        let (Some(prefix), Some(pid)) = (parts.next(), parts.next()) else {
            continue;
        };
        if !matches!(prefix, "run" | "probe" | USER_DIR_PREFIX) {
            continue;
        }
        if let Ok(pid) = pid.parse::<u32>()
            && e.path().join(MARKER).is_file()
            && !alive(pid)
        {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Whether a process has this id.
#[cfg(target_os = "linux")]
fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Whether a process has this id: only "no such process" says there is none.
#[cfg(target_os = "macos")]
fn alive(pid: u32) -> bool {
    i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .is_some_and(|pid| rustix::process::test_kill_process(pid) != Err(rustix::io::Errno::SRCH))
}

/// What a wrapped command runs.
#[cfg(target_os = "linux")]
enum Target<'a> {
    /// The command.
    Program(&'a OsStr, &'a [OsString]),
    /// The helper's own check of what was applied, with a file that must not be readable.
    Check(&'a Path),
}

#[cfg(target_os = "linux")]
impl Sandbox {
    /// [`sandbox_best_effort`], not shared.
    #[must_use]
    pub fn detect(policy: SandboxPolicy) -> Self {
        let mut notes = Vec::new();
        // What a process that is gone left in the temporary root goes, if the root is ours.
        if make_private_dir(&policy.temp_root, "probe-check")
            .and_then(std::fs::remove_dir_all)
            .is_ok()
        {
            sweep(&policy.temp_root);
        }
        let helper = policy
            .helper
            .clone()
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|e| Some(e.parent()?.join("adam-sandbox-exec")))
            })
            .filter(|h| h.is_file());
        let helper = match helper {
            Some(h) if helper_trusted(&h) => Some(h),
            Some(h) => {
                notes.push(format!("{} is writable by others or not ours", h.display()));
                None
            }
            None => None,
        };
        let (mut landlock, mut seccomp) = helper.as_deref().map_or((0, false), probe_helper);
        if policy.without_guard(Guard::Landlock) {
            landlock = 0;
        }
        if policy.without_guard(Guard::Seccomp) {
            seccomp = false;
        }
        let mut found = Found {
            bwrap: None,
            helper,
            landlock,
            seccomp,
            size: true,
            notes,
        };
        let mut sandbox = Self {
            policy,
            found: found.clone(),
        };
        // The namespaces, with the real wrapper (bwrap and the helper), on a canary.
        if !sandbox.policy.without_guard(Guard::Namespaces) {
            for candidate in sandbox.bwrap_candidates() {
                if !candidate.exists() {
                    continue;
                }
                if !root_owned(&candidate) {
                    found.notes.push(format!(
                        "{} is not owned by root alone",
                        candidate.display()
                    ));
                    continue;
                }
                sandbox.found.bwrap = Some(candidate.clone());
                let mut tried = sandbox.probe();
                // An old `bwrap` has no `--size`: say so, and go without (the mounts are then
                // unlimited, which is a missing guard, so `Partial`).
                if let Err(why) = &tried
                    && (why.contains("--size") || why.contains("Unknown option"))
                {
                    sandbox.found.size = false;
                    tried = sandbox.probe();
                    if tried.is_ok() {
                        found.size = false;
                        found.notes.push(
                            "bwrap does not take --size: the private /tmp, home and /dev/shm have no size limit"
                                .to_owned(),
                        );
                    }
                }
                match tried {
                    Ok(()) => {
                        found.bwrap = Some(candidate);
                        break;
                    }
                    Err(why) => {
                        found
                            .notes
                            .push(format!("bwrap {}: {why}", candidate.display()));
                        sandbox.found.bwrap = None;
                    }
                }
            }
        }
        sandbox.found = found.clone();
        // Without namespaces, the helper alone must show its guards work too.
        if found.bwrap.is_none()
            && found.helper.is_some()
            && let Err(why) = sandbox.probe()
        {
            found.notes.push(format!("the helper alone: {why}"));
            found.landlock = 0;
            found.seccomp = false;
        }
        sandbox.found = found;
        sandbox
    }

    fn bwrap_candidates(&self) -> Vec<PathBuf> {
        #[cfg(feature = "test-util")]
        if let Some(b) = &self.policy.bwrap {
            return vec![b.clone()];
        }
        BWRAP.iter().map(PathBuf::from).collect()
    }

    /// Run the real wrapper on a canary: a file outside the folder must not be readable, and a unix
    /// socket and (network off) a TCP socket must be refused.
    fn probe(&self) -> Result<(), String> {
        let dir = make_private_dir(&self.policy.temp_root, "probe")
            .map_err(|e| format!("no private directory: {e}"))?;
        let result = (|| {
            let canary = dir.join("canary");
            std::fs::write(&canary, b"x").map_err(|e| format!("no canary: {e}"))?;
            let run = RunDir::at(dir.clone());
            let mut cmd = if self.found.helper.is_some() {
                self.wrap(
                    Target::Check(&canary),
                    &self.policy.work,
                    Network::Off,
                    &run,
                    &BTreeMap::new(),
                )
            } else {
                let script = format!("test ! -e '{}' && test ! -e /run/user", canary.display());
                self.wrap(
                    Target::Program(
                        OsStr::new("/bin/bash"),
                        &[OsString::from("-c"), OsString::from(script)],
                    ),
                    &self.policy.work,
                    Network::Off,
                    &run,
                    &BTreeMap::new(),
                )
            }
            .map_err(|e| e.to_string())?;
            let out = cmd
                .as_std_mut()
                .output()
                .map_err(|e| format!("cannot start: {e}"))?;
            if out.status.success() {
                Ok(())
            } else {
                Err(format!(
                    "the canary check failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ))
            }
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    /// The paths of `read` that exist.
    fn read_paths(&self, network: Network) -> Vec<PathBuf> {
        let mut seen: Vec<PathBuf> = Vec::new();
        for p in &self.policy.read {
            if p.exists() && !seen.contains(p) {
                seen.push(p.clone());
            }
        }
        if network == Network::On {
            for p in resolver_dirs() {
                if !seen.contains(&p) {
                    seen.push(p);
                }
            }
        }
        seen
    }

    /// The command that runs `target` in the layers this machine has.
    fn wrap(
        &self,
        target: Target<'_>,
        cwd: &Path,
        network: Network,
        run: &RunDir,
        env: &BTreeMap<OsString, OsString>,
    ) -> Result<Command, ConfineError> {
        let namespaced = self.found.bwrap.is_some();
        let mut cmd = if let Some(bwrap) = &self.found.bwrap {
            let mut c = Command::new(bwrap);
            c.args(self.namespace_args(cwd, network, run, env));
            c.arg("--");
            if self.found.helper.is_some() {
                c.arg("/.adam/exec");
                c.args(self.helper_args(network, true, run, &target));
            }
            c
        } else if let Some(helper) = &self.found.helper {
            let mut c = Command::new(helper);
            c.args(self.helper_args(network, false, run, &target));
            c
        } else {
            return Err(ConfineError::Unavailable("no sandbox backend".to_owned()));
        };
        match target {
            Target::Program(program, args) => {
                cmd.arg(program).args(args);
            }
            Target::Check(_) => {}
        }
        cmd.current_dir(cwd);
        // The wrapper itself starts from nothing: what the command sees is set by `--setenv` (inside
        // `bwrap`), or is the helper's own environment.
        cmd.env_clear();
        if !namespaced {
            cmd.envs(env);
        }
        Ok(cmd)
    }

    /// `bwrap`'s arguments up to the program: the namespaces, the environment and what the command
    /// sees.
    fn namespace_args(
        &self,
        cwd: &Path,
        network: Network,
        run: &RunDir,
        env: &BTreeMap<OsString, OsString>,
    ) -> Vec<OsString> {
        let mut a: Vec<OsString> = Vec::new();
        for f in [
            "--die-with-parent",
            "--new-session",
            "--unshare-user-try",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--unshare-cgroup-try",
            "--clearenv",
        ] {
            a.push(f.into());
        }
        if network == Network::Off {
            a.push("--unshare-net".into());
        }
        for (k, v) in env {
            a.push("--setenv".into());
            a.push(k.into());
            a.push(v.into());
        }
        // The system: a link (`/bin` -> `usr/bin`) is made again, a directory is bound read-only.
        for dir in SYSTEM {
            let p = Path::new(dir);
            match std::fs::read_link(p) {
                Ok(target) => {
                    a.push("--symlink".into());
                    a.push(target.into());
                    a.push(p.into());
                }
                Err(_) if p.is_dir() => bind(&mut a, "--ro-bind", p, p),
                Err(_) => {}
            }
        }
        let sized = self.found.size;
        let tmpfs = |a: &mut Vec<OsString>, size: u64, at: &Path| {
            if sized {
                a.push("--size".into());
                a.push(size.to_string().into());
            }
            a.push("--tmpfs".into());
            a.push(at.into());
        };
        for flag in [["--proc", "/proc"], ["--dev", "/dev"]] {
            a.push(flag[0].into());
            a.push(flag[1].into());
        }
        tmpfs(&mut a, SHM_SIZE, Path::new("/dev/shm"));
        tmpfs(&mut a, self.policy.tmp_size, Path::new("/tmp"));
        // The home folder is an empty, private, throw-away folder with only the toolchains in it.
        if let Some(home) = &self.policy.home {
            tmpfs(&mut a, HOME_SIZE, home);
        }
        for p in self.read_paths(network) {
            if SYSTEM.iter().any(|s| Path::new(s) == p) {
                continue;
            }
            bind(&mut a, "--ro-bind", &p, &p);
        }
        let work = self.canonical_work();
        bind(&mut a, "--bind", &work, &work);
        for (from, to) in &run.extra_ro {
            bind(&mut a, "--ro-bind", from, to);
        }
        // The folder's git directory is read-only, whole: a command reads history and cannot commit,
        // switch or configure.
        for (from, to) in self.policy.git.ro_binds() {
            bind(&mut a, "--ro-bind", &from, &to);
        }
        let profile = run.path.join("profile");
        if profile.exists()
            && let Some(home) = &self.policy.home
        {
            bind(&mut a, "--ro-bind", &profile, &home.join(".profile"));
        }
        // The machine's login startup files are not run: `/etc/profile` and `/etc/profile.d` are the sandbox's own,
        // empty. A login shell would otherwise run the desktop's scripts there (an input method that logs through
        // `systemd-cat`, which opens the journal's unix socket, which this sandbox refuses: "Failed to create
        // stream fd" before every command's output). What they give a command, its `PATH`, the sandbox sets.
        let (etc_profile, etc_profile_d) =
            (run.path.join("etc-profile"), run.path.join("etc-profile.d"));
        if etc_profile.is_file() && etc_profile_d.is_dir() {
            for (own, system) in [
                (&etc_profile, "/etc/profile"),
                (&etc_profile_d, "/etc/profile.d"),
            ] {
                let system = Path::new(system);
                // Only over what is there as a plain file or folder: a link is another file's.
                if std::fs::symlink_metadata(system).is_ok_and(|m| !m.file_type().is_symlink()) {
                    bind(&mut a, "--ro-bind", own, system);
                }
            }
        }
        if let Some(helper) = &self.found.helper {
            bind(&mut a, "--ro-bind", helper, Path::new("/.adam/exec"));
        }
        a.push("--chdir".into());
        a.push(cwd.into());
        a
    }

    fn helper_args(
        &self,
        network: Network,
        namespaced: bool,
        run: &RunDir,
        target: &Target<'_>,
    ) -> Vec<OsString> {
        let mut a: Vec<OsString> = Vec::new();
        let mut flag = |f: &str| a.push(f.into());
        if network == Network::On {
            flag("--net");
        }
        if !namespaced {
            // No pid namespace to hold the group, no IPC namespace to hold SysV and POSIX IPC.
            flag("--no-regroup");
            flag("--no-ipc");
        }
        // A layer the machine does not have is said, not assumed: the sandbox reports `Partial`.
        if self.found.landlock == 0 {
            flag("--no-landlock");
        }
        if !self.found.seccomp {
            flag("--no-seccomp");
        }
        // A test of a kernel without Landlock: the helper must be told not to apply it, or it refuses.
        if self.policy.without_guard(Guard::Landlock) {
            flag("--pretend-no-landlock");
        }
        let work = self.canonical_work();
        let mut rule = |kind: &str, p: &Path| {
            a.push(kind.into());
            a.push(p.into());
        };
        for p in self.read_paths(network) {
            rule("--ro", &p);
        }
        for (from, to) in &run.extra_ro {
            rule("--ro", if namespaced { to } else { from });
        }
        for p in PROC_FILES {
            rule("--ro", Path::new(p));
        }
        if namespaced {
            rule("--ro", Path::new("/proc"));
            rule("--rw", Path::new("/tmp"));
            rule("--rw", Path::new("/dev/shm"));
            if let Some(home) = &self.policy.home {
                rule("--rw", home);
            }
        } else {
            rule("--rw", &run.path.join("tmp"));
            rule("--rw", &run.path.join("home"));
        }
        for p in DEVICES {
            rule("--dev", Path::new(p));
        }
        if namespaced {
            // `bwrap --dev` makes a private devpts: a terminal pair of its own, not the person's.
            rule("--dev", Path::new("/dev/ptmx"));
            rule("--dev", Path::new("/dev/pts"));
        }
        rule("--rw", &work);
        for p in self.policy.git.read_dirs() {
            rule("--ro", &p);
        }
        if let Target::Check(canary) = target {
            a.push("--check".into());
            a.push((*canary).into());
        }
        a.push("--".into());
        a
    }

    /// What was trusted at start is looked at again when it is used: a helper or a `bwrap` that was replaced, or
    /// deleted, since then stops the command (it is never run bare).
    fn recheck(&self) -> Result<(), ConfineError> {
        if let Some(helper) = &self.found.helper
            && !helper_trusted(helper)
        {
            return Err(ConfineError::Unavailable(format!(
                "the command was not run: {} is gone, or is no longer ours",
                helper.display()
            )));
        }
        if let Some(bwrap) = &self.found.bwrap
            && !root_owned(bwrap)
        {
            return Err(ConfineError::Unavailable(format!(
                "the command was not run: {} is gone, or is no longer root's alone",
                bwrap.display()
            )));
        }
        Ok(())
    }

    fn namespaced(&self) -> bool {
        self.found.bwrap.is_some()
    }

    /// What this system holds, before what the policy adds: what is missing, or the `None` that says why nothing holds.
    fn system_isolation(&self) -> Result<Vec<String>, Isolation> {
        let f = &self.found;
        let landlock_ok = f.helper.is_some() && f.landlock >= 1 && f.seccomp;
        if f.bwrap.is_none() && !landlock_ok {
            let mut why = String::from("no namespaces and no Landlock with seccomp");
            for n in &f.notes {
                why.push_str(&format!("; {n}"));
            }
            if f.helper.is_none() {
                why.push_str("; adam-sandbox-exec not found");
            } else if f.landlock == 0 {
                why.push_str("; Landlock is not enabled in this kernel");
            } else if !f.seccomp {
                why.push_str("; seccomp is not available");
            }
            return Err(Isolation::None(why));
        }
        let mut missing: Vec<String> = Vec::new();
        if f.bwrap.is_none() {
            missing.push(
                "mount namespace: the home folder's other files exist and their metadata (mode, owner, \
                 times) can be read and changed; no private /tmp, /dev/shm, /proc; .git is not protected: a command can change its hooks and configuration, which a later git outside the sandbox would run"
                    .to_owned(),
            );
            missing
                .push("pid and ipc namespaces: setsid and SysV IPC are refused instead".to_owned());
        }
        for n in &f.notes {
            missing.push(format!("({n})"));
        }
        if f.helper.is_none() {
            missing.push("Landlock and seccomp (adam-sandbox-exec not found)".to_owned());
        } else {
            if f.landlock == 0 {
                missing.push("Landlock (not enabled in this kernel)".to_owned());
            } else if f.landlock < 6 {
                missing.push(format!(
                    "Landlock scoping of signals and abstract sockets (ABI {} of 6, Linux 6.12)",
                    f.landlock
                ));
            }
            if !f.seccomp {
                missing.push("seccomp filter".to_owned());
            }
        }
        Ok(missing)
    }
}

#[cfg(target_os = "linux")]
fn bind(a: &mut Vec<OsString>, flag: &str, from: &Path, to: &Path) {
    a.push(flag.into());
    a.push(from.into());
    a.push(to.into());
}

/// The directories name resolution needs besides `/etc`: where `/etc/resolv.conf` leads.
#[cfg(target_os = "linux")]
fn resolver_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(real) = std::fs::canonicalize("/etc/resolv.conf")
        && !real.starts_with("/etc")
        && !real.starts_with("/usr")
        && let Some(dir) = real.parent()
    {
        out.push(dir.to_path_buf());
    }
    out
}

#[cfg(target_os = "linux")]
pub(crate) fn probe_helper(helper: &Path) -> (u32, bool) {
    let Ok(out) = std::process::Command::new(helper).arg("--probe").output() else {
        return (0, false);
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let field = |name: &str| {
        text.split_whitespace()
            .find_map(|w| w.strip_prefix(name))
            .and_then(|v| v.strip_prefix('='))
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0)
    };
    (field("landlock"), field("seccomp") == 1)
}

/// The directories of toolchains that exist, newest `nvm` node first.
fn toolchain_path(home: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let node = home.join(".nvm/versions/node");
    if let Ok(entries) = std::fs::read_dir(&node) {
        let mut versions: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        versions.sort_by_key(|p| version_key(p));
        if let Some(newest) = versions.pop() {
            dirs.push(newest.join("bin"));
        }
    }
    for rel in [
        ".cargo/bin",
        ".local/bin",
        ".volta/bin",
        ".bun/bin",
        "go/bin",
    ] {
        dirs.push(home.join(rel));
    }
    dirs.retain(|d| d.is_dir());
    dirs
}

fn version_key(p: &Path) -> Vec<u64> {
    p.file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .trim_start_matches('v')
        .split('.')
        .map(|n| n.parse().unwrap_or(0))
        .collect()
}

#[cfg(target_os = "macos")]
const SYSTEM_PATH: &str =
    "/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";
#[cfg(target_os = "linux")]
const SYSTEM_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// The variables the sandbox sets itself, which the host's own setting never replaces.
const OWN: &[&str] = &[
    "PATH",
    "HOME",
    "TMPDIR",
    "BASH_ENV",
    "ENV",
    "IFS",
    "GIT_OPTIONAL_LOCKS",
    #[cfg(target_os = "macos")]
    crate::seatbelt::USER_DIR_SUFFIX,
];

/// Whether a variable the host set on the command may reach it: never one that changes how a program
/// starts (`LD_*`, `DYLD_*`), and never one the sandbox sets itself.
fn host_may_set(name: &str) -> bool {
    !(name.starts_with("LD_") || name.starts_with("DYLD_") || OWN.contains(&name))
}

/// The environment of a command: the sandbox's own variables, the inherited ones on the allow-list,
/// then what the host set on the command by name (a `None` removes). The sandbox's own are final.
fn command_env(
    allow: &[String],
    inherited: impl Fn(&str) -> Option<OsString>,
    own: BTreeMap<OsString, OsString>,
    explicit: &BTreeMap<OsString, Option<OsString>>,
) -> BTreeMap<OsString, OsString> {
    let mut env: BTreeMap<OsString, OsString> = BTreeMap::new();
    for name in allow {
        if host_may_set(name)
            && let Some(v) = inherited(name)
        {
            env.insert(name.into(), v);
        }
    }
    for (k, v) in explicit {
        let name = k.to_string_lossy();
        if !host_may_set(&name) {
            continue;
        }
        match v {
            Some(v) => {
                env.insert(k.clone(), v.clone());
            }
            None => {
                env.remove(k);
            }
        }
    }
    env.extend(own);
    env
}

impl Sandbox {
    pub(crate) fn canonical_work(&self) -> PathBuf {
        std::fs::canonicalize(&self.policy.work).unwrap_or_else(|_| self.policy.work.clone())
    }

    /// [`Confine::confine`] with the network given instead of read from the policy's switch.
    fn confine_with(
        &self,
        cmd: &mut Command,
        limits: &ProcessLimits,
        network: Network,
        host: bool,
    ) -> Result<Confined, ConfineError> {
        match self.isolation() {
            Isolation::None(reason) => {
                return Err(ConfineError::Unavailable(format!(
                    "no sandbox can be made here, so the command was not run: {reason}"
                )));
            }
            Isolation::Full | Isolation::Partial(_) => {}
            _ => return Err(ConfineError::Unavailable("unknown isolation".into())),
        }
        self.recheck()?;
        let work = self.canonical_work();
        let std_cmd = cmd.as_std();
        let program = std_cmd.get_program().to_owned();
        let args: Vec<OsString> = std_cmd.get_args().map(OsStr::to_owned).collect();
        let cwd = std_cmd
            .get_current_dir()
            .map_or_else(|| self.policy.work.clone(), Path::to_path_buf);
        let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
        if !cwd.starts_with(&work) {
            return Err(ConfineError::Invalid(format!(
                "the command's directory {} is not inside the sandbox's folder",
                cwd.display()
            )));
        }
        let explicit: BTreeMap<OsString, Option<OsString>> = std_cmd
            .get_envs()
            .map(|(k, v)| (k.to_owned(), v.map(OsStr::to_owned)))
            .collect();
        let via_shell = rlimits::is_shell(&program);
        let namespaced = self.namespaced();

        let mut run = RunDir::make(&self.policy.temp_root).map_err(|e| {
            ConfineError::Unavailable(format!("cannot make the command's private directory: {e}"))
        })?;
        if namespaced {
            std::fs::write(
                run.path.join("etc-profile"),
                "# The sandbox's own: the machine's login startup files are not run here.\n",
            )
            .and_then(|()| std::fs::create_dir(run.path.join("etc-profile.d")))
            .map_err(|e| {
                ConfineError::Unavailable(format!("cannot make the command's profile: {e}"))
            })?;
        }
        let home = self.policy.home.clone();
        let mut own: BTreeMap<OsString, OsString> = BTreeMap::new();
        if host {
            // The ignore rules the host's own git needs where the folder is (see `hostgit`): the same files
            // read-only at their own paths, and for a folder inside a larger repository a synthetic empty one.
            if let Some(enclosing) = hostgit::enclosing(&work) {
                let repo = run.path.join("enclosing-repo");
                hostgit::make_repository(&repo, enclosing.exclude.as_deref()).map_err(|e| {
                    ConfineError::Unavailable(format!(
                        "cannot make the ignore rules of the folder's repository: {e}"
                    ))
                })?;
                run.extra_ro.push((repo.clone(), repo.clone()));
                run.extra_ro
                    .extend(enclosing.ignores.into_iter().map(|p| (p.clone(), p)));
                own.insert("GIT_DIR".into(), repo.into());
                own.insert("GIT_WORK_TREE".into(), enclosing.top.into());
            }
            if let Some(home) = &home
                && let Some(global) = hostgit::global_excludes(
                    home,
                    &cwd,
                    explicit
                        .get(OsStr::new("XDG_CONFIG_HOME"))
                        .and_then(Option::as_deref)
                        .map(Path::new),
                )
            {
                // Seen at the path git looks at where there is a mount namespace; without one only the real path can
                // be read, so git is told that one.
                let seen = if namespaced {
                    global.named.clone()
                } else {
                    global.src.clone()
                };
                if !seen.starts_with(&work) {
                    run.extra_ro.push((global.src.clone(), seen.clone()));
                }
                // Git inside may not see the configuration that names the file (an `[include]`d one is not bound), so
                // it is told.
                if global.configured || seen != global.named {
                    own.insert("GIT_CONFIG_COUNT".into(), "1".into());
                    own.insert("GIT_CONFIG_KEY_0".into(), "core.excludesFile".into());
                    own.insert("GIT_CONFIG_VALUE_0".into(), seen.into());
                }
            }
        }
        let dirs = home.as_deref().map(toolchain_path).unwrap_or_default();
        let mut path = dirs.clone();
        path.extend(SYSTEM_PATH.split(':').map(PathBuf::from));
        let path = std::env::join_paths(path).unwrap_or_else(|_| SYSTEM_PATH.into());
        own.insert("PATH".into(), path);
        // `git status` and the like refresh the index, which writes: the folder's git is read-only, so
        // they are told not to take the optional lock, and read.
        own.insert("GIT_OPTIONAL_LOCKS".into(), "0".into());
        // The login shell of a command resets `PATH` in `/etc/profile`, and the person's own
        // `~/.profile` is not here: the sandbox writes the one that puts the toolchains back.
        if !dirs.is_empty() {
            let list = std::env::join_paths(&dirs)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            std::fs::write(
                run.path.join("profile"),
                format!("export PATH={}:\"$PATH\"\n", shell_quote(&list)),
            )
            .map_err(|e| {
                ConfineError::Unavailable(format!("cannot write the command's profile: {e}"))
            })?;
        }
        if namespaced {
            own.insert("TMPDIR".into(), "/tmp".into());
            if let Some(home) = &home {
                own.insert("HOME".into(), home.into());
            }
        } else {
            let (tmp, private) = (run.path.join("tmp"), run.path.join("home"));
            for d in [&tmp, &private] {
                std::fs::create_dir_all(d).map_err(|e| {
                    ConfineError::Unavailable(format!("cannot make the command's folders: {e}"))
                })?;
            }
            // macOS has no mount to put the profile at the person's home: it goes in the private one, for the
            // login shells of both kinds.
            #[cfg(target_os = "macos")]
            if run.path.join("profile").is_file() {
                for name in [".profile", ".zprofile"] {
                    std::fs::copy(run.path.join("profile"), private.join(name)).map_err(|e| {
                        ConfineError::Unavailable(format!(
                            "cannot write the command's profile: {e}"
                        ))
                    })?;
                }
            }
            #[cfg(target_os = "macos")]
            {
                run.user_dirs = self.user_dirs().map_err(|e| {
                    ConfineError::Unavailable(format!("cannot make the command's folders: {e}"))
                })?;
                if let Some(dirs) = &run.user_dirs {
                    own.insert(crate::seatbelt::USER_DIR_SUFFIX.into(), dirs.suffix.clone());
                }
            }
            own.insert("TMPDIR".into(), tmp.into());
            own.insert("HOME".into(), private.into());
            if let Some(home) = &home {
                // No namespace to hide the real home folder: the command gets a private one, and is
                // told where the toolchains and the git identity are.
                own.insert("CARGO_HOME".into(), home.join(".cargo").into());
                own.insert("RUSTUP_HOME".into(), home.join(".rustup").into());
                if home.join(".gitconfig").is_file() {
                    own.insert("GIT_CONFIG_GLOBAL".into(), home.join(".gitconfig").into());
                }
            }
        }
        // What the person's cargo configuration would break here, mended through the environment (only for
        // a variable the host did not set on the command). Not for the host's own git.
        if !host {
            let files = cargo_env::config_files(&work, &cwd, home.as_deref());
            let mut readable: Vec<PathBuf> = SYSTEM.iter().map(PathBuf::from).collect();
            #[cfg(target_os = "linux")]
            readable.extend(self.read_paths(network));
            #[cfg(target_os = "macos")]
            readable.extend(self.policy.read.iter().cloned());
            let setting = cargo_env::Setting {
                work: &work,
                home: home.as_deref(),
                readable: &readable,
                network_off: network == Network::Off,
                explicit: &explicit,
            };
            own.extend(cargo_env::overrides(&files, &setting));
        }
        let env = command_env(
            &self.policy.env_allow,
            |n| std::env::var_os(n),
            own,
            &explicit,
        );
        #[cfg(target_os = "linux")]
        let (mut wrapped, plan) = (
            self.wrap(Target::Program(&program, &args), &cwd, network, &run, &env)?,
            rlimits::plan(limits, true),
        );
        #[cfg(target_os = "macos")]
        let (mut wrapped, plan) = (
            self.wrap(&program, &args, &cwd, network, &run, &env)?,
            child::Plan {
                close_inherited: true,
                ..crate::darwin::plan(limits)
            },
        );
        child::install(&mut wrapped, plan);
        let held = Held {
            run,
            via_shell,
            #[cfg(target_os = "macos")]
            watch: crate::darwin::Watch::new(limits.memory),
        };
        *cmd = wrapped;
        Ok(Confined::held(*limits, Arc::new(held)))
    }
}

impl Confine for Sandbox {
    fn confine(&self, cmd: &mut Command, limits: &ProcessLimits) -> Result<Confined, ConfineError> {
        self.confine_with(cmd, limits, self.policy.network.get(), false)
    }

    /// The app's own `git` on the person's folder: in this sandbox, **with the network off whatever the
    /// switch says**, and refused (never run bare) when the sandbox cannot be made.
    fn confine_host(
        &self,
        cmd: &mut Command,
        limits: &ProcessLimits,
    ) -> Option<Result<Confined, ConfineError>> {
        Some(self.confine_with(cmd, limits, Network::Off, true))
    }

    fn describe(&self) -> Enforcement {
        #[cfg(target_os = "linux")]
        return crate::rlimits::Rlimits::new().describe();
        #[cfg(target_os = "macos")]
        crate::darwin::DarwinBackground::new().describe()
    }

    fn isolation(&self) -> Isolation {
        let mut missing = match self.system_isolation() {
            Ok(missing) => missing,
            Err(none) => return none,
        };
        if let Some(problem) = self.policy.folder_problem() {
            missing.push(problem);
        }
        missing.extend(self.policy.git.problems());
        if let Some(drift) = self.policy.git.drift() {
            missing.push(drift);
        }
        if self.policy.network.get() == Network::On {
            missing.push(
                "the network is on: a command can send what it reads to anywhere, so it is not unattended"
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

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A command's private directory: made new, never one that exists, removed with the command.
pub(crate) struct RunDir {
    pub(crate) path: PathBuf,
    owned: bool,
    /// Files and folders this command may read besides the usual ones, as (the file, where the command sees it): the
    /// ignore rules the host's own git needs ([`hostgit`]).
    pub(crate) extra_ro: Vec<(PathBuf, PathBuf)>,
    #[cfg(target_os = "macos")]
    pub(crate) user_dirs: Option<crate::seatbelt::UserDirs>,
}

impl RunDir {
    pub(crate) fn make(root: &Path) -> io::Result<Self> {
        let path = make_private_dir(root, "run")?;
        Ok(Self {
            path,
            owned: true,
            extra_ro: Vec::new(),
            #[cfg(target_os = "macos")]
            user_dirs: None,
        })
    }

    /// A directory that someone else removes (the probe's).
    #[cfg(target_os = "linux")]
    fn at(path: PathBuf) -> Self {
        Self {
            path,
            owned: false,
            extra_ro: Vec::new(),
        }
    }
}

impl Drop for RunDir {
    fn drop(&mut self) {
        if self.owned {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// What the sandbox keeps for one command: its private directory, removed when the command's handle
/// is dropped (a command a timeout or a cancel ended included). It touches nothing of the person's.
struct Held {
    run: RunDir,
    via_shell: bool,
    #[cfg(target_os = "macos")]
    watch: crate::darwin::Watch,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = &self.run;
    }
}

#[async_trait]
impl Confinement for Held {
    async fn stop(&self) {
        #[cfg(target_os = "macos")]
        self.watch.stop();
    }

    #[cfg(target_os = "macos")]
    fn spawn(&self, cmd: &mut Command) -> Option<io::Result<tokio::process::Child>> {
        Some(self.watch.spawn(cmd))
    }

    async fn finish(&self, limits: &ProcessLimits, ended: Ended) -> Option<Stopped> {
        #[cfg(target_os = "macos")]
        if let Some(stopped) = self.watch.finish() {
            return Some(stopped);
        }
        rlimits::stopped_by_rlimit(limits, ended, self.via_shell)
    }
}

/// How the system words a write the sandbox refused: a read-only mount says so, Seatbelt does not.
#[cfg(target_os = "linux")]
const WRITE_REFUSED: &str = "Read-only file system";
#[cfg(target_os = "macos")]
const WRITE_REFUSED: &str = "Operation not permitted";

/// What to tell the model when a command's output shows git refused to write: the folder's git is
/// read-only here on purpose. `None` when the output says nothing of the kind.
#[must_use]
pub fn git_refusal_note(output: &str) -> Option<&'static str> {
    let refused = output.contains(WRITE_REFUSED)
        && (output.contains(".git") || output.contains("index.lock"));
    refused.then_some(GIT_REFUSAL_NOTE)
}

/// What to tell the model when a command's output shows a download that could not happen because the network is
/// off (a crate or a package that is not in the cache, a clone, a name that does not resolve). The host calls it only
/// while its [`NetworkSwitch`] is off; with the network on the same lines mean a real network problem. `None` when
/// the output says nothing of the kind.
#[must_use]
pub fn network_off_note(output: &str) -> Option<&'static str> {
    const SIGNS: &[&str] = &[
        "Could not resolve host",
        "Couldn't resolve host",
        "Temporary failure in name resolution",
        "Name or service not known",
        "nodename nor servname provided",
        "Network is unreachable",
        "failed to lookup address information",
        "ENOTFOUND",
        "offline mode (",
    ];
    SIGNS
        .iter()
        .any(|sign| output.contains(sign))
        .then_some(NETWORK_OFF_NOTE)
}

/// The text of [`network_off_note`].
pub const NETWORK_OFF_NOTE: &str = "The network is off for commands in this mode, so nothing can be downloaded: a crate or package that is not already in the machine's cache cannot be fetched, and a clone or an install cannot run. Work with what is local, or ask the person to turn the network on (the switch is in the folder menu; it also ends the mode that never asks).";

/// The text of [`git_refusal_note`].
pub const GIT_REFUSAL_NOTE: &str = "The folder's git is read-only in this mode: commands can read history (status, diff, log) and edit files, but cannot commit, switch branches or change git's configuration. A command that needs to write to git is one the person is asked about, outside this mode.";

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> OsString {
        x.into()
    }

    #[test]
    fn the_sandboxs_own_variables_are_final_and_ld_variables_never_pass() {
        let own: BTreeMap<_, _> = [
            (s("PATH"), s("/own")),
            (s("HOME"), s("/h")),
            (s("TMPDIR"), s("/t")),
        ]
        .into();
        let explicit: BTreeMap<_, _> = [
            (s("PATH"), Some(s("/host"))),
            (s("HOME"), Some(s("/hosthome"))),
            (s("TMPDIR"), None),
            (s("LD_PRELOAD"), Some(s("/evil.so"))),
            (s("LD_LIBRARY_PATH"), Some(s("/evil"))),
            (s("CI"), Some(s("1"))),
        ]
        .into();
        let env = command_env(
            &["LANG".to_owned(), "LD_AUDIT".to_owned()],
            |n| Some(s(&format!("inherited-{n}"))),
            own,
            &explicit,
        );
        assert_eq!(env.get(&s("PATH")), Some(&s("/own")));
        assert_eq!(env.get(&s("HOME")), Some(&s("/h")));
        assert_eq!(env.get(&s("TMPDIR")), Some(&s("/t")));
        assert_eq!(env.get(&s("CI")), Some(&s("1")));
        assert!(env.keys().all(|k| !k.to_string_lossy().starts_with("LD_")));
        assert_eq!(env.get(&s("LANG")), Some(&s("inherited-LANG")));
    }

    #[test]
    fn private_directories_never_collide_and_never_remove_what_exists() {
        let root = tempfile::tempdir().unwrap();
        let a = make_private_dir(root.path(), "run").unwrap();
        let b = make_private_dir(root.path(), "run").unwrap();
        assert_ne!(a, b);
        std::fs::write(a.join("keep"), "x").unwrap();
        let c = make_private_dir(root.path(), "run").unwrap();
        assert!(a.join("keep").exists() && c != a);
    }

    #[test]
    fn git_refusing_to_write_is_explained_and_nothing_else_is() {
        let noted = |output: String| git_refusal_note(&output).is_some();
        assert!(noted(format!(
            "fatal: Unable to create '/w/.git/index.lock': {WRITE_REFUSED}"
        )));
        assert!(noted(format!(
            "error: could not lock config file .git/config: {WRITE_REFUSED}"
        )));
        assert!(!noted("fatal: not a git repository".to_owned()));
        assert!(!noted(format!(
            "cp: cannot create regular file '/usr/x': {WRITE_REFUSED}"
        )));
    }

    /// What a refusal must leave as it was: mode, owner and entries.
    fn state(dir: &Path) -> (u32, u32, u32, Vec<OsString>) {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(dir).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        (m.mode(), m.uid(), m.gid(), names)
    }

    #[test]
    fn a_temporary_root_that_others_share_is_refused_and_not_changed() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        // Ours, with the sticky bit of a folder that many write in (`/tmp` is one, and root owns it).
        for mode in [0o1777, 0o1755, 0o1700] {
            let shared = t.path().join(format!("shared-{mode:o}"));
            std::fs::create_dir(&shared).unwrap();
            std::fs::write(shared.join("kept"), "x").unwrap();
            std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(mode)).unwrap();
            let before = state(&shared);
            let err = make_private_dir(&shared, "run").expect_err("a shared folder is refused");
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
            assert!(
                err.to_string().ends_with("is a folder others share"),
                "{err}"
            );
            assert_eq!(state(&shared), before, "{mode:o}");
        }
    }

    #[test]
    fn the_probe_directory_leaves_the_folder_that_holds_it_alone() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        for (mode, made) in [
            (0o755, true),
            (0o1777, true),
            (0o770, false),
            (0o702, false),
        ] {
            let host = t.path().join(format!("host-{mode:o}"));
            std::fs::create_dir(&host).unwrap();
            std::fs::set_permissions(&host, std::fs::Permissions::from_mode(mode)).unwrap();
            let before = state(&host);
            match make_probe_dir(&host) {
                Ok(dir) => {
                    assert!(made, "{mode:o} was accepted");
                    let private = std::fs::metadata(&dir).unwrap().permissions().mode();
                    assert_eq!(private & 0o777, 0o700, "{mode:o}");
                    std::fs::remove_dir_all(&dir).unwrap();
                }
                Err(e) => {
                    assert!(!made, "{mode:o}: {e}");
                    assert!(e.to_string().ends_with("can be written by others"), "{e}");
                }
            }
            assert_eq!(state(&host), before, "{mode:o}");
        }
        // No folder at all (the parent of a bare name) is not the current folder.
        assert!(make_probe_dir(Path::new("")).is_err());
    }

    #[test]
    fn a_temporary_root_that_is_not_ours_is_refused_and_not_changed() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // A folder that is someone else's. For an ordinary user `/usr` is one. For root (or whoever owns `/usr`) it is not,
        // and a broken check would change the machine: a folder of another user in a temporary directory stands in.
        let stand_in = tempfile::tempdir().unwrap();
        let me = rustix::process::geteuid();
        let theirs = if me.is_root() || std::fs::metadata("/usr").unwrap().uid() == me.as_raw() {
            let dir = stand_in.path().join("theirs");
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("kept"), "x").unwrap();
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::os::unix::fs::chown(&dir, Some(65534), Some(65534)).unwrap();
            dir
        } else {
            PathBuf::from("/usr")
        };
        let before = state(&theirs);
        // Not given `0700`, and nothing is made in it. The message says it was the check that refused: for an ordinary user
        // the system would refuse the change of mode too, with the same kind.
        let err = make_private_dir(&theirs, "run").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            err.to_string().ends_with("is not a directory of ours"),
            "{err}"
        );
        assert_eq!(state(&theirs), before);
        // A link to a folder of ours is not followed either: the folder keeps its mode and stays empty.
        let t = tempfile::tempdir().unwrap();
        let target = t.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = t.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(
            make_private_dir(&link, "run").is_err(),
            "a link is not followed"
        );
        let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755, "a folder behind a link is not changed");
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
    }

    #[test]
    fn a_dead_process_leaves_nothing_of_ours_after_the_sweep() {
        let root = tempfile::tempdir().unwrap();
        let dead = root.path().join("run-4294967290-ab");
        let alive = root.path().join(format!("run-{}-ab", std::process::id()));
        let not_ours = root.path().join("run-4294967291-cd");
        for d in [&dead, &alive, &not_ours] {
            std::fs::create_dir_all(d).unwrap();
        }
        for d in [&dead, &alive] {
            std::fs::write(d.join(MARKER), "x").unwrap();
        }
        std::fs::write(not_ours.join("precious"), "the person's").unwrap();
        sweep(root.path());
        assert!(
            !dead.exists(),
            "a dead process's directory that we made goes"
        );
        assert!(alive.exists(), "a live process's stays");
        assert!(
            not_ours.join("precious").exists(),
            "a directory found by its name alone is not ours"
        );
    }
}
