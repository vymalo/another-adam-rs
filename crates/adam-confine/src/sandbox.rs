//! The command sandbox of a local agent ([ADR 0116]): what a command may read, write, reach and
//! signal, chosen at start by what the machine supports and reported by
//! [`Confine::isolation`](adam_workspace::Confine::isolation).
//!
//! Three layers, each closing what the others cannot:
//!
//! | Layer | Provided by | What it closes |
//! |---|---|---|
//! | mount, pid, ipc, uts and (network off) net namespaces | the host's `bwrap` (bubblewrap), at a fixed root-owned path, **probed** at start | the rest of the home folder does not exist (so no `chmod`, `stat` or listing of it either: Landlock cannot see metadata), a private `/tmp`, `/dev/shm` and `/proc`, no `/run/user`, no other process |
//! | Landlock | `adam-sandbox-exec` | files by path, `connect`-less TCP when the network is off, abstract sockets, signals to other processes |
//! | seccomp | `adam-sandbox-exec` | sockets, ptrace, keyrings, namespaces, `TIOCSTI`, other-architecture calls ([`seccomp`](crate::seccomp)) |
//!
//! [`Isolation::Full`] needs all three. Without `bwrap` the command still runs under Landlock and
//! seccomp, and the sandbox says [`Partial`](Isolation::Partial) naming what is missing; a host
//! never offers a mode that does not ask on anything but `Full`. A sandbox that cannot be made at all
//! **refuses** the command ([`ConfineError::Unavailable`]): it never runs it bare.
//!
//! [ADR 0116]: https://github.com/vymalo/another-adam-rs/blob/main/docs/decisions/0116-a-local-agents-commands-run-in-a-sandbox-chosen-at-start-and-reported-honestly.md

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use adam_workspace::{
    Confine, ConfineError, Confined, Confinement, Ended, Enforcement, Isolation, ProcessLimits,
    Stopped,
};
use async_trait::async_trait;
use tokio::process::Command;

use crate::child;
use crate::rlimits;

/// Whether a command may use the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// No network at all (not even loopback). The default.
    Off,
    /// TCP and UDP over IPv4 and IPv6, and nothing else. Loopback services and the local network are
    /// reachable: the person turns this on for a command that needs it (`npm install`).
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

/// A guard the tests of this crate remove, to show that it is what stops an escape.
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

/// What a command may touch.
#[derive(Debug, Clone)]
pub struct SandboxPolicy {
    /// The folder the command works in: read and written. `.git/hooks` and `.git/config` of it are
    /// read-only (a later unsandboxed `git` would run what a command put there).
    pub work: PathBuf,
    /// A folder of the host's own, outside `work`, where each command gets a private directory of
    /// the files it needs made for it (removed when it ends).
    pub temp_root: PathBuf,
    /// What is read (and executed), never written: the system and the person's toolchains.
    pub read: Vec<PathBuf>,
    /// The network, held by the host.
    pub network: NetworkSwitch,
    /// The names of the host's variables a command inherits, besides the ones the sandbox sets
    /// (`PATH`, `HOME`, `TMPDIR`): a short list; secrets are never in it.
    pub env_allow: Vec<String>,
    /// `adam-sandbox-exec`: next to the program by default.
    pub helper: Option<PathBuf>,
    /// Remove a guard, in a test.
    #[doc(hidden)]
    pub without: Vec<Guard>,
    home: Option<PathBuf>,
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

/// The read-only system directories.
const SYSTEM: &[&str] = &[
    "/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/etc",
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

/// The files of `/proc` that name no process, and `/sys` for the processor count: all a build asks.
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

const DEVICES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
];

impl SandboxPolicy {
    /// The policy for a command in `work`, with `temp_root` for what the sandbox makes per command
    /// (outside `work`, and not under any directory in `read`).
    #[must_use]
    pub fn new(work: impl Into<PathBuf>, temp_root: impl Into<PathBuf>) -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| h.is_absolute());
        let mut read: Vec<PathBuf> = SYSTEM.iter().map(PathBuf::from).collect();
        if let Some(home) = &home {
            read.extend(TOOLCHAINS.iter().map(|t| home.join(t)));
        }
        Self {
            work: work.into(),
            temp_root: temp_root.into(),
            read,
            network: NetworkSwitch::default(),
            env_allow: ENV_ALLOW.iter().map(|s| (*s).to_owned()).collect(),
            helper: None,
            without: Vec::new(),
            home,
        }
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

    /// The same, with the helper at `path`.
    #[must_use]
    pub fn with_helper(mut self, path: impl Into<PathBuf>) -> Self {
        self.helper = Some(path.into());
        self
    }

    /// The same, without `guard` (a test shows the escape it closes).
    #[doc(hidden)]
    #[must_use]
    pub fn without(mut self, guard: Guard) -> Self {
        self.without.push(guard);
        self
    }

    /// Why the folder is too much to run unattended in, if it is: the home folder itself, a folder
    /// that holds it, or one that holds the person's credentials.
    fn folder_problem(&self) -> Option<&'static str> {
        let work = std::fs::canonicalize(&self.work).ok()?;
        let home = self
            .home
            .as_ref()
            .and_then(|h| std::fs::canonicalize(h).ok());
        if let Some(home) = home {
            if home.starts_with(&work) {
                return Some("the folder is the home folder or holds it");
            }
            for secret in [
                ".ssh",
                ".gnupg",
                ".aws",
                ".config",
                ".kube",
                ".docker",
                ".password-store",
            ] {
                if home.join(secret).starts_with(&work) || work.starts_with(home.join(secret)) {
                    return Some("the folder holds or is inside a credentials folder");
                }
            }
        }
        if work == Path::new("/") {
            return Some("the folder is the root");
        }
        None
    }
}

/// What the machine offers, found once.
#[derive(Debug, Clone)]
struct Found {
    bwrap: Option<PathBuf>,
    bwrap_note: Option<String>,
    helper: Option<PathBuf>,
    landlock: u32,
    seccomp: bool,
}

/// The sandbox of a local agent's commands: a [`Confine`] that wraps the command in the layers the
/// machine supports.
#[derive(Debug)]
pub struct Sandbox {
    policy: SandboxPolicy,
    found: Found,
    run: AtomicU64,
}

/// Where a trusted `bwrap` may be: fixed paths, never `PATH`.
const BWRAP: &[&str] = &["/usr/bin/bwrap"];

/// Whether `path` is a file only root may change: owned by root, not writable by group or others,
/// and so is every directory above it.
fn root_owned(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(real) = std::fs::canonicalize(path) else {
        return false;
    };
    let ok = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0);
    ok(&real) && real.ancestors().skip(1).all(ok)
}

/// Pick the sandbox this machine supports for `policy`: probes once (a few commands), so call it at
/// start. Read [`isolation`](Confine::isolation) of the result before offering a mode that never
/// asks.
#[must_use]
pub fn sandbox_best_effort(policy: SandboxPolicy) -> Arc<Sandbox> {
    Arc::new(Sandbox::detect(policy))
}

impl Sandbox {
    /// [`sandbox_best_effort`], not shared.
    #[must_use]
    pub fn detect(policy: SandboxPolicy) -> Self {
        let helper = policy
            .helper
            .clone()
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|e| Some(e.parent()?.join("adam-sandbox-exec")))
            })
            .filter(|h| h.is_file());
        let (landlock, seccomp) = helper.as_deref().map_or((0, false), probe_helper);
        let mut found = Found {
            bwrap: None,
            bwrap_note: None,
            helper,
            landlock: if policy.without.contains(&Guard::Landlock) {
                0
            } else {
                landlock
            },
            seccomp: seccomp && !policy.without.contains(&Guard::Seccomp),
        };
        let mut sandbox = Self {
            policy,
            found: found.clone(),
            run: AtomicU64::new(0),
        };
        if !sandbox.policy.without.contains(&Guard::Namespaces) {
            for candidate in BWRAP {
                let path = Path::new(candidate);
                if !path.exists() {
                    continue;
                }
                if !root_owned(path) {
                    found.bwrap_note = Some(format!("{candidate} is not owned by root alone"));
                    continue;
                }
                sandbox.found.bwrap = Some(path.to_path_buf());
                match sandbox.probe_namespaces() {
                    Ok(()) => {
                        found.bwrap = Some(path.to_path_buf());
                        found.bwrap_note = None;
                        break;
                    }
                    Err(why) => {
                        sandbox.found.bwrap = None;
                        found.bwrap_note = Some(why);
                    }
                }
            }
        }
        sandbox.found = found;
        sandbox
    }

    /// Run a command in the namespaces and check that what must be hidden is: a file of the host's
    /// outside the folder, the user's runtime directory, and the home folder's own entries.
    fn probe_namespaces(&self) -> Result<(), String> {
        let dir = self.policy.temp_root.join("probe");
        std::fs::create_dir_all(&dir).map_err(|e| format!("no private directory: {e}"))?;
        let canary = dir.join("canary");
        std::fs::write(&canary, b"x").map_err(|e| format!("no private directory: {e}"))?;
        let script = format!(
            "test ! -e '{}' && test ! -e /run/user && test -x /usr/bin/env && \
             ! (exec 3<>/dev/tcp/127.0.0.1/9) 2>/dev/null && test \"$(id -u)\" = \"$(stat -c %u /tmp)\"",
            canary.display()
        );
        let mut cmd = std::process::Command::new(self.found.bwrap.as_ref().ok_or("no bwrap")?);
        cmd.args(self.namespace_args(&self.policy.work, Network::Off, &dir));
        cmd.args(["--", "/bin/bash", "-c", &script]);
        cmd.env_clear().env("PATH", "/usr/bin:/bin");
        let out = cmd
            .output()
            .map_err(|e| format!("bwrap cannot start: {e}"))?;
        let _ = std::fs::remove_dir_all(&dir);
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "bwrap runs but does not hide what it should here: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }

    /// The paths of `read` that exist, with the system links `/bin` and the like resolved the way
    /// the host has them.
    fn read_paths(&self) -> Vec<PathBuf> {
        let mut seen: Vec<PathBuf> = Vec::new();
        for p in &self.policy.read {
            if p.exists() && !seen.contains(p) {
                seen.push(p.clone());
            }
        }
        seen
    }

    /// `bwrap`'s arguments up to the program: the namespaces and what the command sees.
    fn namespace_args(&self, cwd: &Path, network: Network, run_dir: &Path) -> Vec<OsString> {
        let mut a2: Vec<OsString> = Vec::new();
        for f in [
            "--die-with-parent",
            "--new-session",
            "--unshare-user-try",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--unshare-cgroup-try",
        ] {
            a2.push(f.into());
        }
        if network == Network::Off {
            a2.push("--unshare-net".into());
        }
        // The system: a link (`/bin` -> `usr/bin`) is made again, a directory is bound read-only.
        for dir in SYSTEM {
            let p = Path::new(dir);
            match std::fs::read_link(p) {
                Ok(target) => {
                    a2.push("--symlink".into());
                    a2.push(target.into());
                    a2.push(p.into());
                }
                Err(_) if p.is_dir() => bind(&mut a2, "--ro-bind", p, p),
                Err(_) => {}
            }
        }
        for flag in [["--proc", "/proc"], ["--dev", "/dev"], ["--tmpfs", "/tmp"]] {
            a2.push(flag[0].into());
            a2.push(flag[1].into());
        }
        // The home folder is an empty, private, throw-away folder with only the toolchains in it.
        if let Some(home) = &self.policy.home {
            a2.push("--tmpfs".into());
            a2.push(home.into());
        }
        if network == Network::On {
            // Name resolution on a systemd host: `/etc/resolv.conf` points into `/run/systemd`.
            let resolve = Path::new("/run/systemd/resolve");
            if resolve.is_dir() {
                bind(&mut a2, "--ro-bind", resolve, resolve);
            }
        }
        for p in self.read_paths() {
            if SYSTEM.iter().any(|s| Path::new(s) == p) {
                continue;
            }
            bind(&mut a2, "--ro-bind", &p, &p);
        }
        let work =
            std::fs::canonicalize(&self.policy.work).unwrap_or_else(|_| self.policy.work.clone());
        bind(&mut a2, "--bind", &work, &work);
        for p in git_readonly(&work) {
            bind(&mut a2, "--ro-bind", &p, &p);
        }
        if let Some(extra) = git_dirs(&work) {
            for p in extra.rw {
                bind(&mut a2, "--bind", &p, &p);
            }
            for p in extra.ro {
                bind(&mut a2, "--ro-bind", &p, &p);
            }
        }
        let profile = run_dir.join("profile");
        if profile.exists() {
            if let Some(home) = &self.policy.home {
                bind(&mut a2, "--ro-bind", &profile, &home.join(".profile"));
            }
        }
        if let Some(helper) = &self.found.helper {
            bind(&mut a2, "--ro-bind", helper, Path::new("/.adam/exec"));
        }
        a2.push("--chdir".into());
        a2.push(cwd.into());
        a2
    }

    fn helper_args(&self, network: Network, namespaced: bool, tmp: &Path) -> Vec<OsString> {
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
        if self.policy.without.contains(&Guard::Landlock) {
            flag("--no-landlock");
        }
        if self.policy.without.contains(&Guard::Seccomp) {
            flag("--no-seccomp");
        }
        let work =
            std::fs::canonicalize(&self.policy.work).unwrap_or_else(|_| self.policy.work.clone());
        let mut rule = |kind: &str, p: &Path| {
            a.push(kind.into());
            a.push(p.into());
        };
        for p in self.read_paths() {
            rule("--ro", &p);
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
            rule("--rw", tmp);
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
        if let Some(extra) = git_dirs(&work) {
            for p in extra.rw {
                rule("--rw", &p);
            }
        }
        a.push("--".into());
        a
    }
}

fn bind(a: &mut Vec<OsString>, flag: &str, from: &Path, to: &Path) {
    a.push(flag.into());
    a.push(from.into());
    a.push(to.into());
}

fn probe_helper(helper: &Path) -> (u32, bool) {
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

/// The files under a work folder's `.git` that a later unsandboxed `git` would run or obey: made
/// read-only inside the sandbox. A decision, stated in the ADR: the rest of `.git` stays writable so
/// that `git add`, `commit` and `checkout` work.
fn git_readonly(work: &Path) -> Vec<PathBuf> {
    let git = work.join(".git");
    if !git.is_dir() {
        return Vec::new();
    }
    ["hooks", "config", "info/attributes", "modules"]
        .iter()
        .map(|p| git.join(p))
        .filter(|p| p.exists())
        .collect()
}

struct GitDirs {
    rw: Vec<PathBuf>,
    ro: Vec<PathBuf>,
}

/// A work folder that is a linked worktree or a submodule has a `.git` **file** naming a directory
/// elsewhere: that directory (and the common one) must be there for `git` to work.
fn git_dirs(work: &Path) -> Option<GitDirs> {
    let text = std::fs::read_to_string(work.join(".git")).ok()?;
    let gitdir = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
    let gitdir = std::fs::canonicalize(if gitdir.is_absolute() {
        gitdir
    } else {
        work.join(gitdir)
    })
    .ok()?;
    let common = std::fs::read_to_string(gitdir.join("commondir"))
        .ok()
        .and_then(|c| std::fs::canonicalize(gitdir.join(c.trim())).ok())
        .unwrap_or_else(|| gitdir.clone());
    let mut ro = Vec::new();
    for base in [&gitdir, &common] {
        for p in ["hooks", "config", "info/attributes"] {
            let p = base.join(p);
            if p.exists() {
                ro.push(p);
            }
        }
    }
    let mut rw = vec![gitdir];
    if rw[0] != common {
        rw.push(common);
    }
    Some(GitDirs { rw, ro })
}

/// The toolchain directories that exist, newest `nvm` node last in the list but first on `PATH`.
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

const SYSTEM_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

impl Confine for Sandbox {
    fn confine(&self, cmd: &mut Command, limits: &ProcessLimits) -> Result<Confined, ConfineError> {
        match self.isolation() {
            Isolation::None(reason) => {
                return Err(ConfineError::Unavailable(format!(
                    "no sandbox can be made here, so the command was not run: {reason}"
                )));
            }
            Isolation::Full | Isolation::Partial(_) => {}
            _ => return Err(ConfineError::Unavailable("unknown isolation".into())),
        }
        let network = self.policy.network.get();
        let n = self.run.fetch_add(1, Ordering::Relaxed);
        let run_dir = self
            .policy
            .temp_root
            .join(format!("run-{}-{n}", std::process::id()));
        make_private_dir(&run_dir).map_err(|e| {
            ConfineError::Unavailable(format!("cannot make the command's private directory: {e}"))
        })?;
        let held = Held {
            dir: run_dir.clone(),
            via_shell: rlimits::is_shell(cmd.as_std().get_program()),
        };
        let std_cmd = cmd.as_std();
        let program = std_cmd.get_program().to_owned();
        let args: Vec<OsString> = std_cmd.get_args().map(OsStr::to_owned).collect();
        let cwd = std_cmd
            .get_current_dir()
            .map_or_else(|| self.policy.work.clone(), Path::to_path_buf);
        let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
        if !cwd.starts_with(
            std::fs::canonicalize(&self.policy.work).unwrap_or_else(|_| self.policy.work.clone()),
        ) {
            return Err(ConfineError::Invalid(format!(
                "the command's directory {} is not inside the sandbox's folder",
                cwd.display()
            )));
        }
        // What the host set on this command by name, kept; what the host's own process has, dropped.
        let explicit: BTreeMap<OsString, Option<OsString>> = std_cmd
            .get_envs()
            .map(|(k, v)| (k.to_owned(), v.map(OsStr::to_owned)))
            .collect();

        let namespaced = self.found.bwrap.is_some();
        let home = self.policy.home.clone();
        let mut env: BTreeMap<OsString, OsString> = BTreeMap::new();
        for name in &self.policy.env_allow {
            if let Some(v) = std::env::var_os(name) {
                env.insert(name.into(), v);
            }
        }
        let mut path = home.as_deref().map(toolchain_path).unwrap_or_default();
        path.extend(SYSTEM_PATH.split(':').map(PathBuf::from));
        let path = std::env::join_paths(path).unwrap_or_else(|_| SYSTEM_PATH.into());
        // The login shell of a command resets `PATH` in `/etc/profile`; the person's own `~/.profile`
        // is not here, so the sandbox writes the one that puts the toolchains back.
        let profile = format!(
            "export PATH={}:\"$PATH\"\n",
            shell_quote(
                &path
                    .to_string_lossy()
                    .split(':')
                    .take_while(|d| *d != "/usr/local/sbin")
                    .collect::<Vec<_>>()
                    .join(":")
            )
        );
        std::fs::write(run_dir.join("profile"), profile).map_err(|e| {
            ConfineError::Unavailable(format!("cannot write the command's profile: {e}"))
        })?;
        env.insert("PATH".into(), path);
        let tmp: PathBuf = if namespaced {
            "/tmp".into()
        } else {
            run_dir.join("tmp")
        };
        if !namespaced {
            std::fs::create_dir_all(&tmp).map_err(|e| {
                ConfineError::Unavailable(format!("cannot make the temporary folder: {e}"))
            })?;
        }
        env.insert("TMPDIR".into(), tmp.clone().into());
        if let Some(home) = &home {
            if namespaced {
                env.insert("HOME".into(), home.into());
            } else {
                // No namespace to hide the real home folder: the command gets a private one, and is
                // told where the toolchains and the git identity are.
                let private = run_dir.join("home");
                std::fs::create_dir_all(&private).map_err(|e| {
                    ConfineError::Unavailable(format!("cannot make the home folder: {e}"))
                })?;
                env.insert("HOME".into(), private.into());
                env.insert("CARGO_HOME".into(), home.join(".cargo").into());
                env.insert("RUSTUP_HOME".into(), home.join(".rustup").into());
                if home.join(".gitconfig").is_file() {
                    env.insert("GIT_CONFIG_GLOBAL".into(), home.join(".gitconfig").into());
                }
            }
        }
        for (k, v) in explicit {
            match v {
                Some(v) if !DENIED.contains(&k.to_string_lossy().as_ref()) => {
                    env.insert(k, v);
                }
                _ => {
                    env.remove(&k);
                }
            }
        }

        let mut wrapped = match (&self.found.bwrap, &self.found.helper) {
            (Some(bwrap), helper) => {
                let mut c = Command::new(bwrap);
                c.args(self.namespace_args(&cwd, network, &run_dir));
                c.arg("--");
                if helper.is_some() {
                    c.arg("/.adam/exec");
                    c.args(self.helper_args(network, true, &tmp));
                }
                c
            }
            (None, Some(helper)) => {
                let mut c = Command::new(helper);
                c.args(self.helper_args(network, false, &tmp));
                c
            }
            (None, None) => {
                return Err(ConfineError::Unavailable("no sandbox backend".to_owned()));
            }
        };
        wrapped.arg(&program).args(&args);
        wrapped.current_dir(&cwd);
        wrapped.env_clear().envs(&env);
        child::install(&mut wrapped, rlimits::plan(limits, true));
        *cmd = wrapped;
        Ok(Confined::held(*limits, Arc::new(held)))
    }

    fn describe(&self) -> Enforcement {
        crate::rlimits::Rlimits::new().describe()
    }

    fn isolation(&self) -> Isolation {
        let f = &self.found;
        let landlock_ok = f.helper.is_some() && f.landlock >= 1 && f.seccomp;
        if f.bwrap.is_none() && !landlock_ok {
            let mut why = String::from("no namespaces and no Landlock with seccomp");
            if let Some(n) = &f.bwrap_note {
                why.push_str(&format!(" (bwrap: {n})"));
            }
            if f.helper.is_none() {
                why.push_str(" (adam-sandbox-exec not found)");
            } else if f.landlock == 0 {
                why.push_str(" (Landlock is not enabled in this kernel)");
            } else if !f.seccomp {
                why.push_str(" (seccomp is not available)");
            }
            return Isolation::None(why);
        }
        let mut missing: Vec<String> = Vec::new();
        if f.bwrap.is_none() {
            missing.push(
                "mount namespace: the home folder's other files exist and their metadata (mode, owner, \
                 times, listing) can be read and changed; no private /tmp, /dev/shm, /proc"
                    .to_owned(),
            );
            missing
                .push("pid and ipc namespaces: setsid and SysV IPC are refused instead".to_owned());
            if let Some(n) = &f.bwrap_note {
                missing.push(format!("(bwrap: {n})"));
            }
        }
        if f.helper.is_none() {
            missing.push("Landlock and seccomp (adam-sandbox-exec not found)".to_owned());
        } else {
            if f.landlock == 0 {
                missing.push("Landlock (not enabled in this kernel)".to_owned());
            } else if f.landlock < 6 {
                missing.push(format!(
                    "Landlock scoping of signals and abstract sockets (ABI {} of 6)",
                    f.landlock
                ));
            }
            if !f.seccomp {
                missing.push("seccomp filter".to_owned());
            }
        }
        if let Some(problem) = self.policy.folder_problem() {
            missing.push(problem.to_owned());
        }
        if missing.is_empty() {
            Isolation::Full
        } else {
            Isolation::Partial(missing)
        }
    }
}

/// What a host's own variables on the command may never override.
const DENIED: &[&str] = &[
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "BASH_ENV",
    "ENV",
    "PATH",
    "HOME",
    "TMPDIR",
];

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    if let Some(parent) = dir.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    let _ = std::fs::remove_dir_all(dir);
    std::fs::DirBuilder::new().mode(0o700).create(dir)
}

/// What the sandbox keeps for one command: its private directory, removed when the command's handle
/// is dropped (a command a timeout or a cancel ended included).
struct Held {
    dir: PathBuf,
    via_shell: bool,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[async_trait]
impl Confinement for Held {
    async fn stop(&self) {}

    async fn finish(&self, limits: &ProcessLimits, ended: Ended) -> Option<Stopped> {
        rlimits::stopped_by_rlimit(limits, ended, self.via_shell)
    }
}
