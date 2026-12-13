//! `use_repository_environment { repo?, config?, off? }`: a run pod of the repository's own image.
//!
//! ADR 0052: a run pod may run the image the repository's own `devcontainer.json` names, instead of
//! the deployment's. The tool is **offered** by [`RepositoryEnvironmentSource`] only when it can
//! work: the environment is run pods, the deployment allows at least one image prefix
//! (`RUN_POD_REPOSITORY_IMAGES`), and a writable slot of the run holds a devcontainer configuration.
//! A call when it is withheld is refused with the reason, as the tier's refusals are. It moves the
//! run's pod **now**, so the pull and the start are this call's steps and a failure is this call's
//! result; `off: true` goes back to the deployment's image.
//!
//! A configuration that builds its image (`build.dockerfile`, `features`) or uses Compose is refused
//! in words: this coder runs no container engine, so the repository's CI builds and publishes the
//! image and the file names it in `customizations.adam.image` (or `image`). An image outside the
//! allowed prefixes is refused too. The pod's user, mounts, resources, network and runtime class do
//! not move, and the keys that ask for them are listed in the result as ignored.
//!
//! The choice is the conversation's while the pod exists: the pod's
//! `adam.vymalo.com/repository-image` annotation records it, and the coder keeps it in memory across
//! an idle sweep, so a restarted coder reads it back from the pod, and from the setup record in the
//! run's notes (`lifecycle`: the plan, and how far its setup got). It is **not** in the run's
//! metadata: a pod the idle sweep deleted before a restart, or a new run of the conversation, starts
//! again on the deployment's image. `off: true` is the way back; a run whose file is gone has the
//! tool withheld, so it keeps its image until it ends. The result names the digest the node pulled
//! (`digest:`), read from the run container's status, or says the node reported none.
//!
//! A repository with **no** devcontainer configuration may opt in to the deployment's default dev
//! container (ADR 0052 slice 7b): the file `.adam/environment.json` holds `{"workspace": true}`, and
//! the run then gets the `workspace` image the deployment pins by digest
//! (`RUN_POD_WORKSPACE_IMAGE`), with no lifecycle command and no variable. A repository's own
//! `devcontainer.json` always wins; with no opt-in nothing here changes. A repository that opted in
//! on a deployment that pins no image is refused, naming the variable.
//!
//! The configuration's `onCreateCommand`, `postCreateCommand` and `postStartCommand` run in the new
//! pod, once per pod and again when the idle sweep makes the pod again (the `lifecycle` module); a
//! failure refuses the call and puts the image choice back.
//!
//! The file's `containerEnv` and `remoteEnv` become variables of the run pod
//! ([`Environment::set_variables`](adam_workspace::Environment::set_variables)), so every command of
//! the run sees them. A repository may add variables, never replace one: a name the pod template or
//! the coder sets, a secret's name, or one the run environment reserves
//! ([`ToolEnv::reserved_variables`]) refuses the **whole set**, by name and never a value, before
//! the pod is touched. The pod records the names and a digest in annotations, no value; the result
//! lists the names.
//!
//! A file that changed since the run chose it takes effect at the **next tool call** that needs the
//! run's session (`ToolEnv::session`), never by itself: the plan is read again, the pod is
//! replaced and the commands run in the new one.

use std::sync::Arc;
use std::time::Duration;

use adam::prelude::*;
use adam_llm_agent::{Declared, Listing, SourceCtx, ToolNote, ToolSource, Withheld};
use adam_model::ToolSpec;
use adam_workspace::EnvError;
use adam_workspace::devcontainer;
use serde_json::Value;

use super::lifecycle::{RunSetup, SwitchFailure};
use super::{Outcome, ToolEnv, cancelled, environment_error};

/// The name of the tool that moves a run to its repository's image.
pub const USE_REPOSITORY_ENVIRONMENT: &str = "use_repository_environment";

/// The tool's description, for the model.
const USE_REPOSITORY_ENVIRONMENT_DESCRIPTION: &str = "Run this run's commands in the image the \
     repository's own devcontainer configuration names, instead of the deployment's image. Offered \
     only when the repository has a devcontainer configuration and this deployment allows repository \
     images, or when the repository has none, opted in (`.adam/environment.json`) and this deployment \
     pins a default image (then no command runs). It makes the run's pod now (pulling the image can take minutes) and runs the \
     configuration's `onCreateCommand`, `postCreateCommand` and `postStartCommand` in it (10 minutes \
     in all; a failure refuses the call and keeps the previous choice). A configuration that only builds its image (`build.dockerfile`, `features`) or uses \
     Compose is refused: the repository's CI must publish one image and name it. `off: true` goes \
     back to the deployment's image. Use it when the repository's checks need tools the deployment's \
     image does not have, and say so to the person.";

/// What the writable slots of a run offer.
#[derive(Default)]
struct Offers {
    /// A slot holds a devcontainer configuration.
    file: bool,
    /// A slot holds none and has `.adam/environment.json`.
    opted_in: bool,
}

/// The tool's schema, offered by [`RepositoryEnvironmentSource`].
pub fn use_repository_environment_spec() -> ToolSpec {
    ToolSpec {
        name: USE_REPOSITORY_ENVIRONMENT.to_owned(),
        description: USE_REPOSITORY_ENVIRONMENT_DESCRIPTION.to_owned(),
        parameters: serde_json::json!({
            "type": "object",
            "properties": {
                "repo": {
                    "type": "string",
                    "description": "The slot whose configuration to use: its name, or the repository's address. Leave out when the run has one writable slot with a configuration."
                },
                "config": {
                    "type": "string",
                    "description": "The configuration to use when the slot has several: `.devcontainer/devcontainer.json`, `.devcontainer.json`, or `.devcontainer/<folder>/devcontainer.json`."
                },
                "off": {
                    "type": "boolean",
                    "description": "true to go back to the deployment's image, and run no repository's configuration."
                }
            }
        }),
    }
}

/// Run the tool: `off` clears the choice, else the slot's configuration chooses the image, which is
/// checked against the deployment's prefixes, recorded for the run, and made into a pod **now**.
pub async fn use_repository_environment(
    env: &ToolEnv,
    ctx: &ToolCtx,
    repo: Option<&str>,
    config: Option<&str>,
    off: bool,
) -> Outcome {
    if ctx.is_cancelled() {
        return Err(cancelled("the run's environment was not changed"));
    }
    // The environment session and the image belong to the workspace the run reads (ADR 0045
    // slice 7), which a helper inherits from the task it serves.
    let run = ctx.workspace_run_id().to_string();
    if off {
        // The pod is made again on the deployment's image: what runs in it ends with it.
        let stale = super::background::stale_after(env.settings.background_sweep);
        let why = "the run went back to the deployment's image (use_repository_environment); start it again if it is still needed";
        env.commands.stop_run(&run, why).await;
        env.commands
            .stop_run_elsewhere(&env.kept, &run, why, stale)
            .await;
        // Nothing of the repository's runs in the deployment's image: its setup record goes, so a
        // restarted coder does not bring it back.
        env.record_setup(&run, None).await?;
        if let Err(e) = env.environment.set_image(&run, None).await {
            return refusal(env, e);
        }
        *env.setups.of(&run).lock().await = RunSetup {
            restored: true,
            ..RunSetup::default()
        };
        if let Err(e) = env.environment.set_variables(&run, None).await {
            return refusal(env, e);
        }
        let session = env.session(ctx).await?;
        return Ok(ToolOutput::text(format!(
            "The run's commands run in the deployment's image again: {}.",
            session.describe().summary
        )));
    }
    let slot = match env.slot_to_write(ctx, repo).await {
        Ok(slot) => slot,
        Err(outcome) => return outcome,
    };
    let chosen = match choose(slot.path(), config) {
        Ok(chosen) => chosen,
        Err(e) => return refusal(env, e),
    };
    let plan = match &chosen {
        Chosen::File(found) => env.plan_of(slot.path(), found),
        Chosen::Default(opt_in) => env.default_plan(slot.path(), opt_in),
    };
    let plan = match plan {
        Ok(plan) => plan,
        Err(e) => return refusal(env, e),
    };
    let image = plan.image.clone();
    let names = plan.variables.names().join(", ");
    let file = plan.file.clone();
    let counted = plan.variables.len();
    // The run's setup is held for the whole call, so that a tool that finds the pod made again
    // waits for this call's commands and does not run them a second time.
    let setup = env.setups.of(&run);
    let mut setup = setup.lock().await;
    // After a restart the run's earlier choice and setup are read back first, so that the same plan
    // in the same pod is not set up twice and a half-set-up pod is not built on.
    env.restore_setup(&run, &mut setup).await?;
    let switched = match env.switch_to(ctx, &run, plan, &mut setup).await {
        Ok(switched) => switched,
        Err(SwitchFailure::Env(e)) => return refusal(env, e),
        Err(SwitchFailure::Error(e)) => return Err(e),
        Err(SwitchFailure::Refused { why, back }) => {
            return Ok(ToolOutput::error(format!(
                "The repository's setup failed, so the run's environment is not changed: {why}\n\
                 The run's image choice is back to {back}; its pod is made again at the next \
                 command. Fix the command in `{file}` and call this tool again, or leave the \
                 repository's environment alone."
            )));
        }
    };
    let summary = switched.session.describe().summary;
    // The tag is what the file asked for; the digest is what the node pulled, so the person can tell
    // which bytes ran. A node that reports none is said so, never filled in.
    let digest = switched
        .session
        .image_digest()
        .unwrap_or_else(|| "not reported by the node".to_owned());

    let mut text = format!(
        "The run's commands now run in {}.\nimage: {image}\ndigest: {digest}\nfile: {file}\n{summary}",
        match chosen {
            Chosen::File(_) => "the repository's image",
            Chosen::Default(_) => "the deployment's default dev container (the `workspace` image)",
        }
    );
    // The names, never the values: what the pod was given is what the repository said, and a value
    // may be a secret of the repository's own.
    if counted > 0 {
        text.push_str(&format!(
            "\nvariables set from the file (names only): {names}"
        ));
    }
    if let Some(lifecycle) = switched.lifecycle {
        text.push('\n');
        text.push_str(&lifecycle);
    }
    let ignored = match &chosen {
        Chosen::File(found) => found.ignored(),
        Chosen::Default(_) => Vec::new(),
    };
    if !ignored.is_empty() {
        text.push_str(&format!(
            "\nignored (the pod is the deployment's: its user, mounts, resources, network and \
             runtime class do not move, and this tool runs only `onCreateCommand`, \
             `postCreateCommand` and `postStartCommand`): {}",
            ignored.join(", ")
        ));
    }
    Ok(ToolOutput::text(text))
}

/// What a slot offers the run: its own devcontainer configuration, or the opt-in to the default.
enum Chosen {
    /// The repository's `devcontainer.json`: it always wins.
    File(devcontainer::Devcontainer),
    /// The repository has none and opted in to the deployment's `workspace` image.
    Default(devcontainer::WorkspaceOptIn),
}

/// The slot's configuration, or, when it has none and `config` names none, its opt-in to the default
/// dev container. No opt-in is the same refusal as before: the slot has no configuration.
fn choose(dir: &std::path::Path, config: Option<&str>) -> Result<Chosen, EnvError> {
    if config.is_none()
        && devcontainer::find(dir)?.is_none()
        && let Some(opt_in) = devcontainer::workspace_opt_in(dir)?
    {
        return Ok(Chosen::Default(opt_in));
    }
    devcontainer::read(dir, config).map(Chosen::File)
}

/// A refusal the model can act on is a **result** (the file's words, the prefixes); anything else is
/// the environment's error, which may be worth retrying.
fn refusal(env: &ToolEnv, e: EnvError) -> Outcome {
    match e {
        EnvError::Refused(reason) => Ok(ToolOutput::error(reason)),
        EnvError::Config { file, reason } => {
            Ok(ToolOutput::error(format!("{}: {reason}", file.display())))
        }
        other => Err(environment_error(&env.redactor, &other)),
    }
}

/// Offers `use_repository_environment` only when it can work (ADR 0052 decision 4): the run's
/// commands run in run pods, the deployment allows at least one repository image prefix, and a
/// writable slot of the run holds a devcontainer configuration. It withholds the tool otherwise,
/// with the reason, and refuses a call to it.
///
/// The tool is a source's, not one of [`coder_tools`](super::coder_tools): it comes and goes with
/// the run's slots and the deployment, which are read again at each model turn.
pub struct RepositoryEnvironmentSource {
    env: Arc<ToolEnv>,
}

impl RepositoryEnvironmentSource {
    /// The source for the runs of `env`.
    pub fn new(env: Arc<ToolEnv>) -> Self {
        Self { env }
    }

    /// Why the tool cannot work here, or `None` when it can.
    fn unavailable(&self) -> Option<String> {
        match self.env.environment.repository_image_prefixes() {
            None => Some(
                "this deployment runs the commands of a run in the coder's own container, not in a \
                 run pod, so there is no run pod image to move"
                    .to_owned(),
            ),
            Some([]) if self.env.environment.workspace_image().is_none() => Some(
                "this deployment allows no repository image (RUN_POD_REPOSITORY_IMAGES is empty): \
                 the commands run in the deployment's image"
                    .to_owned(),
            ),
            Some(_) => None,
        }
    }

    /// What the writable slots of the root run offer: whether one holds a devcontainer
    /// configuration, and whether one has none and opted in to the default dev container (a file
    /// that cannot be read counts, so that a call says why).
    async fn offers(&self, ctx: &SourceCtx) -> Offers {
        let run = ctx.workspace_run_id().to_string();
        let mut offers = Offers::default();
        let Ok(workspace) = self.env.workspaces.run(&run) else {
            return offers;
        };
        let Ok(slots) = workspace.slots().await else {
            return offers;
        };
        for slot in slots.iter().filter(|slot| slot.writable()) {
            if devcontainer::find(slot.path()).ok().flatten().is_some() {
                offers.file = true;
            } else if !matches!(devcontainer::workspace_opt_in(slot.path()), Ok(None)) {
                offers.opted_in = true;
            }
        }
        offers
    }

    /// The reason to withhold the tool, or `None` when it is offered.
    async fn withheld(&self, ctx: &SourceCtx) -> Option<String> {
        // Run pods are needed whatever the slots offer; the other reasons come after them, so that an
        // opt-in on a deployment that allows no repository image still names its own key.
        if self.env.environment.repository_image_prefixes().is_none() {
            return self.unavailable();
        }
        let offers = self.offers(ctx).await;
        let prefixes_allowed = self
            .env
            .environment
            .repository_image_prefixes()
            .is_some_and(|prefixes| !prefixes.is_empty());
        let pinned = self.env.environment.workspace_image().is_some();
        // A repository's own file needs an allowed prefix; the default dev container needs the pin.
        if (offers.file && prefixes_allowed) || (offers.opted_in && pinned) {
            return None;
        }
        if offers.opted_in && !offers.file {
            return Some(
                "this repository opts in to the default dev container (`.adam/environment.json`), \
                 but this deployment pins no `workspace` image (RUN_POD_WORKSPACE_IMAGE is not set): \
                 the commands run in the deployment's image"
                    .to_owned(),
            );
        }
        if !prefixes_allowed {
            return Some(
                "this deployment allows no repository image (RUN_POD_REPOSITORY_IMAGES is empty): \
                 the commands run in the deployment's image"
                    .to_owned(),
            );
        }
        Some(
            "no writable slot of this run has a devcontainer configuration (`.devcontainer/devcontainer.json`, \
             `.devcontainer.json`, or `.devcontainer/<folder>/devcontainer.json`), so there is no \
             image of a repository's to use"
                .to_owned(),
        )
    }

    /// How long a call may run: the environment is made ready (`RUN_POD_WAIT_SECS` plus
    /// `RUN_POD_READY_TIMEOUT_SECS`, which includes the pull) and the pod is asked for, then the
    /// margin of every tool's own limit.
    fn call_limit(&self) -> Duration {
        self.env.settings.environment_start + Duration::from_secs(30)
    }
}

#[async_trait::async_trait]
impl ToolSource for RepositoryEnvironmentSource {
    async fn specs(&self, ctx: &SourceCtx) -> Vec<ToolSpec> {
        match self.withheld(ctx).await {
            Some(_) => Vec::new(),
            None => vec![use_repository_environment_spec()],
        }
    }

    /// The one tool this source can offer, whether or not this turn withholds it: the set is what a
    /// session's `tools` and `deny_tools` are checked against, and the withholding of a turn says
    /// nothing about the names (ADR 0054 decision 4). A deployment that can never offer it — no run
    /// pods, or no repository image allowed — declares nothing, so a `tools:` entry naming it is
    /// refused instead of being silently ignored.
    fn declared(&self) -> Declared {
        if self.unavailable().is_some() {
            return Declared::All(Vec::new());
        }
        Declared::All(vec![USE_REPOSITORY_ENVIRONMENT.to_owned()])
    }

    async fn listing(&self, ctx: &SourceCtx) -> Listing {
        let specs = self.specs(ctx).await;
        if specs.is_empty() {
            return Listing::default();
        }
        Listing::new(specs).with_note(
            ToolNote::new(USE_REPOSITORY_ENVIRONMENT)
                .with_label("Use the repository's environment")
                .with_timeout(self.call_limit()),
        )
    }

    async fn withhold(&self, ctx: &SourceCtx, tools: &[&str]) -> Vec<Withheld> {
        if !tools.contains(&USE_REPOSITORY_ENVIRONMENT) {
            return Vec::new();
        }
        self.withheld(ctx)
            .await
            .map(|reason| vec![Withheld::new(USE_REPOSITORY_ENVIRONMENT, reason)])
            .unwrap_or_default()
    }

    async fn call(
        &self,
        ctx: &ToolCtx,
        name: &str,
        args: Value,
    ) -> Option<Result<ToolOutput, ToolError>> {
        if name != USE_REPOSITORY_ENVIRONMENT {
            return None;
        }
        let Some(args) = args.as_object() else {
            return Some(Ok(ToolOutput::error("the arguments must be an object")));
        };
        let text = |key: &str| match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(value)) => Ok(super::non_empty(value)),
            Some(_) => Err(format!("`{key}` must be a string")),
        };
        let (repo, config) = match (text("repo"), text("config")) {
            (Ok(repo), Ok(config)) => (repo, config),
            (Err(said), _) | (_, Err(said)) => return Some(Ok(ToolOutput::error(said))),
        };
        let off = match args.get("off") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(off)) => *off,
            Some(_) => return Some(Ok(ToolOutput::error("`off` must be true or false"))),
        };
        Some(use_repository_environment(&self.env, ctx, repo, config, off).await)
    }
}
