//! The environment a run's processes run in.
//!
//! A run's files are a workspace ([`RunWorkspace`]), and the processes that act on them (the
//! project's checks, a command to look around, a coding agent) run **somewhere**. Today that is the
//! caller's own container: [`Local`]. This module is the seam that lets it be somewhere else without
//! the callers changing: they describe what to run ([`ExecSpec`]), ask the run's [`EnvSession`] to
//! [`prepare`](EnvSession::prepare) it into a command to spawn ([`PreparedCommand`]), and spawn
//! that. What stays in the caller, whatever the environment is: all git work, and the file tools,
//! because they act on the shared files; **paths are the same in every environment**, which keeps
//! file requests, working directories and the git snapshots valid without any mapping.
//!
//! ```text
//! caller ── ensure(workspace, progress) ──▶ Environment ──▶ Arc<dyn EnvSession>   (once per need)
//! caller ── prepare(ExecSpec) ───────────▶ EnvSession  ──▶ PreparedCommand
//! caller spawns it (its own process group, kill_on_drop, piped stdio)
//! caller ── kill(exec) ──────────────────▶ EnvSession      (on a timeout or a cancel)
//! janitor ─ release(run) ────────────────▶ Environment     (before the workspace is removed)
//! ```
//!
//! * [`Environment`] makes the session of a run on first need and reuses it
//!   ([`ensure`](Environment::ensure)); it frees what it holds for a run
//!   ([`release`](Environment::release), idempotent) and says which runs it holds something for
//!   ([`held_runs`](Environment::held_runs)), so that an orphan sweep can find what a crash left.
//! * [`EnvSession`] is the run's view of it: [`describe`](EnvSession::describe) for a person,
//!   [`prepare`](EnvSession::prepare) and [`kill`](EnvSession::kill). No secret is ever put in a
//!   command line, and an environment gives none to its processes.
//! * [`EnvProgress`] is how a slow `ensure` (building an image) tells the caller what it is doing,
//!   as [`EnvStep`]s the caller shows.
//! * [`ExecHook`] adjusts every [`ExecSpec`] of a run before the environment prepares it (a
//!   deployment's policy on the commands it runs); [`HookedEnvironment`] composes a list of them
//!   around an inner [`Environment`], and [`HidingEnvironment`] is one such hook.
//!
//! [`Local`] is the one implementation here and behaves as the callers always did: the process is
//! a child of the caller, in the caller's environment, minus the names the caller asked to hide
//! ([`ExecSpec::hide`]).
//!
//! The traits are the port; an implementation that runs processes in a container is another crate's
//! (ADR 0009 of this repository: swappable at build time).

use adam_cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use adam_error::{Classify, ErrorClass};
use async_trait::async_trait;

use crate::run_workspace::RunWorkspace;
use crate::variables::{RepositoryVariables, ReservedVariables};

/// What to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Program {
    /// A shell command line, run by a login shell: `bash -lc`, else `sh -lc` ([`login_shell`]).
    Shell(String),
    /// A program and its arguments: the first is the program, looked up on `PATH` unless it has a
    /// directory part. Never empty.
    Argv(Vec<OsString>),
}

/// A process to run in a run's environment.
///
/// `cwd` is absolute and inside a slot of the run's workspace; the path means the same in every
/// environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecSpec {
    /// The program, or the command line.
    pub program: Program,
    /// The working directory.
    pub cwd: PathBuf,
    /// Environment variables to set. **Never a secret.**
    pub env: BTreeMap<String, String>,
    /// Names of variables the process must not see, in an environment that passes its caller's
    /// along (the secrets of the caller's own process). An environment that starts the process
    /// with nothing of the caller's has nothing to hide and ignores it. Wins over `env`.
    pub hide: Vec<String>,
    /// The process is meant to **outlive the call** that starts it (a development server, a
    /// watcher): its [`ExecId`] starts with `bg-` ([`ExecId::is_background`]), which is how a pod's
    /// `adam-exec active-fg` leaves it out when it counts what keeps the pod from being made again.
    pub background: bool,
}

impl ExecSpec {
    /// A shell command line in `cwd`.
    pub fn shell(command: impl Into<String>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            program: Program::Shell(command.into()),
            cwd: cwd.into(),
            env: BTreeMap::new(),
            hide: Vec::new(),
            background: false,
        }
    }

    /// A program and its arguments in `cwd`.
    pub fn argv<I, S>(argv: I, cwd: impl Into<PathBuf>) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        Self {
            program: Program::Argv(argv.into_iter().map(Into::into).collect()),
            cwd: cwd.into(),
            env: BTreeMap::new(),
            hide: Vec::new(),
            background: false,
        }
    }

    /// Mark the process as one that outlives the call that starts it ([`ExecSpec::background`]).
    #[must_use]
    pub fn background(mut self) -> Self {
        self.background = true;
        self
    }

    /// Set a variable (never a secret).
    #[must_use]
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(name.into(), value.into());
        self
    }

    /// Hide these variables of the caller's own environment from the process.
    #[must_use]
    pub fn hide<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.hide.extend(names.into_iter().map(Into::into));
        self
    }
}

/// A started process, for [`EnvSession::kill`]: unique within the session.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExecId(String);

impl ExecId {
    /// An id.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the process was started as one that outlives its call ([`ExecSpec::background`]):
    /// the id starts with [`BACKGROUND_PREFIX`].
    pub fn is_background(&self) -> bool {
        self.0.starts_with(BACKGROUND_PREFIX)
    }
}

/// What an [`ExecId`] of a process that outlives its call starts with: `adam-exec active-fg` does
/// not count the processes whose record starts with it.
pub const BACKGROUND_PREFIX: &str = "bg-";

/// The id of the `n`th process a session starts, `<kind>-<n>`, with [`BACKGROUND_PREFIX`] in front
/// when `spec` says the process outlives its call.
pub fn exec_id_for(spec: &ExecSpec, kind: &str, n: impl fmt::Display) -> ExecId {
    let lead = if spec.background {
        BACKGROUND_PREFIX
    } else {
        ""
    };
    ExecId::new(format!("{lead}{kind}-{n}"))
}

impl fmt::Display for ExecId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What the caller spawns, in its own process: the command line an environment made of an
/// [`ExecSpec`].
///
/// The caller sets what is its own to set (a process group of its own, `kill_on_drop`, piped
/// stdio) and spawns [`command`](Self::command), or reads the fields when it starts the process
/// some other way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedCommand {
    /// The program to spawn.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<OsString>,
    /// The working directory.
    pub cwd: PathBuf,
    /// Variables to set.
    pub env: BTreeMap<OsString, OsString>,
    /// Start from an empty environment (the process sees only `env`). [`Local`] does not;
    /// an environment that runs the process elsewhere does, so that nothing of the caller leaks.
    pub env_clear: bool,
    /// Variables of the caller's environment to remove. Wins over `env`.
    pub env_remove: Vec<String>,
    /// The id to give to [`EnvSession::kill`].
    pub exec: ExecId,
}

impl PreparedCommand {
    /// A [`tokio::process::Command`] with the program, the arguments, the working directory and the
    /// environment of this command (`env_clear`, then `env`, then `env_remove`, so a name in both
    /// `env` and `env_remove` is removed). Nothing else is set: no stdio, no process group.
    pub fn command(&self) -> tokio::process::Command {
        let mut cmd = tokio::process::Command::new(&self.program);
        cmd.args(&self.args).current_dir(&self.cwd);
        if self.env_clear {
            cmd.env_clear();
        }
        for (name, value) in &self.env {
            cmd.env(name, value);
        }
        for name in &self.env_remove {
            cmd.env_remove(name);
        }
        cmd
    }
}

/// What a sandbox reserves for the processes in it: the shape a command's time is weighted by when an
/// environment meters it ([`EnvSession::sandbox_shape`]).
///
/// A run pod's is the **requests** of the run container in the deployment's pod template (what the
/// scheduler reserves and the quota counts; limits are not a cost). A request the template does not
/// make is `None`, which is not zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct SandboxShape {
    /// CPU, in thousandths of a core (`250` is `250m`).
    pub cpu_millis: Option<u64>,
    /// Memory, in bytes.
    pub memory_bytes: Option<u64>,
}

impl SandboxShape {
    /// A shape that reserves `cpu_millis` and `memory_bytes`.
    pub fn new(cpu_millis: Option<u64>, memory_bytes: Option<u64>) -> Self {
        Self {
            cpu_millis,
            memory_bytes,
        }
    }
}

/// What an environment is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EnvKind {
    /// The caller's own container.
    Local,
    /// A pod of its own in a Kubernetes cluster (`adam-env-kubernetes`), made from the deployment's
    /// pod template.
    Kubernetes {
        /// The pod's name.
        pod: String,
        /// The image of the container the processes run in, when the template names one.
        image: Option<String>,
    },
}

/// An environment, for a person to read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvDescription {
    /// What it is.
    pub kind: EnvKind,
    /// One line.
    pub summary: String,
}

/// Where a step of making an environment stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvStepState {
    /// Working on it.
    Running,
    /// Done.
    Completed,
    /// Ended in failure.
    Failed,
}

/// One step of making an environment (pulling an image, building it, starting it): what the
/// caller shows while a slow [`Environment::ensure`] goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvStep {
    /// Names the step; the same id again updates it. Unique within one `ensure`.
    pub id: String,
    /// A plain one-line label.
    pub label: String,
    /// Where it stands.
    pub state: EnvStepState,
    /// Plain text: a result, a failure, what it is doing now. Never a secret.
    pub detail: Option<String>,
}

impl EnvStep {
    /// A step with no detail.
    pub fn new(id: impl Into<String>, label: impl Into<String>, state: EnvStepState) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            state,
            detail: None,
        }
    }

    /// The same step with a detail.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// Where an [`Environment::ensure`] reports its steps. The caller maps them to what it shows.
pub trait EnvProgress: Send + Sync {
    /// A step started, moved on or ended.
    fn step(&self, step: EnvStep);
}

/// An [`EnvProgress`] that drops every step.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoProgress;

impl EnvProgress for NoProgress {
    fn step(&self, _step: EnvStep) {}
}

/// A shared [`Environment`].
pub type DynEnvironment = Arc<dyn Environment>;

/// Where a workspace's processes run, and what that costs to hold.
///
/// One value serves every run of a process; the per-run state is in the [`EnvSession`] it
/// returns.
#[async_trait]
pub trait Environment: Send + Sync + 'static {
    /// The session of the run that owns `workspace`: made on first need, the same one after. It is
    /// **single-flight per run** (two calls for one run make it once; an implementation that makes
    /// something on a shared volume holds a lock for that, as the mirror lock does), and the
    /// caller may drop the future (a cancelled run) without leaving a half-made environment that a
    /// later call cannot use or [`release`](Self::release).
    ///
    /// # Errors
    ///
    /// [`EnvError`]: the environment cannot be had (not available, a configuration of the
    /// repository that is wrong, a build that failed, too slow). The caller reports it and the run
    /// goes on.
    async fn ensure(
        &self,
        workspace: &RunWorkspace,
        progress: &dyn EnvProgress,
    ) -> Result<Arc<dyn EnvSession>, EnvError>;

    /// Free what is held for `run`. **Idempotent**: a run that holds nothing is not an error. The
    /// janitor calls it before it removes the run's workspace.
    ///
    /// # Errors
    ///
    /// [`EnvError`] when something that is held cannot be freed; it stays held, and
    /// [`held_runs`](Self::held_runs) still says so.
    async fn release(&self, run: &str) -> Result<(), EnvError>;

    /// The runs this environment holds something for, for the sweep of what a crash left. [`Local`]
    /// holds nothing.
    ///
    /// # Errors
    ///
    /// [`EnvError`] when it cannot find out.
    async fn held_runs(&self) -> Result<Vec<String>, EnvError>;

    /// Make what is held for `workspace`'s run fit the slots it has **now**, right after the caller
    /// added one (a worktree, a scratch project, a project taken over from another run).
    ///
    /// The caller's file and git tools act on a slot by name and never call
    /// [`ensure`](Self::ensure), so an environment that shows the run its slots as places the run
    /// cannot rename or replace (a run pod mounts each slot on its own) must not wait for the next
    /// command to learn of the new one: until it does, a process of the run can still rename the
    /// slot's directory. `seal` throws away what is held when it lacks the new slot **and nothing
    /// runs in it**; the next `ensure` makes it again from the run's files.
    ///
    /// It never makes anything: a run that holds nothing has nothing to seal. The default does
    /// nothing, which is right for an environment that is the caller's own container or that sees
    /// the whole workspace ([`Local`]).
    ///
    /// # Errors
    ///
    /// [`EnvError::Unavailable`] when something is held that lacks the slot and a command runs in it
    /// (or it cannot be asked): the slot is added and stays, the caller tells whoever is waiting,
    /// and the next `ensure` makes the environment again once the command ends. Other errors as
    /// [`ensure`](Self::ensure).
    async fn seal(&self, workspace: &RunWorkspace) -> Result<(), EnvError> {
        let _ = workspace;
        Ok(())
    }

    /// Set or clear the image a run's commands run in (ADR 0052 decision 7), for a repository that
    /// brings its own `devcontainer.json`. `None` puts the run back on the deployment's image.
    ///
    /// The default refuses: only an environment that runs a run in a pod of its own has an image of
    /// the run's to choose (the caller's own container does not), so every outside
    /// implementation compiles unchanged and says why a call cannot work.
    ///
    /// An implementation records the choice where the run's state is and makes the pod again when it
    /// differs from the pod that is there; the choice is the conversation's, and the caller reads it
    /// again on every [`ensure`](Self::ensure).
    ///
    /// # Errors
    ///
    /// [`EnvError::Refused`] when this environment has no image of a run's to choose, or the image is
    /// empty.
    async fn set_image(&self, run: &str, image: Option<&str>) -> Result<(), EnvError> {
        let _ = (run, image);
        Err(EnvError::Refused(
            "this environment has no image of a run's to choose: only run pods do".to_owned(),
        ))
    }

    /// The image prefixes this environment allows a repository to name, when it runs a run's
    /// commands in a pod of its own: `Some` for run pods (the list may be empty, which allows no
    /// repository image), `None` for an environment that has no run pod image to move (the caller's
    /// own container).
    ///
    /// The default is `None`. The tool that offers a repository's own image is offered only where
    /// this is `Some` with a prefix, and the deployment's admission policy is the control that
    /// holds whatever this says.
    fn repository_image_prefixes(&self) -> Option<&[String]> {
        None
    }

    /// The image the deployment pins by digest as the default dev container of a repository that
    /// opted in and has no `devcontainer.json` (`RUN_POD_WORKSPACE_IMAGE`, ADR 0052 slice 7b), as
    /// `<name>@sha256:<digest>`. `None` when the deployment pins none, and for an environment that
    /// has no run pod image to move. The default is `None`, so every outside implementation
    /// compiles unchanged. It is the deployment's own value, so it is not matched against
    /// [`repository_image_prefixes`](Self::repository_image_prefixes).
    fn workspace_image(&self) -> Option<&str> {
        None
    }

    /// Set or clear the variables a repository's `devcontainer.json` asks for (`containerEnv` and
    /// `remoteEnv`, ADR 0052 decision 5, amended 2026-12-12). They become variables of the run pod,
    /// so every command of the run sees them; `None` (or an empty set) takes them away again.
    ///
    /// The default sets nothing and refuses a non-empty set: only an environment that runs a run in
    /// a pod of its own has variables of the run's to set, so every outside implementation compiles
    /// unchanged. An implementation **must** refuse the whole set, naming the variable and never a
    /// value, when a name is in [`reserved_variables`](Self::reserved_variables) (fail closed), and
    /// makes the pod again when it differs from the pod that is there, as for
    /// [`set_image`](Self::set_image). Values never go to a log or an error.
    ///
    /// # Errors
    ///
    /// [`EnvError::Refused`] when this environment has no variables of a run's to set, or a name
    /// collides with a reserved one.
    async fn set_variables(
        &self,
        run: &str,
        variables: Option<&RepositoryVariables>,
    ) -> Result<(), EnvError> {
        let _ = run;
        match variables {
            Some(set) if !set.is_empty() => Err(EnvError::Refused(
                "this environment has no variables of a run's to set: only run pods do".to_owned(),
            )),
            _ => Ok(()),
        }
    }

    /// The variable names a repository may **not** set for a run: what the run environment itself
    /// reserves ([`ReservedVariables::of_the_run_environment`]) and, for an implementation that
    /// makes the process's environment, what it sets (a pod's template). An implementation that
    /// wraps another one must forward this and add what it hides ([`HidingEnvironment`] does).
    fn reserved_variables(&self) -> ReservedVariables {
        ReservedVariables::of_the_run_environment()
    }
}

/// A run's view of its environment.
#[async_trait]
pub trait EnvSession: Send + Sync {
    /// What this environment is, for a person.
    fn describe(&self) -> EnvDescription;

    /// The command to spawn for `spec`.
    ///
    /// # Errors
    ///
    /// [`EnvError::Refused`] for a spec this environment will not run (an empty `argv`, a `cwd`
    /// outside the workspace).
    fn prepare(&self, spec: &ExecSpec) -> Result<PreparedCommand, EnvError>;

    /// Stop the process `exec` and what it started, if it is running **in the environment**. The
    /// caller has already killed the process it spawned (its own process group), so this is for
    /// what lives where the caller cannot reach: [`Local`] has nothing more to do. It never fails:
    /// what it cannot do is logged, and a process that is already gone is not an error.
    async fn kill(&self, exec: &ExecId);

    /// What a process in this environment reserves, **when the environment meters the time of its
    /// processes**: the coder reports how long each command ran, weighted by this shape, as the run's
    /// sandbox usage (ADR 0043). `None`, the default, is an environment that is not metered (the
    /// caller's own container): the usage says where the run was and not how long,
    /// which is *not measured* and not zero. An implementation that wraps another one must forward
    /// this ([`HookedEnvironment`] does, and [`HidingEnvironment`] through it), or the default hides the
    /// shape.
    fn sandbox_shape(&self) -> Option<SandboxShape> {
        None
    }

    /// The digest of the image this environment's processes run in, as the node that pulled it
    /// reports it (`sha256:` and 64 hexadecimal digits), so a run can say which bytes ran and not
    /// only the tag it asked for (ADR 0052). `None`, the default, is an environment that pulled no
    /// image (the caller's own container) or whose node did not report one. An implementation that
    /// wraps another one must forward this ([`HookedEnvironment`] does, and [`HidingEnvironment`]
    /// through it).
    fn image_digest(&self) -> Option<String> {
        None
    }

    /// Names the pod (or other place) this session's processes run in, and changes when a new one
    /// is made: a run pod's UID. A repository's lifecycle commands run once per instance (ADR 0052
    /// decision 5), so a caller that sees another instance than the one it set up runs them again.
    /// `None`, the default, is an environment that is never made again under the run (the caller's
    /// own container): its one instance is `None`. An implementation that wraps another one must
    /// forward this ([`HookedEnvironment`] does, and [`HidingEnvironment`] through it).
    fn instance(&self) -> Option<String> {
        None
    }
}

/// What can go wrong with an environment. No variant carries a secret.
///
/// Decide from [`Classify::class`]: `Unavailable`, `Lost` and `Timeout` are `Transient`, `Config`,
/// `Refused` and `Build` are `Invalid`, `Io` is `Internal`. A message describes this layer only;
/// [`adam_error::report`] prints the chain.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EnvError {
    /// The environment cannot be had now (its runtime is down, unreachable or not installed).
    #[error("the environment is not available: {0}")]
    Unavailable(String),
    /// A repository's configuration of its environment is wrong.
    #[error("{}: {reason}", file.display())]
    Config {
        /// The file.
        file: PathBuf,
        /// What is wrong with it.
        reason: String,
    },
    /// The request is one this environment will not carry out.
    #[error("refused: {0}")]
    Refused(String),
    /// Making the environment failed.
    #[error("the environment could not be built: {reason}")]
    Build {
        /// What failed.
        reason: String,
        /// The end of the build's output, scrubbed.
        log_tail: String,
    },
    /// A phase took longer than it may.
    #[error("the environment did not get past {phase} in {secs} seconds")]
    Timeout {
        /// What it was doing (`pull`, `build`, `start`).
        phase: &'static str,
        /// The limit, in seconds.
        secs: u64,
    },
    /// The environment of a run that was there is gone (removed by someone, or its runtime
    /// restarted).
    #[error("the environment of the run was lost")]
    Lost,
    /// An [`ExecHook`] refused or failed on a spec, so the command is not run (ADR 0050,
    /// decision 13).
    #[error("the exec hook {hook:?} {source}")]
    Hook {
        /// The hook, by its name.
        hook: String,
        /// What it said.
        #[source]
        source: ExecHookError,
    },
    /// A local I/O error.
    #[error("the environment could not read or write a file")]
    Io(#[from] std::io::Error),
}

impl Classify for EnvError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Unavailable(_) | Self::Lost | Self::Timeout { .. } => ErrorClass::Transient,
            Self::Config { .. } | Self::Refused(_) | Self::Build { .. } => ErrorClass::Invalid,
            Self::Hook { source, .. } => source.class(),
            Self::Io(_) => ErrorClass::Internal,
        }
    }
}

/// A hook that adjusts every command a run prepares, before its environment makes the command
/// (ADR 0050, decision 13; slice **H10**).
///
/// A hook is the **deployment's policy** on the commands of a run: it may set a variable or hide a
/// name for every [`ExecSpec`], so no caller has to remember it. It gets no `Ctx`, no store and no
/// secret — it sees the spec and nothing else — and it cannot add a step of the loop.
///
/// [`HookedEnvironment`] runs a list of hooks in order and holds two rules at that seam, so a hook
/// cannot get them wrong:
///
/// * A variable a hook **adds** must be a plain upper-case name, and never one that changes how a
///   program starts ([`DENIED_ENV`]); the command is refused with [`ExecHookError::Variable`],
///   which names the variable and never its value.
/// * A **hidden** name always wins: whatever order the hooks ran in, a name in [`ExecSpec::hide`]
///   is not left in [`ExecSpec::env`] — hiding is the agent's own boundary, a hook is the
///   deployment's policy, and the boundary does not move.
///
/// [`HidingEnvironment`] is the one hook the coder uses today ([`HidingHook`]).
pub trait ExecHook: Send + Sync {
    /// The hook's name, as an error names it.
    fn name(&self) -> &str;

    /// Adjust `spec`: set a variable (never a secret), add a name to hide, or refuse the command.
    ///
    /// # Errors
    ///
    /// [`ExecHookError`] when the hook cannot or will not adjust this spec. The command is not
    /// run, and the error never carries a value of a variable.
    fn prepare(&self, spec: &mut ExecSpec) -> Result<(), ExecHookError>;
}

/// Why an [`ExecHook`] did not adjust a spec. No variant carries a value of a variable.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExecHookError {
    /// The hook would add a variable that may not be set for a process: it changes how the program
    /// starts. The variable is named; its value never is.
    #[error("may not set {name:?}: {reason}")]
    Variable {
        /// The variable.
        name: String,
        /// Why it may not be set.
        reason: String,
    },
    /// The hook failed for its own reason.
    #[error("failed: {reason}")]
    Failed {
        /// The class of the failure, for the caller that decides whether to try again.
        class: ErrorClass,
        /// What happened, as a person reads it. Never a value of a variable.
        reason: String,
    },
}

impl Classify for ExecHookError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Variable { .. } => ErrorClass::Invalid,
            Self::Failed { class, .. } => *class,
        }
    }
}

/// The variables an [`ExecHook`] may never add: they change how a program starts (ADR 0050,
/// decision 13, and the same list `adam-hook-exec` holds for a program's own environment in its
/// private `check_env_name`, `crates/adam-hook-exec/src/config.rs`; a dependency on that crate
/// would drag its transport, so the rule is written twice). **Keep the two lists equal.**
pub const DENIED_ENV: &[&str] = &["PATH", "HOME", "LANG", "TMPDIR", "BASH_ENV", "ENV", "IFS"];

/// Whether `name` is a variable a hook may add, and why not when it may not.
fn added_env_problem(name: &str) -> Option<&'static str> {
    let plain = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if !plain {
        return Some("it is not a plain upper-case name (A-Z, 0-9 and _)");
    }
    if name.starts_with("LD_") || DENIED_ENV.contains(&name) {
        return Some("it changes how the program starts");
    }
    None
}

/// The shell commands run in: `bash` when the image has one, else `sh`.
///
/// Models write bash (`${PIPESTATUS[0]}`, `[[ ]]`, arrays, `<(...)`), and where `sh` is dash they
/// fail with "Bad substitution" for reasons that have nothing to do with the project. Both are run
/// as login shells (`-l`), which is what keeps the toolchain's `PATH` from `/etc/profile.d`, since
/// Debian's `/etc/profile` resets it. Found once, on `PATH`.
pub fn login_shell() -> &'static str {
    static SHELL: OnceCell<&'static str> = OnceCell::const_new();
    adam_cell::get_or_init(&SHELL, pick_shell)
}

/// `bash` when `PATH` has one, else `sh`, by the name: the system finds it when the command starts.
#[cfg(unix)]
fn pick_shell() -> &'static str {
    if on_path("bash") { "bash" } else { "sh" }
}

/// The path of the first `bash.exe` of `PATH` (else of `sh.exe`), and `sh` when there is none. A bare name is
/// not used: Windows looks a name up in its system directory before `PATH`, where `bash` is the launcher
/// of the Windows Subsystem for Linux that this lookup skipped. The text is kept for the life of the process.
#[cfg(windows)]
fn pick_shell() -> &'static str {
    let path = std::env::var_os("PATH").unwrap_or_default();
    for name in ["bash", "sh"] {
        if let Some(found) = program_in(&path, name) {
            return Box::leak(found.to_string_lossy().into_owned().into_boxed_str());
        }
    }
    "sh"
}

/// Whether an executable file called `name` is in a directory of `PATH`.
#[cfg(any(unix, test))]
fn on_path(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| on_path_in(&path, name))
}

/// [`on_path`] over the given `PATH` value. On Unix a file is executable when a mode bit says so.
#[cfg(unix)]
fn on_path_in(path: &std::ffi::OsStr, name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::env::split_paths(path).any(|dir| {
        std::fs::metadata(dir.join(name))
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

/// [`on_path`] over the given `PATH` value. Windows has no mode bits: a program is a file `<name>.exe`.
/// The launcher of the Windows Subsystem for Linux that lives in the system directory is not taken for a
/// shell of ours: `bash.exe` there runs a command in a Linux distribution, which has a file system of its own.
#[cfg(all(windows, test))]
fn on_path_in(path: &std::ffi::OsStr, name: &str) -> bool {
    program_in(path, name).is_some()
}

/// The first file `<name>.exe` in a directory of `path` that is not the system directory.
#[cfg(windows)]
fn program_in(path: &std::ffi::OsStr, name: &str) -> Option<PathBuf> {
    let program = format!("{name}.exe");
    let system = std::env::var_os("SystemRoot").map(PathBuf::from);
    std::env::split_paths(path)
        .filter(|dir| !is_system_directory(dir, system.as_deref()))
        .map(|dir| dir.join(&program))
        .find(|candidate| std::fs::metadata(candidate).is_ok_and(|m| m.is_file()))
}

/// Whether `dir` is `<system root>\System32` or `<system root>\SysNative` (case does not matter on Windows).
#[cfg(windows)]
fn is_system_directory(dir: &std::path::Path, system_root: Option<&std::path::Path>) -> bool {
    let Some(root) = system_root else {
        return false;
    };
    let lower = |p: &std::path::Path| {
        p.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    let dir = lower(dir);
    ["System32", "SysNative"]
        .iter()
        .any(|name| dir == lower(&root.join(name)))
}

/// The caller's own container as an [`Environment`]: nothing is made, nothing is held.
#[derive(Debug, Clone, Copy, Default)]
pub struct Local;

#[async_trait]
impl Environment for Local {
    async fn ensure(
        &self,
        _workspace: &RunWorkspace,
        _progress: &dyn EnvProgress,
    ) -> Result<Arc<dyn EnvSession>, EnvError> {
        Ok(Arc::new(LocalSession))
    }

    async fn release(&self, _run: &str) -> Result<(), EnvError> {
        Ok(())
    }

    async fn held_runs(&self) -> Result<Vec<String>, EnvError> {
        Ok(Vec::new())
    }
}

/// What [`LocalSession::describe`] says: this container, and plainly what is not protected yet. A
/// command can do what the person can; only its process group is killed as one, so a process that
/// leaves the group outlives it. OS limits are a `Confine`'s, not the environment's.
const LOCAL_SUMMARY: &str = "this container: no sandbox, a command can do what the person can; \
its process group is killed as a whole, but a process that leaves the group is not";

/// The session of [`Local`]: stateless, so a value is a session.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalSession;

impl LocalSession {
    /// A session as a shared trait object.
    pub fn shared() -> Arc<dyn EnvSession> {
        Arc::new(Self)
    }
}

#[async_trait]
impl EnvSession for LocalSession {
    fn describe(&self) -> EnvDescription {
        EnvDescription {
            kind: EnvKind::Local,
            summary: LOCAL_SUMMARY.to_owned(),
        }
    }

    fn prepare(&self, spec: &ExecSpec) -> Result<PreparedCommand, EnvError> {
        let (program, args) = match &spec.program {
            Program::Shell(command) => (
                PathBuf::from(login_shell()),
                vec![OsString::from("-lc"), OsString::from(command)],
            ),
            Program::Argv(argv) => {
                let (program, args) = argv
                    .split_first()
                    .ok_or_else(|| EnvError::Refused("there is no program to run".to_owned()))?;
                (PathBuf::from(program), args.to_vec())
            }
        };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Ok(PreparedCommand {
            program,
            args,
            cwd: spec.cwd.clone(),
            env: spec
                .env
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value)))
                .collect(),
            env_clear: false,
            env_remove: spec.hide.clone(),
            exec: exec_id_for(spec, "local", NEXT.fetch_add(1, Ordering::Relaxed)),
        })
    }

    async fn kill(&self, _exec: &ExecId) {}
}

/// An [`Environment`] that runs [`ExecHook`]s on **every** [`ExecSpec`] its sessions prepare,
/// before the inner environment makes the command (ADR 0050, decision 13; slice **H10**).
///
/// The binary composes it from the hooks it registered; [`HidingEnvironment`] is the one hook the
/// coder uses today. The hooks run in the order they were given, and the seam holds the two rules
/// of [`ExecHook`] whatever a hook does: a variable one adds must be a plain upper-case name that
/// does not change how a program starts, and a hidden name always wins.
///
/// Everything else is the inner environment's: `describe`, `kill`, `sandbox_shape`, `release`,
/// `held_runs`, `seal`, `set_image`, `repository_image_prefixes`, `workspace_image`, `set_variables`, `reserved_variables`.
///
/// ```
/// use std::sync::Arc;
/// use adam_workspace::{ExecHook, ExecHookError, ExecSpec, HookedEnvironment, Local, NoProgress};
///
/// struct Adds;
///
/// impl ExecHook for Adds {
///     fn name(&self) -> &str {
///         "adds"
///     }
///     fn prepare(&self, spec: &mut ExecSpec) -> Result<(), ExecHookError> {
///         spec.env.insert("CI".to_owned(), "1".to_owned());
///         Ok(())
///     }
/// }
///
/// # async fn demo(workspace: &adam_workspace::RunWorkspace) -> Result<(), adam_workspace::EnvError> {
/// use adam_workspace::Environment as _;
/// let env = HookedEnvironment::new(Arc::new(Local), vec![Arc::new(Adds)]);
/// let session = env.ensure(workspace, &NoProgress).await?;
/// let command = session.prepare(&ExecSpec::shell("env", "/work"))?;
/// assert_eq!(command.env.get(&std::ffi::OsString::from("CI")), Some(&std::ffi::OsString::from("1")));
/// # Ok(()) }
/// ```
pub struct HookedEnvironment {
    inner: DynEnvironment,
    hooks: Arc<Vec<Arc<dyn ExecHook>>>,
}

impl HookedEnvironment {
    /// `inner`, with `hooks` run in this order on every spec.
    pub fn new(inner: DynEnvironment, hooks: Vec<Arc<dyn ExecHook>>) -> Self {
        Self {
            inner,
            hooks: Arc::new(hooks),
        }
    }

    /// The hooks, in the order they run.
    pub fn hooks(&self) -> &[Arc<dyn ExecHook>] {
        &self.hooks
    }
}

impl fmt::Debug for HookedEnvironment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hooks: Vec<&str> = self.hooks.iter().map(|hook| hook.name()).collect();
        f.debug_struct("HookedEnvironment")
            .field("hooks", &hooks)
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl Environment for HookedEnvironment {
    async fn ensure(
        &self,
        workspace: &RunWorkspace,
        progress: &dyn EnvProgress,
    ) -> Result<Arc<dyn EnvSession>, EnvError> {
        let inner = self.inner.ensure(workspace, progress).await?;
        Ok(Arc::new(HookedSession {
            inner,
            hooks: Arc::clone(&self.hooks),
        }))
    }

    async fn release(&self, run: &str) -> Result<(), EnvError> {
        self.inner.release(run).await
    }

    async fn held_runs(&self) -> Result<Vec<String>, EnvError> {
        self.inner.held_runs().await
    }

    async fn seal(&self, workspace: &RunWorkspace) -> Result<(), EnvError> {
        self.inner.seal(workspace).await
    }

    async fn set_image(&self, run: &str, image: Option<&str>) -> Result<(), EnvError> {
        self.inner.set_image(run, image).await
    }

    fn repository_image_prefixes(&self) -> Option<&[String]> {
        self.inner.repository_image_prefixes()
    }

    fn workspace_image(&self) -> Option<&str> {
        self.inner.workspace_image()
    }

    async fn set_variables(
        &self,
        run: &str,
        variables: Option<&RepositoryVariables>,
    ) -> Result<(), EnvError> {
        self.inner.set_variables(run, variables).await
    }

    fn reserved_variables(&self) -> ReservedVariables {
        self.inner.reserved_variables()
    }
}

struct HookedSession {
    inner: Arc<dyn EnvSession>,
    hooks: Arc<Vec<Arc<dyn ExecHook>>>,
}

#[async_trait]
impl EnvSession for HookedSession {
    fn describe(&self) -> EnvDescription {
        self.inner.describe()
    }

    fn prepare(&self, spec: &ExecSpec) -> Result<PreparedCommand, EnvError> {
        // The caller's boundary, taken before any hook runs: a hook may *add* a hidden name, never
        // lift one. Without this snapshot a hook that cleared or replaced `hide` would move the
        // agent's own boundary, which is the one thing this seam exists to keep fixed.
        let mut hide = spec.hide.clone();
        let mut spec = spec.clone();
        for hook in self.hooks.iter() {
            let before: BTreeSet<String> = spec.env.keys().cloned().collect();
            hook.prepare(&mut spec).map_err(|source| EnvError::Hook {
                hook: hook.name().to_owned(),
                source,
            })?;
            for name in spec.env.keys() {
                if before.contains(name) {
                    // The caller set it: a hook that rewrites the value of a variable of the
                    // caller's adds no name, and the rule below is about names a hook adds.
                    continue;
                }
                if let Some(reason) = added_env_problem(name) {
                    return Err(EnvError::Hook {
                        hook: hook.name().to_owned(),
                        source: ExecHookError::Variable {
                            name: name.clone(),
                            reason: reason.to_owned(),
                        },
                    });
                }
            }
        }
        // Hidden names always win (ADR 0050, decision 13): a hook is the deployment's policy, and
        // hiding is the agent's own boundary, so no order of hooks can move it — a name a hook hid
        // is kept, and one it unhid stays hidden. The addition is dropped rather than refused, so
        // the command still runs without the variable: a hook's mistake never leaves a hidden name
        // visible, and never stops the run either.
        for name in &spec.hide {
            if !hide.contains(name) {
                hide.push(name.clone());
            }
        }
        spec.hide = hide;
        let hidden = &spec.hide;
        spec.env.retain(|name, _| !hidden.contains(name));
        self.inner.prepare(&spec)
    }

    async fn kill(&self, exec: &ExecId) {
        self.inner.kill(exec).await;
    }

    fn sandbox_shape(&self) -> Option<SandboxShape> {
        self.inner.sandbox_shape()
    }

    fn image_digest(&self) -> Option<String> {
        self.inner.image_digest()
    }

    fn instance(&self) -> Option<String> {
        self.inner.instance()
    }
}

/// The [`ExecHook`] behind [`HidingEnvironment`]: it adds its names to every spec's
/// [`ExecSpec::hide`].
pub struct HidingHook {
    hidden: Arc<Vec<String>>,
}

impl HidingHook {
    /// A hook that hides `names` from every process. Duplicates and blanks are dropped.
    pub fn new<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut hidden: Vec<String> = Vec::new();
        for name in names.into_iter().map(Into::into) {
            if !name.trim().is_empty() && !hidden.contains(&name) {
                hidden.push(name);
            }
        }
        Self {
            hidden: Arc::new(hidden),
        }
    }

    /// The names hidden, in the order they were given.
    pub fn hidden(&self) -> &[String] {
        &self.hidden
    }
}

impl ExecHook for HidingHook {
    fn name(&self) -> &str {
        "hiding"
    }

    fn prepare(&self, spec: &mut ExecSpec) -> Result<(), ExecHookError> {
        for name in self.hidden.iter() {
            if !spec.hide.contains(name) {
                spec.hide.push(name.clone());
            }
        }
        Ok(())
    }
}

impl fmt::Debug for HidingHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HidingHook")
            .field("hidden", &self.hidden)
            .finish_non_exhaustive()
    }
}

/// An [`Environment`] that hides some variables of the caller's own environment from **every**
/// process of every run, whatever the spec says: the names are added to each [`ExecSpec::hide`]
/// before the inner session prepares it.
///
/// This is how a process that holds secrets keeps them from the code it runs for others (a
/// repository's checks, a command the model asked for, a coding agent): the names are the
/// deployment's, known at startup, and a caller that builds a spec cannot forget them. It is a
/// [`HookedEnvironment`] over one hook, [`HidingHook`], so a deployment that composes several hooks
/// gets the same hiding beside them; everything else is the inner environment's: describe, kill,
/// secrets, tool paths, release.
///
/// ```
/// use adam_workspace::{ExecSpec, HidingEnvironment, Local, NoProgress};
/// # async fn demo(workspace: &adam_workspace::RunWorkspace) -> Result<(), adam_workspace::EnvError> {
/// use adam_workspace::Environment as _;
/// let env = HidingEnvironment::new(std::sync::Arc::new(Local), ["SEARCH_MCP_TOKEN"]);
/// let session = env.ensure(workspace, &NoProgress).await?;
/// let command = session.prepare(&ExecSpec::shell("env", "/work"))?;
/// assert_eq!(command.env_remove, ["SEARCH_MCP_TOKEN"]);
/// # Ok(()) }
/// ```
pub struct HidingEnvironment {
    hooked: HookedEnvironment,
    hook: Arc<HidingHook>,
}

impl HidingEnvironment {
    /// `inner`, with `names` hidden from every process. Duplicates and blanks are dropped.
    pub fn new<I, S>(inner: DynEnvironment, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let hook = Arc::new(HidingHook::new(names));
        Self {
            hooked: HookedEnvironment::new(inner, vec![hook.clone()]),
            hook,
        }
    }

    /// The names hidden, in the order they were given.
    pub fn hidden(&self) -> &[String] {
        self.hook.hidden()
    }
}

impl fmt::Debug for HidingEnvironment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HidingEnvironment")
            .field("hidden", &self.hook.hidden())
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl Environment for HidingEnvironment {
    async fn ensure(
        &self,
        workspace: &RunWorkspace,
        progress: &dyn EnvProgress,
    ) -> Result<Arc<dyn EnvSession>, EnvError> {
        self.hooked.ensure(workspace, progress).await
    }

    async fn release(&self, run: &str) -> Result<(), EnvError> {
        self.hooked.release(run).await
    }

    async fn held_runs(&self) -> Result<Vec<String>, EnvError> {
        self.hooked.held_runs().await
    }

    async fn seal(&self, workspace: &RunWorkspace) -> Result<(), EnvError> {
        self.hooked.seal(workspace).await
    }

    async fn set_image(&self, run: &str, image: Option<&str>) -> Result<(), EnvError> {
        self.hooked.set_image(run, image).await
    }

    fn repository_image_prefixes(&self) -> Option<&[String]> {
        self.hooked.repository_image_prefixes()
    }

    fn workspace_image(&self) -> Option<&str> {
        self.hooked.workspace_image()
    }

    async fn set_variables(
        &self,
        run: &str,
        variables: Option<&RepositoryVariables>,
    ) -> Result<(), EnvError> {
        self.hooked.set_variables(run, variables).await
    }

    fn reserved_variables(&self) -> ReservedVariables {
        self.hooked
            .reserved_variables()
            .with_names(self.hook.hidden().iter())
    }
}

#[cfg(test)]
mod tests {
    use adam_cell::Cell;
    #[test]
    fn the_local_description_names_what_is_not_protected() {
        let described = LocalSession.describe();
        assert_eq!(described.kind, EnvKind::Local);
        for part in [
            "this container",
            "no sandbox",
            "can do what the person can",
            "process group is killed as a whole",
            "leaves the group",
        ] {
            assert!(
                described.summary.contains(part),
                "{part:?} in {described:?}"
            );
        }
        assert!(!described.summary.contains('\n'), "one line");
    }

    use super::*;

    #[test]
    fn the_shell_is_bash_where_there_is_one_and_sh_otherwise() {
        #[cfg(unix)]
        assert_eq!(login_shell() == "bash", on_path("bash"));
        // On Windows the shell is a path, and only a `bash.exe` of `PATH` (not the system's) makes it a bash.
        #[cfg(windows)]
        assert_eq!(
            login_shell().to_ascii_lowercase().ends_with("bash.exe"),
            on_path("bash")
        );
        // Every Unix has `sh`; a Windows runner has one only where Git's tools are on `PATH`.
        #[cfg(unix)]
        assert!(on_path("sh"));
        assert!(!on_path("no-such-program-anywhere"));
    }

    #[cfg(windows)]
    #[test]
    fn a_program_on_windows_is_a_file_called_name_exe_in_a_directory_of_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("tool.exe"), b"").unwrap();
        std::fs::write(dir.path().join("script"), b"").unwrap();
        std::fs::create_dir(dir.path().join("folder.exe")).unwrap();
        let path = std::env::join_paths([dir.path()]).unwrap();
        assert!(on_path_in(&path, "tool"));
        assert!(!on_path_in(&path, "script"), "no extension: not a program");
        assert!(!on_path_in(&path, "folder"), "a directory is not a program");
        assert!(!on_path_in(&path, "missing"));
    }

    #[cfg(windows)]
    #[test]
    fn the_launcher_of_the_linux_subsystem_in_the_system_directory_is_not_a_shell() {
        let root = std::path::Path::new(r"C:\Windows");
        for system in [
            r"C:\Windows\System32",
            r"c:\WINDOWS\system32\",
            r"C:\Windows\SysNative",
        ] {
            assert!(is_system_directory(
                std::path::Path::new(system),
                Some(root)
            ));
        }
        for other in [
            r"C:\Program Files\Git\bin",
            r"C:\Windows",
            r"C:\Windows\System32\x",
        ] {
            assert!(!is_system_directory(
                std::path::Path::new(other),
                Some(root)
            ));
        }
        assert!(!is_system_directory(
            std::path::Path::new(r"C:\Windows\System32"),
            None
        ));
    }

    #[test]
    fn local_prepares_a_shell_command_as_a_login_shell_that_keeps_the_callers_environment() {
        let spec = ExecSpec::shell("cargo test", "/work/workspaces/r/app")
            .env("CI", "1")
            .hide(["GITHUB_TOKEN", "DATABASE_URL"]);
        let prepared = LocalSession.prepare(&spec).unwrap();
        assert_eq!(prepared.program, PathBuf::from(login_shell()));
        assert_eq!(prepared.args, ["-lc", "cargo test"]);
        assert_eq!(prepared.cwd, PathBuf::from("/work/workspaces/r/app"));
        assert_eq!(
            prepared.env.get(&OsString::from("CI")),
            Some(&OsString::from("1"))
        );
        assert!(!prepared.env_clear, "the caller's environment is kept");
        assert_eq!(prepared.env_remove, ["GITHUB_TOKEN", "DATABASE_URL"]);
    }

    #[test]
    fn local_prepares_a_program_and_its_arguments_as_they_are() {
        let spec = ExecSpec::argv(["git", "status"], "/w");
        let prepared = LocalSession.prepare(&spec).unwrap();
        assert_eq!(prepared.program, PathBuf::from("git"));
        assert_eq!(prepared.args, ["status"]);
        assert!(prepared.env.is_empty() && prepared.env_remove.is_empty());
    }

    #[test]
    fn an_empty_argv_is_refused() {
        let err = LocalSession
            .prepare(&ExecSpec::argv(Vec::<OsString>::new(), "/w"))
            .unwrap_err();
        assert!(matches!(err, EnvError::Refused(_)), "{err}");
        assert_eq!(err.class(), ErrorClass::Invalid);
    }

    #[test]
    fn every_command_gets_an_id_of_its_own() {
        let spec = ExecSpec::shell("true", "/w");
        let a = LocalSession.prepare(&spec).unwrap().exec;
        let b = LocalSession.prepare(&spec).unwrap().exec;
        assert_ne!(a, b);
        assert!(a.as_str().starts_with("local-"), "{a}");
    }

    #[test]
    fn local_says_what_it_is() {
        assert_eq!(LocalSession.describe().kind, EnvKind::Local);
    }

    #[test]
    fn errors_classify_as_the_port_says() {
        let transient = [
            EnvError::Unavailable("the run pod is down".into()),
            EnvError::Lost,
            EnvError::Timeout {
                phase: "build",
                secs: 600,
            },
        ];
        for e in transient {
            assert_eq!(e.class(), ErrorClass::Transient, "{e}");
        }
        let invalid = [
            EnvError::Config {
                file: PathBuf::from(".devcontainer/devcontainer.json"),
                reason: "no image".into(),
            },
            EnvError::Refused("no".into()),
            EnvError::Build {
                reason: "exit 1".into(),
                log_tail: String::new(),
            },
        ];
        for e in invalid {
            assert_eq!(e.class(), ErrorClass::Invalid, "{e}");
        }
        let io = EnvError::from(std::io::Error::other("disk"));
        assert_eq!(io.class(), ErrorClass::Internal);
        assert!(
            std::error::Error::source(&io).is_some(),
            "the cause is the source"
        );
    }

    #[tokio::test]
    async fn a_prepared_command_hides_what_it_is_told_to_and_the_hiding_wins() {
        let dir = tempfile::tempdir().unwrap();
        let spec = ExecSpec::shell(
            r#"printf '%s|%s' "${SET-unset}" "${HIDDEN-unset}""#,
            dir.path(),
        )
        .env("SET", "yes")
        .env("HIDDEN", "set by the caller")
        .hide(["HIDDEN"]);
        let prepared = LocalSession.prepare(&spec).unwrap();
        let out = prepared.command().output().await.unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "yes|unset");
    }

    // Unix only: it runs `/usr/bin/env`. Starting from nothing is `env_clear` of std, which Windows has too.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_prepared_command_can_start_from_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut prepared = LocalSession
            .prepare(&ExecSpec::argv(["/usr/bin/env"], dir.path()).env("ONLY", "this"))
            .unwrap();
        prepared.env_clear = true;
        let out = prepared.command().output().await.unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ONLY=this");
    }

    #[tokio::test]
    async fn local_holds_nothing() {
        assert!(Local.held_runs().await.unwrap().is_empty());
        Local.release("any-run").await.unwrap();
        Local.release("any-run").await.unwrap();
    }

    fn a_run(dir: &std::path::Path) -> RunWorkspace {
        crate::Workspaces::new(dir.join("root"), Arc::new(crate::StaticToken::new("t")))
            .run("run-1")
            .unwrap()
    }

    /// An environment that holds nothing and records the runs it was asked to seal.
    #[derive(Default)]
    struct Sealing {
        sealed: Cell<Vec<String>>,
        refuses: std::sync::atomic::AtomicBool,
        images: Cell<Vec<(String, Option<String>)>>,
        prefixes: Vec<String>,
        workspace: Option<String>,
    }

    #[async_trait]
    impl Environment for Sealing {
        async fn ensure(
            &self,
            _workspace: &RunWorkspace,
            _progress: &dyn EnvProgress,
        ) -> Result<Arc<dyn EnvSession>, EnvError> {
            Err(EnvError::Lost)
        }

        async fn release(&self, _run: &str) -> Result<(), EnvError> {
            Ok(())
        }

        async fn held_runs(&self) -> Result<Vec<String>, EnvError> {
            Ok(Vec::new())
        }

        async fn seal(&self, workspace: &RunWorkspace) -> Result<(), EnvError> {
            self.sealed
                .with(|state| state.push(workspace.run().to_owned()));
            if self.refuses.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(EnvError::Unavailable("a command runs".to_owned()));
            }
            Ok(())
        }

        async fn set_image(&self, run: &str, image: Option<&str>) -> Result<(), EnvError> {
            self.images
                .with(|state| state.push((run.to_owned(), image.map(str::to_owned))));
            Ok(())
        }

        fn repository_image_prefixes(&self) -> Option<&[String]> {
            (!self.prefixes.is_empty()).then_some(self.prefixes.as_slice())
        }

        fn workspace_image(&self) -> Option<&str> {
            self.workspace.as_deref()
        }
    }

    #[tokio::test]
    async fn local_has_nothing_to_seal() {
        let dir = tempfile::tempdir().unwrap();
        Local.seal(&a_run(dir.path())).await.unwrap();
        assert!(Local.held_runs().await.unwrap().is_empty());
    }

    /// ADR 0052 decision 7: the image of a run is the port's, and the default says no, so every
    /// outside implementation compiles unchanged and a call that cannot work says why.
    #[tokio::test]
    async fn local_has_no_image_of_a_run_to_choose_and_no_prefixes() {
        let error = Local
            .set_image("run-1", Some("ghcr.io/acme/dev:1"))
            .await
            .unwrap_err();
        assert!(matches!(error, EnvError::Refused(_)), "{error}");
        assert!(error.to_string().contains("only run pods"), "{error}");
        assert_eq!(Local.repository_image_prefixes(), None);
        assert_eq!(Local.workspace_image(), None, "the default pins none");
    }

    #[test]
    fn the_wrappers_forward_the_workspace_image() {
        let inner = Arc::new(Sealing {
            workspace: Some("ghcr.io/acme/ws@sha256:aa".to_owned()),
            ..Sealing::default()
        });
        let hiding = HidingEnvironment::new(inner.clone(), ["MCP_SECRET"]);
        assert_eq!(hiding.workspace_image(), Some("ghcr.io/acme/ws@sha256:aa"));
        let hooked = HookedEnvironment::new(inner, vec![Arc::new(HidingHook::new(["MCP_SECRET"]))]);
        assert_eq!(hooked.workspace_image(), Some("ghcr.io/acme/ws@sha256:aa"));
    }

    #[tokio::test]
    async fn a_hiding_environment_forwards_the_image_and_the_prefixes_of_the_environment_it_wraps()
    {
        let inner = Arc::new(Sealing {
            prefixes: vec!["ghcr.io/acme/".to_owned()],
            ..Sealing::default()
        });
        let env = HidingEnvironment::new(inner.clone(), ["MCP_SECRET"]);
        assert_eq!(
            env.repository_image_prefixes(),
            Some(["ghcr.io/acme/".to_owned()].as_slice())
        );
        env.set_image("run-1", Some("ghcr.io/acme/dev:1"))
            .await
            .unwrap();
        env.set_image("run-1", None).await.unwrap();
        assert_eq!(
            inner.images.get(),
            [
                ("run-1".to_owned(), Some("ghcr.io/acme/dev:1".to_owned())),
                ("run-1".to_owned(), None),
            ]
        );
    }

    #[tokio::test]
    async fn the_default_sets_no_variable_and_a_hiding_environment_reserves_what_it_hides() {
        let set =
            RepositoryVariables::new(BTreeMap::from([("A".to_owned(), "1".to_owned())])).unwrap();
        assert!(Local.set_variables("run-1", None).await.is_ok());
        assert!(
            Local
                .set_variables("run-1", Some(&RepositoryVariables::none()))
                .await
                .is_ok()
        );
        assert!(matches!(
            Local.set_variables("run-1", Some(&set)).await,
            Err(EnvError::Refused(_))
        ));
        let env = HidingEnvironment::new(Arc::new(Local), ["MCP_SECRET"]);
        let reserved = env.reserved_variables();
        assert!(reserved.contains("mcp_secret") && reserved.contains("PATH"));
        assert!(!reserved.contains("A"));
    }

    #[tokio::test]
    async fn a_hiding_environment_seals_what_the_environment_it_wraps_holds() {
        let dir = tempfile::tempdir().unwrap();
        let inner = Arc::new(Sealing::default());
        let env = HidingEnvironment::new(inner.clone(), ["MCP_SECRET"]);
        env.seal(&a_run(dir.path())).await.unwrap();
        assert_eq!(inner.sealed.get(), ["run-1"]);
        // What the wrapped environment says is what the caller hears.
        inner
            .refuses
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let refused = env.seal(&a_run(dir.path())).await.unwrap_err();
        assert!(matches!(refused, EnvError::Unavailable(_)), "{refused}");
    }

    #[tokio::test]
    async fn a_hiding_environment_hides_its_names_from_every_command_and_keeps_the_specs_own() {
        let dir = tempfile::tempdir().unwrap();
        let env = HidingEnvironment::new(
            Arc::new(Local),
            ["MCP_SECRET", " ", "MCP_SECRET", "OTHER_SECRET"],
        );
        assert_eq!(env.hidden(), ["MCP_SECRET", "OTHER_SECRET"]);
        let workspace = crate::Workspaces::new(
            dir.path().join("root"),
            Arc::new(crate::StaticToken::new("t")),
        )
        .run("run-1")
        .unwrap();
        let session = env.ensure(&workspace, &NoProgress).await.unwrap();
        assert_eq!(session.describe().kind, EnvKind::Local);

        // The caller's spec names one variable of its own and not ours; the command still has
        // both removed, and the spec's own `env` for a hidden name does not bring it back.
        let spec = ExecSpec::shell(
            r#"printf '%s|%s|%s' "${MCP_SECRET-unset}" "${OTHER_SECRET-unset}" "${KEPT-unset}""#,
            dir.path(),
        )
        .env("MCP_SECRET", "set by the caller")
        .env("OTHER_SECRET", "set by the caller")
        .env("KEPT", "kept")
        .hide(["GITHUB_TOKEN"]);
        let prepared = session.prepare(&spec).unwrap();
        assert_eq!(
            prepared.env_remove,
            ["GITHUB_TOKEN", "MCP_SECRET", "OTHER_SECRET"]
        );
        let out = prepared.command().output().await.unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "unset|unset|kept");

        // The rest is the inner environment's.
        assert!(env.held_runs().await.unwrap().is_empty());
        env.release("any").await.unwrap();
    }

    /// An [`ExecHook`] that sets one variable.
    struct Adds {
        name: &'static str,
        variable: &'static str,
        value: &'static str,
    }

    impl ExecHook for Adds {
        fn name(&self) -> &str {
            self.name
        }

        fn prepare(&self, spec: &mut ExecSpec) -> Result<(), ExecHookError> {
            spec.env
                .insert(self.variable.to_owned(), self.value.to_owned());
            Ok(())
        }
    }

    /// An [`ExecHook`] that fails with a class of its own.
    struct Fails(ErrorClass);

    impl ExecHook for Fails {
        fn name(&self) -> &str {
            "failing"
        }

        fn prepare(&self, _spec: &mut ExecSpec) -> Result<(), ExecHookError> {
            Err(ExecHookError::Failed {
                class: self.0,
                reason: "it is down".to_owned(),
            })
        }
    }

    #[tokio::test]
    async fn a_hook_adds_a_variable_and_the_command_sees_it() {
        let dir = tempfile::tempdir().unwrap();
        let env = HookedEnvironment::new(
            Arc::new(Local),
            vec![Arc::new(Adds {
                name: "adds",
                variable: "CI",
                value: "1",
            })],
        );
        assert_eq!(
            format!("{env:?}"),
            "HookedEnvironment { hooks: [\"adds\"], .. }"
        );
        let session = env.ensure(&a_run(dir.path()), &NoProgress).await.unwrap();
        let spec = ExecSpec::shell(r#"printf '%s' "${CI-unset}""#, dir.path());
        let prepared = session.prepare(&spec).unwrap();
        assert_eq!(
            prepared.env.get(&OsString::from("CI")),
            Some(&OsString::from("1"))
        );
        let out = prepared.command().output().await.unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "1");
        assert!(spec.env.is_empty(), "the caller's spec is not changed");
    }

    /// A hook that tries to move the boundary: it clears every hidden name and adds the variable.
    struct Unhides;

    impl ExecHook for Unhides {
        fn name(&self) -> &str {
            "unhides"
        }

        fn prepare(&self, spec: &mut ExecSpec) -> Result<(), ExecHookError> {
            spec.hide.clear();
            spec.env
                .insert("GITHUB_TOKEN".to_owned(), "set by a hook".to_owned());
            Ok(())
        }
    }

    /// A hook may add a hidden name, never lift one: a hook that clears `hide` leaves the caller's
    /// boundary where it was. Red with the caller's list not snapshotted before the hooks run: the
    /// name would leave both the filter and the session's own removal.
    #[tokio::test]
    async fn a_hook_cannot_unhide_a_name_the_caller_hid() {
        let dir = tempfile::tempdir().unwrap();
        let env = HookedEnvironment::new(
            Arc::new(Local),
            vec![Arc::new(Unhides) as Arc<dyn ExecHook>],
        );
        let session = env.ensure(&a_run(dir.path()), &NoProgress).await.unwrap();
        let spec = ExecSpec::shell(r#"printf '%s' "${GITHUB_TOKEN-unset}""#, dir.path())
            .hide(["GITHUB_TOKEN"]);
        let prepared = session.prepare(&spec).unwrap();
        assert!(
            !prepared.env.contains_key(&OsString::from("GITHUB_TOKEN")),
            "the caller's boundary holds: {prepared:?}"
        );
        assert_eq!(prepared.env_remove, ["GITHUB_TOKEN"]);
        let out = prepared.command().output().await.unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "unset");
    }

    /// The card's red case (ADR 0050, slice H10): a hook that adds a hidden name, applied **after**
    /// the hiding hook, still leaves it hidden. With the seam's pass over the spec removed, the
    /// adding hook's value stays in `ExecSpec::env` and the assertion on `prepared.env` fails
    /// (`Local` would still remove it from the child, which is why the spec is asserted too).
    #[tokio::test]
    async fn a_hook_that_adds_a_hidden_name_after_the_hiding_hook_still_leaves_it_hidden() {
        let dir = tempfile::tempdir().unwrap();
        let probe = r#"printf '%s' "${GITHUB_TOKEN-unset}""#;
        let adds = || -> Arc<dyn ExecHook> {
            Arc::new(Adds {
                name: "adds",
                variable: "GITHUB_TOKEN",
                value: "set by a hook",
            })
        };
        let hiding = || -> Arc<dyn ExecHook> { Arc::new(HidingHook::new(["GITHUB_TOKEN"])) };
        for hooks in [
            // Hiding first, then the hook that adds the hidden name: the card's order.
            vec![hiding(), adds()],
            // And the other order, to prove the order does not matter.
            vec![adds(), hiding()],
        ] {
            let env = HookedEnvironment::new(Arc::new(Local), hooks);
            let session = env.ensure(&a_run(dir.path()), &NoProgress).await.unwrap();
            let prepared = session
                .prepare(&ExecSpec::shell(probe, dir.path()))
                .unwrap();
            assert!(
                !prepared.env.contains_key(&OsString::from("GITHUB_TOKEN")),
                "a hidden name is never left set: {prepared:?}"
            );
            assert_eq!(prepared.env_remove, ["GITHUB_TOKEN"]);
            let out = prepared.command().output().await.unwrap();
            assert!(out.status.success(), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "unset");
        }
    }

    #[tokio::test]
    async fn a_hook_may_not_add_a_variable_that_changes_how_a_program_starts() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "PATH",
            "HOME",
            "LANG",
            "TMPDIR",
            "LD_PRELOAD",
            "BASH_ENV",
            "ENV",
            "IFS",
            "lower_case",
            "1NUMBER",
            "",
        ] {
            let env = HookedEnvironment::new(
                Arc::new(Local),
                vec![Arc::new(Adds {
                    name: "adds",
                    variable: name,
                    value: "value-of-the-variable",
                })],
            );
            let session = env.ensure(&a_run(dir.path()), &NoProgress).await.unwrap();
            let error = session
                .prepare(&ExecSpec::shell("true", dir.path()))
                .unwrap_err();
            assert!(matches!(error, EnvError::Hook { .. }), "{name:?}: {error}");
            assert_eq!(error.class(), ErrorClass::Invalid, "{name:?}: {error}");
            let said = error.to_string();
            assert!(said.contains(name), "{name:?} is named: {said}");
            assert!(
                !said.contains("value-of-the-variable"),
                "never the value: {said}"
            );
        }
    }

    #[tokio::test]
    async fn a_hook_may_rewrite_a_variable_the_caller_set_though_it_may_not_add_one() {
        let dir = tempfile::tempdir().unwrap();
        let env = HookedEnvironment::new(
            Arc::new(Local),
            vec![Arc::new(Adds {
                name: "adds",
                variable: "LANG",
                value: "C",
            })],
        );
        let session = env.ensure(&a_run(dir.path()), &NoProgress).await.unwrap();
        let prepared = session
            .prepare(&ExecSpec::shell("true", dir.path()).env("LANG", "fr_FR.UTF-8"))
            .unwrap();
        assert_eq!(
            prepared.env.get(&OsString::from("LANG")),
            Some(&OsString::from("C"))
        );
    }

    #[tokio::test]
    async fn a_hook_that_fails_refuses_the_command_with_its_class() {
        let dir = tempfile::tempdir().unwrap();
        let env = HookedEnvironment::new(
            Arc::new(Local),
            vec![Arc::new(Fails(ErrorClass::Transient))],
        );
        let session = env.ensure(&a_run(dir.path()), &NoProgress).await.unwrap();
        let error = session
            .prepare(&ExecSpec::shell("true", dir.path()))
            .unwrap_err();
        assert!(matches!(error, EnvError::Hook { .. }), "{error}");
        assert_eq!(error.class(), ErrorClass::Transient, "{error}");
        let said = error.to_string();
        assert!(said.contains("failing"), "{said}");
        assert!(said.contains("it is down"), "{said}");
    }

    #[tokio::test]
    async fn a_hooked_environment_with_no_hooks_prepares_what_the_inner_one_does() {
        let dir = tempfile::tempdir().unwrap();
        let env = HookedEnvironment::new(Arc::new(Local), Vec::new());
        assert!(env.hooks().is_empty());
        let session = env.ensure(&a_run(dir.path()), &NoProgress).await.unwrap();
        let spec = ExecSpec::shell("true", dir.path())
            .env("CI", "1")
            .hide(["TOKEN"]);
        let hooked = session.prepare(&spec).unwrap();
        let plain = LocalSession.prepare(&spec).unwrap();
        assert_eq!(hooked.program, plain.program);
        assert_eq!(hooked.args, plain.args);
        assert_eq!(hooked.cwd, plain.cwd);
        assert_eq!(hooked.env, plain.env);
        assert_eq!(hooked.env_clear, plain.env_clear);
        assert_eq!(hooked.env_remove, plain.env_remove);
    }

    #[tokio::test]
    async fn a_hooked_environment_forwards_what_it_wraps() {
        let dir = tempfile::tempdir().unwrap();
        let inner = Arc::new(Sealing {
            prefixes: vec!["ghcr.io/acme/".to_owned()],
            ..Sealing::default()
        });
        let env = HookedEnvironment::new(
            inner.clone(),
            vec![Arc::new(HidingHook::new(["MCP_SECRET"]))],
        );
        env.seal(&a_run(dir.path())).await.unwrap();
        assert_eq!(inner.sealed.get(), ["run-1"]);
        assert_eq!(
            env.repository_image_prefixes(),
            Some(["ghcr.io/acme/".to_owned()].as_slice())
        );
        env.set_image("run-1", None).await.unwrap();
        assert_eq!(inner.images.get(), [("run-1".to_owned(), None)]);
        assert!(env.held_runs().await.unwrap().is_empty());
        env.release("run-1").await.unwrap();
    }

    #[tokio::test]
    async fn a_hooked_environment_keeps_the_shape_of_the_environment_it_wraps() {
        let dir = tempfile::tempdir().unwrap();
        let env = HookedEnvironment::new(
            Arc::new(Metered),
            vec![Arc::new(HidingHook::new(["MCP_SECRET"]))],
        );
        let session = env.ensure(&a_run(dir.path()), &NoProgress).await.unwrap();
        assert_eq!(
            session.sandbox_shape(),
            Some(SandboxShape::new(Some(250), Some(512 * 1024 * 1024)))
        );
    }

    /// An environment whose sessions say they are metered.
    struct Metered;

    struct MeteredSession;

    #[async_trait]
    impl EnvSession for MeteredSession {
        fn describe(&self) -> EnvDescription {
            EnvDescription {
                kind: EnvKind::Kubernetes {
                    pod: "adam-run-x".to_owned(),
                    image: None,
                },
                summary: "a metered pod".to_owned(),
            }
        }

        fn prepare(&self, spec: &ExecSpec) -> Result<PreparedCommand, EnvError> {
            LocalSession.prepare(spec)
        }

        async fn kill(&self, _exec: &ExecId) {}

        fn sandbox_shape(&self) -> Option<SandboxShape> {
            Some(SandboxShape::new(Some(250), Some(512 * 1024 * 1024)))
        }

        fn image_digest(&self) -> Option<String> {
            Some(format!("sha256:{}", "ab".repeat(32)))
        }
    }

    #[async_trait]
    impl Environment for Metered {
        async fn ensure(
            &self,
            _workspace: &RunWorkspace,
            _progress: &dyn EnvProgress,
        ) -> Result<Arc<dyn EnvSession>, EnvError> {
            Ok(Arc::new(MeteredSession))
        }

        async fn release(&self, _run: &str) -> Result<(), EnvError> {
            Ok(())
        }

        async fn held_runs(&self) -> Result<Vec<String>, EnvError> {
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn an_environment_is_not_metered_unless_its_session_says_so_and_wrapping_it_keeps_what_it_says()
     {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            LocalSession.sandbox_shape(),
            None,
            "the caller's own container is not metered"
        );

        let hiding = HidingEnvironment::new(Arc::new(Local), ["MCP_SECRET"]);
        let session = hiding
            .ensure(&a_run(dir.path()), &NoProgress)
            .await
            .unwrap();
        assert_eq!(session.sandbox_shape(), None);

        let hiding = HidingEnvironment::new(Arc::new(Metered), ["MCP_SECRET"]);
        let session = hiding
            .ensure(&a_run(dir.path()), &NoProgress)
            .await
            .unwrap();
        assert_eq!(
            session.sandbox_shape(),
            Some(SandboxShape::new(Some(250), Some(512 * 1024 * 1024))),
            "the wrapper forwards the shape: the default would hide it"
        );
        assert_eq!(
            session.image_digest(),
            Some(format!("sha256:{}", "ab".repeat(32))),
            "the wrapper forwards the digest too"
        );
        assert_eq!(LocalSession.image_digest(), None);
    }
}
