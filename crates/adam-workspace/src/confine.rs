//! The OS limits on a command: the [`Confine`] port of
//! ADR 0065
//! decision 6, which sits beside [`Environment`](crate::Environment).
//!
//! A [`Confine`] gets a command that is about to start and the [`ProcessLimits`] of its pool. It may
//! rewrite the command (a transient `systemd` scope wraps it) or set what the child applies before
//! its program runs (rlimits, priority). It hands back a [`Confined`]: the handle that stops what the
//! command started and says, once the command ended, whether the operating system stopped it for a
//! limit ([`Stopped`]). A command stopped that way is **not an error**: the tool says so and the run
//! goes on.
//!
//! This crate holds the port and [`NoConfine`], which limits nothing and says so. The Unix backends
//! (`Rlimits`, `SystemdScope`) are in `adam-confine`, because setting a limit in the child needs
//! `pre_exec`, which is `unsafe`, and this crate forbids that.

use std::fmt;
use std::process::ExitStatus;
use std::sync::Arc;

use adam_error::{Classify, ErrorClass};
use tokio::process::{Child, Command};

/// What one command may use. A field left `None` is not limited.
///
/// Built with [`ProcessLimits::new`] and the `with_` methods; `#[non_exhaustive]`, so a limit a later
/// backend needs is not a breaking change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ProcessLimits {
    /// Memory, in bytes (`MemoryMax` of a scope; the address space where only rlimits exist).
    pub memory: Option<u64>,
    /// CPU, in thousandths of a core (`1500` is a core and a half).
    pub cpu_millicores: Option<u32>,
    /// Processes and threads the command may have at once (`TasksMax`). Never an `RLIMIT_NPROC`: on
    /// Linux that counts every process of the user.
    pub max_processes: Option<u32>,
    /// The largest file the command may write, in bytes (`RLIMIT_FSIZE`).
    pub file_size: Option<u64>,
    /// The CPU time the command may use in all, in seconds (`RLIMIT_CPU`): a backstop for a backend
    /// that cannot cap the rate.
    pub cpu_seconds: Option<u64>,
}

impl ProcessLimits {
    /// No limit at all.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Memory, in bytes.
    #[must_use]
    pub fn with_memory(mut self, bytes: u64) -> Self {
        self.memory = Some(bytes);
        self
    }

    /// CPU, in millicores.
    #[must_use]
    pub fn with_cpu_millicores(mut self, millicores: u32) -> Self {
        self.cpu_millicores = Some(millicores);
        self
    }

    /// Processes and threads at once.
    #[must_use]
    pub fn with_max_processes(mut self, n: u32) -> Self {
        self.max_processes = Some(n);
        self
    }

    /// The largest file, in bytes.
    #[must_use]
    pub fn with_file_size(mut self, bytes: u64) -> Self {
        self.file_size = Some(bytes);
        self
    }

    /// The CPU time in all, in seconds.
    #[must_use]
    pub fn with_cpu_seconds(mut self, seconds: u64) -> Self {
        self.cpu_seconds = Some(seconds);
        self
    }
}

/// How much of [`ProcessLimits`] a [`Confine`] enforces.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Enforcement {
    /// Every limit is enforced.
    Full,
    /// Some limit is not; the list says which, in words a person can read (`"cpu share"`).
    Partial(Vec<&'static str>),
    /// Nothing is enforced.
    None,
}

impl fmt::Display for Enforcement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Full => f.write_str("full"),
            Self::Partial(missing) => write!(f, "partial (not enforced: {})", missing.join(", ")),
            Self::None => f.write_str("none"),
        }
    }
}

/// How much of a **sandbox** (what a command may read, write, reach and signal) a [`Confine`] gives, as
/// opposed to the [`Enforcement`] of its resource limits. A host reads it before it offers a mode that
/// never asks: that mode is only ever offered on [`Full`](Self::Full).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Isolation {
    /// Every guard of the sandbox holds on this machine.
    Full,
    /// The sandbox runs, with these guards missing, in words a person can read. Never enough to stop
    /// asking.
    Partial(Vec<String>),
    /// No sandbox can be made here: a backend that is asked to sandbox then **refuses the command**
    /// ([`ConfineError::Unavailable`]), it never runs it bare. The reason is in words a person reads.
    None(String),
}

impl Isolation {
    /// Whether a mode that never asks may be offered.
    #[must_use]
    pub fn is_full(&self) -> bool {
        matches!(self, Self::Full)
    }
}

impl fmt::Display for Isolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Full => f.write_str("full"),
            Self::Partial(missing) => write!(f, "partial (missing: {})", missing.join("; ")),
            Self::None(reason) => write!(f, "none ({reason})"),
        }
    }
}

/// Why a command was stopped by a limit: what the model is told, never an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stopped {
    /// The command used more memory than its limit; `limit` is in bytes.
    Memory {
        /// The limit it was held to, in bytes.
        limit: u64,
    },
    /// The command used more CPU time than its limit; `seconds` is the limit.
    Cpu {
        /// The CPU time it was held to, in seconds.
        seconds: u64,
    },
    /// The command wrote a file over its limit; `limit` is in bytes.
    FileSize {
        /// The limit it was held to, in bytes.
        limit: u64,
    },
}

impl Stopped {
    /// The label of the reason in a metric (`adam_process_stopped_total{reason}`).
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Memory { .. } => "memory",
            Self::Cpu { .. } => "cpu",
            Self::FileSize { .. } => "file_size",
        }
    }
}

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Memory { limit } => write!(f, "memory limit {}", human_bytes(*limit)),
            Self::Cpu { seconds } => write!(f, "cpu time limit {seconds} s"),
            Self::FileSize { limit } => write!(f, "file size limit {}", human_bytes(*limit)),
        }
    }
}

/// `2147483648` as `2 GB`, `536870912` as `512 MB`: the largest unit that divides the value, else
/// the nearest tenth. Binary units, written the short way a person reads.
#[must_use]
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [(&str, u64); 4] = [
        ("GB", 1 << 30),
        ("MB", 1 << 20),
        ("KB", 1 << 10),
        ("bytes", 1),
    ];
    for (name, size) in UNITS {
        if bytes >= size {
            if bytes.is_multiple_of(size) || size == 1 {
                return format!("{} {name}", bytes / size);
            }
            let tenths = bytes.saturating_mul(10) / size;
            return format!("{}.{} {name}", tenths / 10, tenths % 10);
        }
    }
    "0 bytes".to_owned()
}

/// Why a command could not be confined: the command is not started.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ConfineError {
    /// The limits cannot be applied here (the backend is not available on this system).
    #[error("the limits cannot be applied: {0}")]
    Unavailable(String),
    /// The limits are not valid (a value the system cannot take).
    #[error("invalid limits: {0}")]
    Invalid(String),
}

impl Classify for ConfineError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Unavailable(_) => ErrorClass::Unsupported,
            Self::Invalid(_) => ErrorClass::Invalid,
        }
    }
}

/// How a confined command ended, for [`Confined::finish`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    /// The exit code, `None` when a signal ended it.
    pub code: Option<i32>,
    /// The signal that ended it, on Unix.
    pub signal: Option<i32>,
}

impl From<ExitStatus> for Ended {
    fn from(status: ExitStatus) -> Self {
        #[cfg(unix)]
        let signal = std::os::unix::process::ExitStatusExt::signal(&status);
        #[cfg(not(unix))]
        let signal = None;
        Self {
            code: status.code(),
            signal,
        }
    }
}

/// What a backend keeps for one confined command: it stops what the command started, and says why
/// the operating system ended it. A backend implements it for what it made.
#[async_trait::async_trait]
pub trait Confinement: Send + Sync {
    /// Stop everything the command started, however it hid from its process group. Safe to call
    /// more than once, and when nothing is left.
    async fn stop(&self);

    /// The command ended: whether a limit stopped it, and clean what the backend made. Called once.
    async fn finish(&self, limits: &ProcessLimits, ended: Ended) -> Option<Stopped>;

    /// Start `cmd`, which this backend [confined](Confine::confine) and the caller gave its streams.
    /// A backend whose limits need to own the start (a Windows Job Object: the process begins
    /// suspended, is put in the job and only then runs) answers `Some`. The default is `None`: the
    /// caller starts the command as it always did.
    fn spawn(&self, cmd: &mut Command) -> Option<std::io::Result<Child>> {
        let _ = cmd;
        None
    }
}

/// The handle of one confined command: [`stop`](Self::stop) it, and [`finish`](Self::finish) it when
/// it ended.
pub struct Confined {
    limits: ProcessLimits,
    inner: Option<Arc<dyn Confinement>>,
}

impl Confined {
    /// A command nothing holds beyond its process group ([`NoConfine`]).
    #[must_use]
    pub fn unconfined() -> Self {
        Self {
            limits: ProcessLimits::new(),
            inner: None,
        }
    }

    /// A command held by `inner`, to `limits`.
    #[must_use]
    pub fn held(limits: ProcessLimits, inner: Arc<dyn Confinement>) -> Self {
        Self {
            limits,
            inner: Some(inner),
        }
    }

    /// The limits the command was held to.
    #[must_use]
    pub fn limits(&self) -> &ProcessLimits {
        &self.limits
    }

    /// Start `cmd` through the backend, when the backend must (see [`Confinement::spawn`]). `None`
    /// means the caller starts it itself, as before. Call it where `Command::spawn` would be, after
    /// the streams and `kill_on_drop` are set.
    pub fn spawn(&self, cmd: &mut Command) -> Option<std::io::Result<Child>> {
        self.inner.as_ref().and_then(|inner| inner.spawn(cmd))
    }

    /// Stop everything the command started.
    pub async fn stop(&self) {
        if let Some(inner) = &self.inner {
            inner.stop().await;
        }
    }

    /// The command ended: whether a limit stopped it. A command a timeout or a cancel killed is
    /// not asked: the caller knows why that one ended.
    pub async fn finish(&self, ended: Ended) -> Option<Stopped> {
        match &self.inner {
            Some(inner) => inner.finish(&self.limits, ended).await,
            None => None,
        }
    }
}

impl fmt::Debug for Confined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Confined")
            .field("limits", &self.limits)
            .field("held", &self.inner.is_some())
            .finish()
    }
}

/// The port that limits what a command may take of the machine.
///
/// Call [`confine`](Self::confine) on a fresh command (one made from
/// [`PreparedCommand::command`](crate::PreparedCommand::command)) **before** setting its standard
/// streams, process group and `kill_on_drop`: a backend that wraps the command makes a new one and
/// copies the program, arguments, working directory and variables set on it, and nothing else.
///
/// Run `adam_confine_testkit::confine_conformance!` over an implementation.
pub trait Confine: Send + Sync {
    /// Apply `limits` to `cmd`, which is not started yet.
    ///
    /// # Errors
    ///
    /// [`ConfineError`] when the limits cannot be applied: the command is not started.
    fn confine(&self, cmd: &mut Command, limits: &ProcessLimits) -> Result<Confined, ConfineError>;

    /// What this backend enforces, so that a deployment and the person can be told, and
    /// [`Enforcement::Partial`] names what is not.
    fn describe(&self) -> Enforcement;

    /// Confines a command the **host's own code** runs on the person's folder, as opposed to one the
    /// model asked for: the app's `git` (`ls-files`, `rev-parse`, `status`, `apply`) behind the file
    /// tools. A backend that is **not a sandbox** answers `None` and the command runs as it always
    /// did (the default). A sandbox answers `Some`: the command wrapped as [`confine`](Self::confine)
    /// would, **with the network off whatever the host's switch says** (nothing the host itself runs
    /// needs it, and the person's yes to the network was for the model's commands), or the error
    /// that stops it. It never runs a command bare: a sandbox that cannot be made is an `Err`.
    ///
    /// This is what makes a [`Full`](Isolation::Full) sandbox cover the app's own git as well (ADR
    /// 0116, the owner's decision 4): a repository the model's commands created, or a nested one, has
    /// hooks and configuration the model chose, and a git the app runs on it is held in the same
    /// walls.
    ///
    /// The default is `None` for a backend that says [`isolation`](Self::isolation) is
    /// [`None`](Isolation::None) (it is no sandbox), and **an error for one that says it isolates**
    /// ([`Full`](Isolation::Full) or [`Partial`](Isolation::Partial)) without answering for the
    /// host's own commands: a wrapper that forwards `isolation()` to a sandbox but not this method
    /// would otherwise let git run bare while the host believes it is held. Such a backend
    /// implements `confine_host` (`adam_confine_testkit::confine_conformance!` checks it).
    fn confine_host(
        &self,
        cmd: &mut Command,
        limits: &ProcessLimits,
    ) -> Option<Result<Confined, ConfineError>> {
        let _ = (cmd, limits);
        match self.isolation() {
            Isolation::None(_) => None,
            _ => Some(Err(ConfineError::Unavailable(
                "this backend reports that it isolates commands but does not answer for the host's own \
                 (it must implement `confine_host`), so the command was not run"
                    .to_owned(),
            ))),
        }
    }

    /// What this backend isolates of the machine (files, network, processes, sockets), apart from
    /// the limits [`describe`](Self::describe) names. The default is [`Isolation::None`]: a backend
    /// that does not sandbox says so without being asked.
    fn isolation(&self) -> Isolation {
        Isolation::None("this backend limits resources only; it does not sandbox".to_owned())
    }
}

/// A shared [`Confine`].
pub type DynConfine = Arc<dyn Confine>;

/// A [`Confine`] that limits nothing: for an environment that runs a command somewhere else (a
/// pod has its own limits), for a test, and for a host with no backend.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoConfine;

impl Confine for NoConfine {
    fn confine(
        &self,
        _cmd: &mut Command,
        _limits: &ProcessLimits,
    ) -> Result<Confined, ConfineError> {
        Ok(Confined::unconfined())
    }

    fn describe(&self) -> Enforcement {
        Enforcement::None
    }
}

/// What a [`SpyConfine`] does with a command the host's own code runs ([`Confine::confine_host`]).
#[cfg(any(test, feature = "test-util"))]
#[derive(Debug, Clone)]
pub enum SpyHost {
    /// It is not a sandbox: `confine_host` says `None` (the default of the trait).
    NotASandbox,
    /// It is a sandbox: the command is rewritten to a shell that appends `wrapped` and the value of
    /// `GIT_OPTIONAL_LOCKS` to this file, then runs the command as it was.
    Wrap(std::path::PathBuf),
    /// It is a sandbox that cannot hold the command: the error that stops it.
    Refuse(String),
}

/// What a [`SpyConfine`] was asked to confine.
#[cfg(any(test, feature = "test-util"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpyCall {
    /// The program.
    pub program: std::ffi::OsString,
    /// Its arguments.
    pub args: Vec<std::ffi::OsString>,
    /// The variables set on it by name.
    pub env: Vec<(std::ffi::OsString, Option<std::ffi::OsString>)>,
    /// Its working directory.
    pub cwd: Option<std::path::PathBuf>,
}

/// A [`Confine`] for tests that records what it was asked to wrap and answers as [`SpyHost`] says.
/// `confine` (the model's commands) only counts: it never changes a command.
#[cfg(any(test, feature = "test-util"))]
#[derive(Debug)]
pub struct SpyConfine {
    host: SpyHost,
    host_calls: adam_cell::Cell<Vec<SpyCall>>,
    plain_calls: std::sync::atomic::AtomicUsize,
}

#[cfg(any(test, feature = "test-util"))]
impl SpyConfine {
    /// A spy that answers host commands as `host` says.
    #[must_use]
    pub fn new(host: SpyHost) -> Arc<Self> {
        Arc::new(Self {
            host,
            host_calls: adam_cell::Cell::new(Vec::new()),
            plain_calls: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    /// The commands of the host's own code it was asked to confine, in order.
    #[must_use]
    pub fn host_calls(&self) -> Vec<SpyCall> {
        self.host_calls.read(Clone::clone)
    }

    /// How many commands of the model's kind it was asked to confine.
    #[must_use]
    pub fn plain_calls(&self) -> usize {
        self.plain_calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(any(test, feature = "test-util"))]
impl Confine for SpyConfine {
    fn confine(
        &self,
        _cmd: &mut Command,
        _limits: &ProcessLimits,
    ) -> Result<Confined, ConfineError> {
        self.plain_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(Confined::unconfined())
    }

    fn describe(&self) -> Enforcement {
        Enforcement::None
    }

    /// `Full` for a spy that stands for a sandbox (it wraps or refuses), `None` for one that is not.
    fn isolation(&self) -> Isolation {
        match self.host {
            SpyHost::NotASandbox => Isolation::None("a spy that is no sandbox".to_owned()),
            _ => Isolation::Full,
        }
    }

    fn confine_host(
        &self,
        cmd: &mut Command,
        _limits: &ProcessLimits,
    ) -> Option<Result<Confined, ConfineError>> {
        let std_cmd = cmd.as_std();
        self.host_calls.with(|calls| {
            calls.push(SpyCall {
                program: std_cmd.get_program().to_owned(),
                args: std_cmd.get_args().map(std::ffi::OsStr::to_owned).collect(),
                env: std_cmd
                    .get_envs()
                    .map(|(k, v)| (k.to_owned(), v.map(std::ffi::OsStr::to_owned)))
                    .collect(),
                cwd: std_cmd.get_current_dir().map(std::path::Path::to_path_buf),
            })
        });
        match &self.host {
            SpyHost::NotASandbox => None,
            SpyHost::Refuse(why) => Some(Err(ConfineError::Unavailable(why.clone()))),
            SpyHost::Wrap(mark) => {
                wrap(cmd, mark);
                Some(Ok(Confined::unconfined()))
            }
        }
    }
}

/// What `SpyHost::Wrap` does to a command: the command runs behind a shell that appends a line, naming
/// `GIT_OPTIONAL_LOCKS` of the command's environment, to `mark` and then `exec`s it.
#[cfg(all(unix, any(test, feature = "test-util")))]
fn wrap(cmd: &mut Command, mark: &std::path::Path) {
    let std_cmd = cmd.as_std();
    let mut wrapped = Command::new("/bin/sh");
    wrapped.arg("-c").arg(format!(
        "echo \"wrapped ${{GIT_OPTIONAL_LOCKS:-unset}}\" >> '{}'; exec \"$0\" \"$@\"",
        mark.display()
    ));
    wrapped.arg(std_cmd.get_program());
    wrapped.args(std_cmd.get_args());
    wrapped.env_clear();
    for (k, v) in std_cmd.get_envs() {
        if let Some(v) = v {
            wrapped.env(k, v);
        }
    }
    if let Some(dir) = std_cmd.get_current_dir() {
        wrapped.current_dir(dir);
    }
    *cmd = wrapped;
}

/// The same line is appended to `mark`, by this process and when the command is confined: Windows has no
/// `/bin/sh` to stand in front of the command, and the line says the same (the variable of the command's own
/// environment, `unset` when it has none or an empty one).
#[cfg(all(windows, any(test, feature = "test-util")))]
fn wrap(cmd: &mut Command, mark: &std::path::Path) {
    use std::io::Write as _;
    let locks = cmd
        .as_std()
        .get_envs()
        .find(|(k, _)| *k == "GIT_OPTIONAL_LOCKS")
        .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "unset".to_owned());
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(mark)
    {
        let _ = writeln!(file, "wrapped {locks}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_said_the_way_a_person_reads_them() {
        assert_eq!(human_bytes(2 * 1024 * 1024 * 1024), "2 GB");
        assert_eq!(human_bytes(512 * 1024 * 1024), "512 MB");
        assert_eq!(human_bytes(1536 * 1024 * 1024), "1.5 GB");
        assert_eq!(human_bytes(100), "100 bytes");
        assert_eq!(human_bytes(0), "0 bytes");
    }

    #[test]
    fn a_stop_names_the_limit() {
        let stopped = Stopped::Memory {
            limit: 2 * 1024 * 1024 * 1024,
        };
        assert_eq!(stopped.to_string(), "memory limit 2 GB");
        assert_eq!(stopped.reason(), "memory");
    }

    #[test]
    fn partial_names_what_is_missing() {
        let e = Enforcement::Partial(vec!["cpu share", "process count"]);
        assert_eq!(
            e.to_string(),
            "partial (not enforced: cpu share, process count)"
        );
    }

    /// A wrapper that says it isolates (it forwards `isolation()`) but did not implement `confine_host`.
    struct Forwarder(Isolation);

    impl Confine for Forwarder {
        fn confine(&self, _: &mut Command, _: &ProcessLimits) -> Result<Confined, ConfineError> {
            Ok(Confined::unconfined())
        }
        fn describe(&self) -> Enforcement {
            Enforcement::None
        }
        fn isolation(&self) -> Isolation {
            self.0.clone()
        }
    }

    #[test]
    fn a_backend_that_says_it_isolates_but_does_not_answer_for_the_hosts_commands_stops_them() {
        let limits = ProcessLimits::new();
        for isolation in [Isolation::Full, Isolation::Partial(vec!["x".to_owned()])] {
            let mut cmd = Command::new("git");
            let got = Forwarder(isolation).confine_host(&mut cmd, &limits);
            assert!(
                matches!(got, Some(Err(ConfineError::Unavailable(_)))),
                "{got:?}"
            );
        }
        let mut cmd = Command::new("git");
        let none = Forwarder(Isolation::None("no".to_owned())).confine_host(&mut cmd, &limits);
        assert!(
            none.is_none(),
            "a backend that is no sandbox leaves the command alone"
        );
    }

    #[test]
    fn a_backend_that_is_no_sandbox_leaves_the_hosts_own_commands_alone() {
        // The default of `confine_host`, and `NoConfine`'s: `None`, so the command is not touched.
        let mut cmd = Command::new("git");
        let limits = ProcessLimits::new();
        assert!(NoConfine.confine_host(&mut cmd, &limits).is_none());
        assert_eq!(cmd.as_std().get_program(), "git");
    }

    #[test]
    fn no_confine_says_it_enforces_nothing() {
        let mut cmd = Command::new("true");
        let confined = NoConfine
            .confine(&mut cmd, &ProcessLimits::new().with_memory(1))
            .unwrap();
        assert_eq!(NoConfine.describe(), Enforcement::None);
        assert!(confined.inner.is_none());
    }
}
