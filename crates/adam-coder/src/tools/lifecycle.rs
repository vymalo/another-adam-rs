//! A repository's lifecycle commands in the run pod (ADR 0052 decision 5, amended 2026-12-12).
//!
//! `use_repository_environment` runs the commands of `onCreateCommand`, `postCreateCommand` and
//! `postStartCommand`, in that order, and never `initializeCommand`, `updateContentCommand` or
//! `postAttachCommand`. The rules:
//!
//! * **Once per pod.** The run's setup is remembered with the pod's [instance](adam_workspace::EnvSession::instance),
//!   its UID. A pod the idle sweep deleted is made again with another one, and the next tool that
//!   asks for the run's session finds the setup is not done for it and runs the commands again
//!   ([`ToolEnv::session`]). This memory is the coder process's: a restarted coder does not know
//!   which pods were set up, runs nothing by itself, and runs the commands again only when the tool
//!   is called.
//! * **As any command of the run.** Each is an ordinary command of the run container, started by
//!   the run's session: the pod's user, the pod's network, the pod's mounts, and the names the
//!   checks hide. Nothing runs on the coder's side, and the commands get no variable the repository
//!   chose (`containerEnv` and `remoteEnv` are not set yet).
//! * **10 minutes in all** ([`LIFECYCLE_TIMEOUT`]), shown as one step per command. The command that
//!   runs past the end is stopped.
//! * **A failure refuses.** The call that ran them fails with the command, its exit code and the
//!   tail of its output, and the setup stays undone: the next call runs the commands again.
//!   `use_repository_environment` also puts the run's image choice back to what it was.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use adam::prelude::*;
use adam_cell::Cell;
use adam_code_tools::shell::shell_spec;
use adam_llm_agent::{StepEvent, StepIcon, StepKind, StepState};
use adam_workspace::devcontainer::{LIFECYCLE_TIMEOUT, LifecycleCommand, LifecycleProgram};
use adam_workspace::{EnvSession, Program};
use tokio::sync::Mutex;

use super::{ToolEnv, cancelled, run_error};

/// The most bytes of one command's output the result keeps.
const OUTPUT_TAIL: usize = 2000;

/// The most runs whose setup this process remembers. Past it, the run asked for least recently is
/// forgotten, which is safe: it only means the commands run again when the tool is called.
const MAX_RUNS: usize = 1024;

/// What a run chose and what was run for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The image the run's pod runs.
    pub(crate) image: String,
    /// The slot's directory, where the commands run.
    pub(crate) dir: PathBuf,
    /// The configuration file the plan was read from, relative to the slot, for the words.
    pub(crate) file: String,
    /// The commands, in order.
    pub(crate) commands: Vec<LifecycleCommand>,
}

/// One run's setup.
#[derive(Default)]
pub(crate) struct RunSetup {
    /// What the run chose, once it called the tool.
    pub(crate) plan: Option<Plan>,
    /// The pod [instance](adam_workspace::EnvSession::instance) the plan's commands ran in.
    pub(crate) done: Option<Option<String>>,
}

/// The setups of the runs this process serves.
#[derive(Default)]
pub(crate) struct Setups {
    runs: Cell<HashMap<String, Arc<Mutex<RunSetup>>>>,
}

impl Setups {
    /// The run's setup, made when it has none. The lock is the run's: two calls that find the pod
    /// made again run the commands once.
    pub(crate) fn of(&self, run: &str) -> Arc<Mutex<RunSetup>> {
        self.runs.with(|runs| {
            if let Some(setup) = runs.get(run) {
                return Arc::clone(setup);
            }
            if runs.len() >= MAX_RUNS {
                // A setup nobody holds is a plan nothing is waiting on.
                let idle = runs
                    .iter()
                    .find(|(_, setup)| Arc::strong_count(setup) == 1)
                    .map(|(name, _)| name.clone());
                if let Some(name) = idle {
                    runs.remove(&name);
                }
            }
            let setup = Arc::new(Mutex::new(RunSetup::default()));
            runs.insert(run.to_owned(), Arc::clone(&setup));
            setup
        })
    }

    /// The run's setup when it has one: a run that never chose an image has none, and asking does
    /// not make one.
    pub(crate) fn existing(&self, run: &str) -> Option<Arc<Mutex<RunSetup>>> {
        self.runs.read(|runs| runs.get(run).cloned())
    }
}

/// Why the commands did not all pass.
pub(crate) enum Failure {
    /// A command failed, or the time ran out: said in words for the model.
    Refused(String),
    /// The run was cancelled, or a command could not be started: the tool's own error.
    Error(ToolError),
}

/// What running the commands did.
pub(crate) struct Ran {
    /// One line per command: the hook, the command and how long it took.
    pub(crate) lines: Vec<String>,
}

impl ToolEnv {
    /// Run the plan's commands in `session`, one after another, within [`LIFECYCLE_TIMEOUT`] in all.
    pub(crate) async fn run_lifecycle(
        &self,
        ctx: &ToolCtx,
        session: &dyn EnvSession,
        plan: &Plan,
    ) -> Result<Ran, Failure> {
        let run = ctx.workspace_run_id().to_string();
        let started = Instant::now();
        let mut lines = Vec::new();
        for (n, command) in plan.commands.iter().enumerate() {
            let id = format!("lifecycle:{run}:{n}");
            let label = command.label();
            let shown = self.redactor.scrub(&command.shown()).into_owned();
            let left = LIFECYCLE_TIMEOUT.saturating_sub(started.elapsed());
            if left.is_zero() {
                self.show_lifecycle(ctx, &id, &label, StepState::Failed, "out of time")
                    .await;
                return Err(Failure::Refused(format!(
                    "the lifecycle commands ran out of time: {} minutes in all, and `{label}` (`{shown}`) did not start",
                    LIFECYCLE_TIMEOUT.as_secs() / 60
                )));
            }
            self.show_lifecycle(ctx, &id, &label, StepState::Running, &shown)
                .await;
            let mut spec = shell_spec(&plan.dir, "");
            spec.program = match &command.program {
                LifecycleProgram::Shell(line) => Program::Shell(line.clone()),
                LifecycleProgram::Argv(argv) => {
                    Program::Argv(argv.iter().map(OsString::from).collect())
                }
            };
            let began = Instant::now();
            let outcome = self
                .run(ctx, session, spec, left, OUTPUT_TAIL, false)
                .await
                .map_err(|e| match e {
                    adam_code_tools::shell::RunError::Cancelled => Failure::Error(cancelled(
                        "the repository's lifecycle commands did not finish",
                    )),
                    other => Failure::Error(run_error(&self.redactor, &other)),
                })?;
            let took = began.elapsed();
            if outcome.passed() {
                self.show_lifecycle(
                    ctx,
                    &id,
                    &label,
                    StepState::Completed,
                    &format!("{shown} ({} s)", took.as_secs()),
                )
                .await;
                lines.push(format!("{label}: `{shown}` passed in {} s", took.as_secs()));
                continue;
            }
            let how = if outcome.timed_out {
                format!(
                    "did not end within the {} minutes all the lifecycle commands share, and was stopped",
                    LIFECYCLE_TIMEOUT.as_secs() / 60
                )
            } else if let Some(stopped) = &outcome.stopped {
                format!("was stopped: {stopped:?}")
            } else if let Some(code) = outcome.exit_code {
                format!("failed with exit code {code}")
            } else {
                "was ended by a signal".to_owned()
            };
            let tail = self.redactor.scrub(outcome.tail.trim_end()).into_owned();
            self.show_lifecycle(ctx, &id, &label, StepState::Failed, &how)
                .await;
            return Err(Failure::Refused(format!(
                "`{label}` (`{shown}`) {how}.{}",
                if tail.is_empty() {
                    String::new()
                } else {
                    format!("\nits output ended with:\n{tail}")
                }
            )));
        }
        Ok(Ran { lines })
    }

    /// A step for one lifecycle command.
    async fn show_lifecycle(
        &self,
        ctx: &ToolCtx,
        id: &str,
        label: &str,
        state: StepState,
        detail: &str,
    ) {
        let event = StepEvent::new(
            id.to_owned(),
            StepKind::Command,
            format!("Repository setup: {label}"),
            state,
        )
        .with_icon(StepIcon::Execute)
        .with_detail(self.redactor.scrub(detail));
        ctx.report_step(event).await;
    }

    /// The run's setup for the pod `session` is: run the commands of the plan the run chose when
    /// they were not run in this pod. The tools that run a process ask for the session through
    /// [`session`](Self::session), which calls this, so a pod the idle sweep made again is set up
    /// again before the command that needs it runs. A run that chose nothing costs one map lookup.
    ///
    /// # Errors
    ///
    /// A [`ToolError`] naming the failed command when one did not pass: the setup stays undone and
    /// the next call tries again.
    pub(crate) async fn ensure_set_up(
        &self,
        ctx: &ToolCtx,
        session: &Arc<dyn EnvSession>,
    ) -> Result<(), ToolError> {
        let run = ctx.workspace_run_id().to_string();
        let Some(setup) = self.setups.existing(&run) else {
            return Ok(());
        };
        let mut setup = setup.lock().await;
        let Some(plan) = setup.plan.clone() else {
            return Ok(());
        };
        let instance = session.instance();
        if setup.done.as_ref() == Some(&instance) {
            return Ok(());
        }
        match self.run_lifecycle(ctx, session.as_ref(), &plan).await {
            Ok(_) => {
                setup.done = Some(instance);
                Ok(())
            }
            Err(Failure::Error(e)) => Err(e),
            Err(Failure::Refused(why)) => Err(ToolError::Permanent(format!(
                "the run's pod was made again and the repository's setup failed in it: {why}\n\
                 Nothing was run in the pod. Fix the command in `{}`, or call \
                 `use_repository_environment` with `off: true` to go back to the deployment's image.",
                plan.file
            ))),
        }
    }
}
