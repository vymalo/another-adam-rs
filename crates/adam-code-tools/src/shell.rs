//! Running a shell command for `run_checks` and `run_command`: cwd confined to the worktree, a
//! timeout that kills the whole process tree (a process group; on Windows a Job Object), and an output cap that keeps the tail. The command is
//! prepared by the run's environment ([`EnvSession`]: the coder's own container unless a deployment
//! says otherwise), and the shell is a login shell (`bash -lc`, or `sh -lc` where there is no bash).
//! A command the shell cannot find is recognised ([`missing_tool`]) so that it is reported as a
//! missing toolchain and not as a failing check.

use adam_cell::Cell;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_budget::{ConversationId, Permit, Refused};
use adam_runtime::CancelToken;
use adam_workspace::{
    ConfineError, Confined, Ended, EnvError, EnvKind, EnvSession, ExecSpec, Stopped, safe_fs,
};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::governor::Governor;

pub use adam_workspace::login_shell;

/// Secrets of this process that a project's checks must not see. A check runs
/// repository code (build scripts, tests), which is untrusted. A repository may not set a variable
/// of one of these names for its run pod either (ADR 0052 decision 5).
pub const HIDDEN_FROM_CHECKS: &[&str] = &[
    "GITHUB_TOKEN",
    "GITHUB_APP_PRIVATE_KEY",
    "DATABASE_URL",
    "A2A_BEARER_TOKENS",
    "MODEL_API_KEY",
];

/// How long to wait for the output pipes after the process is gone. A
/// grandchild that outlives its parent may hold them open forever.
const PIPE_GRACE: Duration = Duration::from_secs(2);

/// The most bytes of a command's output that are captured for keeping: the first 4 MiB, the bytes
/// a run may keep in its own state ([`MAX_RUN_KEPT_BYTES`](adam_llm_agent::MAX_RUN_KEPT_BYTES))
/// rather than the 16 MiB one kept output may hold. The capture is a buffer that every call
/// running at once holds (ten by default, so 40 MiB rather than 160), and an output beyond it is
/// kept cut: the view and the last page say `only the first N of M bytes are kept`. The tail
/// beyond the capture is still tracked for the view.
pub const KEPT_OUTPUT_MAX: usize = adam_llm_agent::MAX_RUN_KEPT_BYTES;

/// What is captured beyond [`KEPT_OUTPUT_MAX`], and kept before the tail the model is shown: the
/// margin that `adam_llm_agent::scrub_open_end` and `scrub_open_start` cut back at the edge of a
/// capture, so that no part of a secret that the edge cut is kept. (No secret is longer.)
pub const SCRUB_OVERLAP: usize = adam_llm_agent::SCRUB_OVERLAP;

/// A command's output that was kept for `read_output`, or that could not be.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeptNote {
    /// The output id (`o-...`).
    pub id: String,
    /// Lines kept.
    pub lines: u64,
    /// Bytes kept.
    pub stored: u64,
    /// The output was longer than the bound, and only its first bytes are kept.
    pub cut: bool,
    /// Why it was not kept, when it was not.
    pub refused: Option<String>,
    /// Bytes between the head and the tail of what is shown.
    pub hidden: u64,
    /// `hidden` is an estimate (the output outgrew what was captured).
    pub hidden_about: bool,
}

/// What a command did.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ShellOutcome {
    /// Exit code; `None` when killed by a signal (also on timeout).
    pub exit_code: Option<i32>,
    /// The time limit was hit and the process group was killed.
    pub timed_out: bool,
    /// The last bytes of stdout and stderr, interleaved as they arrived.
    pub tail: String,
    /// Older output was dropped to fit the cap.
    pub truncated: bool,
    /// The first bytes of the output, when it is too long to show whole (set by
    /// `output::settle`: head and tail are what the model is shown).
    pub head: String,
    /// What the command printed in all, in bytes.
    pub total: u64,
    /// The first [`KEPT_OUTPUT_MAX`] and [`SCRUB_OVERLAP`] bytes of the output as captured (only for a
    /// call that settles it); taken by `output::settle`, which scrubs and keeps them.
    pub captured: Vec<u8>,
    /// The last bytes of the output, the tail and the margin before it, when the output is longer
    /// than the tail (and than what was captured, for a call that keeps it): so that scrubbing sees a
    /// secret at the start of the tail whole.
    pub tail_raw: Vec<u8>,
    /// Where the whole output is kept, once it was settled.
    pub kept: Option<KeptNote>,
    /// The operating system stopped the command for passing a limit (ADR 0065): not an error, the
    /// model is told and the run goes on.
    pub stopped: Option<Stopped>,
}

impl std::fmt::Debug for ShellOutcome {
    /// Lengths, never the captured bytes (up to [`KEPT_OUTPUT_MAX`] of them).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellOutcome")
            .field("exit_code", &self.exit_code)
            .field("timed_out", &self.timed_out)
            .field("tail_len", &self.tail.len())
            .field("truncated", &self.truncated)
            .field("head_len", &self.head.len())
            .field("total", &self.total)
            .field("captured_len", &self.captured.len())
            .field("tail_raw_len", &self.tail_raw.len())
            .field("kept", &self.kept)
            .field("stopped", &self.stopped)
            .finish()
    }
}

impl ShellOutcome {
    /// Exit code 0 and no timeout.
    pub fn passed(&self) -> bool {
        !self.timed_out && self.stopped.is_none() && self.exit_code == Some(0)
    }

    /// What makes this failure the same as another of the same command for the repeated-call rule
    /// (`ToolOutput::repeat_key`): `exit:<code>`, `timeout`, or `signal`. `None` for a command that
    /// passed, so a poll that succeeds with a changing output keeps running.
    pub fn repeat_key(&self) -> Option<String> {
        if self.timed_out {
            return Some("timeout".to_owned());
        }
        if let Some(stopped) = self.stopped {
            return Some(format!("stopped:{}", stopped.reason()));
        }
        match self.exit_code {
            Some(0) => None,
            Some(code) => Some(format!("exit:{code}")),
            None => Some("signal".to_owned()),
        }
    }
}

/// Resolve `relative` (a sub-directory of the worktree, `None` = its root) to
/// an existing directory that is inside `root`.
///
/// Rejects absolute paths and `..` outright, and canonicalises the result so a
/// symlink inside the worktree cannot lead out of it either.
///
/// # Errors
///
/// A message for the model when the path escapes or is not a directory.
pub fn resolve_cwd(root: &Path, relative: Option<&str>) -> Result<PathBuf, String> {
    let root = root
        .canonicalize()
        .map_err(|e| format!("cannot resolve the worktree: {e}"))?;
    let Some(relative) = relative
        .map(str::trim)
        .filter(|r| !r.is_empty() && *r != ".")
    else {
        return Ok(root);
    };
    let rel = Path::new(relative);
    if rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::Prefix(_) | Component::RootDir
            )
        })
    {
        return Err(format!(
            "cwd `{relative}` must be a relative path inside the worktree (no absolute paths, no `..`)"
        ));
    }
    let joined = root.join(rel);
    let resolved = joined
        .canonicalize()
        .map_err(|e| format!("cwd `{relative}` does not exist in the worktree: {e}"))?;
    if !resolved.starts_with(&root) {
        return Err(format!("cwd `{relative}` resolves outside the worktree"));
    }
    if !resolved.is_dir() {
        return Err(format!("cwd `{relative}` is not a directory"));
    }
    Ok(resolved)
}

/// The identity of the directory a command ran in, relative to the worktree: `""` for the root.
/// The same directory spelled `web`, `./web`, `web/` or `web//x` is one key, so that a check is
/// told apart by where it ran and not by how the model wrote it. `..` never reaches here
/// ([`resolve_cwd`] refuses it), and a symlink keeps its own name (two names for one directory are
/// two keys, which only costs a check that runs again).
pub fn cwd_key(cwd: Option<&str>) -> String {
    let Some(cwd) = cwd.map(str::trim).filter(|c| !c.is_empty() && *c != ".") else {
        return String::new();
    };
    cwd.split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// The last `cap` bytes of everything pushed.
struct Tail {
    buf: Vec<u8>,
    cap: usize,
    total: u64,
    /// The first bytes, up to [`KEPT_OUTPUT_MAX`] and [`SCRUB_OVERLAP`], for keeping; empty (and
    /// never filled) for a call that does not keep.
    all: Vec<u8>,
    capture: bool,
    /// What is held before the tail, and captured beyond [`KEPT_OUTPUT_MAX`]: at least
    /// [`SCRUB_OVERLAP`], and the longest value the redactor holds when that is more.
    margin: usize,
}

impl Tail {
    fn push(&mut self, chunk: &[u8]) {
        self.total += chunk.len() as u64;
        if self.capture {
            let room = (KEPT_OUTPUT_MAX + self.margin).saturating_sub(self.all.len());
            self.all.extend_from_slice(&chunk[..room.min(chunk.len())]);
        }
        self.buf.extend_from_slice(chunk);
        // Compact lazily so a firehose does not copy on every chunk. What is held is the tail and,
        // when keeping, the overlap before it.
        let hold = self.hold();
        if self.buf.len() > hold * 2 {
            let drop = self.buf.len() - hold;
            self.buf.drain(..drop);
        }
    }

    /// The tail and the margin before it, for every run: a tail cut at its start may begin in the
    /// middle of a secret, and whoever scrubs it needs the bytes before it to cut that back.
    fn hold(&self) -> usize {
        self.cap + self.margin
    }

    /// The last `cap + margin` bytes (what scrubbing needs).
    fn raw(&self) -> Vec<u8> {
        let start = self.buf.len().saturating_sub(self.hold());
        self.buf[start..].to_vec()
    }

    fn finish(&self) -> (String, bool) {
        let start = self.buf.len().saturating_sub(self.cap);
        let text = String::from_utf8_lossy(&self.buf[start..]).into_owned();
        (text, self.total > self.cap as u64)
    }
}

async fn pump(mut reader: impl AsyncRead + Unpin, tail: Arc<Cell<Tail>>) {
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => tail.with(|state| state.push(&chunk[..n])),
        }
    }
}

/// A command the shell could not find, as a run's output says it: the workspace lacks a tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingTool {
    /// The command word the shell could not find (`mvn`).
    pub name: String,
}

/// Whether `outcome` is the shell saying it could not find a command: the run **exited 127** and
/// says so in the way a shell does.
///
/// The exit code is 127 *and* a line names the command: `sh: 1: mvn: not found` (dash), `bash: line
/// 1: mvn: command not found` (also `bash: mvn: command not found`), printed by the shell that ran
/// the command, or by a script the command itself runs (`./check.sh: line 4: cargo: command not
/// found`: the line starts with a word that the command contains). Neither alone is enough. A
/// nested `sh: 1: gti: not found` in the output of a test run that exits 101 is the project's
/// business, not the workspace's, and a bare 127 (a `exit 127` of a script) names nothing the
/// person could install. A missing file (`cat: CLAUDE.md: No such file or directory`), a test
/// that prints "resource not found" and a timeout are not it either.
pub fn missing_tool(outcome: &ShellOutcome, command: &str) -> Option<MissingTool> {
    if outcome.timed_out || outcome.exit_code != Some(127) {
        return None;
    }
    outcome.tail.lines().find_map(|line| {
        let line = line.trim();
        let before = line
            .strip_suffix(": command not found")
            .or_else(|| line.strip_suffix(": not found"))?;
        // `<who>: [line ]<n>: <word>` or `<who>: <word>`.
        let mut parts = before.split(": ");
        let who = parts.next()?;
        let rest: Vec<&str> = parts.collect();
        let (position, word) = match rest.as_slice() {
            [word] => (None, *word),
            [position, word] => (Some(*position), *word),
            _ => return None,
        };
        if let Some(position) = position {
            let digits = position.strip_prefix("line ").unwrap_or(position);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
        }
        // Said by a shell (`sh`, `/bin/sh`, `bash`), or by a script the command runs.
        let shell = matches!(
            who.rsplit('/').next(),
            Some("sh" | "bash" | "dash" | "zsh" | "ash")
        );
        let own_script = !who.is_empty() && command_words(command).any(|word| word == who);
        let plausible =
            !word.is_empty() && word.len() <= 128 && !word.contains(char::is_whitespace);
        (plausible && (shell || own_script)).then(|| MissingTool {
            name: word.to_owned(),
        })
    })
}

/// The words of a shell command line, split at whitespace and at the characters that separate
/// commands and quote: `sh ./check.sh && echo 'x'` has `sh`, `./check.sh`, `echo` and `x`.
fn command_words(command: &str) -> impl Iterator<Item = &str> {
    command
        .split(|c: char| c.is_whitespace() || ";&|()<>`'\"".contains(c))
        .filter(|word| !word.is_empty())
}

/// The most of a `package.json` that is read for a hint: 1 MiB, as for `info/exclude`, far above a
/// real one.
const MAX_PACKAGE_JSON: u64 = 1024 * 1024;

/// What the workspace is missing, if the project brings it itself: the tool `name` is one the
/// project's own dependencies provide (`jest` under `node_modules/.bin`, `pytest` in a virtual
/// environment), which is not a system toolchain the workspace lacks but a dependency nobody
/// installed yet. The project's own install command is the way on. Looks in `dirs` (the directory
/// the command ran in, then the worktree root) for the files that say so. A `package.json` is read
/// as [`safe_fs`] reads what a run can write: a link, a pipe or a file over `MAX_PACKAGE_JSON` is not
/// one.
pub fn project_dependency_hint(dirs: &[&Path], name: &str) -> Option<String> {
    const NODE_TOOLS: &[&str] = &[
        "jest",
        "vitest",
        "tsc",
        "eslint",
        "prettier",
        "webpack",
        "vite",
        "mocha",
        "ts-node",
        "next",
        "nx",
        "turbo",
        "playwright",
        "cypress",
        "rollup",
        "esbuild",
        "babel",
        "tsx",
        "biome",
        "karma",
        "ng",
    ];
    const PYTHON_TOOLS: &[&str] = &[
        "pytest", "tox", "flake8", "black", "mypy", "ruff", "nox", "isort",
    ];
    for dir in dirs {
        // The repository chose what is at this name: a link, a pipe, a device or a file over the cap
        // is no `package.json`.
        if let Ok(text) =
            safe_fs::read_regular_text_blocking(&dir.join("package.json"), MAX_PACKAGE_JSON)
        {
            let declared = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .is_some_and(|json| {
                    ["dependencies", "devDependencies"]
                        .iter()
                        .any(|key| json.get(key).and_then(|d| d.get(name)).is_some())
                });
            if declared || NODE_TOOLS.contains(&name) {
                // The workspace image has no npm (another-agentic-images#35): `corepack npm` fetches it
                // on first use, as corepack fetches a project's own pnpm.
                let install = if dir.join("pnpm-lock.yaml").exists() {
                    "pnpm install"
                } else if dir.join("yarn.lock").exists() {
                    "yarn install"
                } else if dir.join("package-lock.json").exists() {
                    "corepack npm ci"
                } else {
                    "corepack npm install"
                };
                return Some(install.to_owned());
            }
        }
        let python = ["pyproject.toml", "requirements.txt", "setup.py", "tox.ini"]
            .iter()
            .any(|f| dir.join(f).exists());
        if python && PYTHON_TOOLS.contains(&name) {
            let install = if dir.join("poetry.lock").exists() {
                "poetry install"
            } else if dir.join("requirements.txt").exists() {
                "pip install -r requirements.txt (in a virtual environment)"
            } else {
                "pip install -e . (in a virtual environment)"
            };
            return Some(install.to_owned());
        }
    }
    None
}

/// The spec of a command of the project's (a check, a look around): the shell command `command`
/// in `dir`, without the secrets of this process (`GITHUB_TOKEN`, `GITHUB_APP_PRIVATE_KEY`, `DATABASE_URL`, `A2A_BEARER_TOKENS`
/// and `MODEL_API_KEY`: a check runs repository code, which is untrusted).
pub fn shell_spec(dir: &Path, command: &str) -> ExecSpec {
    ExecSpec::shell(command, dir).hide(HIDDEN_FROM_CHECKS.iter().copied())
}

/// Why a command did not run.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// The environment would not prepare it.
    #[error("the environment would not prepare the command")]
    Prepare(#[source] EnvError),
    /// The process could not be started.
    #[error("cannot start the process")]
    Spawn(#[source] io::Error),
    /// The run was cancelled: the process group was killed, or never started.
    #[error("the run was cancelled")]
    Cancelled,
    /// No seat of the process pool freed in time (ADR 0065): nothing ran, and asking again later
    /// is right (`RateLimited`).
    #[error("no process seat is free")]
    Busy(#[source] Refused),
    /// The limits could not be applied: nothing ran.
    #[error("cannot limit the process")]
    Confine(#[source] ConfineError),
    /// This system cannot hold the command's process tree, so nothing ran (`Unsupported`, never
    /// retried). No system answers it now: Windows held no tree until slice 9 of ADR 0114 put a
    /// command in a Job Object. It stays so that a system that cannot hold a tree is refused, not run loose.
    #[error("{0}")]
    Unsupported(&'static str),
}

/// The process trees of the commands that run on Windows, by the pid of each leader.
///
/// Windows has no process group, so a command starts in a Job Object ([`adam_process_job::Job`]), and
/// the job stands where the group stands on Unix: [`kill_group`], [`kill_leftovers`] and
/// [`kill_group_blocking`] end the job of a pid. A job that is dropped ends its processes too, so no
/// command outlives its entry.
#[cfg(windows)]
mod trees {
    use std::collections::HashMap;
    use std::io;

    use adam_cell::{Cell, Lazy};
    use adam_process_job::Job;
    use tokio::process::{Child, Command};

    static JOBS: Lazy<Cell<HashMap<u32, Job>>> = Lazy::new(|| Cell::new(HashMap::new()));

    /// Start `command` in a new job, with no moment in which it runs outside it, and keep the job
    /// under the pid of the process.
    pub(super) fn spawn(command: &mut Command) -> io::Result<Child> {
        let job = Job::new()?;
        let child = job.spawn(command)?;
        if let Some(pid) = child.id() {
            // A job left under a reused pid is of a process that has ended: dropping it ends what is left.
            drop(JOBS.with(|jobs| jobs.insert(pid, job)));
        }
        Ok(child)
    }

    /// End every process of the job of `pid` and forget it. `false` when there is none (it was
    /// ended already, or the pid is not one that this module started).
    pub(super) fn end(pid: u32) -> bool {
        let Some(job) = JOBS.with(|jobs| jobs.remove(&pid)) else {
            return false;
        };
        if let Err(e) = job.terminate() {
            tracing::warn!(pid, error = %e, "cannot end a job");
        }
        true
    }
}

/// Start `cmd`, which is the command's own process tree: a process group on Unix (set by the
/// caller), a Job Object on Windows.
#[cfg(unix)]
fn spawn_held(cmd: &mut Command) -> io::Result<tokio::process::Child> {
    cmd.spawn()
}

/// Start `cmd` in a Job Object of its own ([`trees`]).
#[cfg(windows)]
fn spawn_held(cmd: &mut Command) -> io::Result<tokio::process::Child> {
    trees::spawn(cmd)
}

/// A command's pool and limits: the process's [`Governor`] and the conversation the seat counts
/// against (the root run, so every command of one conversation counts together).
#[derive(Clone, Copy)]
pub struct Governed<'a> {
    /// The pool and the limits.
    pub governor: &'a Governor,
    /// Whose share the seat counts against.
    pub conversation: &'a str,
}

/// Run `spec` in the environment of `session` (a login shell for a [`Program::Shell`](adam_workspace::Program),
/// see [`login_shell`]; agent tool `PATH`s are set up in `/etc/profile.d`).
///
/// The session prepares the command, and it is spawned here, in a process group of its own, with
/// stdin closed and `kill_on_drop`. After `timeout` the whole process group is killed **and**
/// [`EnvSession::kill`] is told, which is for what runs where this process cannot reach. The
/// returned tail holds at most `tail_cap` bytes.
///
/// `cancel` is the run's: when it fires the command is stopped the way a timeout stops it (the
/// whole process group, and the session is told) and nothing is waited for, so a cancel does not
/// sit through a `sleep 60`. A command whose run is already cancelled is not started.
///
/// # Errors
///
/// [`RunError::Prepare`] when the environment refuses the spec, [`RunError::Spawn`] when the process
/// cannot be started, [`RunError::Cancelled`] when `cancel` fired.
pub async fn run_in(
    session: &dyn EnvSession,
    spec: ExecSpec,
    timeout: Duration,
    tail_cap: usize,
    cancel: &CancelToken,
) -> Result<ShellOutcome, RunError> {
    run_timed(session, spec, timeout, tail_cap, SCRUB_OVERLAP, cancel)
        .await
        .0
}

/// [`run_in`], and how long the process ran: from the moment it was spawned to its exit, or, for a
/// command stopped by a timeout or a cancel, until it was stopped. `None` when no process ran (the
/// environment refused the spec, the process could not be started, the run was cancelled first).
/// A pod's commands are metered by it (ADR 0043).
pub async fn run_timed(
    session: &dyn EnvSession,
    spec: ExecSpec,
    timeout: Duration,
    tail_cap: usize,
    margin: usize,
    cancel: &CancelToken,
) -> (Result<ShellOutcome, RunError>, Option<Duration>) {
    run_with(
        session, spec, timeout, tail_cap, margin, cancel, false, None,
    )
    .await
}

/// [`run_timed`] under the process pool and the OS limits of `governed` (ADR 0065): the command
/// takes a seat of the pool (waiting for it, up to the governor's wait) and runs confined. An
/// environment that runs the command somewhere else (a pod has its own limits) is not confined.
pub async fn run_timed_governed(
    session: &dyn EnvSession,
    spec: ExecSpec,
    timeout: Duration,
    tail_cap: usize,
    margin: usize,
    cancel: &CancelToken,
    governed: Option<Governed<'_>>,
) -> (Result<ShellOutcome, RunError>, Option<Duration>) {
    run_with(
        session, spec, timeout, tail_cap, margin, cancel, false, governed,
    )
    .await
}

/// [`run_captured`] under the process pool and the OS limits of `governed`; see
/// [`run_timed_governed`].
pub async fn run_captured_governed(
    session: &dyn EnvSession,
    spec: ExecSpec,
    timeout: Duration,
    tail_cap: usize,
    margin: usize,
    cancel: &CancelToken,
    governed: Option<Governed<'_>>,
) -> (Result<ShellOutcome, RunError>, Option<Duration>) {
    run_with(
        session, spec, timeout, tail_cap, margin, cancel, true, governed,
    )
    .await
}

/// [`run_timed`] that also captures the output for keeping ([`ShellOutcome::captured`]): for a tool
/// that settles it (`output::settle`).
pub async fn run_captured(
    session: &dyn EnvSession,
    spec: ExecSpec,
    timeout: Duration,
    tail_cap: usize,
    margin: usize,
    cancel: &CancelToken,
) -> (Result<ShellOutcome, RunError>, Option<Duration>) {
    run_with(session, spec, timeout, tail_cap, margin, cancel, true, None).await
}

#[tracing::instrument(skip(session, spec, governed), fields(dir = %spec.cwd.display()))]
#[allow(clippy::too_many_arguments)]
async fn run_with(
    session: &dyn EnvSession,
    spec: ExecSpec,
    timeout: Duration,
    tail_cap: usize,
    margin: usize,
    cancel: &CancelToken,
    capture: bool,
    governed: Option<Governed<'_>>,
) -> (Result<ShellOutcome, RunError>, Option<Duration>) {
    if cancel.is_cancelled() {
        return (Err(RunError::Cancelled), None);
    }
    let prepared = match session.prepare(&spec) {
        Ok(prepared) => prepared,
        Err(e) => return (Err(RunError::Prepare(e)), None),
    };
    // Only what runs in this container is governed: a pod has its own limits, and the process that
    // is spawned here for it only carries the command there.
    let governed = governed.filter(|_| matches!(session.describe().kind, EnvKind::Local));
    // Held until the command is gone, however this function returns.
    let _seat = match governed {
        Some(g) => {
            let seat = g.governor.seat(ConversationId::new(g.conversation));
            let seat = tokio::select! {
                biased;
                () = cancel.cancelled() => return (Err(RunError::Cancelled), None),
                seat = seat => seat,
            };
            match seat {
                Ok(seat) => Some(seat),
                Err(refused) => return (Err(RunError::Busy(refused)), None),
            }
        }
        None => None,
    };
    let spawned = match governed {
        Some(g) => spawn_confined(&prepared, g.governor, Stdio::null()),
        None => spawn_prepared(&prepared)
            .map(|child| (child, Confined::unconfined()))
            .map_err(SpawnError::Io),
    };
    let (mut child, confined) = match spawned {
        Ok(spawned) => spawned,
        Err(SpawnError::Io(e)) => return (Err(RunError::Spawn(e)), None),
        Err(SpawnError::Confine(e)) => return (Err(RunError::Confine(e)), None),
    };
    let started = Instant::now();
    let pid = child.id();
    let confined = Arc::new(confined);
    // A governed command's seat is held until its descendants are gone: this ends them however the
    // function ends, a dropped future included (`kill_on_drop` reaches only the leader).
    let _group = governed.map(|_| GroupGuard {
        pid,
        confined: Arc::clone(&confined),
    });
    // On Windows the job of a command is ended when the command's run is, a command that is not
    // governed included, so no job outlives its command.
    #[cfg(windows)]
    let _tree = TreeGuard(pid);

    let tail = Arc::new(Cell::new(Tail {
        buf: Vec::new(),
        cap: tail_cap.max(1),
        total: 0,
        all: Vec::new(),
        capture,
        margin: margin.max(SCRUB_OVERLAP),
    }));
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        readers.push(tokio::spawn(pump(out, tail.clone())));
    }
    if let Some(err) = child.stderr.take() {
        readers.push(tokio::spawn(pump(err, tail.clone())));
    }

    let waited = tokio::select! {
        biased;
        () = cancel.cancelled() => None,
        waited = tokio::time::timeout(timeout, child.wait()) => Some(waited),
    };
    let mut stopped = None;
    let (exit_code, timed_out) = match waited {
        Some(Ok(Ok(status))) => {
            if governed.is_some() {
                // What the command left running is not its own to keep, nor outside its limits.
                kill_group(pid).await;
                confined.stop().await;
            }
            stopped = confined.finish(Ended::from(status)).await;
            (status.code(), false)
        }
        Some(Ok(Err(e))) => {
            confined.stop().await;
            return (Err(RunError::Spawn(e)), Some(started.elapsed()));
        }
        Some(Err(_)) => {
            kill_group(pid).await;
            confined.stop().await;
            let _ = child.kill().await;
            session.kill(&prepared.exec).await;
            // Only to clean up: why a command a timeout stopped ended is known.
            let _ = confined
                .finish(Ended {
                    code: None,
                    signal: Some(9),
                })
                .await;
            (None, true)
        }
        None => {
            kill_group(pid).await;
            confined.stop().await;
            let _ = child.kill().await;
            session.kill(&prepared.exec).await;
            let _ = confined
                .finish(Ended {
                    code: None,
                    signal: Some(9),
                })
                .await;
            for reader in &readers {
                reader.abort();
            }
            return (Err(RunError::Cancelled), Some(started.elapsed()));
        }
    };
    // The process is gone: what is left is waiting for the pipes a grandchild may hold open.
    let ran = started.elapsed();

    let drained = tokio::time::timeout(PIPE_GRACE, async {
        for reader in &mut readers {
            let _ = reader.await;
        }
    })
    .await;
    if drained.is_err() {
        for reader in &readers {
            reader.abort();
        }
    }

    let (text, truncated, captured, tail_raw, total) = tail.with(|tail| {
        let (text, truncated) = tail.finish();
        // Output that fits the tail is shown whole and not kept: nothing is held twice.
        // A tail that is only the end of the output starts anywhere: its raw bytes, with the margin before
        // them, go to whoever scrubs it (`output::settle`, or `ToolEnv::run` for a call that keeps
        // nothing).
        let (captured, tail_raw) = if truncated && capture {
            let whole = tail.total <= tail.all.len() as u64;
            let raw = if whole { Vec::new() } else { tail.raw() };
            (std::mem::take(&mut tail.all), raw)
        } else if truncated {
            (Vec::new(), tail.raw())
        } else {
            (Vec::new(), Vec::new())
        };
        let total = tail.total;
        (text, truncated, captured, tail_raw, total)
    });
    (
        Ok(ShellOutcome {
            exit_code,
            timed_out,
            tail: text,
            truncated,
            total,
            captured,
            tail_raw,
            stopped,
            ..ShellOutcome::default()
        }),
        Some(ran),
    )
}

/// Ends the Job Object of a command when it goes out of scope.
#[cfg(windows)]
struct TreeGuard(Option<u32>);

#[cfg(windows)]
impl Drop for TreeGuard {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            trees::end(pid);
        }
    }
}

/// Ends the process group and the confinement of a governed command when it goes out of scope.
struct GroupGuard {
    pid: Option<u32>,
    confined: Arc<Confined>,
}

impl Drop for GroupGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.pid {
            // Synchronous: a drop cannot await, and the group must be gone before the seat is.
            let _ = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("kill -s KILL -- -{pid}"))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        #[cfg(windows)]
        if let Some(pid) = self.pid {
            trees::end(pid);
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let confined = Arc::clone(&self.confined);
            runtime.spawn(async move { confined.stop().await });
        }
    }
}

/// Why [`spawn_confined`] did not start the command.
#[derive(Debug)]
enum SpawnError {
    Io(io::Error),
    Confine(ConfineError),
}

/// [`spawn_prepared`], confined to the limits of `governor`: the command is made, confined, and
/// then given its streams.
fn spawn_confined(
    prepared: &adam_workspace::PreparedCommand,
    governor: &Governor,
    stdin: Stdio,
) -> Result<(tokio::process::Child, Confined), SpawnError> {
    let mut cmd = prepared.command();
    let confined = governor
        .confine()
        .confine(&mut cmd, governor.limits())
        .map_err(SpawnError::Confine)?;
    cmd.stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    // A backend that holds the command in a Job Object starts it itself (suspended, then in the job);
    // any other leaves the start to the process tree of this module.
    let child = match confined.spawn(&mut cmd) {
        Some(started) => started,
        None => spawn_held(&mut cmd),
    }
    .map_err(SpawnError::Io)?;
    Ok((child, confined))
}

/// What a process that outlives a call holds: a seat of the process pool and, for a command that
/// runs in this container, its confinement. Dropping it kills the process group, stops the scope and
/// only then gives the seat back (ADR 0065), so a seat is free only once the process and its
/// descendants are gone.
#[must_use = "the seat is given back as soon as this is dropped, and the process group is killed"]
pub struct Hold {
    _group: GroupGuard,
    _seat: Permit,
}

impl std::fmt::Debug for Hold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hold").finish_non_exhaustive()
    }
}

/// A seat of the process pool for a process that is started with [`spawn_seated`]: `None` when
/// `governor` is `None` (nothing is governed).
///
/// # Errors
///
/// [`RunError::Busy`] when no seat frees within the governor's wait: nothing is started, and
/// asking again later is right.
pub async fn seat_of(
    governor: Option<&Governor>,
    conversation: &str,
) -> Result<Option<Permit>, RunError> {
    match governor {
        Some(governor) => governor
            .seat(ConversationId::new(conversation))
            .await
            .map(Some)
            .map_err(RunError::Busy),
        None => Ok(None),
    }
}

/// Spawn what an environment prepared with the streams a long-lived process needs: `stdin` as
/// given, stdout and stderr piped, a process group of its own and `kill_on_drop`. With a `governor`
/// and a `seat` ([`seat_of`]) it runs confined and the returned [`Hold`] keeps the seat until the
/// process group is gone; without, it is [`spawn_prepared`] with `stdin` and no hold.
///
/// Not async, so that a caller that must not await between two steps can use it.
///
/// # Errors
///
/// [`RunError::Spawn`] when the process cannot be started, [`RunError::Confine`] when its limits
/// cannot be applied.
pub fn spawn_seated(
    prepared: &adam_workspace::PreparedCommand,
    governor: Option<&Governor>,
    seat: Option<Permit>,
    stdin: Stdio,
) -> Result<(tokio::process::Child, Option<Hold>), RunError> {
    match (governor, seat) {
        (Some(governor), Some(seat)) => {
            let (child, confined) =
                spawn_confined(prepared, governor, stdin).map_err(|e| match e {
                    SpawnError::Io(e) => RunError::Spawn(e),
                    SpawnError::Confine(e) => RunError::Confine(e),
                })?;
            let hold = Hold {
                _group: GroupGuard {
                    pid: child.id(),
                    confined: Arc::new(confined),
                },
                _seat: seat,
            };
            Ok((child, Some(hold)))
        }
        _ => {
            let mut cmd = prepared.command();
            cmd.stdin(stdin)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            #[cfg(unix)]
            cmd.process_group(0);
            Ok((spawn_held(&mut cmd).map_err(RunError::Spawn)?, None))
        }
    }
}

/// Spawn what an environment prepared: in a process group of its own, with stdin closed, stdout and
/// stderr piped, and `kill_on_drop`. The caller owns the child, its pipes and its end.
///
/// # Errors
///
/// The error of spawning the process.
pub fn spawn_prepared(
    prepared: &adam_workspace::PreparedCommand,
) -> io::Result<tokio::process::Child> {
    let mut cmd = prepared.command();
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    spawn_held(&mut cmd)
}

/// SIGKILL the process group led by `pid` (it was started with
/// `process_group(0)`, so its group id is its pid). Uses the shell's `kill`
/// builtin: this crate forbids `unsafe`, and `kill(1)` may be absent from slim
/// images.
///
/// On Windows it ends the Job Object of the command that `pid` leads (ADR 0114), and every process in it.
///
/// **`pid` must be that of a child this process started with [`spawn_prepared`]**
/// (its own group), never one read from elsewhere: whatever group it names is killed.
pub async fn kill_group(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    if let GroupKill::Failed(why) = try_kill_group(pid).await {
        tracing::warn!(
            pid,
            why,
            "could not kill the process group; killing the shell only"
        );
    }
}

/// What [`try_kill_group`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupKill {
    /// The group had members and got SIGKILL.
    Killed,
    /// The group was already gone (`ESRCH`): a command that ended and left nothing. Not an error.
    Gone,
    /// The group exists or could not be told, and the signal was not delivered (`EPERM`, no `sh`).
    Failed(String),
}

/// End the Job Object of the command that `pid` leads: killed, or already gone (the job was ended, or
/// `pid` is not a command this module started).
#[cfg(windows)]
#[allow(clippy::unused_async)]
pub async fn try_kill_group(pid: u32) -> GroupKill {
    if trees::end(pid) {
        GroupKill::Killed
    } else {
        GroupKill::Gone
    }
}

/// SIGKILL the process group led by `pid`, telling "already gone" apart from a real failure.
#[cfg(unix)]
pub async fn try_kill_group(pid: u32) -> GroupKill {
    let out = Command::new("sh")
        .arg("-c")
        .arg(format!("kill -s KILL -- -{pid}"))
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .await;
    match out {
        Ok(out) if out.status.success() => GroupKill::Killed,
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            // ESRCH, or a group that /proc shows empty where `kill` words it differently.
            let empty =
                std::path::Path::new("/proc/self/stat").exists() && group_members(pid).is_empty();
            if err.contains("No such process") || empty {
                GroupKill::Gone
            } else {
                GroupKill::Failed(err)
            }
        }
        Err(e) => GroupKill::Failed(e.to_string()),
    }
}

/// The pids of the processes that are members of the process group `group`.
pub fn group_members(group: u32) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(rest) = stat.rsplit_once(") ").map(|(_, rest)| rest) else {
            continue;
        };
        if rest
            .split_whitespace()
            .nth(2)
            .and_then(|g| g.parse::<u32>().ok())
            == Some(group)
            && pid != std::process::id()
        {
            found.push(pid);
        }
    }
    found
}

/// SIGKILL these processes (the shell's `kill`: this crate forbids `unsafe`).
#[cfg(unix)]
async fn kill_pids(pids: &[u32]) {
    if pids.is_empty() {
        return;
    }
    let list: Vec<String> = pids.iter().map(u32::to_string).collect();
    let _ = tokio::process::Command::new("sh")
        .arg("-c")
        .arg(format!("kill -s KILL -- {}", list.join(" ")))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
}

/// What a command's process group left after the leader ended: killed (they are ours: a group id
/// is not reused while a member lives).
#[cfg(unix)]
pub async fn kill_leftovers(group: u32) {
    kill_pids(&group_members(group)).await;
}

/// What a command's Job Object holds after the leader ended: ended, with the job. Nothing is left to
/// kill when the job was ended already.
#[cfg(windows)]
#[allow(clippy::unused_async)]
pub async fn kill_leftovers(group: u32) {
    trees::end(group);
}

/// SIGKILL these processes, waiting for the shell (for a `Drop`).
#[cfg(unix)]
fn kill_pids_blocking(pids: &[u32], group: Option<u32>) {
    let mut targets: Vec<String> = pids.iter().map(u32::to_string).collect();
    if let Some(group) = group {
        targets.push(format!("-{group}"));
    }
    if targets.is_empty() {
        return;
    }
    let _ = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("kill -s KILL -- {}", targets.join(" ")))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// SIGKILL the process group `pid` leads, and what is left of it, without waiting on a runtime.
#[cfg(unix)]
pub fn kill_group_blocking(pid: u32) {
    kill_pids_blocking(&group_members(pid), Some(pid));
}

/// End the Job Object of the command that `pid` leads, without waiting on a runtime.
#[cfg(windows)]
pub fn kill_group_blocking(pid: u32) {
    trees::end(pid);
}

#[cfg(test)]
mod tests {
    use adam_workspace::{EnvDescription, EnvKind, ExecId, LocalSession, PreparedCommand};
    use async_trait::async_trait;

    use super::*;

    const LONG: Duration = Duration::from_secs(30);

    /// A command of the project's in `dir`, in this container.
    async fn run_shell(
        dir: &Path,
        command: &str,
        timeout: Duration,
        tail_cap: usize,
    ) -> Result<ShellOutcome, RunError> {
        run_in(
            &LocalSession,
            shell_spec(dir, command),
            timeout,
            tail_cap,
            &CancelToken::new(),
        )
        .await
    }

    /// An environment that is this container and keeps a record of what it was asked.
    #[derive(Default)]
    struct Recording {
        prepared: Cell<Vec<ExecId>>,
        killed: Cell<Vec<ExecId>>,
        refuse: bool,
    }

    #[async_trait]
    impl EnvSession for Recording {
        fn describe(&self) -> EnvDescription {
            EnvDescription {
                kind: EnvKind::Local,
                summary: "a recording environment".to_owned(),
            }
        }

        fn prepare(&self, spec: &ExecSpec) -> Result<PreparedCommand, EnvError> {
            if self.refuse {
                return Err(EnvError::Refused("not here".to_owned()));
            }
            let prepared = LocalSession.prepare(spec)?;
            self.prepared
                .with(|state| state.push(prepared.exec.clone()));
            Ok(prepared)
        }

        async fn kill(&self, exec: &ExecId) {
            self.killed.with(|state| state.push(exec.clone()));
        }
    }

    #[tokio::test]
    async fn captures_exit_code_and_both_streams() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_shell(dir.path(), "echo out; echo err >&2; exit 3", LONG, 1024)
            .await
            .unwrap();
        assert_eq!(out.exit_code, Some(3));
        assert!(!out.passed() && !out.timed_out && !out.truncated);
        assert!(
            out.tail.contains("out") && out.tail.contains("err"),
            "{:?}",
            out.tail
        );

        let ok = run_shell(dir.path(), "true", LONG, 1024).await.unwrap();
        assert!(ok.passed());
    }

    #[tokio::test]
    async fn runs_in_the_given_directory() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("marker.txt"), "x").unwrap();
        let out = run_shell(dir.path(), "ls", LONG, 1024).await.unwrap();
        assert!(out.tail.contains("marker.txt"), "{:?}", out.tail);
    }

    #[tokio::test]
    async fn keeps_only_the_tail_of_large_output() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_shell(
            dir.path(),
            "i=0; while [ $i -lt 2000 ]; do echo line-$i; i=$((i+1)); done",
            LONG,
            200,
        )
        .await
        .unwrap();
        assert!(out.truncated);
        assert!(out.tail.len() <= 200, "{}", out.tail.len());
        assert!(out.tail.contains("line-1999"), "{:?}", out.tail);
        assert!(!out.tail.contains("line-0\n"), "{:?}", out.tail);
    }

    /// What is captured for keeping is the whole output (first bytes) when it is long, with its
    /// size; short output is only in the tail, and nothing is held twice.
    #[tokio::test]
    async fn long_output_is_captured_whole_for_keeping_and_short_output_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let long = run_captured(
            &LocalSession,
            shell_spec(dir.path(), "seq 1 20000"),
            LONG,
            1024,
            SCRUB_OVERLAP,
            &CancelToken::new(),
        )
        .await
        .0
        .unwrap();
        assert!(long.truncated);
        let expected: String = (1..=20000).map(|i| format!("{i}\n")).collect();
        assert_eq!(long.total, expected.len() as u64);
        assert_eq!(String::from_utf8(long.captured.clone()).unwrap(), expected);
        assert!(long.tail.ends_with("20000\n"));
        let short = run_shell(dir.path(), "seq 1 5", LONG, 1024).await.unwrap();
        assert!(!short.truncated && short.captured.is_empty() && short.total == 10);
    }

    /// A command that prints more than the capture holds: the capture stops at
    /// [`KEPT_OUTPUT_MAX`] and the margin, the output is still counted whole, and the tail is the
    /// real tail (what the model is shown is unchanged).
    #[tokio::test]
    async fn a_command_captures_at_most_the_kept_output_bound() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_captured(
            &LocalSession,
            shell_spec(dir.path(), "head -c 20971520 /dev/zero | tr '\\0' a"),
            LONG,
            1024,
            SCRUB_OVERLAP,
            &CancelToken::new(),
        )
        .await
        .0
        .unwrap();
        assert!(out.truncated);
        assert_eq!(out.total, 20 * 1024 * 1024);
        assert_eq!(out.captured.len(), KEPT_OUTPUT_MAX + SCRUB_OVERLAP);
        assert_eq!(out.tail.len(), 1024);
        assert!(out.tail.bytes().all(|b| b == b'a'));
    }

    #[tokio::test]
    async fn a_timeout_kills_the_process_group_and_reports_it() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("survivor");
        // The timeout leaves a login shell on a loaded machine time to start and
        // print (400 ms did not, once, in CI, nor did 2 s under the instrumented
        // coverage run); the grandchild outlives it by far.
        let timeout = Duration::from_secs(5);
        let grandchild_delay = 8;
        // A background grandchild that would create a file if it survived.
        let script = format!(
            "(sleep {grandchild_delay}; touch {}) & echo started; sleep 60",
            marker.display()
        );
        let started = std::time::Instant::now();
        let out = run_shell(dir.path(), &script, timeout, 1024).await.unwrap();
        assert!(out.timed_out, "{out:?}");
        assert!(!out.passed());
        assert!(out.tail.contains("started"), "{:?}", out.tail);
        assert!(
            started.elapsed() < timeout + Duration::from_secs(5),
            "returned promptly, not after the sleeps"
        );
        // The grandchild started before the timeout, so a survivor would have
        // touched the marker by timeout + its delay; wait past that.
        let deadline = started + timeout + Duration::from_secs(grandchild_delay + 1);
        tokio::time::sleep_until(deadline.into()).await;
        assert!(!marker.exists(), "the grandchild was killed with the group");
    }

    #[tokio::test]
    async fn secrets_of_this_process_are_not_visible_to_checks() {
        let dir = tempfile::tempdir().unwrap();
        // The spec sets the names itself, so the hiding is testable without touching this
        // process's environment: what a spec hides is hidden even when the spec sets it.
        let spec = shell_spec(
            dir.path(),
            "env | grep -c -E '^(GITHUB_TOKEN|GITHUB_APP_PRIVATE_KEY|DATABASE_URL|A2A_BEARER_TOKENS|MODEL_API_KEY)=' || true; echo kept=$KEPT",
        )
        .env("GITHUB_TOKEN", "a")
        .env("GITHUB_APP_PRIVATE_KEY", "e")
        .env("DATABASE_URL", "b")
        .env("A2A_BEARER_TOKENS", "c")
        .env("MODEL_API_KEY", "d")
        .env("KEPT", "yes");
        let out = run_in(&LocalSession, spec, LONG, 1024, &CancelToken::new())
            .await
            .unwrap();
        // (a login shell may print profile noise before the count)
        assert!(out.tail.lines().any(|l| l.trim() == "0"), "{:?}", out.tail);
        assert!(
            out.tail.contains("kept=yes"),
            "other variables still pass: {:?}",
            out.tail
        );
    }

    #[tokio::test]
    async fn the_command_that_runs_is_the_one_the_session_prepared() {
        let dir = tempfile::tempdir().unwrap();
        let session = Recording::default();
        let out = run_in(
            &session,
            shell_spec(dir.path(), "echo hi"),
            LONG,
            1024,
            &CancelToken::new(),
        )
        .await
        .unwrap();
        assert!(out.passed() && out.tail.contains("hi"), "{out:?}");
        assert_eq!(session.prepared.read(|state| state.len()), 1);
        assert!(
            session.killed.read(|state| state.is_empty()),
            "a command that ends on its own is not killed"
        );
    }

    #[tokio::test]
    async fn a_timeout_kills_the_group_here_and_tells_the_session_which_command() {
        let dir = tempfile::tempdir().unwrap();
        let session = Recording::default();
        let out = run_in(
            &session,
            shell_spec(dir.path(), "sleep 60"),
            Duration::from_secs(1),
            1024,
            &CancelToken::new(),
        )
        .await
        .unwrap();
        assert!(out.timed_out, "{out:?}");
        let prepared = session.prepared.get();
        let killed = session.killed.get();
        assert_eq!(prepared.len(), 1);
        assert_eq!(
            killed, prepared,
            "the session is told which command timed out"
        );
    }

    #[tokio::test]
    async fn a_cancel_stops_the_command_at_once_and_tells_the_session_which() {
        let dir = tempfile::tempdir().unwrap();
        let session = Recording::default();
        let cancel = CancelToken::new();
        let fire = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            fire.cancel();
        });
        let started = std::time::Instant::now();
        let err = run_in(
            &session,
            shell_spec(dir.path(), "sleep 60"),
            LONG,
            1024,
            &cancel,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, RunError::Cancelled), "{err:?}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "a cancel does not wait for the command: {:?}",
            started.elapsed()
        );
        assert_eq!(
            session.killed.get(),
            session.prepared.get(),
            "the session is told which command was stopped"
        );
    }

    #[tokio::test]
    async fn a_run_that_is_already_cancelled_starts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran");
        let session = Recording::default();
        let cancel = CancelToken::new();
        cancel.cancel();
        let err = run_in(
            &session,
            shell_spec(dir.path(), &format!("touch {}", marker.display())),
            LONG,
            1024,
            &cancel,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, RunError::Cancelled), "{err:?}");
        assert!(session.prepared.read(|state| state.is_empty()));
        assert!(!marker.exists());
    }

    #[tokio::test]
    async fn a_spec_the_environment_refuses_is_not_run() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ran");
        let session = Recording {
            refuse: true,
            ..Recording::default()
        };
        let err = run_in(
            &session,
            shell_spec(dir.path(), &format!("touch {}", marker.display())),
            LONG,
            1024,
            &CancelToken::new(),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, RunError::Prepare(EnvError::Refused(_))),
            "{err:?}"
        );
        assert!(!marker.exists());
    }

    #[cfg(target_os = "linux")]
    fn governor(processes: u32) -> Governor {
        use adam_budget::Budget;
        let budget = Budget::builder().processes(processes).build();
        Governor::new(
            Arc::new(adam_admission_local::LocalAdmission::new(budget)),
            Arc::new(adam_confine::Rlimits::new()),
            adam_workspace::ProcessLimits::new(),
        )
        .with_wait(Duration::from_millis(100))
    }

    /// Whether a process with `needle` among its arguments is alive.
    #[cfg(target_os = "linux")]
    fn alive(needle: &str) -> bool {
        std::fs::read_dir("/proc")
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
            .any(|cmdline| String::from_utf8_lossy(&cmdline).contains(needle))
    }

    #[cfg(target_os = "linux")]
    async fn gone_within(needle: &str, limit: Duration) -> bool {
        let started = Instant::now();
        while alive(needle) {
            if started.elapsed() > limit {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        true
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn killing_a_group_that_already_ended_is_not_a_failure() {
        // A command that exited and left nothing: its group id is free, `kill` says "No such process".
        let mut child = tokio::process::Command::new("true")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id().unwrap();
        child.wait().await.unwrap();
        assert_eq!(try_kill_group(pid).await, GroupKill::Gone);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn killing_a_live_group_ends_its_background_children() {
        let mut child = tokio::process::Command::new("sh")
            .arg("-c")
            .arg("sleep 300.333 & wait")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id().unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(try_kill_group(pid).await, GroupKill::Killed);
        let _ = child.wait().await;
        assert!(
            gone_within("300.333", Duration::from_secs(2)).await,
            "a background child outlived the group kill"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_cancelled_governed_command_ends_its_background_children() {
        let dir = tempfile::tempdir().unwrap();
        let governor = governor(1);
        let cancel = CancelToken::new();
        let canceller = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            canceller.cancel();
        });
        let out = run_timed_governed(
            &LocalSession,
            shell_spec(dir.path(), "sleep 300.444 & wait"),
            LONG,
            1024,
            0,
            &cancel,
            Some(Governed {
                governor: &governor,
                conversation: "c",
            }),
        )
        .await
        .0;
        assert!(matches!(out, Err(RunError::Cancelled)), "{out:?}");
        assert!(
            gone_within("300.444", Duration::from_secs(2)).await,
            "a cancelled run left its background child behind"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_governed_command_leaves_nothing_of_its_own_behind() {
        let dir = tempfile::tempdir().unwrap();
        let governor = governor(1);
        let out = run_timed_governed(
            &LocalSession,
            shell_spec(dir.path(), "sleep 300.111 & echo done"),
            LONG,
            1024,
            0,
            &CancelToken::new(),
            Some(Governed {
                governor: &governor,
                conversation: "c",
            }),
        )
        .await
        .0
        .unwrap();
        assert!(out.tail.contains("done"), "{out:?}");
        assert!(
            gone_within("300.111", Duration::from_secs(2)).await,
            "a background process outlived its command's seat"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_dropped_governed_run_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let governor = governor(1);
        let cancel = CancelToken::new();
        let run = run_timed_governed(
            &LocalSession,
            shell_spec(dir.path(), "sleep 300.222 & wait"),
            LONG,
            1024,
            0,
            &cancel,
            Some(Governed {
                governor: &governor,
                conversation: "c",
            }),
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(500), run)
                .await
                .is_err(),
            "the command was meant to still be running"
        );
        assert!(
            gone_within("300.222", Duration::from_secs(2)).await,
            "a dropped run left its processes behind"
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_process_that_keeps_running_holds_its_seat_until_it_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let governor = governor(1);
        let seat = seat_of(Some(&governor), "c").await.unwrap();
        let prepared = LocalSession
            .prepare(&shell_spec(dir.path(), "sleep 300.333 & wait"))
            .unwrap();
        let (child, hold) = spawn_seated(&prepared, Some(&governor), seat, Stdio::null()).unwrap();
        assert!(hold.is_some());

        // The pool has one seat and a background process has it: a command waits, then is busy.
        let busy = run_timed_governed(
            &LocalSession,
            shell_spec(dir.path(), "echo hi"),
            LONG,
            1024,
            0,
            &CancelToken::new(),
            Some(Governed {
                governor: &governor,
                conversation: "c",
            }),
        )
        .await
        .0;
        assert!(matches!(busy, Err(RunError::Busy(_))), "{busy:?}");
        assert!(matches!(
            seat_of(Some(&governor), "c").await,
            Err(RunError::Busy(_))
        ));

        drop(child);
        drop(hold);
        assert!(
            gone_within("300.333", Duration::from_secs(2)).await,
            "the process outlived its hold"
        );
        let out = run_timed_governed(
            &LocalSession,
            shell_spec(dir.path(), "echo hi"),
            LONG,
            1024,
            0,
            &CancelToken::new(),
            Some(Governed {
                governor: &governor,
                conversation: "c",
            }),
        )
        .await
        .0
        .unwrap();
        assert!(out.tail.contains("hi"), "{out:?}");
    }

    #[tokio::test]
    async fn nothing_is_held_without_a_governor() {
        let dir = tempfile::tempdir().unwrap();
        assert!(seat_of(None, "c").await.unwrap().is_none());
        let prepared = LocalSession
            .prepare(&shell_spec(dir.path(), "true"))
            .unwrap();
        let (mut child, hold) = spawn_seated(&prepared, None, None, Stdio::null()).unwrap();
        assert!(hold.is_none());
        assert!(child.wait().await.unwrap().success());
    }

    #[tokio::test]
    async fn a_program_that_cannot_start_is_a_spawn_error() {
        let dir = tempfile::tempdir().unwrap();
        let spec = ExecSpec::argv(["/nonexistent/program"], dir.path());
        let err = run_in(&LocalSession, spec, LONG, 1024, &CancelToken::new())
            .await
            .unwrap_err();
        assert!(matches!(err, RunError::Spawn(_)), "{err:?}");
    }

    #[tokio::test]
    async fn bash_constructs_work_when_there_is_a_bash() {
        if login_shell() != "bash" {
            eprintln!("skipping: no bash on PATH");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        // The owner's case: `${PIPESTATUS[0]}` is "Bad substitution" in dash.
        let out = run_shell(
            dir.path(),
            "false | true; echo status=${PIPESTATUS[0]}; [[ a == a ]] && echo ok; arr=(x y); echo ${arr[1]}",
            LONG,
            1024,
        )
        .await
        .unwrap();
        assert!(out.passed(), "{out:?}");
        assert!(out.tail.contains("status=1"), "{:?}", out.tail);
        assert!(
            out.tail.contains("ok") && out.tail.contains('y'),
            "{:?}",
            out.tail
        );
    }

    fn failed(code: i32, tail: &str) -> ShellOutcome {
        ShellOutcome {
            exit_code: Some(code),
            timed_out: false,
            tail: tail.to_owned(),
            truncated: false,
            ..ShellOutcome::default()
        }
    }

    fn named(name: &str) -> Option<MissingTool> {
        Some(MissingTool {
            name: name.to_owned(),
        })
    }

    #[test]
    fn a_command_the_shell_cannot_find_is_a_missing_tool() {
        // What dash, bash as `bash -c`, and a script under bash print, each with exit 127.
        let m = |tail: &str, command: &str| missing_tool(&failed(127, tail), command);
        assert_eq!(m("sh: 1: mvn: not found\n", "mvn package"), named("mvn"));
        assert_eq!(
            m("bash: line 1: mvn: command not found\n", "mvn package"),
            named("mvn")
        );
        assert_eq!(
            m("bash: mvn: command not found", "mvn package"),
            named("mvn")
        );
        assert_eq!(
            m("/bin/sh: 1: ./gradlew: not found", "./gradlew build"),
            named("./gradlew")
        );
        // After output of its own.
        assert_eq!(
            m(
                "building\nsh: 1: mvn: not found\n",
                "echo building; mvn verify"
            ),
            named("mvn")
        );
        // A script the command runs names itself first.
        assert_eq!(
            m(
                "ls: fine\n./check.sh: line 4: cargo: command not found\n",
                "sh ./check.sh"
            ),
            named("cargo")
        );
        assert_eq!(
            m("check.sh: 3: mvn: not found", "sh check.sh"),
            named("mvn")
        );
        // The first one is the one that is missing.
        assert_eq!(
            m(
                "sh: 1: mvn: not found\nsh: 2: gradle: not found",
                "mvn; gradle"
            ),
            named("mvn")
        );
    }

    #[test]
    fn a_failure_that_is_not_a_missing_command_is_not_one() {
        let m = |code: i32, tail: &str, command: &str| missing_tool(&failed(code, tail), command);
        // A nested shell's "not found" in the output of a run that failed on its own terms (a test
        // suite, cargo's 101) is the project's business: only exit 127 says the command itself
        // could not be found.
        assert_eq!(m(101, "sh: 1: gti: not found", "cargo test"), None);
        assert_eq!(m(1, "sh: 1: mvn: not found", "mvn package || exit 1"), None);
        assert_eq!(
            m(2, "bash: line 3: jq: command not found", "make test"),
            None
        );
        // A bare 127 names nothing.
        assert_eq!(m(127, "something went wrong", "./run.sh"), None);
        // A line in another shape, from something else that happens to print "not found".
        assert_eq!(m(127, "FAILED: user 7: resource not found", "x"), None);
        assert_eq!(
            m(
                127,
                "cat: CLAUDE.md: No such file or directory",
                "cat CLAUDE.md"
            ),
            None
        );
        assert_eq!(m(127, "sh: 1: the thing you wanted: not found", "x"), None);
        // A name that is only part of a word of the command is not the command's script.
        assert_eq!(m(127, "check: 1: mvn: not found", "sh ./check.sh"), None);
        assert_eq!(
            m(
                127,
                "check.sh: 1: mvn: not found",
                "echo check.sh-is-fine; exit 127"
            ),
            None
        );
        // A line from a tool the command does not run (it could be anything in the output).
        assert_eq!(
            m(127, "other: 1: mvn: not found", "echo hi; exit 127"),
            None
        );
        // A pass, a timeout, a signal.
        assert_eq!(m(0, "sh: 1: mvn: not found", "true"), None);
        let mut timed_out = failed(127, "sh: 1: mvn: not found");
        timed_out.timed_out = true;
        assert_eq!(missing_tool(&timed_out, "mvn"), None);
        let mut signalled = failed(1, "");
        signalled.exit_code = None;
        assert_eq!(missing_tool(&signalled, "x"), None);
    }

    #[tokio::test]
    async fn a_real_missing_command_is_recognised_in_the_shell_that_runs_it() {
        let dir = tempfile::tempdir().unwrap();
        let command = "no-such-toolchain --version";
        let out = run_shell(dir.path(), command, LONG, 1024).await.unwrap();
        assert_eq!(out.exit_code, Some(127), "{out:?}");
        assert_eq!(
            missing_tool(&out, command),
            named("no-such-toolchain"),
            "{:?}",
            out.tail
        );
        // A command that exists and fails is not.
        let command = "ls /no/such/dir";
        let out = run_shell(dir.path(), command, LONG, 1024).await.unwrap();
        assert!(!out.passed());
        assert_eq!(missing_tool(&out, command), None, "{:?}", out.tail);
        // The nested case for real: a script that fails on its own after a nested shell said it.
        let command = "sh -c 'no-such-inner-tool' ; exit 101";
        let out = run_shell(dir.path(), command, LONG, 1024).await.unwrap();
        assert_eq!(out.exit_code, Some(101));
        assert_eq!(missing_tool(&out, command), None, "{:?}", out.tail);
    }

    #[test]
    fn a_tool_the_project_brings_is_a_dependency_to_install_not_a_toolchain_to_wait_for() {
        let dir = tempfile::tempdir().unwrap();
        let here = [dir.path()];
        // Nothing says the project has it.
        assert_eq!(project_dependency_hint(&here, "jest"), None);
        assert_eq!(project_dependency_hint(&here, "mvn"), None);
        // A package.json: a dev dependency (any name), or a well-known node tool.
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"devDependencies": {"my-lint": "1"}, "dependencies": {"left-pad": "1"}}"#,
        )
        .unwrap();
        assert_eq!(
            project_dependency_hint(&here, "jest").as_deref(),
            Some("corepack npm install")
        );
        assert_eq!(
            project_dependency_hint(&here, "my-lint").as_deref(),
            Some("corepack npm install")
        );
        assert_eq!(
            project_dependency_hint(&here, "left-pad").as_deref(),
            Some("corepack npm install")
        );
        assert_eq!(
            project_dependency_hint(&here, "mvn"),
            None,
            "a system toolchain"
        );
        // The lock file picks the project's own installer.
        std::fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
        assert_eq!(
            project_dependency_hint(&here, "vitest").as_deref(),
            Some("pnpm install")
        );
        std::fs::remove_file(dir.path().join("pnpm-lock.yaml")).unwrap();
        std::fs::write(dir.path().join("package-lock.json"), "{}").unwrap();
        assert_eq!(
            project_dependency_hint(&here, "tsc").as_deref(),
            Some("corepack npm ci")
        );
        // Python, only with a file that says it is a Python project.
        let py = tempfile::tempdir().unwrap();
        assert_eq!(project_dependency_hint(&[py.path()], "pytest"), None);
        std::fs::write(py.path().join("requirements.txt"), "pytest\n").unwrap();
        assert!(
            project_dependency_hint(&[py.path()], "pytest")
                .unwrap()
                .contains("pip install -r requirements.txt")
        );
        // The directory the command ran in, then the worktree root.
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        assert_eq!(
            project_dependency_hint(&[sub.as_path(), dir.path()], "eslint").as_deref(),
            Some("corepack npm ci")
        );
    }

    /// The `package.json` a repository can make into anything: the hint comes from a regular file
    /// and from nothing else.
    #[test]
    fn a_package_json_that_is_a_link_is_no_package_json() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let target = elsewhere.path().join("deps.json");
        std::fs::write(&target, r#"{"devDependencies": {"left-pad": "1"}}"#).unwrap();
        let package = dir.path().join("package.json");
        crate::test_support::symlink(&target, &package).unwrap();
        let here = [dir.path()];
        assert_eq!(project_dependency_hint(&here, "left-pad"), None);
        // Not even a well-known node tool: a link is not a project file at all.
        assert_eq!(project_dependency_hint(&here, "jest"), None);
        // The same content as the file itself gives the hint, so the link is what was refused.
        std::fs::remove_file(&package).unwrap();
        std::fs::copy(&target, &package).unwrap();
        assert_eq!(
            project_dependency_hint(&here, "left-pad").as_deref(),
            Some("corepack npm install")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_package_json_that_is_a_pipe_is_not_waited_on() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(dir.path().join("package.json"))
                .status()
                .unwrap()
                .success()
        );
        let path = dir.path().to_owned();
        let (done, answer) = tokio::sync::oneshot::channel();
        // A thread, so that a read that waits for a writer fails this test instead of hanging it.
        std::thread::spawn(move || {
            let hint = (
                project_dependency_hint(&[path.as_path()], "left-pad"),
                project_dependency_hint(&[path.as_path()], "jest"),
            );
            let _ = done.send(hint);
        });
        let hint = tokio::time::timeout(Duration::from_secs(5), answer)
            .await
            .expect("a pipe in place of package.json is not waited on")
            .expect("the thread answers");
        assert_eq!(hint, (None, None));
    }

    #[test]
    fn a_package_json_over_the_cap_is_not_read_in_full() {
        let dir = tempfile::tempdir().unwrap();
        let head = r#"{"devDependencies": {"left-pad": "1"}}"#;
        let of_size = |size: u64| {
            let size = usize::try_from(size).unwrap();
            format!("{head}{}", " ".repeat(size - head.len()))
        };
        let package = dir.path().join("package.json");
        let here = [dir.path()];
        // At the cap it is read as any other.
        std::fs::write(&package, of_size(MAX_PACKAGE_JSON)).unwrap();
        assert_eq!(
            project_dependency_hint(&here, "left-pad").as_deref(),
            Some("corepack npm install")
        );
        // One byte over, it is no package.json: not its dependencies, not a well-known tool.
        std::fs::write(&package, of_size(MAX_PACKAGE_JSON + 1)).unwrap();
        assert_eq!(project_dependency_hint(&here, "left-pad"), None);
        assert_eq!(project_dependency_hint(&here, "jest"), None);
    }

    #[test]
    fn cwd_escapes_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("sub/dir")).unwrap();
        std::fs::write(root.path().join("file.txt"), "x").unwrap();
        crate::test_support::symlink(outside.path(), root.path().join("link")).unwrap();

        let canonical = root.path().canonicalize().unwrap();
        assert_eq!(resolve_cwd(root.path(), None).unwrap(), canonical);
        assert_eq!(resolve_cwd(root.path(), Some(".")).unwrap(), canonical);
        assert_eq!(
            resolve_cwd(root.path(), Some("sub/dir")).unwrap(),
            canonical.join("sub/dir")
        );

        for bad in ["..", "../x", "sub/../..", "/etc", "file.txt", "missing"] {
            assert!(
                resolve_cwd(root.path(), Some(bad)).is_err(),
                "{bad} must be rejected"
            );
        }
        assert!(
            resolve_cwd(root.path(), Some("link")).is_err(),
            "symlink escape"
        );
    }
}
