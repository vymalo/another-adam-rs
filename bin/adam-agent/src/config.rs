//! Configuration of the `adam-agent` binary, read from the environment.
//!
//! The variables every agent binary shares are read by [`adam_service`], with the same names,
//! defaults and messages as in `adam-coder`; this binary adds the one that says which agent it is.
//!
//! | Variable | Meaning | Default |
//! |---|---|---|
//! | `ADAM_AGENT_DIR` | the folder that holds `agent/` (or `agent/` itself): the one agent this process serves. **Required by every role** (there is no embedded agent), and an existing directory | required |
//! | `ROLE` | what this process runs: `all`, `control-plane` or `worker` ([`adam_host::Role`](https://docs.rs/adam-host)) | `all` |
//! | `DATABASE_URL` | the run store: `postgres://`/`postgresql://`, `mongodb://`/`mongodb+srv://` or `sqlite://<path>` (one file, one process; `ROLE=all` only) | required |
//! | `A2A_BEARER_TOKENS` | comma-separated tokens accepted by the A2A server | required for `all` and `control-plane`, non-empty (fail closed) |
//! | `PUBLIC_URL` | URL clients reach the JSON-RPC endpoint at (agent card) | required for `all` and `control-plane` |
//! | `LISTEN_ADDR` | bind address: the A2A server, or for `worker` its `/healthz` listener | `0.0.0.0:8080` |
//! | `WORKERS` | runs advanced concurrently by this process | `4` |
//! | `WORKER_ID` | lease identity of this worker; letters, digits, `.`, `_`, `-` | random per process |
//! | `MODEL_BASE_URL` | OpenAI-compatible gateway, with its `/v1` prefix | required for `all` and `worker` |
//! | `MODEL_API_KEY` | bearer token for it (may be empty for local servers) | required for `all` and `worker` |
//! | `MODEL` | model alias of the agent | required for `all` and `worker` |
//! | `MAX_ACCESS_TIER` | the highest access tier a person may pick for a message (`access-tier/v1`): `plan`, `edits`, `auto` or `bypass`, lower case. The card lists the tiers up to it, a higher one is refused, and the agent's tools keep to the tier of the message (`adam_assembly::tier`). Read by every role | `auto` |
//! | `MCP_ALLOW_STDIO` | let the folder's `mcp.json` start local processes (`command` servers) | `false` |
//! | `MCP_ALLOW_INSECURE` | let it reach plain-`http` MCP servers on other machines (development only) | `false` |
//! | `MCP_CA_FILE` | a PEM file of certificates trusted for the MCP servers and the thread-tools endpoint, beside the default roots: the way to reach `https` servers of a private CA | unset |
//! | `MCP_ALLOW_URL_VARS` | let it write `${VAR}` in a server's `url` (headers may always) | `false` |
//! | `A2A_ALLOW_INSECURE_REMOTES` | let a remote subagent (`a2a:`) be at a plain-`http` URL that is not this machine, such as a Kubernetes service in the same cluster; the messages and the bearer then cross the network in clear text, so protect it (a NetworkPolicy, mesh mTLS) | `false` |
//! | `MCP_MAX_CALL_SECS` | the longest one MCP server is waited for, a call and a connection each: what `timeoutSecs` and `connectTimeoutSecs` ask for and the defaults (60 s and 30 s) are lowered to it, and a value the file asks for is at least 1 s (1 to 86400); a larger value is lowered to it, with a warning at startup | `900` |
//! | `THREAD_TOOLS_MAX_CALL_SECS` | the longest a call to a tool of the thread's tools endpoint is waited for, whatever time the tool says it may take (1 to 86400); a tool that says nothing is waited for 60 s | `3600` |
//!
//! Every problem is reported at once, so a misconfigured deployment is fixed in one round trip.
//! What a role does not use is not validated (a control plane connects no model and no MCP
//! server), except `ADAM_AGENT_DIR`, which every role reads: the control plane serves the card
//! of the folder and the workers run its prompt.

use std::path::PathBuf;

use adam::{AGENT_DIR_ENV, SiMemoryCeiling};
use adam_a2a::AccessTier;
use adam_cell::Lazy;
use adam_config::{Key, Kind, Settings};
pub use adam_service::{ConfigError, McpSettings};
use adam_service::{ModelConfig, ServiceConfig};
use secrecy::ExposeSecret as _;

use crate::approvals::{APPROVAL_TOOLS_ENV, ApprovalTools};

/// The binary's configuration.
#[derive(Clone)]
pub struct Config {
    /// What every agent binary reads: the role, the database, how the process is reached, how
    /// many runs it advances.
    pub service: ServiceConfig,
    /// `ADAM_AGENT_DIR`: the folder the agent's files are read from, an existing directory.
    pub agent_dir: PathBuf,
    /// `MAX_ACCESS_TIER`: the highest access tier a message may name (`access-tier/v1`). Every role
    /// reads it: the control plane declares the tiers up to it and refuses a higher one, the workers'
    /// agents keep to the tier of the message, never above it.
    pub max_access_tier: AccessTier,
    /// What stepping a run needs besides the files. `Some` exactly when
    /// [`Role::runs_workers`](adam_service::ServiceConfig::role); a control plane holds none of it.
    pub worker: Option<WorkerConfig>,
}

/// What the roles that run workers (`all`, `worker`) need besides the agent's files.
#[derive(Clone)]
pub struct WorkerConfig {
    /// `MODEL_BASE_URL`, `MODEL_API_KEY` and `MODEL`.
    pub model: ModelConfig,
    /// `MCP_ALLOW_*`: what the MCP servers of the folder's `mcp.json` may be.
    pub mcp: McpSettings,
    /// `ADAM_EXTRA_MCP_FILE`: a file of MCP servers (the shape of `mcp.json`) added to the
    /// folder's own before they connect, an existing file. `None`: only the folder's servers.
    pub extra_mcp_file: Option<PathBuf>,
    /// `A2A_ALLOW_INSECURE_REMOTES`: a remote subagent (`a2a:`) may be at a plain `http` URL that is
    /// not this machine (`AgentDef::allow_insecure_remotes`). Off: such a URL stops the process.
    pub allow_insecure_remotes: bool,
    /// `APPROVAL_TOOLS`: the tools whose calls wait for the person's yes (`approvals/v1`). Empty,
    /// the default, asks about nothing.
    pub approval_tools: ApprovalTools,
    /// `SI_MEMORY`: the deployment's ceiling on the self-improvement memory, `on` by default
    /// (`AgentDef::si_memory_ceiling`, ADR 0081 decision 11). It only narrows the folder's
    /// `si_memory:` key, never widens it.
    pub si_memory: SiMemoryCeiling,
    /// `SI_MEMORY_DIR`: the folder L1 keeps its problems in (ADR 0081 decision 2, one folder per
    /// process), an existing directory. `None` when unset: `serve` then uses the default, a `memory`
    /// folder of the state directory ([`adam_service::default_si_memory_dir`]).
    pub si_memory_dir: Option<PathBuf>,
    /// `SI_MEMORY_STORE`: where L1 lives.
    pub si_memory_store: SiMemoryStore,
    /// `MEMORY_URL`: the deployment's L2, named by the scheme its adapter takes (`mongodb://`,
    /// `mongodb+srv://`). `None`: no L2, and L1 alone works (ADR 0081 decision 11).
    pub memory: Option<MemoryStore>,
    /// `MEMORY_PROMOTION*`: the promotion pass between L1 and L2 (ADR 0096). `None` is `off`, the
    /// default. `Some` has passed the checks of [`adam_schedule::parse_promotion`] (an L2, an L1
    /// folder, and for `a2a` a URL and a token); [`serve`](crate::serve) builds the pass from it
    /// (`adam_memory_a2a::build_pass`) and schedules it.
    pub promotion: Option<adam_schedule::PromotionSettings>,
    /// `MEMORY_PROMOTION_REVIEWER_*`: the model of its own that the built-in pass's reviewer asks
    /// (ADR 0096), all or nothing; `None` is the deployment's model (`model`). Read only when
    /// `promotion` is `builtin`; beside `a2a` it is a problem.
    pub promotion_reviewer: Option<ModelConfig>,
}

/// The L2 store `MEMORY_URL` names and its parse live in `adam-service`, so `adam-coder` and
/// `adam-agent` read the variable the same way. Re-exported here for the name this binary always
/// had (`crate::config::MemoryStore`, `MEMORY_URL_ENV`).
pub use adam_service::{MEMORY_URL_ENV, MemoryStore};

/// The variable that is the deployment's ceiling on the self-improvement memory.
pub const SI_MEMORY_ENV: &str = "SI_MEMORY";

/// The variable that says where L1 lives.
pub const SI_MEMORY_STORE_ENV: &str = "SI_MEMORY_STORE";

/// Where the agent keeps its L1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SiMemoryStore {
    /// `folder`, the default: the folder of `SI_MEMORY_DIR`, or of the state directory.
    #[default]
    Folder,
    /// `database`: the PostgreSQL of `DATABASE_URL`, for an agent whose disk does not outlive it.
    /// Its replicas share one L1.
    Database,
}

/// `SI_MEMORY_STORE`. Only a PostgreSQL run store can hold L1, and a folder is not read beside it.
fn parse_si_memory_store(
    get: &impl Fn(&str) -> Option<String>,
    database_url: &str,
    problems: &mut Vec<String>,
) -> SiMemoryStore {
    let store = match get(SI_MEMORY_STORE_ENV).as_deref().map(str::trim) {
        None | Some("folder") => return SiMemoryStore::Folder,
        Some("database") => SiMemoryStore::Database,
        Some(_) => {
            problems.push(format!("{SI_MEMORY_STORE_ENV} must be folder or database"));
            return SiMemoryStore::Folder;
        }
    };
    if !["postgres://", "postgresql://"]
        .iter()
        .any(|scheme| database_url.starts_with(scheme))
    {
        problems.push(format!(
            "{SI_MEMORY_STORE_ENV}=database needs a postgres:// DATABASE_URL"
        ));
    }
    if get(SI_MEMORY_DIR_ENV).is_some() {
        problems.push(format!(
            "{SI_MEMORY_STORE_ENV}=database keeps no folder: unset {SI_MEMORY_DIR_ENV}"
        ));
    }
    store
}

/// The variable that names the folder L1 keeps its problems in.
pub const SI_MEMORY_DIR_ENV: &str = "SI_MEMORY_DIR";

/// The variable that lets a remote subagent be at a plain `http` URL on another machine.
pub const ALLOW_INSECURE_REMOTES_ENV: &str = "A2A_ALLOW_INSECURE_REMOTES";

/// The rows `adam-agent` adds to [`adam_service::KEYS`] (ADR 0099): the variables only this
/// binary reads.
const AGENT_KEYS: &[Key] = &[
    Key::new(
        "a2a.allow_insecure_remotes",
        ALLOW_INSECURE_REMOTES_ENV,
        Kind::Bool,
    )
    .default_value("false"),
    Key::new("a2a.max_access_tier", MAX_ACCESS_TIER_ENV, Kind::String).default_value("auto"),
    Key::new("approvals.tools", APPROVAL_TOOLS_ENV, Kind::List),
    Key::new("memory.si_store", SI_MEMORY_STORE_ENV, Kind::String).default_value("folder"),
];

/// The variable that is the highest access tier a message may name.
pub const MAX_ACCESS_TIER_ENV: &str = "MAX_ACCESS_TIER";

/// The tier an agent works under when a message names none, and the cap when none is set: `auto`
/// (`bypass` is the deployment's opt-in).
pub const DEFAULT_ACCESS_TIER: AccessTier = AccessTier::Auto;

/// Where the committed JSON Schema of this binary's file is published (its `$id`; the first line of a file
/// that `config print --emit-file` writes names it).
pub const SCHEMA_URL: &str = "https://raw.githubusercontent.com/vymalo/another-adam-rs/main/docs/reference/adam-agent.config.schema.json";

/// The table of `adam-agent`: [`adam_service::KEYS`] and its own row, one row for each variable
/// [`Config`] and `export` read.
pub fn keys() -> &'static [Key] {
    static TABLE: Lazy<Vec<Key>> = Lazy::new(|| [adam_service::KEYS, AGENT_KEYS].concat());
    &TABLE
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("service", &self.service)
            .field("agent_dir", &self.agent_dir)
            .field("max_access_tier", &self.max_access_tier)
            .field("worker", &self.worker)
            .finish()
    }
}

impl std::fmt::Debug for WorkerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerConfig")
            .field("model", &self.model)
            .field("mcp", &self.mcp)
            .field("extra_mcp_file", &self.extra_mcp_file)
            .field("allow_insecure_remotes", &self.allow_insecure_remotes)
            .field("approval_tools", &self.approval_tools)
            .field("si_memory", &self.si_memory)
            .field("si_memory_dir", &self.si_memory_dir)
            .field("si_memory_store", &self.si_memory_store)
            .field("memory", &self.memory)
            .field("promotion", &self.promotion)
            .field("promotion_reviewer", &self.promotion_reviewer)
            .finish()
    }
}

impl Config {
    /// Read the process environment.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] listing every missing or malformed variable.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Read the configuration in force: the file, the process environment over it and the
    /// defaults ([`keys`], ADR 0099). The deprecated aliases, which have no key, are read from the
    /// environment as before.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] listing every missing or malformed variable.
    pub fn from_settings(settings: &Settings) -> Result<Self, ConfigError> {
        Self::from_lookup(adam_service::settings::lookup(settings, &[]))
    }

    /// Read variables through `lookup` (`None` = unset). Blank values count as unset, except
    /// `MODEL_API_KEY`, which may be empty.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] listing every missing or malformed variable.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let mut problems = Vec::new();
        let service = ServiceConfig::parse(&lookup, &mut problems);

        let agent_dir = parse_agent_dir(&lookup, &mut problems);
        let max_access_tier = adam_service::parse_access_tier(
            &|name: &str| lookup(name).filter(|v| !v.trim().is_empty()),
            MAX_ACCESS_TIER_ENV,
            DEFAULT_ACCESS_TIER,
            &mut problems,
        );

        // The workers' variables: a control plane neither needs nor validates them.
        let worker = service.worker.is_some().then(|| {
            let get = |name: &str| lookup(name).filter(|v| !v.trim().is_empty());
            let memory = adam_service::parse_memory_url(&get, &mut problems);
            let si_memory_dir = adam_service::parse_dir(&get, SI_MEMORY_DIR_ENV, &mut problems);
            let si_memory = parse_si_memory(&get, &mut problems);
            let si_memory_store =
                parse_si_memory_store(&get, service.database_url.expose_secret(), &mut problems);
            // The pass needs both halves it moves between (ADR 0096 decision 7). L1 is on by
            // default, so it has a folder unless the deployment switched it off.
            let promotion = adam_schedule::parse_promotion(
                &get,
                memory.is_some(),
                si_memory_dir.is_some() || si_memory == SiMemoryCeiling::On,
                &mut problems,
            );
            // The built-in pass's own judge; with the pass off nothing is read.
            let promotion_reviewer = adam_service::parse_reviewer_model(&lookup, &mut problems);
            WorkerConfig {
                model: ModelConfig::parse(&lookup, &mut problems),
                mcp: McpSettings::parse(&lookup, &mut problems),
                extra_mcp_file: adam_service::parse_file(
                    &get,
                    adam::EXTRA_MCP_FILE_ENV,
                    &mut problems,
                ),
                allow_insecure_remotes: adam_service::parse_flag(
                    &get,
                    ALLOW_INSECURE_REMOTES_ENV,
                    &mut problems,
                ),
                approval_tools: ApprovalTools::parse(&get, &mut problems),
                si_memory,
                memory,
                si_memory_dir,
                si_memory_store,
                promotion,
                promotion_reviewer,
            }
        });

        ConfigError::check(problems)?;
        Ok(Self {
            service,
            agent_dir,
            max_access_tier,
            worker,
        })
    }
}

/// `ADAM_AGENT_DIR`, required and an existing directory, read by every role and by `export`.
/// A problem is added to `problems` and an empty path returned when it is not.
pub(crate) fn parse_agent_dir(
    lookup: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> PathBuf {
    // No default and no embedded copy: a silent persona would hide a missing mount.
    match lookup(AGENT_DIR_ENV).filter(|v| !v.trim().is_empty()) {
        None => {
            problems.push(format!(
                "{AGENT_DIR_ENV} is required: the folder that holds `agent/` (or `agent/` itself); \
                 this binary serves the agent that folder describes and has none of its own"
            ));
            PathBuf::new()
        }
        Some(raw) => {
            let path = PathBuf::from(raw);
            if !path.is_dir() {
                problems.push(format!(
                    "{AGENT_DIR_ENV} {:?} is not a directory (name the folder that holds \
                     `agent/`, or `agent/` itself)",
                    path.display().to_string()
                ));
            }
            path
        }
    }
}

/// `SI_MEMORY`: `on` (the default, and for a blank value) or `off`; anything else is a problem and
/// the process does not start, as ADR 0081 decision 12 requires of a bad memory configuration.
fn parse_si_memory(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> SiMemoryCeiling {
    let Some(raw) = get(SI_MEMORY_ENV) else {
        return SiMemoryCeiling::On;
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "on" => SiMemoryCeiling::On,
        "off" => SiMemoryCeiling::Off,
        _ => {
            problems.push(format!(
                "{SI_MEMORY_ENV} must be `on` or `off`, got {:?}",
                raw.trim()
            ));
            SiMemoryCeiling::On
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use adam_host::Role;

    use super::*;

    type Vars = HashMap<String, String>;

    /// A valid configuration for the role `all`, with `ADAM_AGENT_DIR` naming `dir`.
    fn full(dir: &std::path::Path) -> Vars {
        [
            ("DATABASE_URL", "postgres://u:hunter2@db/adam"),
            ("MODEL_BASE_URL", "https://gw.example/v1"),
            ("MODEL_API_KEY", "sk-secret"),
            ("MODEL", "large"),
            ("A2A_BEARER_TOKENS", "one,two"),
            ("PUBLIC_URL", "http://agent.svc:8080/"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .chain([(AGENT_DIR_ENV.to_owned(), dir.display().to_string())])
        .collect()
    }

    fn parse(vars: &Vars) -> Result<Config, ConfigError> {
        Config::from_lookup(|k| vars.get(k).cloned())
    }

    fn problems_of(vars: &Vars) -> Vec<String> {
        parse(vars).unwrap_err().problems
    }

    #[test]
    fn a_valid_configuration_reads_the_service_the_model_and_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let c = parse(&full(dir.path())).expect("valid");
        assert_eq!(c.agent_dir, dir.path());
        assert_eq!(c.service.role, Role::All);
        assert_eq!(c.service.listen_addr, "0.0.0.0:8080".parse().unwrap());
        let worker = c.worker.expect("the default role runs workers");
        assert_eq!(worker.model.alias, "large");
        assert_eq!(worker.model.api_key.expose_secret(), "sk-secret");
        assert_eq!(worker.mcp, McpSettings::default());
    }

    /// `MAX_ACCESS_TIER` caps the tiers a person may pick: `auto` unless the deployment says more or
    /// less, read by every role, and a word that is not one of the four is a startup problem.
    #[test]
    fn the_cap_of_the_access_tiers_is_auto_unless_the_deployment_says_otherwise() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        assert_eq!(parse(&vars).unwrap().max_access_tier, AccessTier::Auto);
        for tier in AccessTier::ALL {
            vars.insert("MAX_ACCESS_TIER".into(), tier.as_str().into());
            assert_eq!(parse(&vars).unwrap().max_access_tier, tier);
            // A control plane declares the tiers too: it reads the cap.
            vars.insert("ROLE".into(), "control-plane".into());
            assert_eq!(parse(&vars).unwrap().max_access_tier, tier);
            vars.remove("ROLE");
        }
        vars.insert("MAX_ACCESS_TIER".into(), "  ".into());
        assert_eq!(parse(&vars).unwrap().max_access_tier, AccessTier::Auto);
        for bad in ["root", "Plan", "plan,edits", "4"] {
            vars.insert("MAX_ACCESS_TIER".into(), bad.into());
            assert!(
                problems_of(&vars)
                    .iter()
                    .any(|p| p.starts_with("MAX_ACCESS_TIER") && p.contains(&format!("{bad:?}"))),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_extra_mcp_file_is_read_by_the_workers_and_must_be_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("extra.json");
        std::fs::write(&file, r#"{"mcpServers": {}}"#).unwrap();
        let mut vars = full(dir.path());
        assert_eq!(parse(&vars).unwrap().worker.unwrap().extra_mcp_file, None);
        vars.insert("ADAM_EXTRA_MCP_FILE".into(), file.display().to_string());
        assert_eq!(
            parse(&vars).unwrap().worker.unwrap().extra_mcp_file,
            Some(file)
        );
        for bad in [
            dir.path().display().to_string(),
            "/not/a/file.json".to_owned(),
        ] {
            vars.insert("ADAM_EXTRA_MCP_FILE".into(), bad);
            assert!(
                problems_of(&vars)
                    .iter()
                    .any(|p| p.starts_with("ADAM_EXTRA_MCP_FILE"))
            );
        }
        // A control plane connects no server: the variable is not its business.
        vars.insert("ROLE".into(), "control-plane".into());
        assert!(parse(&vars).unwrap().worker.is_none());
    }

    /// No default, no embedded copy: without the variable the process does not start, and the
    /// message says what to set.
    #[test]
    fn the_agent_dir_is_required_by_every_role() {
        let dir = tempfile::tempdir().unwrap();
        for role in Role::VALUES {
            let mut vars = full(dir.path());
            vars.insert("ROLE".into(), role.as_str().into());
            vars.remove(AGENT_DIR_ENV);
            let problems = problems_of(&vars);
            let problem = problems
                .iter()
                .find(|p| p.starts_with(AGENT_DIR_ENV))
                .unwrap_or_else(|| panic!("{role}: {problems:?}"));
            assert!(problem.contains("is required"), "{problem}");
            // Blank is unset.
            vars.insert(AGENT_DIR_ENV.into(), "  ".into());
            assert!(
                problems_of(&vars)
                    .iter()
                    .any(|p| p.starts_with(AGENT_DIR_ENV)),
                "{role}"
            );
        }
    }

    #[test]
    fn the_agent_dir_must_be_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "x").unwrap();
        for bad in [dir.path().join("nowhere"), file] {
            let mut vars = full(dir.path());
            vars.insert(AGENT_DIR_ENV.into(), bad.display().to_string());
            let problems = problems_of(&vars);
            let problem = problems
                .iter()
                .find(|p| p.starts_with(AGENT_DIR_ENV))
                .unwrap_or_else(|| panic!("{problems:?}"));
            assert!(problem.contains("is not a directory"), "{problem}");
            assert!(problem.contains(&bad.display().to_string()), "{problem}");
        }
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let problems = problems_of(&HashMap::new());
        for name in [
            "DATABASE_URL",
            "PUBLIC_URL",
            "A2A_BEARER_TOKENS",
            "MODEL_BASE_URL",
            "MODEL_API_KEY",
            "MODEL",
            AGENT_DIR_ENV,
        ] {
            assert!(
                problems.iter().any(|p| p.starts_with(name)),
                "{name} missing from {problems:?}"
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        vars.insert("MCP_ALLOW_STDIO".into(), "maybe".into());
        vars.insert("WORKERS".into(), "0".into());
        let problems = problems_of(&vars);
        for name in ["MCP_ALLOW_STDIO", "WORKERS"] {
            assert!(problems.iter().any(|p| p.starts_with(name)), "{problems:?}");
        }
    }

    #[test]
    fn the_mcp_flags_are_read_by_the_roles_that_run_workers() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        vars.insert("MCP_ALLOW_STDIO".into(), "true".into());
        vars.insert("MCP_ALLOW_INSECURE".into(), "1".into());
        vars.insert("MCP_ALLOW_URL_VARS".into(), "true".into());
        let mcp = parse(&vars).unwrap().worker.unwrap().mcp;
        assert!(mcp.allow_stdio && mcp.allow_insecure && mcp.allow_url_vars);
    }

    /// `A2A_ALLOW_INSECURE_REMOTES` is off unless set, read by the workers (who bind the remote
    /// subagents), and anything but a boolean is a problem.
    #[test]
    fn plain_http_remote_subagents_need_the_deployments_say_so() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        assert!(!parse(&vars).unwrap().worker.unwrap().allow_insecure_remotes);
        vars.insert(ALLOW_INSECURE_REMOTES_ENV.into(), "true".into());
        assert!(parse(&vars).unwrap().worker.unwrap().allow_insecure_remotes);
        vars.insert(ALLOW_INSECURE_REMOTES_ENV.into(), "yes".into());
        let problems = problems_of(&vars);
        assert!(
            problems
                .iter()
                .any(|p| p.contains("A2A_ALLOW_INSECURE_REMOTES must be true or false")),
            "{problems:?}"
        );
        // A control plane binds no subagent and does not read it.
        vars.insert("ROLE".into(), "control-plane".into());
        assert!(parse(&vars).is_ok());
    }

    /// `SI_MEMORY` is the deployment's ceiling on the self-improvement memory (ADR 0081): `on` by
    /// default, `off` when the deployment runs none, and anything else stops the start with the
    /// configuration's exit code (78). A control plane binds no agent and does not read it.
    #[test]
    fn the_memory_ceiling_is_read_by_the_workers_and_a_bad_one_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        assert_eq!(
            parse(&vars).unwrap().worker.unwrap().si_memory,
            SiMemoryCeiling::On,
            "on when unset"
        );
        vars.insert(SI_MEMORY_ENV.into(), "off".into());
        assert_eq!(
            parse(&vars).unwrap().worker.unwrap().si_memory,
            SiMemoryCeiling::Off
        );
        vars.insert(SI_MEMORY_ENV.into(), "  ".into());
        assert_eq!(
            parse(&vars).unwrap().worker.unwrap().si_memory,
            SiMemoryCeiling::On,
            "blank is unset"
        );
        vars.insert(SI_MEMORY_ENV.into(), "sometimes".into());
        let error = parse(&vars).unwrap_err();
        assert!(
            error
                .problems
                .iter()
                .any(|p| p.contains("SI_MEMORY must be `on` or `off`")),
            "{error}"
        );
        assert_eq!(adam_service::exit_code(&error), 78);
        vars.insert("ROLE".into(), "control-plane".into());
        assert!(parse(&vars).unwrap().worker.is_none());
    }

    /// `SI_MEMORY_DIR` names the folder L1 keeps its problems in (ADR 0081 decision 2): unset is
    /// `None` here (`serve` then uses the default state directory), and a path that is not an
    /// existing directory stops the start with 78.
    #[test]
    fn the_memory_folder_is_read_by_the_workers_and_must_be_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        assert_eq!(parse(&vars).unwrap().worker.unwrap().si_memory_dir, None);
        vars.insert(SI_MEMORY_DIR_ENV.into(), dir.path().display().to_string());
        assert_eq!(
            parse(&vars).unwrap().worker.unwrap().si_memory_dir,
            Some(dir.path().to_path_buf())
        );
        let file = dir.path().join("a-file");
        std::fs::write(&file, "x").unwrap();
        for bad in [
            file.display().to_string(),
            dir.path().join("nowhere").display().to_string(),
        ] {
            vars.insert(SI_MEMORY_DIR_ENV.into(), bad);
            let error = parse(&vars).unwrap_err();
            assert!(
                error
                    .problems
                    .iter()
                    .any(|p| p.contains("SI_MEMORY_DIR") && p.contains("is not a directory")),
                "{error}"
            );
            assert_eq!(adam_service::exit_code(&error), 78);
        }
        // A control plane binds no agent and does not read it.
        vars.insert("ROLE".into(), "control-plane".into());
        assert!(parse(&vars).unwrap().worker.is_none());
    }

    #[test]
    fn the_memory_goes_into_the_database_only_where_that_can_hold_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        let store = |vars: &_| parse(vars).map(|it| it.worker.unwrap().si_memory_store);
        assert_eq!(store(&vars).unwrap(), SiMemoryStore::Folder);
        vars.insert(SI_MEMORY_STORE_ENV.into(), "database".into());
        assert_eq!(store(&vars).unwrap(), SiMemoryStore::Database);
        let refused = |name: &str, value: &str, says: &str| {
            let mut vars = vars.clone();
            vars.insert(name.into(), value.into());
            let error = parse(&vars).unwrap_err();
            assert!(error.problems.iter().any(|p| p.contains(says)), "{error}");
        };
        refused(SI_MEMORY_STORE_ENV, "redis", "folder or database");
        refused("DATABASE_URL", "mongodb://db/adam", "needs a postgres://");
        refused(
            SI_MEMORY_DIR_ENV,
            &dir.path().display().to_string(),
            "keeps no folder",
        );
    }

    /// `MEMORY_URL` names the L2 store by the scheme its adapter takes (ADR 0081 decisions 4 and
    /// 11): unset is no L2 and L1 alone, each known scheme selects its adapter, any other scheme is
    /// a problem naming the variable and exit 78, and a control plane does not read it.
    #[test]
    fn memory_url_selects_the_adapter_its_scheme_names() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        assert_eq!(parse(&vars).unwrap().worker.unwrap().memory, None);
        for (url, want) in [
            (
                "mongodb://localhost:27017/adam",
                MemoryStore::Mongo("mongodb://localhost:27017/adam".into()),
            ),
            (
                "mongodb+srv://cluster.example/adam",
                MemoryStore::Mongo("mongodb+srv://cluster.example/adam".into()),
            ),
            (
                "postgres://localhost/adam",
                MemoryStore::Postgres("postgres://localhost/adam".into()),
            ),
            (
                "postgresql://localhost/adam",
                MemoryStore::Postgres("postgresql://localhost/adam".into()),
            ),
            (
                "redis://:hunter2@cache:6379/0",
                MemoryStore::Redis("redis://:hunter2@cache:6379/0".into()),
            ),
            (
                "rediss://cache:6380",
                MemoryStore::Redis("rediss://cache:6380".into()),
            ),
        ] {
            vars.insert(MEMORY_URL_ENV.into(), url.into());
            assert_eq!(
                parse(&vars).unwrap().worker.unwrap().memory,
                Some(want),
                "{url}"
            );
        }
        vars.insert(MEMORY_URL_ENV.into(), "memcached://localhost".into());
        let error = parse(&vars).unwrap_err();
        assert!(
            error
                .problems
                .iter()
                .any(|p| p.contains("MEMORY_URL") && p.contains("postgres://")),
            "{error}"
        );
        assert_eq!(adam_service::exit_code(&error), 78);
        vars.insert("ROLE".into(), "control-plane".into());
        assert!(parse(&vars).unwrap().worker.is_none());
    }

    /// `MEMORY_PROMOTION*` (ADR 0096 decision 7, slice P2): `off` is the default and reads nothing
    /// else; an unknown mode, a missing L2 or L1, and `a2a` without a URL or a token are exit 78;
    /// a valid `builtin` or `a2a` is read (and built by `serve`); a control plane does not
    /// read it.
    #[test]
    fn memory_promotion_is_off_by_default_and_a_bad_one_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let l1 = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        assert!(parse(&vars).unwrap().worker.unwrap().promotion.is_none());
        // Off reads nothing else: a bad schedule beside it is not looked at.
        vars.insert("MEMORY_PROMOTION".into(), "off".into());
        vars.insert("MEMORY_PROMOTION_SCHEDULE".into(), "nonsense".into());
        assert!(parse(&vars).unwrap().worker.unwrap().promotion.is_none());
        vars.remove("MEMORY_PROMOTION_SCHEDULE");

        // An unknown mode.
        vars.insert("MEMORY_PROMOTION".into(), "sometimes".into());
        let error = parse(&vars).unwrap_err();
        assert!(
            error
                .problems
                .iter()
                .any(|p| p.contains("MEMORY_PROMOTION must be"))
        );
        assert_eq!(adam_service::exit_code(&error), 78);

        // No L2: L1 is on by default, with a folder of its own, so only the L2 is missing.
        vars.insert("MEMORY_PROMOTION".into(), "builtin".into());
        let error = parse(&vars).unwrap_err();
        assert!(
            error.problems.iter().any(|p| p.contains("needs an L2")),
            "{error}"
        );
        assert!(
            error.problems.iter().all(|p| !p.contains("needs an L1")),
            "{error}"
        );
        assert_eq!(adam_service::exit_code(&error), 78);
        // L1 switched off, with or without an L2.
        vars.insert(SI_MEMORY_ENV.into(), "off".into());
        let error = parse(&vars).unwrap_err();
        assert!(
            error.problems.iter().any(|p| p.contains("needs an L1")),
            "{error}"
        );
        vars.insert(MEMORY_URL_ENV.into(), "redis://cache:6379".into());
        let error = parse(&vars).unwrap_err();
        assert!(
            error.problems.iter().all(|p| !p.contains("needs an L2")),
            "{error}"
        );
        assert!(
            error.problems.iter().any(|p| p.contains("needs an L1")),
            "{error}"
        );
        // An explicit folder does not undo the switch's refusal of L1 by default, but it is a folder.
        vars.remove(SI_MEMORY_ENV);
        vars.insert(SI_MEMORY_DIR_ENV.into(), l1.path().display().to_string());
        let promotion = parse(&vars).unwrap().worker.unwrap().promotion.unwrap();
        assert_eq!(promotion.schedule, "0 */6 * * *");

        // `a2a` without a URL, without a token, with both.
        vars.insert("MEMORY_PROMOTION".into(), "a2a".into());
        let error = parse(&vars).unwrap_err();
        assert!(
            error
                .problems
                .iter()
                .any(|p| p.contains("MEMORY_PROMOTION_URL")),
            "{error}"
        );
        assert!(
            error
                .problems
                .iter()
                .any(|p| p.contains("MEMORY_PROMOTION_TOKEN")),
            "{error}"
        );
        assert_eq!(adam_service::exit_code(&error), 78);
        vars.insert(
            "MEMORY_PROMOTION_URL".into(),
            "https://judge.example/a2a".into(),
        );
        vars.insert("MEMORY_PROMOTION_TOKEN".into(), "judge-token-1".into());
        let worker = parse(&vars).unwrap().worker.unwrap();
        let shown = format!("{worker:?}");
        assert!(
            !shown.contains("judge-token-1") && !shown.contains("judge.example"),
            "{shown}"
        );
        assert!(
            matches!(
                worker.promotion.unwrap().mode,
                adam_schedule::PromotionMode::A2a { .. }
            ),
            "a valid a2a configuration is read, and `serve` builds it"
        );

        vars.insert("ROLE".into(), "control-plane".into());
        assert!(parse(&vars).unwrap().worker.is_none());
    }

    /// `MEMORY_PROMOTION_REVIEWER_*`: the built-in pass's judge is a model of its own, all or
    /// nothing, and only when the pass is `builtin`; with none the deployment's model judges.
    #[test]
    fn the_promotion_reviewer_has_its_own_model_or_the_deployments() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        vars.insert(MEMORY_URL_ENV.into(), "redis://cache:6379".into());
        vars.insert("MEMORY_PROMOTION".into(), "builtin".into());
        let reviewer = |vars: &HashMap<String, String>| {
            parse(vars).map(|c| c.worker.unwrap().promotion_reviewer)
        };
        assert!(
            reviewer(&vars).unwrap().is_none(),
            "the deployment's model judges"
        );

        vars.insert(
            "MEMORY_PROMOTION_REVIEWER_MODEL".into(),
            "judge-large".into(),
        );
        let error = reviewer(&vars).unwrap_err();
        assert!(
            error
                .problems
                .iter()
                .any(|p| p.contains("MEMORY_PROMOTION_REVIEWER_BASE_URL")),
            "{error}"
        );
        assert_eq!(adam_service::exit_code(&error), 78);

        vars.insert(
            "MEMORY_PROMOTION_REVIEWER_BASE_URL".into(),
            "https://judge.example/v1".into(),
        );
        vars.insert(
            "MEMORY_PROMOTION_REVIEWER_API_KEY".into(),
            "judge-key-1".into(),
        );
        let own = reviewer(&vars).unwrap().expect("a model of its own");
        assert_eq!(own.alias, "judge-large");
        let shown = format!("{own:?}");
        assert!(!shown.contains("judge-key-1"), "{shown}");

        // Beside `a2a` the delegate judges, so a reviewer variable is refused.
        vars.insert("MEMORY_PROMOTION".into(), "a2a".into());
        vars.insert(
            "MEMORY_PROMOTION_URL".into(),
            "https://judge.example/a2a".into(),
        );
        vars.insert("MEMORY_PROMOTION_TOKEN".into(), "judge-token-1".into());
        let error = reviewer(&vars).unwrap_err();
        assert!(
            error
                .problems
                .iter()
                .any(|p| p.contains("with a2a the delegate judges")),
            "{error}"
        );
        // With the pass off nothing is read.
        vars.remove("MEMORY_PROMOTION");
        assert!(reviewer(&vars).unwrap().is_none());
    }

    /// `DEFAULT_MODEL_CONTEXT_WINDOW` is read with the model: a count of tokens, or a startup error
    /// with the configuration's exit code (78), as is a different value in its deprecated alias
    /// `MODEL_CONTEXT_WINDOW` (ADR 0088); a control plane runs no model and does not read it.
    #[test]
    fn the_context_window_is_read_by_the_workers_and_a_bad_one_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        assert_eq!(
            parse(&vars).unwrap().worker.unwrap().model.context_window,
            None
        );
        vars.insert("DEFAULT_MODEL_CONTEXT_WINDOW".into(), "131072".into());
        assert_eq!(
            parse(&vars).unwrap().worker.unwrap().model.context_window,
            Some(131_072)
        );
        // Two answers to one question stop the start.
        vars.insert("MODEL_CONTEXT_WINDOW".into(), "65536".into());
        let error = parse(&vars).unwrap_err();
        assert!(
            error
                .problems
                .iter()
                .any(|p| p.starts_with("DEFAULT_MODEL_CONTEXT_WINDOW and MODEL_CONTEXT_WINDOW")),
            "{error}"
        );
        assert_eq!(adam_service::exit_code(&error), 78);
        vars.remove("MODEL_CONTEXT_WINDOW");
        vars.insert("DEFAULT_MODEL_CONTEXT_WINDOW".into(), "lots".into());
        let error = parse(&vars).unwrap_err();
        assert!(
            error
                .problems
                .iter()
                .any(|p| p.starts_with("DEFAULT_MODEL_CONTEXT_WINDOW")),
            "{error}"
        );
        assert_eq!(adam_service::exit_code(&error), 78);
        vars.insert("ROLE".into(), "control-plane".into());
        assert!(parse(&vars).unwrap().worker.is_none());
    }

    /// `MAX_PARALLEL_TOOL_CALLS` is read with the workers' settings: 1 to 32, 10 by default; anything
    /// else stops the start (78) and names the variable; a control plane does not read it.
    #[test]
    fn the_parallel_limit_is_read_by_the_workers_and_a_bad_one_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        let limit = |vars: &HashMap<String, String>| {
            parse(vars)
                .unwrap()
                .service
                .worker
                .unwrap()
                .max_parallel_tool_calls
        };
        assert_eq!(limit(&vars), 10);
        vars.insert("MAX_PARALLEL_TOOL_CALLS".into(), "4".into());
        assert_eq!(limit(&vars), 4);
        for bad in ["0", "33", "many"] {
            vars.insert("MAX_PARALLEL_TOOL_CALLS".into(), bad.into());
            let error = parse(&vars).unwrap_err();
            assert!(
                error
                    .problems
                    .iter()
                    .any(|p| p.starts_with("MAX_PARALLEL_TOOL_CALLS")),
                "{bad}: {error}"
            );
            assert_eq!(adam_service::exit_code(&error), 78);
        }
        vars.insert("ROLE".into(), "control-plane".into());
        assert!(parse(&vars).unwrap().service.worker.is_none());
    }

    /// A control plane serves the card and starts runs, which needs no model and no MCP server, so
    /// it reads and validates none of their variables.
    #[test]
    fn a_control_plane_needs_no_model_and_validates_no_worker_variable() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        vars.insert("ROLE".into(), "control-plane".into());
        for name in ["MODEL_BASE_URL", "MODEL_API_KEY", "MODEL"] {
            vars.remove(name);
        }
        vars.insert("MCP_ALLOW_STDIO".into(), "maybe".into());
        vars.insert("WORKERS".into(), "0".into());
        let c = parse(&vars).expect("a control plane starts runs, it does not step them");
        assert!(c.worker.is_none());
        assert!(c.service.worker.is_none());
    }

    #[test]
    fn a_worker_needs_no_front_variables_and_hides_its_secrets_from_debug() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = full(dir.path());
        vars.insert("ROLE".into(), "worker".into());
        vars.remove("A2A_BEARER_TOKENS");
        vars.remove("PUBLIC_URL");
        let c = parse(&vars).expect("a worker serves no A2A");
        let text = format!("{c:?}");
        for secret in ["hunter2", "sk-secret"] {
            assert!(!text.contains(secret), "{secret} leaked: {text}");
        }
        assert!(text.contains("agent_dir"), "{text}");
    }
}
