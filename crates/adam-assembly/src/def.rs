//! [`AgentDef`]: a manifest plus the values the code supplies, and [`AgentDef::bind`], which
//! checks it against the registered tools and renders the prompts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use adam_agent_fs::{
    AgentManifest, Diagnostic, EmbeddedAgent, InstructionPart, Instructions, Limits as FileLimits,
    ManifestSource, McpConfig, ModelRef, SessionDef, SessionModeDef, SiMemoryKey, SiMemoryOptions,
    SiMemoryWord, SkillSelection, Strictness, Subagent, ToolList, ToolsLoading,
};
use adam_core::{DynSecretSource, ProcessEnv};
use adam_llm_agent::{
    DynSkillCatalog, DynTool, DynToolSource, Limits, LlmStarter, SESSION_TOOLS, SessionDefaults,
    SessionTools, SiMemoryHandle, ToolSet,
};
use adam_model::ReasoningEffort;
use adam_runtime::{RuntimeBuilder, SessionLimits, SessionMode, glob};
use secrecy::SecretString;

use crate::assembly::{BoundDef, Rounds};
use crate::error::{Error, Origin, ToolClash};
use crate::mcp::{self, McpBinding};
#[cfg(feature = "remote")]
use crate::remote::RemoteEndpoint;
#[cfg(feature = "remote")]
use crate::remote_session::{RemoteRoundAgent, RemoteRoundStarter};
use crate::skills::{self, RunSkills, RunSkillsHandle, SkillFiles, SkillSet};
use crate::suggest::closest;
use crate::template::{self, Piece};

/// How long a round of a session on a subagent may take when its file says nothing
/// (`limits.max_minutes`): 30 minutes.
pub const DEFAULT_SUBAGENT_MINUTES: u32 = 30;

/// Something an [`AgentDef`] can be made from: the owned manifest that a directory produces, or
/// the `'static` one that `build.rs` embeds. Both end up as the same [`AgentManifest`], so an
/// agent binds the same way wherever its files came from.
pub trait IntoManifest {
    /// The owned manifest.
    ///
    /// # Errors
    ///
    /// An embedded manifest whose frontmatter cannot be decoded: the generated code and
    /// `adam-agent-fs` are not the same version.
    fn into_manifest(self) -> Result<AgentManifest, adam_agent_fs::Error>;

    /// The bytes of the files the skills bundle. The default is none, which is right for a
    /// manifest whose skills bundle nothing; a directory's manifest gets them from
    /// [`AgentDef::resources_from`] and an embedded agent brings its own.
    fn skill_files(&self) -> SkillFiles {
        SkillFiles::default()
    }
}

impl IntoManifest for AgentManifest {
    fn into_manifest(self) -> Result<AgentManifest, adam_agent_fs::Error> {
        Ok(self)
    }
}

impl IntoManifest for &AgentManifest {
    fn into_manifest(self) -> Result<AgentManifest, adam_agent_fs::Error> {
        Ok(self.clone())
    }
}

impl IntoManifest for EmbeddedAgent {
    fn into_manifest(self) -> Result<AgentManifest, adam_agent_fs::Error> {
        self.to_manifest()
    }

    fn skill_files(&self) -> SkillFiles {
        SkillFiles::from_embedded(self)
    }
}

impl IntoManifest for &EmbeddedAgent {
    fn into_manifest(self) -> Result<AgentManifest, adam_agent_fs::Error> {
        self.to_manifest()
    }

    fn skill_files(&self) -> SkillFiles {
        SkillFiles::from_embedded(self)
    }
}

/// How long a parent waits for a remote task before it answers the call with an error result
/// (the default of [`AgentDef::remote_timeout`]).
pub(crate) const DEFAULT_MAX_WAIT: Duration = Duration::from_secs(60 * 60);

/// What a deployment gives the agent files that name a secret: the bearer token of a remote
/// subagent (`auth: bearer:VAR`) and the `${VAR}` of an `mcp.json`.
#[derive(Debug, Clone)]
#[cfg_attr(not(any(feature = "remote", feature = "mcp")), allow(dead_code))]
pub(crate) struct Secrets {
    /// Values given in code ([`AgentDef::env`]), taken before `source`.
    pub(crate) env: Arc<BTreeMap<String, SecretString>>,
    /// Where a name with no value in `env` is asked: the process environment unless the host
    /// says otherwise ([`AgentDef::secrets`], ADR 0047).
    pub(crate) source: DynSecretSource,
}

impl Default for Secrets {
    fn default() -> Self {
        Self {
            env: Arc::default(),
            source: Arc::new(ProcessEnv),
        }
    }
}

/// What a deployment decides about remote (`a2a:`) subagents, given to [`AgentDef`] and used at
/// bind. It exists without the feature `remote`, where no remote subagent binds, so the setters
/// keep their signatures in every build.
#[derive(Debug, Clone)]
pub(crate) struct RemoteSettings {
    /// Allow `http` to hosts that are not this machine.
    #[cfg_attr(not(feature = "remote"), allow(dead_code))]
    pub(crate) allow_insecure: bool,
    /// How long a parent waits for a remote task.
    pub(crate) max_wait: Duration,
    /// The process's own leaf: with it, a remote subagent whose card lists the compact signed wire is called on it.
    #[cfg(feature = "compact")]
    pub(crate) leaf: Option<Arc<adam_leaf::LeafHolder>>,
}

impl Default for RemoteSettings {
    fn default() -> Self {
        Self {
            allow_insecure: false,
            max_wait: DEFAULT_MAX_WAIT,
            #[cfg(feature = "compact")]
            leaf: None,
        }
    }
}

/// The deployment's ceiling on the self-improvement memory (ADR 0081 decision 11): `SI_MEMORY`,
/// `on` for `adam-coder` and `adam-agent`, `off` for `adam-engine`.
///
/// It only **narrows** the folder's `si_memory:` key: `Off` here is off whatever the folder says,
/// and a folder's `off` is off whatever the ceiling says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SiMemoryCeiling {
    /// The folder's key decides; an absent key is on.
    #[default]
    On,
    /// No self-improvement memory, whatever the folder says.
    Off,
}

/// What a run's self-improvement memory is, once the deployment's ceiling and the folder's
/// `si_memory:` key are both read ([`AgentDef::si_memory`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SiMemorySetting {
    /// No memory: nothing is built, no folder is read and no tool is offered.
    Off,
    /// On, with the folder's options (the deployment's bounds where it names none).
    On(SiMemoryOptions),
}

impl SiMemorySetting {
    /// Whether a run holds a memory at all.
    #[must_use]
    pub fn is_on(&self) -> bool {
        matches!(self, Self::On(_))
    }
}

/// An agent as its files describe it, before it is tied to tools, state and a model.
///
/// Made from a manifest with [`from_manifest`](Self::from_manifest) (the embedded one from
/// `adam::include_agent!()`, or the one a directory loads: the same code path), it takes the
/// values the code supplies for `{{placeholders}}`, and [`bind`](Self::bind) checks it against
/// the registered tools:
///
/// ```
/// # use adam_assembly::AgentDef;
/// # use adam_agent_fs::{Dir, ManifestSource, Strictness};
/// # use adam_llm_agent::ToolSet;
/// # let root = std::env::temp_dir().join("adam-assembly-doc-def");
/// # let _ = std::fs::remove_dir_all(&root);
/// # std::fs::create_dir_all(root.join("agent")).unwrap();
/// # std::fs::write(root.join("agent/instructions.md"),
/// #     "---\nname: helper\nvars: { tone: plain }\n---\nAnswer in a {{tone}} style.\n").unwrap();
/// let package = Dir::new(&root).load()?.into_package(Strictness::Lenient)?;
/// let def = AgentDef::from_manifest(package.agents[0].clone())?
///     .var("tone", "formal")
///     .bind(ToolSet::new())?;
/// # let _ = std::fs::remove_dir_all(&root);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct AgentDef {
    manifest: AgentManifest,
    /// Whether a root that declares no subagent has `general` ([`without_general`](Self::without_general)).
    general: bool,
    /// Values supplied by the code, by agent (its registration name) and var.
    values: BTreeMap<String, BTreeMap<String, String>>,
    /// The bytes of the files the skills bundle.
    files: SkillFiles,
    /// What the deployment decides about remote (`a2a:`) subagents.
    remote: RemoteSettings,
    /// The deployment's declared model aliases ([ADR 0054] slice 11): a control plane that admits
    /// a person's `start.config` without binding the agent checks a session's `model` against
    /// them. Empty until [`model_aliases`](Self::model_aliases) says otherwise, and then every
    /// pick is refused.
    ///
    /// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
    aliases: Vec<String>,
    /// The values and the source of the secrets the files name.
    secrets: Secrets,
    /// The MCP tools of each agent: connected from its `mcp.json`, or supplied by hand.
    mcp: McpBinding,
    /// The skills the root's run finds on the way ([`run_skills`](Self::run_skills)).
    run_skills: Option<RunSkillsHandle>,
    /// What the deployment allows of the sessions of one conversation
    /// ([`session_limits`](Self::session_limits)).
    session_limits: SessionLimits,
    /// The deployment's `MAX_PARALLEL_TOOL_CALLS`, as the sessions' bounds need it on a process that
    /// binds no agent ([`session_max_parallel`](Self::session_max_parallel)).
    max_parallel: Option<usize>,
    /// The root's reasoning level when its file sets none
    /// ([`reasoning_effort`](Self::reasoning_effort)).
    reasoning_effort: Option<ReasoningEffort>,
    /// The compiled plugins `plugins:` may name ([`plugin`](Self::plugin)).
    plugins: BTreeMap<String, PluginFactory>,
    /// The deployment's ceiling on the self-improvement memory ([`si_memory_ceiling`](Self::si_memory_ceiling)).
    si_memory_ceiling: SiMemoryCeiling,
    /// The run's memory, when the deployment gave it one
    /// ([`si_memory_handle`](Self::si_memory_handle)).
    si_memory_handle: Option<SiMemoryHandle>,
    /// The groups the host defines ([`tool_group`](Self::tool_group)).
    host_groups: Vec<HostGroup>,
}

/// A group the host defines: its loader and its members, as the built-in groups have them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HostGroup {
    name: String,
    note: String,
    members: Vec<String>,
}

/// The plugins one agent runs, by registered name.
pub(crate) type NodePlugins = Vec<(String, Arc<dyn adam_plugin::Plugin>)>;

/// Makes a plugin from the options an agent file gives it.
#[derive(Clone)]
pub(crate) struct PluginFactory(Arc<MakePlugin>);

type MakePlugin = dyn Fn(&BTreeMap<String, String>) -> Arc<dyn adam_plugin::Plugin> + Send + Sync;

impl std::fmt::Debug for PluginFactory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PluginFactory")
    }
}

impl AgentDef {
    /// A definition from a manifest: `&AGENT` from `adam::include_agent!()`, or an
    /// [`AgentManifest`] from a directory.
    ///
    /// # Errors
    ///
    /// [`Error::Manifest`] when an embedded manifest cannot be decoded.
    pub fn from_manifest(manifest: impl IntoManifest) -> Result<Self, Error> {
        let files = manifest.skill_files();
        Ok(Self {
            manifest: manifest.into_manifest()?,
            aliases: Vec::new(),
            values: BTreeMap::new(),
            files,
            remote: RemoteSettings::default(),
            secrets: Secrets::default(),
            mcp: McpBinding::default(),
            run_skills: None,
            session_limits: SessionLimits::default(),
            max_parallel: None,
            reasoning_effort: None,
            plugins: BTreeMap::new(),
            si_memory_ceiling: SiMemoryCeiling::default(),
            si_memory_handle: None,
            host_groups: Vec::new(),
            general: true,
        })
    }

    /// Read the files the skills bundle (`references/`, `scripts/`, `assets/`) from `source`,
    /// the source the manifest came from, so that `read_skill_file` can serve them. Only a
    /// manifest made without its source needs this: an embedded agent brings its files, and
    /// [`from_source`](Self::from_source) calls this itself.
    ///
    /// The files are read now, once, so that a missing one is a startup error and a run never
    /// touches the disk.
    ///
    /// # Errors
    ///
    /// [`Error::Manifest`] when a file cannot be read, and [`Error::SkillTooLarge`] for a skill
    /// whose files are over [`SKILL_RESOURCE_LIMIT`](adam_agent_fs::SKILL_RESOURCE_LIMIT).
    pub fn resources_from(mut self, source: &impl ManifestSource) -> Result<Self, Error> {
        self.files = SkillFiles::read(&self.manifest, source)?;
        Ok(self)
    }

    /// One definition per agent of a source: one for an `agent/` package, one per directory of
    /// an `agents/` package. `strictness` decides whether warnings fail the load, as they do for
    /// a build script (`Strictness::Strict` is `build("agent").strict()`).
    ///
    /// # Errors
    ///
    /// [`Error::Manifest`] when the source cannot be read or has errors.
    pub fn from_source(
        source: &impl ManifestSource,
        strictness: Strictness,
    ) -> Result<Vec<Self>, Error> {
        source
            .load()?
            .into_package(strictness)?
            .agents
            .into_iter()
            .map(|agent| Self::from_manifest(agent)?.resources_from(source))
            .collect()
    }

    /// Leave `general` out: a root that declares no subagent then has no subagent and no session tool, as
    /// before ADR 0115. For a host that must never delegate, and for a test that pins an agent's
    /// own tools. A root that declares subagents is unchanged. Calling it makes the definition
    /// differ from what a deployment of the folder runs, so a host that serves a folder does not.
    #[must_use]
    pub fn without_general(mut self) -> Self {
        self.general = false;
        self
    }

    /// The root agent's name.
    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    /// The manifest this definition was made from.
    pub fn manifest(&self) -> &AgentManifest {
        &self.manifest
    }

    /// Add the MCP servers of `extra` to the root agent's own (`mcp.json`), so that
    /// `connect_mcp` (feature `mcp`) connects both and `bind` checks the sum. The servers of
    /// subagents are untouched. A name that both have is an error and nothing is added: a file
    /// that is added over an agent can never replace one of its servers. `file` names where
    /// `extra` came from, for the diagnostic.
    ///
    /// # Errors
    ///
    /// [`Error::Manifest`] with an [`Invalid`](adam_agent_fs::Error::Invalid) error that names `file`
    /// and every clashing server.
    pub fn with_extra_mcp(mut self, extra: McpConfig, file: &Path) -> Result<Self, Error> {
        let own = self.manifest.mcp.take().unwrap_or_default();
        match own.clone().merged_with(extra) {
            Ok(merged) => {
                self.manifest.mcp = Some(merged);
                Ok(self)
            }
            Err(names) => {
                let diagnostics = names
                    .iter()
                    .map(|name| {
                        Diagnostic::error(
                            file,
                            None,
                            format!(
                                "the server `{name}` is also in the agent's own `mcp.json`: \
                                 rename it in this file (a server of the agent is never replaced)"
                            ),
                        )
                    })
                    .collect();
                Err(Error::Manifest(adam_agent_fs::Error::Invalid {
                    diagnostics,
                }))
            }
        }
    }

    /// Read the file `file` (the `mcpServers` shape of `mcp.json`, parsed by the same loader) and
    /// add its servers with [`with_extra_mcp`](Self::with_extra_mcp). Returns the definition and
    /// what the loader warned about (an unknown key, a literal credential), for the caller to log.
    ///
    /// # Errors
    ///
    /// [`Error::Manifest`]: the file cannot be read ([`Io`](adam_agent_fs::Error::Io)), has errors
    /// (invalid JSON, a bad server: every finding, as `path:line: error: ...`), or names a server
    /// the agent already has.
    pub fn with_extra_mcp_file(self, file: &Path) -> Result<(Self, Vec<Diagnostic>), Error> {
        let text = std::fs::read_to_string(file).map_err(|source| {
            Error::Manifest(adam_agent_fs::Error::Io {
                path: file.to_path_buf(),
                source,
            })
        })?;
        let mut diagnostics = Vec::new();
        let config = adam_agent_fs::parse_mcp(file, &text, &mut diagnostics);
        let Some(config) = config.filter(|_| !diagnostics.iter().any(Diagnostic::is_error)) else {
            return Err(Error::Manifest(adam_agent_fs::Error::Invalid {
                diagnostics,
            }));
        };
        Ok((self.with_extra_mcp(config, file)?, diagnostics))
    }

    /// The names of the environment variables the MCP servers of this definition (every local
    /// agent's, extra servers included) refer to as `${NAME}` or `${NAME:-default}`, sorted: what
    /// a deployment hides from the processes the agent starts and registers with its redactor.
    /// Names only, never values.
    pub fn mcp_env_references(&self) -> BTreeSet<String> {
        let mut agents = Vec::new();
        mcp::local_agents(&self.manifest, &self.manifest.name, &mut agents);
        agents
            .into_iter()
            .filter_map(|(_, manifest)| manifest.mcp.as_ref())
            .flat_map(McpConfig::env_references)
            .collect()
    }

    /// Supply the value of a var of the root agent. It overrides the default under `vars`, and
    /// is the only way to give a value to a var declared without one (`vars: { repo: }`).
    #[must_use]
    pub fn var(self, name: impl Into<String>, value: impl ToString) -> Self {
        let root = self.manifest.name.clone();
        self.agent_var(root, name, value)
    }

    /// Supply the value of a var of another agent, by the name it is registered under
    /// (`coder/reviewer`). Naming an agent the definition does not contain fails at
    /// [`bind`](Self::bind).
    #[must_use]
    pub fn agent_var(
        mut self,
        agent: impl Into<String>,
        name: impl Into<String>,
        value: impl ToString,
    ) -> Self {
        self.values
            .entry(agent.into())
            .or_default()
            .insert(name.into(), value.to_string());
        self
    }

    /// Give an environment variable a value here, in code, for the agent files that read one:
    /// `auth: bearer:BILLING_TOKEN` on a remote subagent reads `BILLING_TOKEN`. A value given here
    /// wins over the [`secrets`](Self::secrets) source (the process environment by default), so a composition root that fetches its secrets from a
    /// vault (or a test) does not have to put them in the environment. The value is held as a
    /// secret: it is not shown by `Debug`, and no error carries it.
    #[must_use]
    pub fn env(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        Arc::make_mut(&mut self.secrets.env).insert(name.into(), SecretString::from(value.into()));
        self
    }

    /// Where a variable that agent files name and [`env`](Self::env) does not give is asked: the
    /// process environment by default, which is a server's. An application that embeds adam gives
    /// its own source, or [`NoSecrets`](adam_core::NoSecrets), which refuses every name (ADR 0047,
    /// decision 5). It serves the bearer tokens of remote subagents (asked at [`bind`](Self::bind))
    /// and the `${VAR}` of the `mcp.json` files (asked at `connect_mcp`, so call this first).
    #[must_use]
    pub fn secrets(mut self, source: adam_core::DynSecretSource) -> Self {
        self.secrets.source = source;
        self
    }

    /// Allow remote subagents at plain `http` URLs that are not this machine: for development, or
    /// a service of the same cluster (`A2A_ALLOW_INSECURE_REMOTES` in `adam-agent`). **The messages
    /// and the bearer token cross the network in clear text**, so the network must be trusted on
    /// its own (a NetworkPolicy that admits only the caller, or a mesh with mTLS). Even then a card
    /// cannot widen it: an `https` card is never answered with a plain-`http` interface, and plain
    /// `http` goes only to the card's own host. Off by default: `bind` refuses such a URL with
    /// [`Error::RemoteUrl`], and the client refuses an agent card that offers such an interface.
    /// `localhost`, `*.localhost` and loopback addresses never need it.
    #[must_use]
    pub fn allow_insecure_remotes(mut self, allow: bool) -> Self {
        self.remote.allow_insecure = allow;
        self
    }

    /// Give the assembly the process's own leaf (ADR 0109): a remote subagent whose card lists `COMPACT-COSE` is then called on the
    /// compact signed wire, signed with it, and a round that has the person's envelope (kept with the run, ADR 0110 decision 3) passes
    /// it on unchanged. A card without the interface, or a round without an envelope, uses the interfaces and the bearer as before.
    #[cfg(feature = "compact")]
    #[must_use]
    pub fn remote_leaf(mut self, leaf: Arc<adam_leaf::LeafHolder>) -> Self {
        self.remote.leaf = Some(leaf);
        self
    }

    /// What the deployment allows of the sessions of one conversation (ADR 0045 decision 5): the
    /// most open, the most working and the most rounds a session may have (default 16, 4 and 20).
    /// The root's file may **lower** each with `limits.max_open_sessions`,
    /// `limits.max_working_sessions` and `limits.max_session_rounds`, never raise it: a larger
    /// value is the deployment's, with a warning. A subagent's file has no say.
    #[must_use]
    pub fn session_limits(mut self, limits: SessionLimits) -> Self {
        self.session_limits = limits;
        self
    }

    /// The deployment's `MAX_PARALLEL_TOOL_CALLS` (1 to 32), for the bounds of the sessions
    /// ([`session_bounds`](Self::session_bounds), ADR 0054 decision 2). Every role that serves A2A
    /// gives it, so the control plane of a split deployment, which binds no agent, admits the same
    /// `start.config` the workers' session tools do. [`bind`](Self::bind) takes it as the agents'
    /// own limit too, unless [`BoundDef::max_parallel`](crate::BoundDef::max_parallel) says another:
    /// a worker sets the one value in both places. Unset: the loop's default, 10.
    #[must_use]
    pub fn session_max_parallel(mut self, n: usize) -> Self {
        self.max_parallel = Some(n);
        self
    }

    /// The root's reasoning level when its file sets none (ADR 0063 decision 8): an embedded
    /// engine's host gives the level its folder would, and the root's own `reasoning_effort` wins
    /// over it. It is the **root's only**: it never applies to a subagent, which has its own file.
    /// It wins over the agent's `model_preset` and the profile. It is checked against the root
    /// model's profile at [`BoundDef::model`](crate::BoundDef::model) — not at
    /// [`bind`](Self::bind), which does not know the model — and the refusal reports the value as
    /// `reasoning_effort` on the agent's file even when this setter supplied it
    /// ([`EffortSource::Folder`](crate::EffortSource::Folder)): the setting is the file's, whether
    /// a file or the host gave it, so the message names the agent and its file. A level the profile
    /// does not take is [`Error::ReasoningEffort`]. `None` (the default) sets nothing.
    #[must_use]
    pub fn reasoning_effort(mut self, effort: Option<ReasoningEffort>) -> Self {
        self.reasoning_effort = effort;
        self
    }

    /// The deployment's ceiling on the self-improvement memory (ADR 0081 decision 11): `SI_MEMORY`,
    /// `on` by default and `off` for a deployment that runs none. It reaches
    /// [`si_memory`](Self::si_memory), which the process reads to decide whether a run holds a
    /// memory at all.
    #[must_use]
    pub fn si_memory_ceiling(mut self, ceiling: SiMemoryCeiling) -> Self {
        self.si_memory_ceiling = ceiling;
        self
    }

    /// The run's memory: the store and the scope its two tools read and write (ADR 0081
    /// decision 6), built by the deployment ([`SiMemoryHandle`]).
    ///
    /// [`bind`](Self::bind) offers `si_recall` and `si_record` as one lazy group **only** when this
    /// is set and [`si_memory`](Self::si_memory) resolves `On`: a run with `si_memory: off`, with
    /// `SI_MEMORY=off`, or with no handle has neither tool nor loader, so its tool list is what it
    /// was.
    #[must_use]
    pub fn si_memory_handle(mut self, handle: SiMemoryHandle) -> Self {
        self.si_memory_handle = Some(handle);
        self
    }

    /// A group of tools the host defines, loaded on demand like the built-in ones: the loader
    /// `load__group__<name>` (and `find_tools`, for a `searchable` agent) says what `note` says,
    /// and a load adds the members to the next request.
    ///
    /// It applies to the root of a `searchable` agent, and only to the members the agent has
    /// (given to [`bind`](Self::bind) and selected by its `tools:`); a group with none is not
    /// made. Unlike a built-in group's tool, a member the instructions name still loads on
    /// demand: the host chose the group. A name another group has, or a tool that is a member
    /// of two groups, is refused at [`bind`](Self::bind) (`GroupName`, `GroupOverlap`). A lazy
    /// or `eager` agent offers the members in every request.
    #[must_use]
    pub fn tool_group(
        mut self,
        name: impl Into<String>,
        note: impl Into<String>,
        members: Vec<String>,
    ) -> Self {
        self.host_groups.push(HostGroup {
            name: name.into(),
            note: note.into(),
            members,
        });
        self
    }

    /// What the run's self-improvement memory is: the deployment's ceiling
    /// ([`si_memory_ceiling`](Self::si_memory_ceiling)) and the folder's `si_memory:` key, both
    /// read (ADR 0081 decision 11).
    ///
    /// Either can only narrow the other: a ceiling of [`SiMemoryCeiling::Off`] is
    /// [`SiMemorySetting::Off`] whatever the folder says, a folder's `si_memory: off` is
    /// [`SiMemorySetting::Off`] whatever the deployment allows, and an absent key follows the
    /// ceiling. Pure, so a control plane that serves the card reads what the workers that run the
    /// agent will do.
    #[must_use]
    pub fn si_memory(&self) -> SiMemorySetting {
        if self.si_memory_ceiling == SiMemoryCeiling::Off {
            return SiMemorySetting::Off;
        }
        match &self.manifest.frontmatter.si_memory {
            Some(SiMemoryKey::Word(SiMemoryWord::Off)) => SiMemorySetting::Off,
            Some(SiMemoryKey::Options(options)) => SiMemorySetting::On(options.clone()),
            Some(SiMemoryKey::Word(SiMemoryWord::On)) | None => {
                SiMemorySetting::On(SiMemoryOptions::default())
            }
        }
    }

    /// The limits the sessions of the root agent run under: the deployment's
    /// ([`session_limits`](Self::session_limits)) lowered by the root's file. Pure, and the same
    /// on every process role, so a control plane that serves the card without binding the agent
    /// (its `maxOpen`) reads what the workers that run it enforce.
    pub fn effective_session_limits(&self) -> SessionLimits {
        lowered_by_file(
            self.session_limits,
            self.manifest.frontmatter.limits.as_ref(),
            None,
        )
    }

    /// The deployment's declared model aliases ([ADR 0054] slice 11), which a session's `model`
    /// is checked against. Give the same list to the worker's
    /// [`BoundDef::model_aliases`](crate::BoundDef::model_aliases) so both roles admit the same
    /// configs.
    ///
    /// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
    #[must_use]
    pub fn model_aliases<I, S>(mut self, aliases: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.aliases = aliases.into_iter().map(Into::into).collect();
        self
    }

    /// What a person's `start.config` on a helper of the root is held to ([ADR 0054] decision 2),
    /// as `(name, bounds)` in the order the card lists the helpers: the very bounds
    /// [`Assembly::session_bounds`](crate::Assembly::session_bounds) gives the session tools of a
    /// worker, **without binding the agent**. `max_parallel_tool_calls` is the deployment's
    /// `MAX_PARALLEL_TOOL_CALLS` ([`session_max_parallel`](Self::session_max_parallel); the loop's
    /// 10 when unset), lowered by the helper's file; the rounds are
    /// [`effective_session_limits`](Self::effective_session_limits)'s. Give the definition the
    /// deployment's [`session_limits`](Self::session_limits) and `session_max_parallel` first, as a
    /// worker does.
    ///
    /// Both roles call one function (`bounds_of`), so a control plane that answers A2A and a worker
    /// that runs the rounds admit the same numbers in a `start.config`. **They do not admit the same
    /// tool names**: a worker knows the names of the tools it binds and refuses a concrete
    /// `deny_tools` entry no tool has (and, when every source declares what it can offer, any `tools`
    /// entry that selects none; a declared name may be a shape, `*__*` for a relayed
    /// `<server>__<tool>`); this control plane knows no name (`SessionBounds::tools` is empty), so it
    /// checks the shape alone and admits what a worker may still refuse. **Give both roles the same
    /// `MAX_PARALLEL_TOOL_CALLS` and `SESSION_MAX_ROUNDS`**: a control plane with a larger value
    /// would admit what a worker then narrows at run time, never the reverse. The model's window is
    /// a fact of the model, which neither role knows here: `context_window` is `None`, `admit`
    /// applies only its floor and the run takes the minimum with the model's window.
    ///
    /// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
    pub fn session_bounds(&self) -> Vec<(String, adam_runtime::SessionBounds)> {
        let max_rounds = self.effective_session_limits().max_rounds();
        session_targets(
            &self.manifest,
            &self.manifest.name,
            &self.remote,
            self.general,
        )
        .into_iter()
        .map(|target| {
            let bounds = crate::bounds::bounds_of(
                &self.manifest,
                &target,
                self.max_parallel,
                max_rounds,
                self.aliases.clone(),
                Vec::new(),
                false,
                target.skills.clone(),
            );
            (target.name, bounds)
        })
        .collect()
    }

    /// What each subagent's file says of its sessions (`session:`, [ADR 0089] decision 4), by the
    /// name the model writes in `agent`, in the order of the root's manifest: the `mode` and `wait`
    /// a `subagent_start` naming none gets, and the widest `mode` one may name. A subagent whose
    /// file has no block is [`SessionDefaults::default`]. The same list the session tools are made
    /// with, and made without binding, as [`session_bounds`](Self::session_bounds) is.
    ///
    /// [ADR 0089]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0089-every-child-is-a-session-and-the-one-shot-subagent-tool-goes.md
    pub fn session_defaults(&self) -> Vec<(String, SessionDefaults)> {
        session_targets(
            &self.manifest,
            &self.manifest.name,
            &self.remote,
            self.general,
        )
        .into_iter()
        .map(|target| (target.name, target.session))
        .collect()
    }

    /// What the root's A2A front serves `child-sessions/v1` for: each subagent of the root, local
    /// and remote, in the order of the manifest, with the time limit of its rounds, and the
    /// *effective* limits ([`effective_session_limits`](Self::effective_session_limits)). `None`
    /// when the root has no subagent: it has no session tools either. The same function on every
    /// process role and made without binding, so a control plane that never builds the agent
    /// serves the card and the sessions a worker's tools agree with.
    ///
    /// Only with the feature `sessions` (which `a2a` turns on).
    #[cfg(feature = "sessions")]
    pub fn child_sessions(&self) -> Option<adam_a2a_runtime::ChildSessions> {
        use adam_a2a_runtime::{ChildSessionAgent, ChildSessions};
        let limits = self.effective_session_limits();
        let helpers = session_targets(
            &self.manifest,
            &self.manifest.name,
            &self.remote,
            self.general,
        )
        .into_iter()
        .map(|helper| {
            let agent = ChildSessionAgent::new(helper.name, helper.agent, helper.description);
            let agent = if helper.remote { agent.remote() } else { agent };
            match helper.within {
                Some(within) => agent.within(within),
                None => agent,
            }
        })
        .collect::<Vec<_>>();
        if helpers.is_empty() {
            return None;
        }
        match ChildSessions::new(helpers, limits.max_open()) {
            Ok(sessions) => Some(sessions.with_limits(limits)),
            Err(problem) => {
                tracing::warn!(agent = %self.manifest.name, %problem, "no child sessions");
                None
            }
        }
    }

    /// Register, on a process that serves the A2A front but does not step the root's helpers, the
    /// starters of each of them, local and remote, under `<root>/<name>`: what a person's session
    /// round needs to be started there. A worker with the full agents
    /// ([`Assembly::register`](crate::Assembly::register)) steps them. An agent with no subagent
    /// registers nothing. Do not call it on a runtime that also registers the assembly: a second
    /// registration under a name replaces the first.
    ///
    /// A process that registers only starters holds no endpoint, so it cannot send the
    /// `CancelTask` of a remote round it cancels. The front follows a cancel of a round, or an idle expiry, of a session
    /// on a remote helper with a closing round (`adam_a2a_runtime::ChildSessionAgent::remote`),
    /// which a worker steps and whose `RemoteRoundAgent` cancels the task. Without the feature
    /// `remote` a remote subagent gets no starter: [`bind`](Self::bind) refuses it
    /// ([`Error::RemoteNotEnabled`]).
    #[must_use]
    pub fn session_starters(&self, builder: RuntimeBuilder) -> RuntimeBuilder {
        let root = &self.manifest.name;
        if self.manifest.subagents.is_empty() {
            // The copy of the root every root with no subagent has (ADR 0115).
            return if self.general {
                builder.starter(LlmStarter::new(format!("{root}/{GENERAL_SUBAGENT}")))
            } else {
                builder
            };
        }
        self.manifest
            .subagents
            .iter()
            .fold(builder, |builder, sub| match sub {
                Subagent::Local(child) => {
                    builder.starter(LlmStarter::new(format!("{root}/{}", child.name)))
                }
                #[cfg(feature = "remote")]
                Subagent::Remote(agent) => {
                    builder.starter(RemoteRoundStarter::new(format!("{root}/{}", agent.name)))
                }
                // No remote subagent binds without the feature, so none has rounds to start.
                #[cfg(not(feature = "remote"))]
                Subagent::Remote(_) => builder,
            })
    }

    /// How long a parent waits for the task of a remote subagent before the call is answered with
    /// an error result (default one hour; the remote task is left where it is). A zero is raised to
    /// one millisecond.
    #[must_use]
    pub fn remote_timeout(mut self, max_wait: Duration) -> Self {
        self.remote.max_wait = max_wait.max(Duration::from_millis(1));
        self
    }

    /// Let the **root** agent load skills that its run finds on the way (the skills of a
    /// repository it prepared), through `skills`: a name with a `/` (`<source>/<skill>`) goes to
    /// it, a name without never does. With it set the root always has `load_skill` and
    /// `read_skill_file`, and its prompt gets one fixed sentence about them (also when the folder
    /// has no skill of its own), so what a run finds is a tool result and never changes the
    /// system prompt or the tool list. Subagents get none. `skills: []` in the root's
    /// frontmatter turns skills off altogether: no tool, no sentence, and `skills` is never called.
    ///
    /// Calling this again replaces it.
    #[must_use]
    pub fn run_skills(mut self, skills: Arc<dyn RunSkills>) -> Self {
        self.run_skills = Some(RunSkillsHandle(skills));
        self
    }

    /// Give an agent the tools of its MCP servers, made by code of your own: a client other than
    /// `adam-mcp`, or a test double. `agent` is the name the agent is registered under (`coder`,
    /// `coder/researcher`); each tool must be named `<server>__<tool>` after a server of **that
    /// agent's own** `mcp.json`. An agent whose `mcp.json` lists servers must be given tools here
    /// or by `connect_mcp` (feature `mcp`), or [`bind`](Self::bind) refuses it. Calling this again
    /// for the same agent replaces the tools.
    ///
    /// Checked at [`bind`](Self::bind): [`Error::McpForeignTool`], [`Error::McpToolClash`],
    /// [`Error::McpUnknownAgent`].
    #[must_use]
    pub fn mcp_tools(mut self, agent: impl Into<String>, tools: ToolSet) -> Self {
        self.mcp.set(agent, None, tools);
        self
    }

    /// Register a compiled plugin under `name`, so that an agent file may list it in `plugins:`
    /// (ADR 0050, slice H6). A subagent runs the plugins of its parent. Registering a name again
    /// replaces it. Only compiled plugins are named: an agent file never declares a program.
    ///
    /// The same plugin serves every agent that names it; use [`plugin_with`](Self::plugin_with)
    /// when the options of the file matter.
    ///
    /// Checked at [`bind`](Self::bind): [`Error::UnknownPlugin`] for a name nobody registered.
    #[must_use]
    pub fn plugin(self, name: impl Into<String>, plugin: Arc<dyn adam_plugin::Plugin>) -> Self {
        self.plugin_with(name, move |_| Arc::clone(&plugin))
    }

    /// Like [`plugin`](Self::plugin), made from the `options` the agent file gives (empty for a
    /// bare name).
    #[must_use]
    pub fn plugin_with(
        mut self,
        name: impl Into<String>,
        make: impl Fn(&BTreeMap<String, String>) -> Arc<dyn adam_plugin::Plugin> + Send + Sync + 'static,
    ) -> Self {
        self.plugins
            .insert(name.into(), PluginFactory(Arc::new(make)));
        self
    }

    /// Connect to the MCP servers of the root agent's `mcp.json` and of each local subagent's, and
    /// keep their tools for [`bind`](Self::bind). Only with the feature `mcp`.
    ///
    /// Each agent gets its own connections: two directories that both name a server `linear`
    /// connect twice, with their own headers. `${VAR}` in the files is expanded from
    /// [`env`](Self::env) first and then from the [`secrets`](Self::secrets) source (the process
    /// environment by default), so a token given in code reaches a server the same way it reaches
    /// a remote subagent. Everything that can be wrong
    /// (an unset variable, `type: sse`, a local process the policy does not allow, a server that
    /// is down, an allow-list that names a tool the server lacks) is an error here, at startup:
    /// see `adam_mcp::McpServers::connect`.
    ///
    /// The connections live as long as the tools do: as long as the [`Assembly`](crate::Assembly)
    /// built from this definition. Call it after the [`env`](Self::env) and
    /// [`secrets`](Self::secrets) calls it should see, and once: it connects again each time. A
    /// `secrets` called later reaches the remote subagents at `bind`, not these servers.
    ///
    /// # Errors
    ///
    /// [`Error::Mcp`], naming the agent and its `mcp.json`, for the first server that fails.
    #[cfg(feature = "mcp")]
    pub async fn connect_mcp(mut self, policy: &adam_mcp::McpPolicy) -> Result<Self, Error> {
        let env = adam_mcp::Env::from_values(Arc::clone(&self.secrets.env))
            .source(Arc::clone(&self.secrets.source));
        let mut agents = Vec::new();
        mcp::local_agents(&self.manifest, &self.manifest.name, &mut agents);
        let mut connected = Vec::new();
        for (name, manifest) in agents {
            let Some(config) = mcp::declared(manifest) else {
                continue;
            };
            let servers = adam_mcp::McpServers::connect(config, &env, policy)
                .await
                .map_err(|source| {
                    Error::mcp(Origin::new(name.clone(), mcp::file_of(manifest)), source)
                })?;
            connected.push((
                name,
                config.clone(),
                servers.tools(),
                servers.instructions_by_server(),
                servers.prompt_commands(),
            ));
        }
        for (name, config, tools, instructions, prompts) in connected {
            self.mcp
                .set_connected(name, config, tools, instructions, prompts);
        }
        Ok(self)
    }

    /// The MCP binding, to keep across reloads (dev reload).
    #[cfg(all(feature = "dev", feature = "mcp"))]
    pub(crate) fn mcp_binding(&self) -> &McpBinding {
        &self.mcp
    }

    /// Replace the MCP binding: dev reload gives a fresh definition the connections made once.
    #[cfg(all(feature = "dev", feature = "mcp"))]
    pub(crate) fn with_mcp_binding(mut self, binding: McpBinding) -> Self {
        self.mcp = binding;
        self
    }

    /// Check the definition against the registered tools and render the prompts.
    ///
    /// Everything that can be wrong with the files, given these tools, is found here, at
    /// startup, and not in the middle of a run:
    ///
    /// * a name in `tools:` that no tool has ([`Error::UnknownTool`], with a "did you mean"),
    ///   or a pattern (`linear__*`) that matches none;
    /// * a `{{placeholder}}` that `vars` does not declare, a var that is declared and never
    ///   used, a var with no value, a value supplied for an undeclared var, or a `{{` that is
    ///   not a placeholder;
    /// * a value supplied for an agent the definition does not contain;
    /// * a `retry:` name that is not one of the agent's tools once they are all bound
    ///   ([`Error::UnknownRetryTool`], with a "did you mean"; a tool of a declared MCP server that
    ///   gave no tools is skipped with a warning), or an entry that is no policy
    ///   ([`Error::InvalidRetry`]).
    ///
    /// The root agent gets every registered tool when it has no `tools:`; a subagent gets none
    /// (decision D3 of `docs/reference/agent-files.md`), whatever its parent has. An agent that has
    /// subagents, the root or a subagent with its own, then gets the six session tools of
    /// `adam-llm-agent` (`subagent_start` and the others) after its own tools and its skills' tools:
    /// that is how it delegates ([ADR 0089]: every child is a session, and no tool is named after a
    /// subagent). One more thing is refused here:
    ///
    /// * a subagent named like a tool of the parent, like another subagent, or like one of the
    ///   session tools ([`Error::SubagentToolClash`]): the words the model reads for tools and for
    ///   subagents stay apart;
    ///
    /// A remote subagent (`a2a:`) takes the same name checks, and is checked here too: its URL must be https (or local, unless
    /// [`allow_insecure_remotes`](Self::allow_insecure_remotes)) and carry no credentials
    /// ([`Error::RemoteUrl`]), and the variable of its `auth: bearer:VAR` must hold a token
    /// ([`Error::RemoteAuth`]). The token is read now and kept in memory, and the network is not
    /// touched until the first round. Without the feature `remote` (on by default) there is no A2A
    /// client: the subagent is refused after the name checks and before any secret is read
    /// ([`Error::RemoteNotEnabled`]).
    ///
    /// An agent's MCP tools (`mcp.json`) come from its own directory only, and are part of the
    /// catalog `tools:` selects from, next to the registered tools (`tools: ['linear__*']`
    /// selects a server's tools; a subagent that lists none gets none). An agent whose `mcp.json`
    /// lists servers must have been given tools (`connect_mcp`, feature `mcp`, or
    /// [`mcp_tools`](Self::mcp_tools)): [`Error::McpNotConnected`] otherwise (fail closed). An
    /// empty set given for such an agent binds, with a warning naming the agent and its servers. The
    /// tools must come from the same `mcp.json` ([`Error::McpChanged`]), be named after its
    /// servers ([`Error::McpForeignTool`]) and not share a name with a registered tool
    /// ([`Error::McpToolClash`]).
    ///
    /// Nothing is built yet: the model and the state come next ([`BoundDef`]).
    ///
    /// [ADR 0089]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0089-every-child-is-a-session-and-the-one-shot-subagent-tool-goes.md
    ///
    /// # Errors
    ///
    /// The first problem found, in the order above; see [`Error`].
    pub fn bind(self, tools: ToolSet) -> Result<BoundDef, Error> {
        let catalog = Catalog::new(&tools)?;
        #[cfg(feature = "sessions")]
        let child_sessions = self.child_sessions();
        // An agent given MCP tools that the definition does not contain: a typo, found before the
        // walk, so that the message is about the name and not about a server that "is not
        // connected".
        let mut agents = Vec::new();
        mcp::local_agents(&self.manifest, &self.manifest.name, &mut agents);
        let agent_names: Vec<String> = agents.into_iter().map(|(name, _)| name).collect();
        if let Some(agent) = self.mcp.agents().find(|a| !agent_names.contains(a)) {
            return Err(Error::McpUnknownAgent {
                agent: agent.clone(),
                suggestion: closest(agent, agent_names.iter().map(String::as_str))
                    .map(str::to_owned),
                known: agent_names,
            });
        }
        let si_memory = match (&self.si_memory_handle, self.si_memory()) {
            (Some(handle), SiMemorySetting::On(_)) => Some(handle.clone()),
            _ => None,
        };
        let mut walk = Walk {
            general: self.general,
            catalog: &catalog,
            values: &self.values,
            files: &self.files,
            remote: &self.remote,
            secrets: &self.secrets,
            mcp: &self.mcp,
            plugins: &self.plugins,
            si_memory,
            host_groups: &self.host_groups,
            run_skills: self.run_skills.as_ref(),
            session_limits: lowered_by_file(
                self.session_limits,
                self.manifest.frontmatter.limits.as_ref(),
                Some(&self.manifest.name),
            ),
            // The host's level for the root when its file sets none (ADR 0063 decision 8).
            root_effort: self
                .reasoning_effort
                .map(|effort| effort.as_str().to_owned()),
            root_modes: None,
            nodes: Vec::new(),
            remotes: Vec::new(),
        };
        walk.agent(&self.manifest, self.manifest.name.clone(), None)?;
        let Walk {
            nodes,
            remotes,
            session_limits,
            ..
        } = walk;

        let known: Vec<String> = nodes.iter().map(|n| n.name.clone()).collect();
        for agent in self.values.keys() {
            if !known.contains(agent) {
                return Err(Error::UnknownAgent {
                    agent: agent.clone(),
                    suggestion: closest(agent, known.iter().map(String::as_str)).map(str::to_owned),
                    known,
                });
            }
        }
        let root = self.manifest.name.clone();
        let bound = BoundDef::new(self.manifest, nodes, remotes, session_limits)
            .with_default_max_parallel(self.max_parallel);
        #[cfg(feature = "sessions")]
        let bound = bound.with_child_sessions(child_sessions);
        #[cfg(feature = "mcp")]
        let bound = bound.with_prompt_commands(
            self.mcp
                .get(&root)
                .map(|given| given.prompts.clone())
                .unwrap_or_default(),
        );
        #[cfg(not(feature = "mcp"))]
        let _ = root;
        Ok(bound)
    }
}

/// The MCP tools of one agent: the tools `bind` may offer, and the names each server gave — from
/// the same check that ties a tool to its server ([`Walk::mcp_tools`]).
type McpTools = (Vec<(String, DynTool)>, BTreeMap<String, Vec<String>>);

/// One local agent, bound: its rendered prompt and its tools. The model comes later.
#[derive(Clone)]
pub(crate) struct Node {
    /// The registration name: `coder`, `coder/reviewer`.
    pub(crate) name: String,
    /// The index of the parent in the node list; `None` for the root.
    pub(crate) parent: Option<usize>,
    pub(crate) file: PathBuf,
    pub(crate) description: Option<String>,
    pub(crate) model: ModelRef,
    /// `reasoning_effort` of the agent's file (ADR 0063): the level its model calls ask for by
    /// default, as written. The assembly checks it against the model profile's levels.
    pub(crate) reasoning_effort: Option<String>,
    /// `model_preset` of the agent's file (ADR 0064): the named preset its model calls start from.
    pub(crate) model_preset: Option<String>,
    /// `urgency` of the agent's file (ADR 0098), as written, or its parent's when it says none: how
    /// long its model calls may wait when nobody waits for the run. The assembly checks the word.
    pub(crate) urgency: Option<String>,
    /// `model_fallback` of the agent's file (ADR 0064, amended 2026-11-23): the alias its run
    /// continues on, once, when its model is locked.
    pub(crate) model_fallback: Option<String>,
    pub(crate) prompt: String,
    /// The skills catalog the run's system prompt carries, rendered per request for a session's
    /// `skills` ([`DynSkillCatalog`], ADR 0054 slice 7); `None` when the agent has no skills.
    pub(crate) catalog: Option<DynSkillCatalog>,
    /// What follows the catalog in every request: the session tools' guide when the agent has
    /// them.
    pub(crate) tail: Option<String>,
    pub(crate) tools: Vec<(String, DynTool)>,
    pub(crate) limits: Limits,
    /// `limits.max_output_tokens` of the agent's file, as written (ADR 0064): the cap the agent
    /// asks for, before the preset, the model's profile and the fallback. `None` when the file
    /// says nothing.
    pub(crate) max_output_tokens: Option<u32>,
    /// `limits.max_parallel` of the agent's file: it lowers the deployment's setting for this
    /// agent, and a larger value is clamped to it (ADR 0049, ADR 0054 decision 3).
    pub(crate) max_parallel: Option<usize>,
    /// `retry:` of the agent's file: the retry policy per tool, by name, each one of its tools
    /// (ADR 0061). The agent's own; a subagent's are its file's.
    pub(crate) retry: Vec<(String, adam_agent_fs::RetryDef, adam_runtime::RetryPolicy)>,
    /// The plugins the agent runs, by name, in order: its parent's, then its own (ADR 0050, H6).
    pub(crate) plugins: NodePlugins,
    /// The outcome observer of the root's self-improvement memory, when the deployment asked for one
    /// (ADR 0081 decision 7). Not a plugin of the file: it is not listed by name and a subagent does
    /// not inherit it.
    pub(crate) outcome_observer: Option<Arc<dyn adam_plugin::Plugin>>,
    /// The skills the agent may use, in order.
    pub(crate) skills: Vec<String>,
    /// The skills whose body is in the prompt.
    pub(crate) preloaded: Vec<String>,
    /// The registration names of the subagents a session can be started on, sorted; empty for an
    /// agent with no subagent.
    pub(crate) session_agents: Vec<String>,
    /// The subagents a session can be started on, as [`session_roster`] found them (ADR 0054
    /// slice 1 part 2): the roster the session tools are made from, once the model — and with it
    /// the deployment's `MAX_PARALLEL_TOOL_CALLS` — is known. Empty for an agent with no subagent.
    pub(crate) session_targets: Vec<SessionTarget>,
    /// The agents that work the rounds of a session on a remote subagent, one per remote subagent
    /// of this agent.
    pub(crate) round_agents: Rounds,
    /// The `mcp.json` servers whose `when` loads them only when a run's task matches: the server
    /// and its keywords, in name order. [`AgentInfo::when`](crate::AgentInfo::when) carries them, so
    /// a definition that differs only in a `when` compares unequal to one that does not.
    pub(crate) when: Vec<(String, Vec<String>)>,
    /// `tools_loading` of the agent's file (ADR 0066, decision 1): `eager` offers every tool in
    /// every request, `lazy` (the default) lets a run load them in groups. Part of the info because
    /// an eager agent with a `when` server behaves differently: nothing is withheld.
    pub(crate) tools_loading: ToolsLoading,
    /// Sources this agent alone has, added at [`BoundDef::build`](crate::BoundDef): the
    /// `mcp.json` servers whose `when` loads them only when a run's task matches.
    pub(crate) sources: Vec<DynToolSource>,
    /// The modes of `agent-mode/v1` the **root** declares (ADR 0039, decision 3), on every agent:
    /// a child starts in its parent's mode, so its tools are narrowed by the same set.
    pub(crate) modes: Option<std::sync::Arc<crate::modes::Modes>>,
}

/// One subagent a session may be started on, as `bind` found it ([ADR 0054] slice 1 part 2). What
/// [`BoundDef::build`](crate::BoundDef) still needs to make its [`SessionBounds`]: the values of
/// the folder's own are on the subagent's [`Node`], and the rest is the deployment's, known only
/// once the model is.
///
/// The same list makes the helpers of `child-sessions/v1` ([`AgentDef::child_sessions`]), so the
/// card, the A2A front and the session tools cannot disagree about who a session may run on.
///
/// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
/// [`SessionBounds`]: adam_runtime::SessionBounds
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionTarget {
    /// The name the model writes in `agent`.
    pub(crate) name: String,
    /// The name it is registered under on the runtime (`coder/reviewer`).
    pub(crate) agent: String,
    pub(crate) description: String,
    /// The time limit of each of its rounds (`None`: none).
    pub(crate) within: Option<Duration>,
    pub(crate) remote: bool,
    /// The names of the skills its folder selects ([`skills::selected_names`]): what a session's
    /// `skills` may name (ADR 0054, slice 7). Empty for a remote subagent, which refuses the
    /// option.
    pub(crate) skills: Vec<String>,
    /// The file's `session:`: the defaults and the ceiling of a start (ADR 0089 decision 4).
    pub(crate) session: SessionDefaults,
    /// A copy of the root (`general`, ADR 0115): its rounds work on the model the person picked
    /// for the parent's message.
    pub(crate) copy: bool,
}

/// A remote (A2A) subagent, found on the way: what [`Assembly::remotes`](crate::Assembly::remotes) lists.
/// The agent that works its rounds is made in [`session_roster`].
#[derive(Debug, Clone)]
pub(crate) struct Remote {
    /// The registration name of the agent that owns it.
    pub(crate) parent: String,
    pub(crate) agent: adam_agent_fs::RemoteAgent,
}

/// The registered tools by name, in registration order.
struct Catalog {
    entries: Vec<(String, DynTool)>,
}

impl Catalog {
    fn new(tools: &ToolSet) -> Result<Self, Error> {
        let mut entries: Vec<(String, DynTool)> = Vec::new();
        for tool in tools {
            let name = tool.spec().name;
            if entries.iter().any(|(n, _)| *n == name) {
                return Err(Error::DuplicateTool { tool: name });
            }
            entries.push((name, tool.clone()));
        }
        Ok(Self { entries })
    }

    /// This catalog and `more` after it: the registered tools and one agent's own MCP tools.
    fn with(&self, more: &[(String, DynTool)]) -> Self {
        let mut entries = self.entries.clone();
        entries.extend(more.iter().cloned());
        Self { entries }
    }

    fn names(&self) -> Vec<String> {
        self.entries.iter().map(|(n, _)| n.clone()).collect()
    }

    fn get(&self, name: &str) -> Option<&(String, DynTool)> {
        self.entries.iter().find(|(n, _)| n == name)
    }
}

/// The walk over the agent tree, root first, each agent before its subagents.
struct Walk<'a> {
    /// Whether a root that declares no subagent has `general` ([`AgentDef::without_general`]).
    general: bool,
    catalog: &'a Catalog,
    values: &'a BTreeMap<String, BTreeMap<String, String>>,
    files: &'a SkillFiles,
    remote: &'a RemoteSettings,
    secrets: &'a Secrets,
    mcp: &'a McpBinding,
    plugins: &'a BTreeMap<String, PluginFactory>,
    /// What the root's run finds ([`AgentDef::run_skills`]); a subagent has none.
    run_skills: Option<&'a RunSkillsHandle>,
    /// What the sessions of every agent run under: the deployment's, lowered by the root's file.
    session_limits: SessionLimits,
    /// The root's reasoning level when its file sets none ([`AgentDef::reasoning_effort`]),
    /// as its wire word; it never applies to a subagent, which has its own file.
    root_effort: Option<String>,
    /// The root's modes (`modes/<name>.md`), once the root's tools are known: every agent of the
    /// assembly narrows by them, because a child run starts in its parent's mode.
    root_modes: Option<std::sync::Arc<crate::modes::Modes>>,
    /// The run's self-improvement memory, when the deployment gave one **and** the ceiling allows
    /// it (ADR 0081 decision 6): the root's tools, never a subagent's.
    si_memory: Option<SiMemoryHandle>,
    /// The groups the host defines ([`AgentDef::tool_group`]); the root's only.
    host_groups: &'a [HostGroup],
    nodes: Vec<Node>,
    remotes: Vec<Remote>,
}

impl Walk<'_> {
    /// The plugins of one agent: its parent's first, then its own that the parent does not have.
    /// A name nobody registered is [`Error::UnknownPlugin`].
    fn plugins_of(
        &self,
        origin: &Origin,
        manifest: &AgentManifest,
        parent: Option<usize>,
    ) -> Result<NodePlugins, Error> {
        let mut out: NodePlugins = parent
            .map(|index| self.nodes[index].plugins.clone())
            .unwrap_or_default();
        for entry in &manifest.frontmatter.plugins {
            let name = entry.name();
            let Some(factory) = self.plugins.get(name) else {
                let available: Vec<String> = self.plugins.keys().cloned().collect();
                return Err(Error::UnknownPlugin {
                    origin: origin.clone(),
                    plugin: name.to_owned(),
                    suggestion: closest(name, available.iter().map(String::as_str))
                        .map(str::to_owned),
                    available,
                });
            };
            if out.iter().all(|(have, _)| have != name) {
                out.push((name.to_owned(), (factory.0)(&entry.options())));
            }
        }
        Ok(out)
    }

    fn agent(
        &mut self,
        manifest: &AgentManifest,
        name: String,
        parent: Option<usize>,
    ) -> Result<(), Error> {
        let origin = Origin::new(name.clone(), manifest.path.clone());
        // The agent's own MCP tools, checked, then chosen from with the registered ones. The
        // grouping by server comes from the same loop that decides which server a tool belongs to.
        let (own_mcp, mcp_by_server) = self.mcp_tools(manifest, &name)?;
        let catalog = self.catalog.with(&own_mcp);
        let mut tools = resolve_tools(
            &origin,
            manifest.frontmatter.tools.as_ref(),
            parent.is_none(),
            &catalog,
        )?;
        let mut prompt = render_prompt(&origin, manifest, self.values.get(&name))?;
        // The servers whose `when` makes them groups: their tools are withheld by the source below
        // until the task holds a keyword or the run loads the group, and their instructions are the
        // group's note.
        //
        // An `eager` folder keeps every tool in every request (ADR 0066, decision 1): a `when`
        // withholds nothing, so its server's section stays in the prompt as it did before lazy
        // loading existed.
        let eager = manifest.frontmatter.tools_loading == ToolsLoading::Eager;
        // A `searchable` agent (ADR 0066 amended, ADR 0115) has every MCP server as a group, `when`
        // or not, and finds them with `find_tools`; a server with no keyword loads only by the
        // loader or the search.
        let searchable = manifest.frontmatter.tools_loading == ToolsLoading::Searchable;
        let triggers: Vec<(String, Vec<String>)> = if eager {
            Vec::new()
        } else {
            mcp::declared(manifest)
                .into_iter()
                .flat_map(|config| config.servers.iter())
                .filter_map(|(server, entry)| match entry.when() {
                    Some(when) => Some((server.clone(), when.keywords.clone())),
                    None if searchable => Some((server.clone(), Vec::new())),
                    None => None,
                })
                .collect()
        };
        // What `find_tools` searches: every group bound below, and whether the agent's copy has it.
        let mut finder_groups: Vec<(Arc<crate::groups::Groups>, bool)> = Vec::new();
        // What the agent's MCP servers said about themselves, once, here: the prompt is the same
        // for every model call of the process, so the cached prefix holds. A triggered server's
        // section is its group's note: `Groups` gives it to the first prompt when the task loads
        // the group, and to the load's result when the run loads it.
        if let Some(given) = self.mcp.get(&name) {
            let eager: Vec<(String, String)> = given
                .instructions
                .iter()
                .filter(|(server, _)| !triggers.iter().any(|(triggered, _)| triggered == server))
                .cloned()
                .collect();
            let text = crate::mcp::join_sections(&eager);
            if !text.is_empty() {
                prompt.push_str("\n\n");
                prompt.push_str(&text);
            }
        }
        // The loaders reserve `load__`: a registered tool with the prefix is refused at bind even
        // when this agent does not select it (the catalogue is the host's), and so is a selected
        // MCP tool (a server named `load` is refused earlier, but a hand-built config may slip).
        if let Some(reserved) = self
            .catalog
            .names()
            .into_iter()
            .chain(tools.iter().map(|(tool, _)| tool.clone()))
            .find(|tool| tool.starts_with(adam_llm_agent::RESERVED_LOADER_PREFIX))
        {
            return Err(Error::ReservedLoaderName {
                origin: origin.clone(),
                tool: reserved,
            });
        }
        let mut sources: Vec<DynToolSource> = Vec::new();
        if !triggers.is_empty() {
            // Each server whose `when` did not match the task is one group, named after the
            // server: its tools are withheld until the group's loader is called (or the task holds
            // one of its keywords), and its instructions are the group's note, said in the load's
            // result rather than in the prompt (ADR 0066, decisions 2 and 3).
            let defs: Vec<crate::groups::Group> = triggers
                .iter()
                .map(|(server, keywords)| {
                    // Only the tools this agent selected: a load may not offer a tool the agent
                    // was never given (its `tools:` narrowed the server's list).
                    let members: Vec<String> = mcp_by_server
                        .get(server)
                        .map(|names| {
                            names
                                .iter()
                                .filter(|name| tools.iter().any(|(selected, _)| selected == *name))
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    let note = self
                        .mcp
                        .get(&name)
                        .and_then(|given| {
                            given
                                .instructions
                                .iter()
                                .find(|(named, _)| named == server)
                                .map(|(_, text)| text.clone())
                        })
                        .unwrap_or_default();
                    crate::groups::Group::for_server(server.clone(), note, members)
                        .with_keywords(keywords.clone())
                })
                .collect();
            let groups = Arc::new(crate::groups::Groups::bind(&origin, defs, &tools)?);
            tools.extend(groups.loader_tools());
            sources.push(groups.clone());
            finder_groups.push((groups, true));
        }
        // The built-in tools of the screen, the plan and the web are groups of a `searchable`
        // agent; an agent whose own instructions name one keeps it in every request (a tool the
        // model forgets it has is worse than a token saved).
        if searchable && parent.is_none() {
            let named = |tool: &str| mentions(&prompt, tool);
            let mut defs: Vec<crate::groups::Group> = Vec::new();
            for (group, note, members) in BUILTIN_GROUPS {
                let members: Vec<String> = members
                    .iter()
                    .copied()
                    .filter(|member| !named(member) && tools.iter().any(|(have, _)| have == member))
                    .map(str::to_owned)
                    .collect();
                if !members.is_empty() {
                    defs.push(crate::groups::Group::new(group, note, members));
                }
            }
            // The groups the host defined: the same loaders, a member the instructions name still
            // loads on demand (the host chose the group).
            for host in self.host_groups {
                let members: Vec<String> = host
                    .members
                    .iter()
                    .filter(|member| tools.iter().any(|(have, _)| have == *member))
                    .cloned()
                    .collect();
                if !members.is_empty() {
                    defs.push(crate::groups::Group::new(
                        host.name.clone(),
                        host.note.clone(),
                        members,
                    ));
                }
            }
            if !defs.is_empty() {
                let groups = Arc::new(crate::groups::Groups::bind(&origin, defs, &tools)?);
                tools.extend(groups.loader_tools());
                sources.push(groups.clone());
                finder_groups.push((groups, true));
            }
        }
        // The self-improvement memory's two tools load as one group, and only when this run has a
        // memory (ADR 0081 decision 6): `off`, or no handle from the deployment, leaves the tool
        // list exactly as it was, so the golden of a folder that does not use it does not move.
        // What the self-improvement memory added: the root's own, never its copy's (ADR 0081
        // decision 6, ADR 0115).
        let mut si_tools: Vec<String> = Vec::new();
        let mut si_source: Option<DynToolSource> = None;
        if parent.is_none()
            && let Some(handle) = &self.si_memory
        {
            let mut members = Vec::new();
            for tool in handle.tools() {
                members.push(tool.spec().name);
                tools.push((tool.spec().name, tool));
            }
            let member_names = members.clone();
            let defs = vec![crate::groups::Group::new(
                adam_llm_agent::SI_MEMORY_GROUP,
                "What this agent has already learnt here: the problems it met, the remedies it \
                 tried, what it predicted and what it saw. Call `si_recall` before solving \
                 something that looks familiar; `si_record` writes what you learn.",
                members,
            )];
            let groups = Arc::new(crate::groups::Groups::bind(&origin, defs, &tools)?);
            let loaders = groups.loader_tools();
            si_tools = member_names
                .into_iter()
                .chain(loaders.iter().map(|(name, _)| name.clone()))
                .collect();
            tools.extend(loaders);
            let source: DynToolSource = groups.clone();
            si_source = Some(Arc::clone(&source));
            sources.push(source);
            finder_groups.push((groups, false));
        }
        // An agent that has an MCP tool can get a long result that is kept and paged: it reads the
        // rest with `read_output` (a folder agent keeps it in the run's state, up to 4 MiB).
        let has_mcp_tool = tools
            .iter()
            .any(|(n, _)| own_mcp.iter().any(|(m, _)| m == n));
        if has_mcp_tool && !tools.iter().any(|(n, _)| n == adam_llm_agent::READ_OUTPUT) {
            tools.push((
                adam_llm_agent::READ_OUTPUT.to_owned(),
                Arc::new(adam_llm_agent::ReadOutput),
            ));
        }
        // The folder's own text ends here: the skills catalog and the session tools' guide are
        // rendered per run, after it, so a session narrows the catalog and the root's prefix stays
        // the same bytes (ADR 0054 slice 7, ADR 0044).
        let base = std::mem::take(&mut prompt);
        let registered = tools.len();
        let AgentSkills {
            names: skills,
            preloaded,
            catalog,
        } = add_skills(
            &origin,
            manifest,
            self.files,
            self.run_skills.filter(|_| parent.is_none()),
            &mut tools,
        )?;
        // The tools `add_skills` appended, so a clash can say whose tool it hit.
        let skill_tools: Vec<String> = tools[registered..].iter().map(|(n, _)| n.clone()).collect();
        let mcp_names: Vec<String> = own_mcp.iter().map(|(n, _)| n.clone()).collect();
        // The session tools (ADR 0045) go to every agent that has subagents: they are how it
        // delegates, at any depth of the folder (ADR 0089 slice C4).
        let Roster {
            agents: session_agents,
            targets: session_targets,
            rounds: round_agents,
        } = session_roster(
            &origin,
            parent.is_none() && self.general,
            manifest,
            &Taken {
                skill_tools: &skill_tools,
                mcp_tools: &mcp_names,
            },
            self.remote,
            self.secrets,
            &tools,
        )?;
        // An agent that has the session tools reads what they are, after the skills catalog: the
        // same bytes for the same helpers, whatever the deployment's limits (ADR 0054 decision 9).
        // It follows the catalog in every request, so it is the prompt's tail.
        // A root whose only helper is the default `general` keeps the six tools and their guide
        // behind one loader, a group (ADR 0066, ADR 0115): the first request grows by the loader
        // and the model still knows it can start a helper. A root that declares helpers, and an
        // `eager` folder, keep them in every request.
        let helpers_group = parent.is_none()
            && !eager
            && !session_targets.is_empty()
            && (searchable || (self.general && manifest.subagents.is_empty()));
        let mut helpers_loader: Option<(String, DynToolSource)> = None;
        if helpers_group {
            let roster: Vec<adam_llm_agent::SessionAgent> = session_targets
                .iter()
                .map(|target| adam_llm_agent::SessionAgent {
                    name: target.name.clone(),
                    agent: target.agent.clone(),
                    description: target.description.clone(),
                    within: target.within,
                    remote: target.remote,
                    bounds: adam_runtime::SessionBounds::default(),
                    session: target.session,
                })
                .collect();
            // Only to name and describe the tools: the ones the agent calls are made at `model`,
            // with their real bounds, and have the same names and specs.
            let provisional: Vec<(String, DynTool)> = SessionTools::new(roster)
                .tools()
                .into_iter()
                .map(|tool| (tool.spec().name, tool))
                .collect();
            let mut group = crate::groups::Group::new(
                HELPERS_GROUP,
                SessionTools::guide_for(session_targets.iter().map(|target| target.name.as_str())),
                provisional.iter().map(|(name, _)| name.clone()).collect(),
            );
            group.short_note = HELPERS_NOTE.to_owned();
            let groups = Arc::new(crate::groups::Groups::bind(
                &origin,
                vec![group],
                &provisional,
            )?);
            let loaders = groups.loader_tools();
            let loader_name = loaders.first().map(|(name, _)| name.clone());
            tools.extend(loaders);
            let source: DynToolSource = groups.clone();
            sources.push(Arc::clone(&source));
            finder_groups.push((groups, false));
            helpers_loader = loader_name.map(|name| (name, source));
        }
        // `find_tools`: the one search over every group above (ADR 0066 amended). The copy of the
        // root searches the groups it has.
        let mut copy_finder: Option<DynTool> = None;
        if searchable && !finder_groups.is_empty() {
            if tools
                .iter()
                .any(|(tool, _)| tool == crate::groups::FIND_TOOLS)
            {
                return Err(Error::ReservedLoaderName {
                    origin: origin.clone(),
                    tool: crate::groups::FIND_TOOLS.to_owned(),
                });
            }
            let all: Vec<Arc<crate::groups::Groups>> =
                finder_groups.iter().map(|(g, _)| Arc::clone(g)).collect();
            if let Some(finder) = crate::groups::FindTools::new(all) {
                tools.push((crate::groups::FIND_TOOLS.to_owned(), Arc::new(finder)));
            }
            let kept: Vec<Arc<crate::groups::Groups>> = finder_groups
                .iter()
                .filter(|(_, kept)| *kept)
                .map(|(g, _)| Arc::clone(g))
                .collect();
            copy_finder = crate::groups::FindTools::new(kept).map(|f| Arc::new(f) as DynTool);
        }
        let tail = (!session_targets.is_empty() && !helpers_group).then(|| {
            SessionTools::guide_for(session_targets.iter().map(|target| target.name.as_str()))
        });
        let retry = retry_policies(&origin, manifest, &tools)?;
        let plugins = self.plugins_of(&origin, manifest, parent)?;
        // The root's modes: a name in a mode's `tools:` is one of the agent's tools (fail closed),
        // and every agent narrows by the same set (a child starts in its parent's mode). The
        // session tools are made at `model`, after this, and are the agent's all the same: a mode
        // that names them keeps them, so it can still delegate (ADR 0089 slice C4).
        if parent.is_none() {
            let mut offered: Vec<String> = tools.iter().map(|(name, _)| name.clone()).collect();
            if !session_targets.is_empty() {
                offered.extend(SESSION_TOOLS.iter().map(|name| (*name).to_owned()));
            }
            self.root_modes = resolve_modes(&origin, manifest, &offered)?;
        }
        let index = self.nodes.len();
        let root_declares_none = parent.is_none() && self.general && manifest.subagents.is_empty();
        self.nodes.push(Node {
            name: name.clone(),
            parent,
            file: manifest.path.clone(),
            description: manifest.frontmatter.description.clone(),
            model: manifest
                .frontmatter
                .model
                .clone()
                .unwrap_or(ModelRef::Inherit),
            reasoning_effort: manifest
                .frontmatter
                .reasoning_effort
                .clone()
                .or_else(|| parent.is_none().then(|| self.root_effort.clone()).flatten()),
            model_preset: manifest.frontmatter.model_preset.clone(),
            urgency: manifest.frontmatter.urgency.clone().or_else(|| {
                parent
                    .and_then(|p| self.nodes.get(p))
                    .and_then(|p| p.urgency.clone())
            }),
            model_fallback: manifest.frontmatter.model_fallback.clone(),
            prompt: base,
            catalog,
            tail,
            tools,
            limits: limits(manifest.frontmatter.limits.as_ref()),
            max_output_tokens: manifest
                .frontmatter
                .limits
                .as_ref()
                .and_then(|file| file.max_output_tokens),
            max_parallel: manifest
                .frontmatter
                .limits
                .as_ref()
                .and_then(|file| file.max_parallel)
                .map(|n| usize::try_from(n).unwrap_or(usize::MAX)),
            retry,
            plugins,
            outcome_observer: if parent.is_none() {
                self.si_memory
                    .as_ref()
                    .and_then(SiMemoryHandle::outcome_observer)
            } else {
                None
            },
            skills,
            preloaded,
            session_agents,
            session_targets,
            round_agents,
            when: triggers,
            tools_loading: manifest.frontmatter.tools_loading,
            sources,
            modes: self.root_modes.clone(),
        });
        if root_declares_none {
            // What the copy does not have: the root's memory, and the loader of the helper tools.
            let mut left_out = si_tools.clone();
            let mut left_sources: Vec<DynToolSource> = si_source.iter().cloned().collect();
            if let Some((loader, source)) = &helpers_loader {
                left_out.push(loader.clone());
                left_sources.push(Arc::clone(source));
            }
            // The copy searches only the groups it has: not the helper tools, not the memory.
            let finder_swap = |tools: &mut Vec<(String, DynTool)>| {
                if let Some(at) = tools
                    .iter()
                    .position(|(tool, _)| tool == crate::groups::FIND_TOOLS)
                {
                    match &copy_finder {
                        Some(finder) => tools[at].1 = Arc::clone(finder),
                        None => {
                            tools.remove(at);
                        }
                    }
                }
            };
            self.copy_of_root(index, &left_out, &left_sources, finder_swap);
        }
        for sub in &manifest.subagents {
            match sub {
                Subagent::Local(child) => {
                    self.agent(child, format!("{name}/{}", child.name), Some(index))?;
                }
                Subagent::Remote(remote) => self.remotes.push(Remote {
                    parent: name.clone(),
                    agent: remote.clone(),
                }),
            }
        }
        Ok(())
    }
}

impl Walk<'_> {
    /// The copy of the root that a root declaring no subagent has, `root/general` (ADR 0115): the
    /// root's node as it was made, so what the copy has is what the root has and nothing is made
    /// twice (its MCP servers are the root's connections, not new ones). What it does not have:
    ///
    /// * the session tools and their guide: it has no subagent, so a copy never has a copy;
    /// * the self-improvement memory (`left_out`, `left_sources`), which is the root's alone (ADR 0081
    ///   decision 6), and the observer of its outcomes.
    ///
    /// Everything else a deployment gives every agent (the host's hooks, sources and state, the
    /// access tier and the modes) is given to this node as to any other, when the assembly builds it.
    fn copy_of_root(
        &mut self,
        root: usize,
        left_out: &[String],
        left_sources: &[DynToolSource],
        finder_swap: impl FnOnce(&mut Vec<(String, DynTool)>),
    ) {
        let mut copy = self.nodes[root].clone();
        copy.name = format!("{}/{GENERAL_SUBAGENT}", copy.name);
        copy.parent = Some(root);
        copy.description = Some(GENERAL_DESCRIPTION.to_owned());
        copy.tail = None;
        copy.session_agents = Vec::new();
        copy.session_targets = Vec::new();
        copy.round_agents = Rounds::default();
        copy.outcome_observer = None;
        copy.tools.retain(|(tool, _)| !left_out.contains(tool));
        finder_swap(&mut copy.tools);
        copy.sources
            .retain(|source| !left_sources.iter().any(|gone| Arc::ptr_eq(source, gone)));
        self.nodes.push(copy);
    }

    /// The MCP tools of one agent: what was connected or supplied for it, checked against its own
    /// `mcp.json` and the registered tools. Empty when it has no servers.
    fn mcp_tools(&self, manifest: &AgentManifest, name: &str) -> Result<McpTools, Error> {
        let declared = mcp::declared(manifest);
        let servers: Vec<String> = declared
            .map(|config| config.servers.keys().cloned().collect())
            .unwrap_or_default();
        let origin = Origin::new(name, mcp::file_of(manifest));
        let Some(given) = self.mcp.get(name) else {
            return if servers.is_empty() {
                Ok((Vec::new(), BTreeMap::new()))
            } else {
                Err(Error::McpNotConnected { origin, servers })
            };
        };
        if given.config.as_ref().is_some_and(|c| Some(c) != declared) {
            return Err(Error::McpChanged { origin });
        }
        let mut entries: Vec<(String, DynTool)> = Vec::new();
        let mut by_server: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for tool in &given.tools {
            let tool_name = tool.spec().name;
            // The one place a tool is tied to its server: the name check below and the grouping
            // the selector reads come from this find.
            let Some(server) = servers.iter().find(|server| {
                tool_name
                    .strip_prefix(server.as_str())
                    .is_some_and(|rest| rest.starts_with("__"))
            }) else {
                return Err(Error::McpForeignTool {
                    origin,
                    tool: tool_name,
                    servers,
                });
            };
            if entries.iter().any(|(n, _)| *n == tool_name) {
                return Err(Error::DuplicateTool { tool: tool_name });
            }
            if self.catalog.get(&tool_name).is_some() {
                return Err(Error::McpToolClash {
                    origin,
                    tool: tool_name,
                });
            }
            by_server
                .entry(server.clone())
                .or_default()
                .push(tool_name.clone());
            entries.push((tool_name, Arc::clone(tool)));
        }
        if entries.is_empty() && !servers.is_empty() {
            // Not refused: an empty set can be meant (supplied by hand, or servers that offer no
            // tool this agent can use). But it is never silent.
            tracing::warn!(
                agent = %name,
                servers = ?servers,
                "the agent's mcp.json lists servers, and it has no MCP tool"
            );
        }
        Ok((entries, by_server))
    }
}

/// What [`add_skills`] found for one agent: the skills its file selects, the preloaded ones, and
/// the catalog the system prompt carries.
struct AgentSkills {
    /// The names it selects, preloaded included.
    names: Vec<String>,
    /// The ones whose body is in the prompt.
    preloaded: Vec<String>,
    /// The catalog, `None` for an agent with no skill.
    catalog: Option<DynSkillCatalog>,
}

/// Give the agent its skills: the tools `load_skill` and `read_skill_file` after the agent's own,
/// and the catalog its system prompt carries ([`PromptCatalog`]). What it found — the selected and
/// preloaded names and the catalog, `None` for an agent without skills — is an [`AgentSkills`].
/// The catalog is **not** appended to the prompt here: the run renders it, with the session's
/// selection when it has one (ADR 0054, slice 7).
///
/// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
fn add_skills(
    origin: &Origin,
    manifest: &AgentManifest,
    files: &SkillFiles,
    run: Option<&RunSkillsHandle>,
    tools: &mut Vec<(String, DynTool)>,
) -> Result<AgentSkills, Error> {
    // `skills: []` is off for everything: what the run finds too.
    let off = matches!(
        &manifest.frontmatter.skills,
        Some(SkillSelection::Named(names)) if names.is_empty()
    );
    let run = run.filter(|_| !off);
    let set = match skills::resolve(origin, manifest, files)? {
        Some(set) => set,
        None if run.is_some() => SkillSet::empty(),
        None => {
            return Ok(AgentSkills {
                names: Vec::new(),
                preloaded: Vec::new(),
                catalog: None,
            });
        }
    };
    let set = Arc::new(set);
    let added = set.tools(run);
    for tool in &added {
        let name = tool.spec().name;
        if tools.iter().any(|(n, _)| *n == name) {
            return Err(Error::ReservedToolName {
                origin: origin.clone(),
                tool: name,
            });
        }
    }
    tools.extend(added.into_iter().map(|tool| (tool.spec().name, tool)));
    let catalog: DynSkillCatalog = Arc::new(skills::PromptCatalog {
        set: Arc::clone(&set),
        run: run.is_some(),
    });
    Ok(AgentSkills {
        names: set.names(),
        preloaded: set.preloaded(),
        catalog: Some(catalog),
    })
}

/// Where some of an agent's tools came from, so that a name clash can say whose tool it hit.
struct Taken<'a> {
    /// The tools `add_skills` appended.
    skill_tools: &'a [String],
    /// The agent's own MCP tools (selected or not: only a selected one is in `tools`).
    mcp_tools: &'a [String],
}

/// What [`session_roster`] found for one agent: what its session tools are made from.
struct Roster {
    /// The registration names of its subagents, sorted: what the loop's turn-end wait names.
    agents: Vec<String>,
    /// Its subagents, in the order of the manifest.
    targets: Vec<SessionTarget>,
    /// The agents that work the rounds of its remote subagents.
    rounds: Rounds,
}

/// The subagents of the agent as its six session tools offer them (ADR 0045, ADR 0089 slice C4):
/// the roster, in the order of the manifest, and an agent of its own for the rounds of each remote
/// one. Nothing is offered under a subagent's name: a subagent is the `agent` of a
/// `subagent_start`. A name must still not be one the agent's model already reads for something
/// else (a tool, another subagent, one of the session tools), and a remote subagent is checked
/// against the deployment's rules here, before any model is needed.
fn session_roster(
    origin: &Origin,
    is_root: bool,
    manifest: &AgentManifest,
    taken: &Taken<'_>,
    remote: &RemoteSettings,
    secrets: &Secrets,
    tools: &[(String, DynTool)],
) -> Result<Roster, Error> {
    // The subagents checked so far, by name, with the file of each.
    let mut subagents: Vec<(&str, &std::path::Path)> = Vec::new();
    #[cfg_attr(not(feature = "remote"), allow(unused_mut))]
    let mut rounds = Rounds::default();
    for sub in &manifest.subagents {
        let (name, file) = match sub {
            Subagent::Local(child) => (child.name.as_str(), child.path.as_path()),
            Subagent::Remote(agent) => (agent.name.as_str(), agent.path.as_path()),
        };
        let clash = if let Some((_, file)) = subagents.iter().find(|(n, _)| *n == name) {
            Some(ToolClash::Subagent {
                file: file.to_path_buf(),
            })
        } else if tools.iter().any(|(n, _)| n == name) {
            // Whose tool it is depends on what `add_skills` and the MCP servers added, not on
            // the name: without skills, a registered tool may be called `load_skill`.
            Some(if taken.skill_tools.iter().any(|t| t == name) {
                ToolClash::SkillTool
            } else if taken.mcp_tools.iter().any(|t| t == name) {
                ToolClash::McpTool {
                    server: name.split_once("__").map_or(name, |(s, _)| s).into(),
                }
            } else {
                ToolClash::Tool
            })
        } else {
            None
        };
        let sub_origin = Origin::new(format!("{}/{name}", origin.agent), file);
        if name.starts_with(adam_llm_agent::RESERVED_LOADER_PREFIX) {
            return Err(Error::ReservedLoaderName {
                origin: sub_origin,
                tool: name.to_owned(),
            });
        }
        if let Some(clash) = clash {
            return Err(Error::SubagentToolClash {
                origin: sub_origin,
                parent: origin.agent.clone(),
                tool: name.to_owned(),
                clash,
            });
        }
        match sub {
            Subagent::Local(_) => {}
            // The rounds of a session on it are runs of an agent of its own, which holds the
            // connection: the URL and the token are checked now, the network touched at the first
            // round.
            #[cfg(feature = "remote")]
            Subagent::Remote(agent) => {
                let endpoint = RemoteEndpoint::bind(&sub_origin, agent, remote, secrets)?;
                if agent.files {
                    // Never silent: the file asks for what no round does (ADR 0089 slice C4).
                    tracing::warn!(
                        agent = %sub_origin.agent,
                        file = %file.display(),
                        "`files: true` has no effect: a remote subagent's round describes each file \
                         of the answer in a line and shares none"
                    );
                }
                rounds.push(RemoteRoundAgent::new(
                    sub_origin.agent.clone(),
                    Arc::new(endpoint),
                    remote.max_wait,
                ));
            }
            // Refused before any secret is read: this build has no A2A client to call it with.
            #[cfg(not(feature = "remote"))]
            Subagent::Remote(_) => {
                let _ = secrets;
                return Err(Error::RemoteNotEnabled { origin: sub_origin });
            }
        }
        subagents.push((name, file));
    }
    // A helper that declares no subagent has no session tool; the root that declares none has the
    // six, with the one target `general` (ADR 0115).
    if manifest.subagents.is_empty() && !is_root {
        return Ok(Roster {
            agents: Vec::new(),
            targets: Vec::new(),
            rounds,
        });
    }
    // The five tools come after the agent's own and its skills' tools, and are named so that a
    // clash with a tool or a subagent is found now.
    for name in SESSION_TOOLS {
        if tools.iter().any(|(n, _)| n == name) || subagents.iter().any(|(n, _)| *n == name) {
            let clash = manifest
                .subagents
                .iter()
                .find_map(|sub| match sub {
                    Subagent::Local(child) if child.name == name => Some(child.path.clone()),
                    Subagent::Remote(agent) if agent.name == name => Some(agent.path.clone()),
                    _ => None,
                })
                .map_or(ToolClash::Tool, |file| ToolClash::Subagent { file });
            return Err(Error::SubagentToolClash {
                origin: origin.clone(),
                parent: origin.agent.clone(),
                tool: name.to_owned(),
                clash,
            });
        }
    }
    // The six tools themselves are made at `BoundDef::build`, where the deployment's
    // `MAX_PARALLEL_TOOL_CALLS` and the model are known: each subagent's bounds need both (ADR
    // 0054 slice 1 part 2). Their names and order are fixed here, so a clash is still found
    // before a model is needed, and `AgentInfo::tools` names them.
    let targets = session_targets(manifest, &origin.agent, remote, is_root);
    let mut agents: Vec<String> = targets.iter().map(|t| t.agent.clone()).collect();
    agents.sort();
    Ok(Roster {
        agents,
        targets,
        rounds,
    })
}

/// The subagents of an agent a session can be started on, in the order of the manifest: the one
/// list the session tools, the card and the A2A front are made from, so they cannot disagree. A
/// local subagent's rounds are limited by its `limits.max_minutes`, a remote one's by the
/// deployment's remote wait.
fn session_targets(
    manifest: &AgentManifest,
    root: &str,
    remote: &RemoteSettings,
    is_root: bool,
) -> Vec<SessionTarget> {
    if manifest.subagents.is_empty() {
        // A root that declares no subagent has one, `general`: a copy of itself (ADR 0115). A
        // helper that declares none has none, so a copy never has a copy.
        return if is_root {
            vec![general_target(manifest, root)]
        } else {
            Vec::new()
        };
    }
    manifest
        .subagents
        .iter()
        .map(|sub| match sub {
            Subagent::Local(child) => SessionTarget {
                name: child.name.clone(),
                agent: format!("{root}/{}", child.name),
                description: child.frontmatter.description.clone().unwrap_or_default(),
                within: run_limit(child.frontmatter.limits.as_ref()),
                remote: false,
                skills: skills::selected_names(child),
                session: session_defaults(child.frontmatter.session),
                copy: false,
            },
            Subagent::Remote(agent) => SessionTarget {
                name: agent.name.clone(),
                agent: format!("{root}/{}", agent.name),
                description: agent.description.clone(),
                within: Some(remote.max_wait),
                remote: true,
                skills: Vec::new(),
                session: session_defaults(agent.session),
                copy: false,
            },
        })
        .collect()
}

/// The name of the subagent every root that declares none has: a copy of the root, with its own
/// context (ADR 0115). A folder that declares a subagent has exactly those, and no `general`
/// unless it declares one of that name itself.
pub const GENERAL_SUBAGENT: &str = "general";

/// The group whose loader holds the session tools of a root that has only `general`.
const HELPERS_GROUP: &str = "helpers";

/// The built-in tools a `searchable` agent loads by group: the group, the line its loader and
/// `find_tools` say it is for, and its members (those the agent has). A tool the agent's own
/// instructions name stays in every request.
const BUILTIN_GROUPS: [(&str, &str, &[&str]); 3] = [
    (
        "screen",
        "show a table, cards, a diagram or a diff on the person's screen",
        &["show", "ui_catalog"],
    ),
    (
        "plan",
        "write down a plan for the work and tick its steps off",
        &["plan_work", "plan_check", "plan_add"],
    ),
    (
        "web",
        "search the web for pages that answer a question, and read a page",
        &["web_search", "web_fetch"],
    ),
];

/// Whether `text` names the tool `name`: the name, not inside a longer word of letters, digits or
/// underscores.
fn mentions(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let before = text[..at].chars().next_back().is_none_or(|c| !word(c));
        let after = text[at + name.len()..]
            .chars()
            .next()
            .is_none_or(|c| !word(c));
        before && after
    })
}

/// What the loader of that group says it is for.
const HELPERS_NOTE: &str = "start a helper, a copy of yourself, to look into something on the side";

/// What the model reads of `general` in `subagent_start`.
const GENERAL_DESCRIPTION: &str = "A copy of you, with an empty context of its own: your instructions, model, skills and tools. \
     Give it a piece of work that can be done apart from this conversation, and say everything it needs to know.";

/// The one target of a root with no declared subagent: a copy of the root, from its own file. Its
/// time limit, skills and `session:` are what a declared subagent's would be, read from the
/// root's file, so the bounds, the card and the tools agree on them.
fn general_target(manifest: &AgentManifest, root: &str) -> SessionTarget {
    SessionTarget {
        name: GENERAL_SUBAGENT.to_owned(),
        agent: format!("{root}/{GENERAL_SUBAGENT}"),
        description: GENERAL_DESCRIPTION.to_owned(),
        within: run_limit(manifest.frontmatter.limits.as_ref()),
        remote: false,
        skills: skills::selected_names(manifest),
        session: SessionDefaults::default(),
        copy: true,
    }
}

/// The deployment's session limits lowered by the root's file: each value of the file that is
/// larger than the deployment's is the deployment's, and with `warn_for` (the agent's name) it
/// says so once. `max_working` stays at most `max_open`.
fn lowered_by_file(
    deployment: SessionLimits,
    file: Option<&FileLimits>,
    warn_for: Option<&str>,
) -> SessionLimits {
    let Some(file) = file else {
        return deployment;
    };
    if let Some(agent) = warn_for {
        for (key, setting, asked, allowed) in [
            (
                "max_open_sessions",
                "SESSION_MAX_OPEN",
                file.max_open_sessions,
                deployment.max_open(),
            ),
            (
                "max_working_sessions",
                "SESSION_MAX_WORKING",
                file.max_working_sessions,
                deployment.max_working(),
            ),
            (
                "max_session_rounds",
                "SESSION_MAX_ROUNDS",
                file.max_session_rounds,
                deployment.max_rounds(),
            ),
        ] {
            if let Some(asked) = asked.filter(|asked| *asked > allowed) {
                tracing::warn!(
                    agent,
                    asked,
                    allowed,
                    key,
                    setting,
                    "a `limits` entry is more than the deployment allows; the sessions run under the allowed number"
                );
            }
        }
    }
    deployment.lowered_by(
        file.max_open_sessions,
        file.max_working_sessions,
        file.max_session_rounds,
    )
}

/// A subagent file's `session:` as `subagent_start` applies it (ADR 0089 decision 4): its `mode`,
/// the default and the ceiling, and its `wait`, a default. No block is no default.
fn session_defaults(file: Option<SessionDef>) -> SessionDefaults {
    let Some(SessionDef { mode, wait }) = file else {
        return SessionDefaults::default();
    };
    SessionDefaults {
        mode: mode.map(session_mode),
        wait,
    }
}

/// The runtime's mode for a file's word. No wildcard: a mode added to either enum fails to compile
/// here (Rule 3).
fn session_mode(file: SessionModeDef) -> SessionMode {
    match file {
        SessionModeDef::OneShot => SessionMode::OneShot,
        SessionModeDef::Sealed => SessionMode::Sealed,
        SessionModeDef::Open => SessionMode::Open,
    }
}

/// The time limit of a subagent's run: `limits.max_minutes` of its file, 30 minutes when it says
/// nothing, none for `0`. The loader refuses more than a day; a hand-made value is clamped.
fn run_limit(file: Option<&FileLimits>) -> Option<Duration> {
    let minutes = file
        .and_then(|limits| limits.max_minutes)
        .unwrap_or(DEFAULT_SUBAGENT_MINUTES);
    (minutes > 0)
        .then(|| Duration::from_secs(u64::from(minutes.min(adam_agent_fs::MAX_MINUTES_LIMIT)) * 60))
}

/// The loop's limits: what the frontmatter sets, the loop's default for the rest.
pub(crate) fn limits(file: Option<&FileLimits>) -> Limits {
    let default = Limits::default();
    let Some(file) = file else {
        return default;
    };
    Limits {
        max_turns: file.max_turns.unwrap_or(default.max_turns),
        max_tool_calls: file.max_tool_calls.unwrap_or(default.max_tool_calls),
        max_output_tokens: file.max_output_tokens.unwrap_or(default.max_output_tokens),
        max_history_tokens: file
            .max_history_tokens
            .unwrap_or(default.max_history_tokens),
    }
}

/// The root's modes, resolved against the names of the tools the agent ends up with, `available`
/// (ADR 0039, decision 3): a
/// pattern is expanded (one that matches nothing is an error), a plain name the agent does not have
/// is dropped with a warning (a deployment's environment decides some tools, and a folder's `tools:`
/// may narrow them: a mode only narrows what exists, so it can never widen anything by it), and
/// exactly one mode is the default (the loader checked it). `None` for a folder without `modes/`.
fn resolve_modes(
    origin: &Origin,
    manifest: &AgentManifest,
    available: &[String],
) -> Result<Option<std::sync::Arc<crate::modes::Modes>>, Error> {
    use crate::modes::{Modes, ResolvedMode};

    if manifest.modes.is_empty() {
        return Ok(None);
    }
    let mut resolved = Vec::with_capacity(manifest.modes.len());
    for mode in &manifest.modes {
        let at = origin.in_file(mode.path.clone());
        let allowed = match &mode.tools {
            None => None,
            Some(ToolList::All) => Some(available.to_vec()),
            Some(ToolList::Named(names)) => {
                let mut chosen: Vec<String> = Vec::new();
                for wanted in names {
                    if wanted.contains('*') {
                        let mut any = false;
                        for name in available.iter().filter(|name| glob(wanted, name)) {
                            any = true;
                            if !chosen.contains(name) {
                                chosen.push(name.clone());
                            }
                        }
                        if !any {
                            return Err(Error::NoToolMatches {
                                origin: at.clone(),
                                pattern: wanted.clone(),
                                available: available.to_vec(),
                            });
                        }
                    } else if available.iter().any(|name| name == wanted) {
                        if !chosen.contains(wanted) {
                            chosen.push(wanted.clone());
                        }
                    } else {
                        // A tool the deployment does not offer (one a setting adds), or one the
                        // agent's own `tools:` left out: the mode cannot offer it either, and a
                        // warning says the list is not what its author thought.
                        tracing::warn!(
                            agent = %at.agent,
                            mode = %mode.name,
                            tool = %wanted,
                            suggestion = closest(wanted, available.iter().map(String::as_str)),
                            "a mode's `tools` names a tool the agent does not have; it is left out"
                        );
                    }
                }
                Some(chosen)
            }
        };
        resolved.push(ResolvedMode {
            name: mode.name.clone(),
            title: mode.title.clone(),
            description: mode.description.clone(),
            tools: allowed,
            prompt: mode.prompt.clone(),
        });
    }
    let default = manifest
        .modes
        .iter()
        .find(|mode| mode.default)
        .map_or_else(|| manifest.modes[0].name.clone(), |mode| mode.name.clone());
    Ok(Modes::new(resolved, default).map(std::sync::Arc::new))
}

/// The tools an agent gets, by name, in the order its `tools:` lists them.
fn resolve_tools(
    origin: &Origin,
    list: Option<&ToolList>,
    is_root: bool,
    catalog: &Catalog,
) -> Result<Vec<(String, DynTool)>, Error> {
    let names = match list {
        // A root agent with no `tools:` gets everything registered; a subagent gets nothing.
        None if is_root => return Ok(catalog.entries.clone()),
        None => return Ok(Vec::new()),
        Some(ToolList::All) => return Ok(catalog.entries.clone()),
        Some(ToolList::Named(names)) => names,
    };
    let mut chosen: Vec<(String, DynTool)> = Vec::new();
    let mut add = |entry: &(String, DynTool)| {
        if !chosen.iter().any(|(n, _)| *n == entry.0) {
            chosen.push(entry.clone());
        }
    };
    for wanted in names {
        if wanted.contains('*') {
            let mut any = false;
            for entry in catalog.entries.iter().filter(|(n, _)| glob(wanted, n)) {
                any = true;
                add(entry);
            }
            if !any {
                return Err(Error::NoToolMatches {
                    origin: origin.clone(),
                    pattern: wanted.clone(),
                    available: catalog.names(),
                });
            }
        } else if let Some(entry) = catalog.get(wanted) {
            add(entry);
        } else {
            let available = catalog.names();
            return Err(Error::UnknownTool {
                origin: origin.clone(),
                tool: wanted.clone(),
                suggestion: closest(wanted, available.iter().map(String::as_str))
                    .map(str::to_owned),
                available,
            });
        }
    }
    Ok(chosen)
}

/// The policies of `retry:` (ADR 0061, decision 6), each for one of the agent's `tools`: its own,
/// the MCP servers' (connected before binding, so known here) and the skill and subagent tools.
fn retry_policies(
    origin: &Origin,
    manifest: &AgentManifest,
    tools: &[(String, DynTool)],
) -> Result<Vec<(String, adam_agent_fs::RetryDef, adam_runtime::RetryPolicy)>, Error> {
    let mut policies = Vec::new();
    let declared: Vec<&String> = mcp::declared(manifest)
        .map(|config| config.servers.keys().collect())
        .unwrap_or_default();
    for (tool, def) in &manifest.frontmatter.retry {
        // A tool of a declared server that gave no tools (an `optional` one that is down, an empty
        // set given in code): the server is already warned about, and its policy waits for it.
        if let Some((server, _)) = tool.split_once("__")
            && declared.iter().any(|d| d.as_str() == server)
            && !tools.iter().any(|(name, _)| {
                name.strip_prefix(server)
                    .is_some_and(|r| r.starts_with("__"))
            })
        {
            tracing::warn!(
                agent = %origin.agent,
                tool = %tool,
                server = %server,
                "the MCP server of a `retry` entry gave no tools; the entry is not used"
            );
            continue;
        }
        if !tools.iter().any(|(name, _)| name == tool) {
            let available: Vec<String> = tools.iter().map(|(name, _)| name.clone()).collect();
            return Err(Error::UnknownRetryTool {
                origin: origin.clone(),
                tool: tool.clone(),
                suggestion: closest(tool, available.iter().map(String::as_str)).map(str::to_owned),
                available,
            });
        }
        let invalid = |reason: &str| Error::InvalidRetry {
            origin: origin.clone(),
            tool: tool.clone(),
            reason: reason.to_owned(),
        };
        let attempts = def
            .attempts
            .filter(|n| (1..=adam_agent_fs::MAX_RETRY_ATTEMPTS).contains(n))
            .ok_or_else(|| invalid("`attempts` is from 1 to 20"))?;
        let (Some(initial), Some(bound)) = (def.initial_backoff(), def.bound()) else {
            return Err(invalid("a backoff is not a duration"));
        };
        if initial.max(bound) > adam_agent_fs::MAX_RETRY_BACKOFF {
            return Err(invalid("a backoff is over 1h"));
        }
        if def.max_backoff.is_some() && bound < initial {
            return Err(invalid("`max_backoff` is shorter than `backoff`"));
        }
        let mut policy = adam_runtime::RetryPolicy::new(attempts).with_backoff(initial, bound);
        if def.multiplier.is_some() {
            let factor = def
                .factor()
                .filter(|m| *m > 0.0)
                .ok_or_else(|| invalid("`multiplier` is not a positive number"))?;
            policy = policy.with_multiplier(factor);
        }
        if let Some(on) = &def.on {
            let classes = adam_runtime::RetryClasses::from_names(on.iter().map(String::as_str))
                .map_err(|name| invalid(&format!("`{name}` is not a retryable class")))?;
            if classes == adam_runtime::RetryClasses::NONE {
                return Err(invalid("`on` names no class"));
            }
            policy = policy.with_retry_on(classes);
        }
        policies.push((tool.clone(), def.clone(), policy));
    }
    Ok(policies)
}

/// Render the prompt of one agent: `instructions.md` and each `instructions/*.md`, then joined
/// the way [`Instructions::prompt`] joins them.
fn render_prompt(
    origin: &Origin,
    manifest: &AgentManifest,
    supplied: Option<&BTreeMap<String, String>>,
) -> Result<String, Error> {
    let declared = &manifest.frontmatter.vars;
    let no_values = BTreeMap::new();
    let supplied = supplied.unwrap_or(&no_values);

    // The files of the prompt. A part sits in `instructions/` next to the instructions file.
    let parts_dir = manifest.path.with_file_name("instructions");
    let files: Vec<(PathBuf, &str)> =
        std::iter::once((manifest.path.clone(), manifest.instructions.body.as_str()))
            .chain(
                manifest
                    .instructions
                    .parts
                    .iter()
                    .map(|p| (parts_dir.join(&p.file), p.body.as_str())),
            )
            .collect();

    let mut parsed: Vec<(PathBuf, Vec<Piece>)> = Vec::with_capacity(files.len());
    for (file, text) in files {
        let pieces = template::parse(text).map_err(|syntax| Error::Template {
            origin: origin.in_file(&file),
            line: syntax.line,
            problem: syntax.problem,
        })?;
        parsed.push((file, pieces));
    }

    let declared_names = || declared.keys().map(String::as_str);
    let mut used: BTreeSet<&str> = BTreeSet::new();
    for (file, pieces) in &parsed {
        for piece in pieces {
            let Piece::Var { name, line } = piece else {
                continue;
            };
            if !declared.contains_key(name) {
                return Err(Error::UnknownVar {
                    origin: origin.in_file(file),
                    line: *line,
                    var: name.clone(),
                    suggestion: closest(name, declared_names()).map(str::to_owned),
                    declared: declared_names().map(str::to_owned).collect(),
                });
            }
            used.insert(name);
        }
    }
    if let Some(name) = supplied.keys().find(|n| !declared.contains_key(*n)) {
        return Err(Error::UnknownVarValue {
            origin: origin.clone(),
            var: name.clone(),
            suggestion: closest(name, declared_names()).map(str::to_owned),
            declared: declared_names().map(str::to_owned).collect(),
        });
    }
    if let Some(name) = declared_names().find(|n| !used.contains(n)) {
        return Err(Error::UnusedVar {
            origin: origin.clone(),
            var: name.to_owned(),
        });
    }
    let mut values = declared.clone();
    values.extend(supplied.clone());
    if let Some(name) = used
        .iter()
        .find(|n| values.get(**n).is_none_or(String::is_empty))
        .copied()
    {
        return Err(Error::UnsetVar {
            origin: origin.clone(),
            var: (*name).to_owned(),
        });
    }

    let mut rendered = parsed
        .iter()
        .map(|(_, pieces)| template::render(pieces, &values));
    let body = rendered.next().unwrap_or_default();
    let parts = manifest
        .instructions
        .parts
        .iter()
        .zip(rendered)
        .map(|(part, body)| InstructionPart {
            file: part.file.clone(),
            body,
        })
        .collect();
    Ok(Instructions { body, parts }.prompt())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One agent whose file carries `extra` as additional frontmatter lines.
    fn def_with(extra: &str) -> AgentDef {
        let root = tempfile::tempdir().expect("a temporary directory");
        std::fs::create_dir_all(root.path().join("agent")).expect("the folder");
        std::fs::write(
            root.path().join("agent/instructions.md"),
            format!("---\nname: chat\ndescription: Chats.\ntools: []\n{extra}---\nHello.\n"),
        )
        .expect("the instructions");
        AgentDef::from_source(&adam_agent_fs::Dir::new(root.path()), Strictness::Lenient)
            .expect("a loadable folder")
            .remove(0)
    }

    /// ADR 0081 decision 11: the folder's `off` is off whatever the deployment allows, the
    /// deployment's `off` is off whatever the folder says, and an absent key follows the ceiling.
    #[test]
    fn a_folder_says_off_and_the_deployment_says_off_and_either_wins() {
        assert_eq!(
            def_with("si_memory: off\n").si_memory(),
            SiMemorySetting::Off
        );
        assert_eq!(
            def_with("si_memory: off\n")
                .si_memory_ceiling(SiMemoryCeiling::On)
                .si_memory(),
            SiMemorySetting::Off,
            "the folder's off is off"
        );
        assert_eq!(
            def_with("si_memory: on\n")
                .si_memory_ceiling(SiMemoryCeiling::Off)
                .si_memory(),
            SiMemorySetting::Off,
            "SI_MEMORY=off beats a folder's on"
        );
        assert_eq!(
            def_with("")
                .si_memory_ceiling(SiMemoryCeiling::Off)
                .si_memory(),
            SiMemorySetting::Off,
            "an absent key follows the ceiling"
        );
        assert_eq!(
            def_with("").si_memory(),
            SiMemorySetting::On(SiMemoryOptions::default()),
            "on by default"
        );
    }

    /// ADR 0081 decision 6, the wiring: a run with a memory is offered the two tools and their
    /// loader; `si_memory: off`, a ceiling of `off`, or no handle leaves the tool list untouched.
    #[test]
    fn a_run_with_a_memory_gets_the_two_tools_and_their_group() {
        use adam_memory::{InProcessSiMemory, Scope, Scrubber, Settings};

        let handle = || {
            let memory = Arc::new(InProcessSiMemory::new(Settings::new(Scrubber::new(
                |text: &str| text.to_owned(),
            ))));
            SiMemoryHandle::one_caller(memory, Scope::agent("dep", "-", "chat"), "caller")
        };
        let tools_of = |def: AgentDef| -> Vec<String> {
            def.bind(ToolSet::new())
                .expect("a bindable folder")
                .tool_names()
        };

        let on = tools_of(def_with("si_memory: on\n").si_memory_handle(handle()));
        for name in [
            adam_llm_agent::SI_RECALL,
            adam_llm_agent::SI_RECORD,
            "load__group__memory",
        ] {
            assert!(on.iter().any(|tool| tool == name), "{name} in {on:?}");
        }

        let off = tools_of(def_with("si_memory: off\n").si_memory_handle(handle()));
        assert!(!off.iter().any(|tool| tool.starts_with("si_")), "{off:?}");
        assert!(
            !off.iter().any(|tool| tool == "load__group__memory"),
            "{off:?}"
        );

        let ceiling = tools_of(
            def_with("si_memory: on\n")
                .si_memory_ceiling(SiMemoryCeiling::Off)
                .si_memory_handle(handle()),
        );
        assert!(
            !ceiling.iter().any(|tool| tool.starts_with("si_")),
            "SI_MEMORY=off with a handle offers nothing: {ceiling:?}"
        );

        let no_handle = tools_of(def_with("si_memory: on\n"));
        assert!(
            !no_handle.iter().any(|tool| tool.starts_with("si_")),
            "{no_handle:?}"
        );
    }

    /// A folder that names options turns memory on and keeps them, so the run reads the bounds it
    /// wrote rather than the defaults.
    #[test]
    fn a_folder_that_names_options_keeps_them() {
        let setting = def_with("si_memory:\n  recall: false\n  preload_kib: 8\n").si_memory();
        let SiMemorySetting::On(ref options) = setting else {
            panic!("options are on");
        };
        assert_eq!(options.recall, Some(false));
        assert_eq!(options.preload_kib, Some(8));
        assert!(setting.is_on());
    }

    #[test]
    fn a_subagents_run_limit_is_30_minutes_unless_its_file_says_otherwise() {
        let minutes = |m: Option<u32>| {
            let limits = FileLimits {
                max_minutes: m,
                ..FileLimits::default()
            };
            run_limit(Some(&limits))
        };
        let min = |n: u64| Some(Duration::from_secs(n * 60));
        assert_eq!(run_limit(None), min(30));
        assert_eq!(minutes(None), min(30));
        assert_eq!(minutes(Some(5)), min(5));
        assert_eq!(minutes(Some(0)), None, "0 is no limit");
        assert_eq!(minutes(Some(1_440)), min(1_440));
        assert_eq!(minutes(Some(99_999)), min(1_440), "clamped to a day");
    }

    #[test]
    fn limits_take_the_file_over_the_default() {
        assert_eq!(limits(None), Limits::default());
        let set = FileLimits {
            max_turns: Some(7),
            max_history_tokens: Some(0),
            ..FileLimits::default()
        };
        let got = limits(Some(&set));
        assert_eq!(got.max_turns, 7);
        assert_eq!(got.max_history_tokens, 0);
        assert_eq!(got.max_tool_calls, Limits::default().max_tool_calls);
        assert_eq!(got.max_output_tokens, Limits::default().max_output_tokens);
    }

    #[test]
    fn an_omitted_history_budget_is_the_loops_default() {
        let set = FileLimits {
            max_turns: Some(7),
            ..FileLimits::default()
        };
        assert_eq!(
            limits(Some(&set)).max_history_tokens,
            adam_llm_agent::DEFAULT_MAX_HISTORY_TOKENS
        );
        assert_eq!(
            limits(None).max_history_tokens,
            adam_llm_agent::DEFAULT_MAX_HISTORY_TOKENS
        );
    }
}
