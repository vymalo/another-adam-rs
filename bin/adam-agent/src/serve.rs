//! The agent as one process: [`serve`] reads the folder, assembles the agent (for the roles that
//! run workers: the model and the MCP servers) and hands it to [`adam_service::serve`], which
//! connects Postgres and runs the halves the `ROLE` asks for until told to stop.
//!
//! The sequence and the lifecycle are in the [README](https://github.com/vymalo/another-adam-rs/blob/main/bin/adam-agent/docs/process.md).
//!
//! Everything that can be wrong with the files is found before anything connects to Postgres:
//! a mistake in them stops the process with every diagnostic, whether or not the database is up.

use std::future::Future;

use adam::AgentDef;
use adam_llm_agent::{HookSet, ModelParking};
use secrecy::ExposeSecret as _;

use crate::agent::{WorkerParts, agents, card_of_folder};
use crate::config::{Config, SiMemoryStore, WorkerConfig};
use crate::error::AgentError;
use crate::folder;
use crate::redact;

/// Run the agent until `shutdown` resolves (SIGTERM in the binary).
///
/// Which components run depends on the role; see [`adam_service::serve`]. On shutdown the server
/// stops taking connections, and the workers finish and commit the steps they are in before this
/// returns.
///
/// # Errors
///
/// [`AgentError`]: the folder (`ADAM_AGENT_DIR`) cannot be read, an MCP server of its `mcp.json`
/// cannot be connected, the files and the code disagree, or the service cannot start or stops
/// unexpectedly (Postgres, the listen address, a component). Each error says which step failed
/// and never contains a credential.
pub async fn serve(
    config: Config,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<(), AgentError> {
    // The files first, for every role and before anything connects.
    let mut folder = folder::load(&config.agent_dir)?;
    // The process's own leaf (ADR 0109): asked for at once, so it is there by the first run; the model
    // client signs with it and `/readyz` follows it.
    let signing = adam_service::Signing::start(&config.service.leaf)?;
    folder::log(&folder);

    // The extra MCP servers `ADAM_EXTRA_MCP_FILE` names are added to the folder's own, by the
    // roles that connect servers; a name the folder has is refused.
    if let Some(file) = config
        .worker
        .as_ref()
        .and_then(|worker| worker.extra_mcp_file.as_ref())
    {
        let (def, warnings) = folder
            .def
            .clone()
            .with_extra_mcp_file(file)
            .map_err(|e| AgentError::ExtraMcp(Box::new(e)))?;
        for warning in &warnings {
            tracing::warn!(warning = %warning, "a warning while adding the extra MCP servers");
        }
        tracing::info!(file = %file.display(), "extra MCP servers added to the folder's own");
        folder.def = def;
    }
    // The deployment's session limits for every role (SESSION_*); the root's file may only lower them.
    // `MAX_PARALLEL_TOOL_CALLS` too, so a control plane, which binds no agent, holds a person's
    // `start.config` to the bounds a worker's session tools use (ADR 0054 decision 2).
    folder.def = folder
        .def
        .session_limits(config.service.sessions.limits)
        .session_max_parallel(config.service.sessions.max_parallel_tool_calls);
    if !folder.def.manifest().subagents.is_empty() {
        let limits = folder.def.effective_session_limits();
        tracing::info!(
            max_open = limits.max_open(),
            max_working = limits.max_working(),
            max_rounds = limits.max_rounds(),
            idle_days = config.service.sessions.idle_ttl.as_secs() / 86_400,
            "session limits"
        );
    }
    let mut memories = None;
    if config.worker.is_some() {
        // A remote subagent that lists the compact signed wire is called on it with the process's own leaf, passing on the
        // person's envelope the run kept (ADR 0108, ADR 0110 decision 3). A process with no leaf calls as before.
        let def = match &signing {
            Some(signing) => folder.def.remote_leaf(signing.holder().clone()),
            None => folder.def,
        };
        let workers = for_workers(def, &config)
            .await
            .map_err(AgentError::Memory)?;
        folder.def = workers.def;
        memories = workers.memories;
    }
    let agent_name = folder.def.name().to_owned();
    let named_vars = folder.def.mcp_env_references();

    // The card of the files this process runs, for the roles that serve A2A.
    let card = config
        .service
        .public_url
        .as_ref()
        .map(|url| card_of_folder(&folder, url))
        .transpose()?;

    // Only a role that runs workers builds the model client and connects the MCP servers.
    let parts = match (&config.worker, &config.service.worker) {
        (Some(worker), Some(settings)) => Some(WorkerParts {
            // The deployment's hook programs that apply to the agent this process serves (ADR
            // 0050, slice P2b), started with the workers' parts: one that cannot start stops the
            // process (exit 78), as an unreadable key file does, and it happens before the model
            // client is built or any MCP server connects (the memory's folder is opened earlier,
            // by `for_workers`). The assembly gives the set to the root and its subagents.
            hooks: hooks_of(&config, folder.def.name())?,
            approval_tools: worker.approval_tools.clone(),
            model: worker
                .model
                .clone()
                .with_signing(signing.clone())
                .client()
                .map_err(AgentError::Model)?,
            alias: &worker.model.alias,
            profiles: worker.model.profiles.clone(),
            // The requests to the thread tools carry the leaf's `Request-Signature` beside the grant's token (ADR 0108): the
            // orchestration layer's agents' listener may check which agent calls. A process with no leaf signs nothing.
            mcp: match &signing {
                Some(signing) => worker.mcp.policy().thread_tools_signer(std::sync::Arc::new(
                    adam_service::LeafRequestSigner::new(signing.clone()),
                )),
                None => worker.mcp.policy(),
            },
            options: settings.options(),
            // What a call was given and what it answered go into its step: the secrets of this
            // process (the configuration's and the environment's) are scrubbed from both.
            step_io: redact::step_io_named(&config, redact::process_vars(), &named_vars),
            max_parallel: settings.max_parallel_tool_calls,
            // A refused model call parks the run (ADR 0067); behind the injector or a gateway that
            // checks the process's own leaf, so does a gateway that cannot be reached.
            parking: ModelParking::new(worker.model.park_limit)
                .when_unreachable(worker.model.parks_when_unreachable()),
            switch_confirm: worker.model.switch_confirm,
            urgency: worker.model.urgency,
            // The number the card is served under: the folder's `limits.max_inline_upload_bytes`,
            // else `UPLOADS_INLINE_MAX_BYTES`, else 10 MiB.
            inline_upload_threshold: adam_service::inline_upload_threshold(
                folder
                    .def
                    .manifest()
                    .frontmatter
                    .limits
                    .as_ref()
                    .and_then(|limits| limits.max_inline_upload_bytes),
                config.service.uploads_inline_max_bytes,
            ),
            max_access_tier: config.max_access_tier,
            // One admission per process (ADR 0065), from the deployment's ceilings: the pools the agent
            // asks and `resources/v1` reports (ADR 0117).
            admission: Some(std::sync::Arc::new(
                adam_admission_local::LocalAdmission::new(settings.budget()),
            )),
        }),
        _ => None,
    };

    // Where this agent's commands run, for its card (`usage/v1`): it has no command tool of its
    // own, so only a `command` MCP server the deployment allows or a hook program starts one, in
    // this container. A control plane reads neither setting and declares nothing.
    let sandbox = config.worker.as_ref().zip(parts.as_ref()).map(|(w, p)| {
        if w.mcp.allow_stdio || !p.hooks.is_empty() {
            adam_a2a::SandboxDeclaration::Local
        } else {
            adam_a2a::SandboxDeclaration::None
        }
    });
    let card = card.map(|card| match sandbox {
        Some(sandbox) => card.declare_sandbox(sandbox),
        None => card,
    });

    // The evidence of the L2 lessons, opened once: the promotion pass files it, and a person's forget
    // (`memory/v1`) must remove it from the same store.
    let evidence = match (&config.worker, &memories) {
        (Some(worker), Some(memories))
            if worker.promotion.is_some() || config.service.a2a.memory =>
        {
            adam_service::promotion_evidence(
                worker.memory.as_ref(),
                adam_memory::MemoryScope::new(&agent_name),
                adam_memory::EvidenceSettings::new(memories.lesson_settings.scrubber.clone()),
            )
            .await
        }
        _ => None,
    };
    let catalog = match (&config.worker, &memories) {
        (Some(worker), Some(memories)) if config.service.a2a.memory => {
            adam_service::memory_catalog(
                &agent_name,
                adam_service::MemoryStores {
                    l1: Some(memories.l1.clone()),
                    l2_named: worker.memory.is_some(),
                    l2: memories.l2.clone(),
                    evidence: evidence.clone(),
                },
            )
        }
        _ => None,
    };

    // The promotion pass, when the deployment switched it on (ADR 0096): built from this process's
    // L1 and L2 and the model its reviewer asks, before `parts` is spent by the assembly.
    let promotion = match (&config.worker, &parts, memories) {
        (Some(worker), Some(parts), Some(memories)) => promotion_of(
            worker,
            &agent_name,
            config.service.person.is_on(),
            memories,
            evidence,
            &parts.model,
            parts.alias,
        )?,
        (Some(worker), _, None) if worker.promotion.is_some() => {
            tracing::error!(
                "MEMORY_PROMOTION is on but this process holds no L1, so the promotion pass is not scheduled"
            );
            None
        }
        _ => None,
    };
    // `access-tier/v1`: every role that serves A2A declares the tiers up to the cap and refuses a
    // higher one (the card lists the entry when `serve` is given them); the workers' agents keep to
    // the tier of the message (`WorkerParts::max_access_tier`).
    let agents = agents(folder.def, card, parts)
        .await?
        .access_tiers(adam_a2a::AccessTiers::up_to(
            config.max_access_tier,
            crate::config::DEFAULT_ACCESS_TIER,
        ))
        .signing(signing)
        .memory(catalog);
    let agents = match promotion {
        Some(run) => adam_service::with_promotion(agents, run),
        None => agents,
    };
    adam_service::serve(&config.service, agents, shutdown).await?;
    Ok(())
}

/// The promotion pass `worker.promotion` asks for, over this process's stores and the model its
/// reviewer asks (ADR 0096). `None` when the deployment did not switch it on, and, with one error
/// line, when it did and the L2 could not be reached at start (a restart schedules it).
/// `per_person`: over each verified person's memory by itself. `evidence` is the store `MEMORY_URL`
/// names, so the evidence of several processes can agree on a candidate; with none that is reachable
/// it stays in this process.
fn promotion_of(
    worker: &crate::config::WorkerConfig,
    name: &str,
    per_person: bool,
    memories: Memories,
    evidence: Option<adam_memory::DynEvidenceScopes>,
    model: &adam_model::DynModel,
    alias: &str,
) -> Result<Option<adam_service::PromotionRun>, AgentError> {
    let Some(settings) = &worker.promotion else {
        return Ok(None);
    };
    let Some(l2) = memories.l2 else {
        tracing::error!(
            "MEMORY_PROMOTION is on but the L2 memory could not be reached at start, so the promotion pass is not scheduled"
        );
        return Ok(None);
    };
    // The judge: the model of its own the deployment configured for it, else the deployment's.
    let (model, alias) =
        adam_service::reviewer_model(worker.promotion_reviewer.as_ref(), model, alias)
            .map_err(AgentError::Model)?;
    let held_by = if evidence.is_some() {
        "the L2 store"
    } else {
        "this process alone"
    };
    let pass = adam_memory_a2a::build_pass(
        settings,
        adam_memory_a2a::PassParts {
            l1: memories.l1,
            over: adam_memory_a2a::PassOver::of_agent(name, per_person),
            l2,
            lesson_settings: memories.lesson_settings,
            evidence,
            reviewer: std::sync::Arc::new(adam_llm_agent::ModelReviewer::new(model, alias)),
        },
    )
    .map_err(AgentError::Promotion)?;
    tracing::info!(
        schedule = %settings.schedule,
        mode = ?settings.mode,
        evidence = held_by,
        "the promotion pass is on"
    );
    Ok(Some(adam_service::PromotionRun {
        pass,
        schedule: settings.schedule.clone(),
        audience: name.to_owned(),
        timeout: settings.timeout,
    }))
}

/// The deployment's hook programs that apply to the agent `agent` (ADR 0050, slice P2b): a
/// [`HookSet`] of the programs started, scrubbed with this process's own secrets. Empty when
/// `ADAM_HOOKS_FILE` is unset, so a deployment without one behaves as it did before.
///
/// # Errors
///
/// [`AgentError::Hooks`] for the first program that cannot start (exit 78): a deployment that
/// declared a program and cannot run it does not serve.
fn hooks_of(config: &Config, agent: &str) -> Result<HookSet, AgentError> {
    let secrets = redact::secret_values(config, redact::process_vars());
    config
        .service
        .hooks
        .hook_set_for(agent, move |text: &str| redact::scrub(&secrets, text))
        .map_err(AgentError::Hooks)
}

/// The definition the workers bind: what the deployment decides of the folder's remote subagents
/// applied, which is whether one may be at plain `http` on another machine (a service of the same
/// cluster: `A2A_ALLOW_INSECURE_REMOTES`).
async fn for_workers(def: AgentDef, config: &Config) -> Result<Workers, adam_memory::MemoryError> {
    for_workers_in(def, config, &|name| std::env::var(name).ok()).await
}

/// What [`for_workers`] made: the definition, and the stores the promotion pass reads and writes
/// (ADR 0096), which the definition's handle holds only as the two tools.
struct Workers {
    def: AgentDef,
    /// `None` when the run holds no L1: memory off, or a folder that did not open.
    memories: Option<Memories>,
}

impl Workers {
    fn without_memory(def: AgentDef) -> Self {
        Self {
            def,
            memories: None,
        }
    }
}

/// This process's L1 and, when `MEMORY_URL` named one that connected, its L2.
struct Memories {
    l1: adam_memory::DynSiMemory,
    l2: Option<adam_memory::DynMemoryScopes>,
    lesson_settings: adam_memory::LessonSettings,
}

/// [`for_workers`] with the environment `env` (`STATE_DIRECTORY`, `XDG_STATE_HOME`) that decides
/// where L1 lives when `SI_MEMORY_DIR` is unset, so a test never reads the process's own.
async fn for_workers_in(
    def: AgentDef,
    config: &Config,
    env: &impl Fn(&str) -> Option<String>,
) -> Result<Workers, adam_memory::MemoryError> {
    let Some(worker) = &config.worker else {
        return Ok(Workers::without_memory(def));
    };
    let def = def
        .allow_insecure_remotes(worker.allow_insecure_remotes)
        .si_memory_ceiling(worker.si_memory);
    // The memory is the deployment's L1 (ADR 0081 decision 2): on by default, in the folder the
    // deployment names or else the state directory's own. A ceiling of `off` or a folder whose
    // `si_memory:` key is `off` (a chat agent's) means the run holds none and is offered neither
    // tool, and no directory is created.
    if !def.si_memory().is_on() {
        return Ok(Workers::without_memory(def));
    }
    let secrets = crate::redact::secret_values(config, crate::redact::process_vars());
    let scrub = {
        let secrets = secrets.clone();
        adam_memory::Scrubber::new(move |text: &str| crate::redact::scrub(&secrets, text))
    };
    let settings = adam_memory::Settings::new(scrub);
    let l1 = match worker.si_memory_store {
        SiMemoryStore::Folder => folder_l1(worker, &config.agent_dir, env, settings)?,
        SiMemoryStore::Database => database_l1(config, settings).await,
    };
    let Some(l1) = l1 else {
        return Ok(Workers::without_memory(def));
    };
    // One L1 holds every run's memory: `memory_scopes_of` says whose part of it a run works in,
    // the verified person's or, where no person is verified, the calling server's.
    let name = def.name().to_owned();
    let handle = adam_llm_agent::SiMemoryHandle::new(
        l1.clone(),
        adam_service::memory_scopes_of(config.service.person.is_on(), &name),
    );
    // The deployment's L2, when `MEMORY_URL` names one: the run's own lessons come back from
    // `si_recall` after the L1 problems. A store that cannot be reached is a warning, not a
    // refusal to serve (ADR 0081 decision 12).
    let lesson_settings =
        adam_memory::LessonSettings::new(adam_memory::Scrubber::new(move |text: &str| {
            crate::redact::scrub(&secrets, text)
        }));
    let l2: Option<adam_memory::DynMemoryScopes> = match &worker.memory {
        None => None,
        Some(crate::config::MemoryStore::Postgres(url)) => {
            match adam_store_postgres::PgMemory::connect(
                url,
                lesson_settings.clone(),
                adam_memory::MemoryScope::new(name.clone()),
            )
            .await
            {
                // The table is schema version 10 of the run store's database; a deployment that
                // shares that database has it already. `migrate` is idempotent and takes the same
                // advisory lock, so a process that serves memory alone can create it here.
                Ok(l2) => match l2.migrate().await {
                    Ok(()) => Some(std::sync::Arc::new(l2)),
                    Err(error) => {
                        tracing::warn!(%error, "the L2 memory table cannot be created; runs read L1 alone");
                        None
                    }
                },
                Err(error) => {
                    tracing::warn!(%error, "the L2 memory cannot be reached; runs read L1 alone");
                    None
                }
            }
        }
        Some(crate::config::MemoryStore::Mongo(url)) => {
            match adam_store_mongodb::memory::MongoMemory::connect(
                url,
                MEMORY_DATABASE,
                lesson_settings.clone(),
                adam_memory::MemoryScope::new(name.clone()),
            )
            .await
            {
                Ok(l2) => Some(std::sync::Arc::new(l2)),
                Err(error) => {
                    tracing::warn!(%error, "the L2 memory cannot be reached; runs read L1 alone");
                    None
                }
            }
        }
        Some(crate::config::MemoryStore::Redis(url)) => {
            redis_l2(url, lesson_settings.clone(), &name)
                .map(|l2| std::sync::Arc::new(l2) as adam_memory::DynMemoryScopes)
        }
    };
    let handle = match &l2 {
        Some(l2) => handle.with_l2(l2.clone()),
        None => handle,
    };
    tracing::info!(store = ?worker.si_memory_store, l2 = l2.is_some(), "the self-improvement memory (L1) is on");
    Ok(Workers {
        def: def.si_memory_handle(handle),
        memories: Some(Memories {
            l1,
            l2,
            lesson_settings,
        }),
    })
}

/// The L1 folder. `None` when it cannot be opened: that is not a reason to refuse to serve, so the
/// run goes on without a memory (ADR 0081 decision 12), and the operator reads why.
fn folder_l1(
    worker: &WorkerConfig,
    agent_dir: &std::path::Path,
    env: &impl Fn(&str) -> Option<String>,
    settings: adam_memory::Settings,
) -> Result<Option<adam_memory::DynSiMemory>, adam_memory::MemoryError> {
    let dir = worker
        .si_memory_dir
        .clone()
        .unwrap_or_else(|| adam_service::default_si_memory_dir(env, Some(agent_dir)));
    match adam_memory::FolderSiMemory::open(&dir, settings) {
        Ok(memory) => Ok(Some(std::sync::Arc::new(memory))),
        // An agent is a single main process: a folder another process holds stops this one (78).
        Err(error @ adam_memory::MemoryError::Locked { .. }) => Err(error),
        Err(error) => {
            tracing::warn!(%error, dir = %dir.display(), "the self-improvement memory's folder cannot be opened; runs go on without it");
            Ok(None)
        }
    }
}

/// The L1 in the run store's own PostgreSQL. `None` when its table cannot be made, as for a folder.
async fn database_l1(
    config: &Config,
    settings: adam_memory::Settings,
) -> Option<adam_memory::DynSiMemory> {
    let url = config.service.database_url.expose_secret();
    match adam_store_postgres::PgShelfRows::connect(url).await {
        Ok(rows) => Some(std::sync::Arc::new(rows.memory(settings))),
        Err(error) => {
            tracing::warn!(%error, "the self-improvement memory's table cannot be used; runs go on without it");
            None
        }
    }
}

/// The Redis L2 `MEMORY_URL` names, scoped to the agent's name. `RedisMemory::open` only parses
/// the URL and connects on each call, so an unreachable server shows later as a failed recall or
/// record (the memory's callers already treat that as no lessons); a URL that does not parse is a
/// warning and L1 alone (ADR 0081 decision 12).
fn redis_l2(
    url: &str,
    settings: adam_memory::LessonSettings,
    name: &str,
) -> Option<adam_memory_redis::RedisMemory> {
    match adam_memory_redis::RedisMemory::open(url, settings, adam_memory::MemoryScope::new(name)) {
        Ok(l2) => Some(l2),
        Err(error) => {
            tracing::warn!(%error, "the L2 memory cannot be reached; runs read L1 alone");
            None
        }
    }
}

/// The database `MEMORY_URL` selects when its path names none.
const MEMORY_DATABASE: &str = "adam_memory";

#[cfg(test)]
mod tests {
    use adam_llm_agent::ToolSet;

    use super::*;

    /// A deployment that asks for the promotion pass (ADR 0096) is no longer refused: `serve` goes on
    /// to read the folder, which is missing here, so what stops it is the folder and not the pass.
    #[tokio::test]
    async fn a_deployment_that_asks_for_the_promotion_pass_is_served() {
        let tmp = tempfile::tempdir().expect("a temporary directory");
        let l1 = tempfile::tempdir().expect("a temporary directory");
        let vars: std::collections::HashMap<String, String> = [
            (
                "DATABASE_URL",
                "postgres://u:hunter2@127.0.0.1:1/adam".to_owned(),
            ),
            ("MODEL_BASE_URL", "https://gw.example/v1".to_owned()),
            ("MODEL_API_KEY", "sk-secret".to_owned()),
            ("MODEL", "large".to_owned()),
            ("A2A_BEARER_TOKENS", "one".to_owned()),
            ("PUBLIC_URL", "http://agent.svc:8080/".to_owned()),
            ("ADAM_AGENT_DIR", tmp.path().display().to_string()),
            ("MEMORY_URL", "redis://127.0.0.1:1".to_owned()),
            ("SI_MEMORY_DIR", l1.path().display().to_string()),
            ("MEMORY_PROMOTION", "builtin".to_owned()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let config = Config::from_lookup(|k| vars.get(k).cloned()).expect("a valid configuration");
        assert!(config.worker.as_ref().unwrap().promotion.is_some());
        let error = serve(config, async {}).await.expect_err("no folder");
        assert!(matches!(error, AgentError::Folder { .. }), "{error:?}");
    }

    /// The configuration of a worker over `agent`, plus `extra` variables.
    fn worker_config(agent: &std::path::Path, extra: &[(&str, &str)]) -> Config {
        let vars: std::collections::HashMap<String, String> = [
            ("DATABASE_URL", "postgres://u:p@db/adam".to_owned()),
            ("MODEL_BASE_URL", "https://gw.example/v1".to_owned()),
            ("MODEL_API_KEY", "k".to_owned()),
            ("MODEL", "m".to_owned()),
            ("A2A_BEARER_TOKENS", "t".to_owned()),
            ("PUBLIC_URL", "http://agent.svc:8080/".to_owned()),
            ("ADAM_AGENT_DIR", agent.display().to_string()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .chain(
            extra
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        )
        .collect();
        Config::from_lookup(|k| vars.get(k).cloned()).expect("a valid configuration")
    }

    /// An agent folder whose instructions carry `frontmatter_extra` (a `si_memory:` line, or none).
    fn agent_folder(frontmatter_extra: &str) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().expect("a temporary directory");
        std::fs::create_dir_all(tmp.path().join("agent")).expect("the folder");
        std::fs::write(
            tmp.path().join("agent/instructions.md"),
            format!("---\nname: helper\ndescription: Helps.\ntools: []\n{frontmatter_extra}---\nHello.\n"),
        )
        .expect("the instructions");
        tmp
    }

    /// Whether `dir` is held as an L1 folder: the folder adapter's lock refuses a second opener.
    fn is_held(dir: &std::path::Path) -> bool {
        matches!(
            adam_memory::FolderSiMemory::open(
                dir,
                adam_memory::Settings::new(adam_memory::Scrubber::new(|t: &str| t.to_owned()))
            ),
            Err(adam_memory::MemoryError::Locked { .. })
        )
    }

    /// L1 is on by default (ADR 0081, amended): with `SI_MEMORY_DIR` unset a worker opens the
    /// state directory's `memory` folder, creating it, and holds it. `STATE_DIRECTORY` moves it,
    /// then `XDG_STATE_HOME`; the agent's own folder is the last resort.
    #[tokio::test]
    async fn l1_is_on_by_default_in_the_default_state_directory() {
        let agent = agent_folder("");
        let def = || crate::folder::load(agent.path()).expect("the folder").def;
        let config = worker_config(agent.path(), &[]);
        let own = agent.path().join(".adam/memory");
        assert!(!own.exists());
        let held = for_workers_in(def(), &config, &|_| None)
            .await
            .expect("opens");
        assert!(own.is_dir(), "created");
        assert!(is_held(&own), "held while the agent lives");
        drop(held);
        assert!(!is_held(&own), "released when it is dropped");

        let state = tempfile::tempdir().expect("a temporary directory");
        let state_dir = state.path().join("lib");
        let xdg = state.path().join("xdg");
        let held = for_workers_in(def(), &config, &|name| match name {
            "STATE_DIRECTORY" => Some(state_dir.display().to_string()),
            "XDG_STATE_HOME" => Some(xdg.display().to_string()),
            _ => None,
        })
        .await
        .expect("opens");
        assert!(is_held(&state_dir.join("memory")), "STATE_DIRECTORY wins");
        assert!(!xdg.exists());
        drop(held);
        let held = for_workers_in(def(), &config, &|name| {
            (name == "XDG_STATE_HOME").then(|| xdg.display().to_string())
        })
        .await
        .expect("opens");
        assert!(is_held(&xdg.join("adam/memory")), "then XDG_STATE_HOME");
        drop(held);
    }

    /// The switches: `SI_MEMORY=off` and a folder whose `si_memory: off` (a chat agent's) open
    /// nothing and create nothing, and an explicit `SI_MEMORY_DIR` still wins over the default.
    #[tokio::test]
    async fn l1_is_off_by_the_switch_and_for_a_chat_agent_and_the_explicit_folder_wins() {
        let env = |_: &str| None;
        let agent = agent_folder("");
        let def = crate::folder::load(agent.path()).expect("the folder").def;
        let _off = for_workers_in(
            def.clone(),
            &worker_config(agent.path(), &[("SI_MEMORY", "off")]),
            &env,
        )
        .await
        .expect("serves");
        assert!(!agent.path().join(".adam").exists(), "SI_MEMORY=off");

        let chat = agent_folder("si_memory: off\n");
        let def_chat = crate::folder::load(chat.path()).expect("the folder").def;
        let _chat = for_workers_in(def_chat, &worker_config(chat.path(), &[]), &env)
            .await
            .expect("serves");
        assert!(!chat.path().join(".adam").exists(), "a chat folder");

        let named = tempfile::tempdir().expect("a temporary directory");
        let named_dir = named.path().display().to_string();
        let held = for_workers_in(
            def,
            &worker_config(agent.path(), &[("SI_MEMORY_DIR", &named_dir)]),
            &env,
        )
        .await
        .expect("opens");
        assert!(is_held(named.path()), "the named folder");
        assert!(!agent.path().join(".adam").exists(), "not the default");
        drop(held);
    }

    /// A directory that cannot be created fails closed with one log line: the worker serves
    /// without a memory and does not stop.
    #[tokio::test]
    async fn an_unwritable_default_folder_serves_without_l1() {
        let agent = agent_folder("");
        let blocker = agent.path().join("blocker");
        std::fs::write(&blocker, "a file").expect("a file");
        let def = crate::folder::load(agent.path()).expect("the folder").def;
        let config = worker_config(agent.path(), &[]);
        for_workers_in(def, &config, &|name| {
            (name == "STATE_DIRECTORY").then(|| blocker.join("state").display().to_string())
        })
        .await
        .expect("serves without a memory");
        assert!(!blocker.join("state").exists());
    }

    /// `A2A_ALLOW_INSECURE_REMOTES` reaches the binding of the remote subagents through `serve`'s
    /// own step: off, an in-cluster `http` remote stops the start; on, it binds.
    #[tokio::test]
    async fn the_switch_reaches_the_remote_subagents() {
        let tmp = tempfile::tempdir().expect("a temporary directory");
        std::fs::create_dir_all(tmp.path().join("agent/subagents")).expect("the folders");
        std::fs::write(
            tmp.path().join("agent/instructions.md"),
            "---\nname: chat\ndescription: Chats.\ntools: []\n---\nHello.\n",
        )
        .expect("the instructions");
        std::fs::write(
            tmp.path().join("agent/subagents/browser.md"),
            "---\ndescription: Reads pages.\na2a: http://browser.agents.svc:8080/card\n---\n",
        )
        .expect("the subagent");
        let config = |flag: Option<&str>| {
            let dir = tmp.path().display().to_string();
            Config::from_lookup(|name| {
                Some(
                    match name {
                        "DATABASE_URL" => "postgres://u:p@db/adam",
                        "MODEL_BASE_URL" => "https://gw.example/v1",
                        "MODEL_API_KEY" => "k",
                        "MODEL" => "m",
                        "A2A_BEARER_TOKENS" => "t",
                        "PUBLIC_URL" => "http://agent.svc:8080/",
                        "A2A_ALLOW_INSECURE_REMOTES" => return flag.map(str::to_owned),
                        n if n == adam::AGENT_DIR_ENV => return Some(dir.clone()),
                        _ => return None,
                    }
                    .to_owned(),
                )
            })
            .expect("a valid configuration")
        };
        let bind = |flag: Option<&str>| {
            let config = config(flag);
            assert!(config.worker.is_some(), "the role runs workers");
            let def = crate::folder::load(tmp.path()).expect("the folder").def;
            async move {
                for_workers_in(def, &config, &|_| None)
                    .await
                    .expect("the folder opens")
                    .def
                    .bind(ToolSet::new())
                    .is_ok()
            }
        };
        assert!(!bind(None).await, "off by default");
        assert!(!bind(Some("false")).await);
        assert!(bind(Some("true")).await);
    }

    /// `SI_MEMORY_STORE=database` keeps L1 beside the runs, so two processes of one agent serve one
    /// memory and no folder is made. A database that does not answer leaves the runs without one.
    /// Needs a PostgreSQL (`ADAM_TEST_POSTGRES_URL`) for its first half.
    #[tokio::test]
    async fn the_database_holds_the_memory_of_every_replica() {
        use adam_memory::{AttemptDraft, AttemptId, Provenance, Scope};
        let agent = agent_folder("");
        let store = ("SI_MEMORY_STORE", "database");
        if let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") {
            let config = worker_config(agent.path(), &[store, ("DATABASE_URL", &url)]);
            let replica = || async {
                let def = crate::folder::load(agent.path()).expect("the folder").def;
                for_workers_in(def, &config, &|_| None)
                    .await
                    .expect("serves")
                    .memories
                    .expect("a memory")
                    .l1
            };
            let (one, two) = (replica().await, replica().await);
            let caller = format!("test-{}", std::process::id());
            let scope = Scope::agent("d", caller, "helper");
            let run = adam_core::RunId::new();
            let (id, by) = (
                AttemptId::for_call(run, "1"),
                Provenance::new(run, "a chat"),
            );
            let draft = AttemptDraft::new("a root cause", id, by)
                .remedy("a remedy")
                .predicted("it holds");
            one.record(&scope, draft).await.expect("records");
            assert_eq!(two.recall(&scope).await.expect("recalls").len(), 1);
            assert!(two.forget(&scope, "a root cause").await.expect("forgets"));
            assert!(one.recall(&scope).await.expect("recalls").is_empty());
        }
        let nowhere = "postgres://u:p@127.0.0.1:1/adam";
        let config = worker_config(agent.path(), &[store, ("DATABASE_URL", nowhere)]);
        let def = crate::folder::load(agent.path()).expect("the folder").def;
        let served = for_workers_in(def, &config, &|_| None).await;
        assert!(served.expect("serves without a memory").memories.is_none());
        assert!(!agent.path().join(".adam").exists());
    }

    /// A `redis://` `MEMORY_URL` builds an L2 that records a lesson and recalls it. Needs a Redis
    /// (`ADAM_TEST_REDIS_URL`); skipped when unset, a failure under `ADAM_TEST_REQUIRE_DB=1`.
    #[tokio::test]
    async fn a_redis_memory_url_builds_an_l2_that_records_and_recalls() {
        use adam_memory::{Audience, LessonDraft, LessonProvenance, Memory};
        let Some(url) = adam_core::testing::test_env("ADAM_TEST_REDIS_URL") else {
            return;
        };
        let settings =
            adam_memory::LessonSettings::new(adam_memory::Scrubber::new(|t: &str| t.to_owned()));
        let l2 = redis_l2(&url, settings, "adam-agent-redis-test")
            .expect("the URL parses")
            .with_key_prefix(format!("adam-bin-test:agent:{}", std::process::id()));
        let audience = Audience::new("redis-url-test");
        let draft = LessonDraft::new(
            audience.clone(),
            "a root cause",
            LessonProvenance::new(["a source"], "reviewed"),
        );
        l2.record(draft).await.expect("records");
        let lessons = l2.recall(&audience).await.expect("recalls");
        assert!(
            lessons.iter().any(|l| l.root_cause == "a root cause"),
            "{lessons:?}"
        );
    }
}
