//! A repository's lifecycle commands, variables and changed file in the run pod (ADR 0052
//! decision 5, amended 2026-12-12).
//!
//! `use_repository_environment` runs the commands of `onCreateCommand`, `postCreateCommand` and
//! `postStartCommand`, in that order, and never `initializeCommand`, `updateContentCommand` or
//! `postAttachCommand`. The rules:
//!
//! * **Once per pod.** The run's setup is remembered with the pod's [instance](adam_workspace::EnvSession::instance),
//!   its UID. A pod the idle sweep deleted is made again with another one, and the next tool that
//!   asks for the run's session finds the setup is not done for it and runs the commands again
//!   ([`ToolEnv::session`]).
//! * **A restart loses nothing** (ADR 0052, amended). The process's memory is a cache; the record
//!   is the run's notes ([`SetupNote`](super::notes::SetupNote), on the volume): the plan's file and
//!   digest, the pod's instance and how far the setup got (`pending`, `running`, `done`). It is
//!   written before the pod is touched, before the first command and after the last. A restarted
//!   coder reads it at the run's next tool call ([`ToolEnv::restore_setup`]): the plan is read
//!   again from the repository's file (a file whose digest changed is not the same plan: the
//!   changed-file rule decides), and the environment is told the image and variables again.
//!   `done` in the pod that is there: nothing runs. `done` in a pod that is gone, or `pending`: the
//!   commands run, once. `running` in the pod that is there: the pod may hold a command the dead
//!   process started, so the pod is **made again** and the commands run in the new one, from the
//!   start. A record that cannot be written before the commands refuses the call, with nothing run.
//! * **As any command of the run.** Each is an ordinary command of the run container, started by
//!   the run's session: the pod's user, the pod's network, the pod's mounts, and the names the
//!   checks hide. Nothing runs on the coder's side. The variables a repository set
//!   (`containerEnv` and `remoteEnv`) are variables of the **pod**, not of the command, so the
//!   command's own environment (`ExecSpec::env`) holds none of them and the hidden names stay hidden.
//! * **10 minutes in all** ([`LIFECYCLE_TIMEOUT`]), shown as one step per command. The command that
//!   runs past the end is stopped.
//! * **A failure refuses.** The call that ran them fails with the command, its exit code and the
//!   tail of its output, and the setup stays undone: the next call runs the commands again.
//!   `use_repository_environment` also puts the run's image choice back to what it was.
//! * **Variables never replace a name of the coder's.** [`ToolEnv::reserved_variables`] is the list:
//!   what the environment reserves (the template's own variables, the run environment's), the
//!   secrets the checks hide ([`HIDDEN_FROM_CHECKS`]) and the names the coder's children need
//!   ([`NEVER_HIDDEN`], `LC_*`). One collision refuses the whole set, by name and never a value.
//! * **A changed file takes effect on the next tool call, and only then** (Q28.c). The run's plan
//!   keeps the digest of the file it was read from. A tool that asks for the run's session
//!   ([`ToolEnv::session`]) reads the file again: when it changed, the plan is made again from it,
//!   the pod is replaced and the commands run in the new one ([`ToolEnv::apply_changed_file`]).
//!   Nothing watches the file, and nothing happens between two calls.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use adam::prelude::*;
use adam_cell::Cell;
use adam_code_tools::shell::HIDDEN_FROM_CHECKS;
use adam_code_tools::shell::shell_spec;
use adam_llm_agent::{StepEvent, StepIcon, StepKind, StepState};
use adam_workspace::devcontainer::{self, LIFECYCLE_TIMEOUT, LifecycleCommand, LifecycleProgram};
use adam_workspace::{EnvError, EnvSession, Program, RepositoryVariables, ReservedVariables};
use tokio::sync::Mutex;

use super::notes::{SetupNote, SetupState};
use super::{ToolEnv, cancelled, run_error};
use crate::mcp_secrets::NEVER_HIDDEN;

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
    /// The variables the file set (`containerEnv`, `remoteEnv`), checked against the reserved
    /// names. `Debug` shows names only.
    pub(crate) variables: RepositoryVariables,
    /// The digest of the file the plan was read from: when the file's digest is another, the file
    /// changed and the plan is read again at the next tool call.
    pub(crate) digest: String,
    /// Where the plan came from.
    pub(crate) origin: PlanOrigin,
}

impl Plan {
    /// The record of this plan in `state`.
    fn note(&self, state: SetupState) -> SetupNote {
        SetupNote {
            image: self.image.clone(),
            dir: self.dir.to_string_lossy().into_owned(),
            file: self.file.clone(),
            digest: self.digest.clone(),
            default_workspace: self.origin == PlanOrigin::DefaultWorkspace,
            state,
        }
    }
}

/// Where a [`Plan`] came from (ADR 0052).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlanOrigin {
    /// The repository's own `devcontainer.json`.
    Devcontainer,
    /// The repository has none and opted in (`.adam/environment.json`): the deployment's `workspace`
    /// image by digest (`RUN_POD_WORKSPACE_IMAGE`, slice 7b). It has no commands and no variables.
    DefaultWorkspace,
}

/// One run's setup.
#[derive(Default)]
pub(crate) struct RunSetup {
    /// What the run chose, once it called the tool.
    pub(crate) plan: Option<Plan>,
    /// The pod [instance](adam_workspace::EnvSession::instance) the plan's commands ran in.
    pub(crate) done: Option<Option<String>>,
    /// The pod instance whose commands began and did not all pass, read from the record after a
    /// restart: that pod may hold what the dead process started, so it is made again.
    pub(crate) unfinished: Option<Option<String>>,
    /// The record was read for this run in this process.
    pub(crate) restored: bool,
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
    /// A pod whose setup the record says began and did not finish (a coder that restarted
    /// mid-setup) is made again first, so the commands never run twice in one pod and never on top
    /// of what the dead process left running. Returns the session to use: the new one in that case.
    ///
    /// # Errors
    ///
    /// A [`ToolError`] naming the failed command when one did not pass: the setup stays undone and
    /// the next call tries again. A record that cannot be written refuses before any command runs.
    pub(crate) async fn ensure_set_up(
        &self,
        ctx: &ToolCtx,
        session: Arc<dyn EnvSession>,
    ) -> Result<Arc<dyn EnvSession>, ToolError> {
        let run = ctx.workspace_run_id().to_string();
        let Some(setup) = self.setups.existing(&run) else {
            return Ok(session);
        };
        let mut setup = setup.lock().await;
        let Some(plan) = setup.plan.clone() else {
            return Ok(session);
        };
        let mut session = session;
        let mut instance = session.instance();
        if setup.done.as_ref() == Some(&instance) {
            return Ok(session);
        }
        if setup.unfinished.as_ref() == Some(&instance) {
            session = self.discard_pod(ctx, &run, &plan).await?;
            instance = session.instance();
        }
        setup.unfinished = None;
        if !plan.commands.is_empty() {
            // Written before the first command: a crash from here on leaves a trace.
            self.record_setup(
                &run,
                Some((
                    &plan,
                    SetupState::Running {
                        instance: instance.clone(),
                    },
                )),
            )
            .await?;
            match self.run_lifecycle(ctx, session.as_ref(), &plan).await {
                Ok(_) => {}
                Err(Failure::Error(e)) => return Err(e),
                Err(Failure::Refused(why)) => {
                    return Err(ToolError::Permanent(format!(
                        "the run's pod was made again and the repository's setup failed in it: {why}\n\
                         Nothing was run in the pod. Fix the command in `{}`, or call \
                         `use_repository_environment` with `off: true` to go back to the deployment's image.",
                        plan.file
                    )));
                }
            }
        }
        setup.done = Some(instance.clone());
        self.record_best_effort(
            &run,
            Some((&plan, SetupState::Done { instance })),
            "the setup passed",
        )
        .await;
        Ok(session)
    }

    /// Write the run's setup record: `None` clears it.
    ///
    /// # Errors
    ///
    /// A transient [`ToolError`] when the notes cannot be written.
    pub(crate) async fn record_setup(
        &self,
        run: &str,
        record: Option<(&Plan, SetupState)>,
    ) -> Result<(), ToolError> {
        let note = record.map(|(plan, state)| plan.note(state));
        self.notes
            .update(run, |notes| notes.setup = note)
            .await
            .map_err(|e| {
                ToolError::Transient(format!(
                    "the run's setup cannot be recorded in its notes ({e}); nothing was run"
                ))
            })
    }

    /// [`record_setup`](Self::record_setup) for a record whose loss only means the setup is done
    /// again after a restart: a failure is logged, not returned.
    async fn record_best_effort(&self, run: &str, record: Option<(&Plan, SetupState)>, what: &str) {
        if let Err(e) = self.record_setup(run, record).await {
            tracing::warn!(run, what, error = %e, "cannot record the setup state; after a restart the setup runs again");
        }
    }

    /// Write the record the run's in-memory setup describes (after a failed move put it back).
    async fn record_of(&self, run: &str, setup: &RunSetup) {
        let record = setup.plan.as_ref().map(|plan| {
            let state = if let Some(instance) = &setup.done {
                SetupState::Done {
                    instance: instance.clone(),
                }
            } else if let Some(instance) = &setup.unfinished {
                SetupState::Running {
                    instance: instance.clone(),
                }
            } else {
                SetupState::Pending
            };
            (plan, state)
        });
        self.record_best_effort(run, record, "the earlier choice is back")
            .await;
    }

    /// Make the run's pod again and set the choice back on it: what a pod that holds what a dead
    /// process started needs. What runs in it ends with it.
    async fn discard_pod(
        &self,
        ctx: &ToolCtx,
        run: &str,
        plan: &Plan,
    ) -> Result<Arc<dyn EnvSession>, ToolError> {
        let stale = super::background::stale_after(self.settings.background_sweep);
        let why = "the run's setup was interrupted by a restart, so its pod is made again; start it again if it is still needed";
        self.commands.stop_run(run, why).await;
        self.commands
            .stop_run_elsewhere(&self.kept, run, why, stale)
            .await;
        let release = self.environment.release(run).await;
        if let Err(e) = release {
            return Err(super::environment_error(&self.redactor, &e));
        }
        // `release` forgets the choice: the plan's image and variables are set again.
        self.environment
            .set_image(run, Some(&plan.image))
            .await
            .map_err(|e| super::environment_error(&self.redactor, &e))?;
        self.environment
            .set_variables(run, Some(&plan.variables))
            .await
            .map_err(|e| super::environment_error(&self.redactor, &e))?;
        self.session_made(ctx).await
    }

    /// Read the run's setup record once per process, and make the run's plan what it says
    /// (`restored`): a coder that restarted knows its runs' choices again. The plan is read again
    /// from the repository's file. When the file's digest is not the recorded one, or the plan no
    /// longer passes the checks, the plan stays a **stub** (the image, no command) whose digest
    /// matches no file, so the changed-file rule ([`apply_changed_file`](Self::apply_changed_file))
    /// decides at the same call: it moves the run to what the file says now, or fails closed.
    ///
    /// # Errors
    ///
    /// A [`ToolError`] when the notes cannot be read, or the environment refuses the image or the
    /// variables.
    pub(crate) async fn restore_setup(
        &self,
        run: &str,
        setup: &mut RunSetup,
    ) -> Result<(), ToolError> {
        if setup.restored {
            return Ok(());
        }
        let notes =
            self.notes.load_shared(run).await.map_err(|e| {
                ToolError::Transient(format!("the run's notes cannot be read ({e})"))
            })?;
        let note = notes.and_then(|notes| notes.setup.clone());
        if setup.plan.is_some() {
            setup.restored = true;
            return Ok(());
        }
        let Some(note) = note else {
            setup.restored = true;
            return Ok(());
        };
        let dir = PathBuf::from(&note.dir);
        if !dir.starts_with(self.workspaces.root()) {
            tracing::warn!(
                run,
                "the run's setup record names a directory outside the workspace root; it is ignored"
            );
            setup.restored = true;
            return Ok(());
        }
        let (plan, whole) = self.plan_from_note(&dir, &note);
        self.environment
            .set_image(run, Some(&plan.image))
            .await
            .map_err(|e| super::environment_error(&self.redactor, &e))?;
        if whole {
            self.environment
                .set_variables(run, Some(&plan.variables))
                .await
                .map_err(|e| super::environment_error(&self.redactor, &e))?;
        }
        match &note.state {
            SetupState::Pending => {}
            SetupState::Running { instance } => setup.unfinished = Some(instance.clone()),
            SetupState::Done { instance } => setup.done = Some(instance.clone()),
        }
        setup.plan = Some(plan);
        setup.restored = true;
        Ok(())
    }

    /// The plan `note` describes, read again from its file, and whether it is the whole plan
    /// (`true`) or a stub of the recorded image (`false`).
    fn plan_from_note(&self, dir: &std::path::Path, note: &SetupNote) -> (Plan, bool) {
        let found = if note.default_workspace {
            devcontainer::workspace_opt_in(dir)
                .ok()
                .flatten()
                .filter(|opt| opt.digest == note.digest)
                .and_then(|opt| self.default_plan(dir, &opt).ok())
        } else {
            devcontainer::read(dir, Some(&note.file))
                .ok()
                .filter(|found| found.digest == note.digest)
                .and_then(|found| self.plan_of(dir, &found).ok())
        };
        // The recorded image is what the pod runs; a plan that reads differently now is not it.
        match found.filter(|plan| plan.image == note.image) {
            Some(plan) => (plan, true),
            None => (
                Plan {
                    image: note.image.clone(),
                    dir: dir.to_owned(),
                    file: note.file.clone(),
                    commands: Vec::new(),
                    variables: RepositoryVariables::none(),
                    digest: format!("restored:{}", note.digest),
                    origin: if note.default_workspace {
                        PlanOrigin::DefaultWorkspace
                    } else {
                        PlanOrigin::Devcontainer
                    },
                },
                false,
            ),
        }
    }

    /// [`restore_setup`](Self::restore_setup) for the run `ctx` serves.
    pub(crate) async fn restore(&self, ctx: &ToolCtx) -> Result<(), ToolError> {
        let run = ctx.workspace_run_id().to_string();
        let setup = self.setups.of(&run);
        let mut setup = setup.lock().await;
        self.restore_setup(&run, &mut setup).await
    }
}

impl ToolEnv {
    /// The variable names a repository may not set for the run pod: what the environment reserves
    /// (its template's own variables, what the run environment reserves, and every name a hook hides),
    /// the secrets the checks hide ([`HIDDEN_FROM_CHECKS`]) and the names the coder's children need
    /// ([`NEVER_HIDDEN`], and `LC_*`).
    pub fn reserved_variables(&self) -> ReservedVariables {
        self.environment.reserved_variables().merged(
            &ReservedVariables::new()
                .with_names(HIDDEN_FROM_CHECKS.iter().copied())
                .with_names(NEVER_HIDDEN.iter().copied())
                .with_prefixes(["LC_"]),
        )
    }

    /// The run's plan from a configuration `found` in the slot `dir`: its image (checked against the
    /// deployment's prefixes), its commands, and its variables, checked against
    /// [`reserved_variables`](Self::reserved_variables). Nothing is touched: every refusal leaves the
    /// run as it was.
    ///
    /// # Errors
    ///
    /// [`EnvError::Refused`] in words: never a value of a variable.
    pub(crate) fn plan_of(
        &self,
        dir: &std::path::Path,
        found: &devcontainer::Devcontainer,
    ) -> Result<Plan, EnvError> {
        let allowed = self
            .environment
            .repository_image_prefixes()
            .unwrap_or_default();
        let image = found.image(allowed)?;
        // The commands and the variables are read before the pod is touched: a hook that is not a
        // command, or a variable that is not allowed, is refused with the run as it was.
        let commands = found.lifecycle()?;
        let variables = found.variables()?;
        variables.check(&self.reserved_variables())?;
        Ok(Plan {
            image,
            dir: dir.to_owned(),
            file: super::repository_file(&found.source),
            commands,
            variables,
            digest: found.digest.clone(),
            origin: PlanOrigin::Devcontainer,
        })
    }

    /// The plan of a repository with no `devcontainer.json` that opted in (`opt_in`): the
    /// deployment's `workspace` image, pinned by digest, with no command and no variable. The image
    /// is the deployment's own, so the repository prefixes do not apply; it is checked again here
    /// (fail closed) because the plan must never name a tag.
    ///
    /// # Errors
    ///
    /// [`EnvError::Refused`] naming `RUN_POD_WORKSPACE_IMAGE` when the deployment pins none, or what
    /// it pins is not an image by digest.
    pub(crate) fn default_plan(
        &self,
        dir: &std::path::Path,
        opt_in: &devcontainer::WorkspaceOptIn,
    ) -> Result<Plan, EnvError> {
        let image = self.environment.workspace_image().ok_or_else(|| {
            EnvError::Refused(format!(
                "`{}` opts this repository in to the default dev container, but this deployment pins \
                 no `workspace` image (RUN_POD_WORKSPACE_IMAGE is not set): the commands run in the \
                 deployment's image. Ask the person who runs this deployment",
                opt_in.source.display()
            ))
        })?;
        devcontainer::check_pinned_image(image).map_err(|why| {
            EnvError::Refused(format!(
                "this deployment's RUN_POD_WORKSPACE_IMAGE {why}; ask the person who runs this deployment"
            ))
        })?;
        Ok(Plan {
            image: image.to_owned(),
            dir: dir.to_owned(),
            file: opt_in.source.to_string_lossy().into_owned(),
            commands: Vec::new(),
            variables: RepositoryVariables::none(),
            digest: opt_in.digest.clone(),
            origin: PlanOrigin::DefaultWorkspace,
        })
    }

    /// Put the run's image and variables back to what `plan` (the run's earlier choice) says, or to
    /// the deployment's when there was none.
    async fn put_back(&self, run: &str, plan: Option<&Plan>) {
        let image = plan.map(|plan| plan.image.as_str());
        if let Err(e) = self.environment.set_image(run, image).await {
            tracing::warn!(run, error = %e, "cannot put the run's image back after a failed setup");
        }
        let variables = plan.map(|plan| &plan.variables);
        if let Err(e) = self.environment.set_variables(run, variables).await {
            tracing::warn!(run, error = %e, "cannot put the run's variables back after a failed setup");
        }
    }

    /// Move the run to `plan`: what runs in the pod that is replaced is stopped, the image and the
    /// variables are recorded, the pod is made **now**, and the plan's commands run in it (unless
    /// the same plan already ran in this very pod). `setup` is the run's, locked by the caller for the
    /// whole call. A failure puts the run's choice back to the earlier plan's.
    pub(crate) async fn switch_to(
        &self,
        ctx: &ToolCtx,
        run: &str,
        plan: Plan,
        setup: &mut RunSetup,
    ) -> Result<Switched, SwitchFailure> {
        let previous = setup.plan.clone();
        let previous_done = setup.done.clone();
        let previous_unfinished = setup.unfinished.clone();

        // The choice is recorded before the pod is touched: a crash from here on finds it.
        self.record_setup(run, Some((&plan, SetupState::Pending)))
            .await
            .map_err(SwitchFailure::Error)?;

        // What runs in the pod that is about to be replaced ends with it; the reason is the true one.
        let stale = super::background::stale_after(self.settings.background_sweep);
        let why = "the run's image changed (use_repository_environment); start it again if it is still needed";
        self.commands.stop_run(run, why).await;
        self.commands
            .stop_run_elsewhere(&self.kept, run, why, stale)
            .await;
        if let Err(e) = self.environment.set_image(run, Some(&plan.image)).await {
            self.record_of(run, setup).await;
            return Err(SwitchFailure::Env(e));
        }
        if let Err(e) = self
            .environment
            .set_variables(run, Some(&plan.variables))
            .await
        {
            self.put_back(run, previous.as_ref()).await;
            self.record_of(run, setup).await;
            return Err(SwitchFailure::Env(e));
        }
        // Make it now: the pull and the start are this call's steps, and a failure is its result.
        let mut session = match self.session_made(ctx).await {
            Ok(session) => session,
            Err(e) => {
                self.record_of(run, setup).await;
                return Err(SwitchFailure::Error(e));
            }
        };
        let mut instance = session.instance();
        // A pod whose earlier setup the record says did not finish may hold what a dead process
        // started: it is made again, so the commands never run on top of it.
        if previous_unfinished.as_ref() == Some(&instance) {
            session = match self.discard_pod(ctx, run, &plan).await {
                Ok(session) => session,
                Err(e) => {
                    self.record_of(run, setup).await;
                    return Err(SwitchFailure::Error(e));
                }
            };
            instance = session.instance();
        }

        // The same plan in the same pod has had its commands run: once per pod.
        let already = previous.as_ref() == Some(&plan)
            && previous_done.as_ref() == Some(&instance)
            && previous_unfinished.is_none();
        let lifecycle = if plan.commands.is_empty() {
            None
        } else if already {
            Some("lifecycle: already run in this pod".to_owned())
        } else {
            let begun = self
                .record_setup(
                    run,
                    Some((
                        &plan,
                        SetupState::Running {
                            instance: instance.clone(),
                        },
                    )),
                )
                .await;
            if let Err(e) = begun {
                self.put_back(run, previous.as_ref()).await;
                self.record_of(run, setup).await;
                return Err(SwitchFailure::Error(e));
            }
            match self.run_lifecycle(ctx, session.as_ref(), &plan).await {
                Ok(ran) => Some(format!("lifecycle:\n{}", ran.lines.join("\n"))),
                Err(failure) => {
                    self.put_back(run, previous.as_ref()).await;
                    // The commands of the previous plan ran in the pod they ran in: that pod is
                    // still this one only when the image did not change.
                    setup.done = previous_done.filter(|done| done == &instance);
                    setup.unfinished = previous_unfinished.filter(|u| u == &instance);
                    let back = match &previous {
                        Some(plan) => format!("`{}`", plan.image),
                        None => "the deployment's image".to_owned(),
                    };
                    setup.plan = previous;
                    self.record_of(run, setup).await;
                    return Err(match failure {
                        Failure::Error(e) => SwitchFailure::Error(e),
                        Failure::Refused(why) => SwitchFailure::Refused { why, back },
                    });
                }
            }
        };
        setup.unfinished = None;
        self.record_best_effort(
            run,
            Some((
                &plan,
                SetupState::Done {
                    instance: instance.clone(),
                },
            )),
            "the setup passed",
        )
        .await;
        setup.plan = Some(plan);
        setup.done = Some(instance);
        Ok(Switched { session, lifecycle })
    }

    /// The run's file changed since its plan was read: read it again and move the run to what it
    /// says now. Called by [`session`](Self::session) at the **next tool call**, never by itself: no
    /// watcher exists, so a changed file does nothing until a tool asks for the run's session.
    ///
    /// `Ok(None)`: the run chose nothing, or the file is as it was. `Ok(Some(session))`: the pod was
    /// replaced and the commands ran in it.
    ///
    /// # Errors
    ///
    /// A [`ToolError`], failing closed, when the file cannot be read now, or it is refused (an image
    /// outside the prefixes, a variable that collides with a reserved one, a hook that is not a
    /// command), or the new setup fails. The pod is **not** replaced then, and the message says how
    /// to go on (fix the file, or `use_repository_environment` with `off: true`).
    pub(crate) async fn apply_changed_file(
        &self,
        ctx: &ToolCtx,
    ) -> Result<Option<Arc<dyn EnvSession>>, ToolError> {
        let run = ctx.workspace_run_id().to_string();
        let Some(setup) = self.setups.existing(&run) else {
            return Ok(None);
        };
        let mut setup = setup.lock().await;
        let Some(old) = setup.plan.clone() else {
            return Ok(None);
        };
        let refused = |why: String| {
            ToolError::Permanent(format!(
                "the repository's `{}` changed and is refused now: {why}\n\
                 The run's pod is as it was. Fix the file, or call `use_repository_environment` \
                 with `off: true` to go back to the deployment's image.",
                old.file
            ))
        };
        let plan = match old.origin {
            PlanOrigin::Devcontainer => {
                let found = match devcontainer::read(&old.dir, Some(&old.file)) {
                    Ok(found) if found.digest == old.digest => return Ok(None),
                    Ok(found) => found,
                    Err(e) => return Err(refused(env_words(&e))),
                };
                self.plan_of(&old.dir, &found)
                    .map_err(|e| refused(env_words(&e)))?
            }
            // The repository had no `devcontainer.json`: one that appeared now wins, and the opt-in
            // file that changed or went is read again.
            PlanOrigin::DefaultWorkspace => {
                let found = devcontainer::find(&old.dir).map_err(|e| refused(env_words(&e)))?;
                if let Some(file) = found {
                    let file = file.to_string_lossy().into_owned();
                    let found = devcontainer::read(&old.dir, Some(&file))
                        .map_err(|e| refused(env_words(&e)))?;
                    self.plan_of(&old.dir, &found)
                        .map_err(|e| refused(env_words(&e)))?
                } else {
                    match devcontainer::workspace_opt_in(&old.dir) {
                        Ok(Some(opt)) if opt.digest == old.digest => return Ok(None),
                        Ok(Some(opt)) => self
                            .default_plan(&old.dir, &opt)
                            .map_err(|e| refused(env_words(&e)))?,
                        Ok(None) => {
                            return Err(refused(
                                "the repository no longer opts in to the default dev container"
                                    .to_owned(),
                            ));
                        }
                        Err(e) => return Err(refused(env_words(&e))),
                    }
                }
            }
        };
        match self.switch_to(ctx, &run, plan, &mut setup).await {
            Ok(switched) => Ok(Some(switched.session)),
            Err(SwitchFailure::Refused { why, back }) => Err(ToolError::Permanent(format!(
                "the repository's `{}` changed and its setup failed in the new pod: {why}\n\
                 The run's image choice is back to {back}; its pod is made again at the next \
                 command, and the changed file is tried again then.",
                old.file
            ))),
            Err(SwitchFailure::Error(e)) => Err(e),
            Err(SwitchFailure::Env(e)) => Err(super::environment_error(&self.redactor, &e)),
        }
    }
}

/// What `switch_to` made.
pub(crate) struct Switched {
    /// The run's session, in the pod that was made.
    pub(crate) session: Arc<dyn EnvSession>,
    /// What the commands did, in words, when there were some.
    pub(crate) lifecycle: Option<String>,
}

/// Why `switch_to` did not move the run.
pub(crate) enum SwitchFailure {
    /// A command failed or the time ran out; the choice is back to `back`.
    Refused {
        /// The command's failure, in words.
        why: String,
        /// The earlier choice, in words.
        back: String,
    },
    /// The run was cancelled or the pod could not be made: the tool's own error.
    Error(ToolError),
    /// The environment refused the image or the variables.
    Env(EnvError),
}

/// A refusal of the environment in words, without a value (no variant carries one).
fn env_words(e: &EnvError) -> String {
    match e {
        EnvError::Refused(reason) => reason.clone(),
        EnvError::Config { file, reason } => format!("{}: {reason}", file.display()),
        other => other.to_string(),
    }
}
