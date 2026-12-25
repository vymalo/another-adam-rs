//! [`Engine`] and [`EngineBuilder`]: the runtime and its worker on the host's tokio runtime, and
//! every call through the code the A2A server calls.

use adam_cell::{Cell, Lazy};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use a2a::{Message, Part, Role, Task};
use adam_a2a::{
    BackendError, CHILD_SESSIONS_EXTENSION, Caller, PROMPT_STATEMENT_EXTENSION, STEER_EXTENSION,
    TaskBackend, TaskQuery,
};
use adam_a2a_runtime::{
    Commands, FILE_REF_TYPE, RuntimeTaskBackend, carries_questions_answer, default_inbound,
    task_id_for, vymalo_inbound,
};
use adam_agent_fs::{AgentManifest, Command, Subagent};
use adam_assembly::AgentDef;
use adam_budget::{DeviceRules, DynAdmission, Throttled};
use adam_code_tools::PersonDir;
use adam_core::{
    ConversationScope, DynSecretSource, DynStore, DynTurnKeys, RunId, RunQuery, RunStatus, TurnKeys,
};
use adam_device_state::{DeviceReadings, DeviceState, DynDeviceState};
use adam_llm_agent::{DEFAULT_MAX_PARALLEL, HookSet, Plugin, StepIo, ToolSet};
use adam_model::{DynModel, ModelProfiles, ReasoningEffort};
use adam_runtime::{
    BroadcastSink, FileRef, RetryPolicy, RunView, Runtime, RuntimeBuilder, RuntimeError,
    SCHEDULE_CONVERSATION_PREFIX, SessionLimits,
};
use adam_ui::Ui;
use tokio::sync::{RwLock, RwLockReadGuard, oneshot, watch};
use tokio::task::AbortHandle;

use crate::events::EngineSink;
use crate::{
    ApprovalRequest, ConversationId, Decision, Delivered, EngineError, Firing, FiringQuery,
    ListQuery, Page, RunEvents, RunFile, RunInfo, RunState, Say, SayPart, SessionHelper,
    SessionInfo, StartSession, Turn, default_secrets,
};

/// Why a firing a host cancelled ended (#289).
const FIRING_CANCEL_REASON: &str = "cancelled by the host";

/// The page token of [`Engine::firings`]: the position of the page's last firing and the schedule
/// the query names, so a token of another query is refused.
mod firing_token {
    use adam_core::RunId;
    use adam_core::time::Timestamp;

    use crate::EngineError;

    pub(super) fn write(filter: &str, at: Timestamp, run: RunId) -> String {
        format!("{at}|{run}|{filter}")
    }

    pub(super) fn read(token: &str, filter: &str) -> Result<(Timestamp, RunId), EngineError> {
        let bad = || EngineError::Invalid("the page token is not one of this query's".to_owned());
        let mut parts = token.splitn(3, '|');
        let at = parts.next().and_then(|t| t.parse().ok()).ok_or_else(bad)?;
        let run = parts
            .next()
            .and_then(|r| uuid::Uuid::parse_str(r).ok())
            .map(RunId)
            .ok_or_else(bad)?;
        (parts.next() == Some(filter))
            .then_some((at, run))
            .ok_or_else(bad)
    }
}

/// The one subject every call of an engine is made as: the engine serves one person, and the
/// backend scopes runs to a subject. Not `anonymous`, which the backend lets continue nothing.
const SUBJECT: &str = "adam-engine";

/// The default of [`Limits::event_capacity`].
const DEFAULT_EVENT_CAPACITY: usize = 256;

/// The largest [`Limits::event_capacity`]: the channel allocates every slot at once.
const MAX_EVENT_CAPACITY: usize = 1 << 16;

/// What the engine runs within. Set the fields on [`Limits::default`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Limits {
    /// Runs stepped at the same time (the runtime's `concurrency`). Default 4, at least 1.
    pub concurrency: usize,
    /// Tool calls of one model turn run at the same time, for every agent; an agent's file may
    /// lower it. Default 10, 1 to 32.
    pub max_parallel_tools: usize,
    /// How long a run stays leased to the worker without renewal. Default 30 s; zero is refused.
    pub lease_ttl: Duration,
    /// The live events the engine's ring holds, every run's together: a reader of
    /// [`Engine::events`] that falls further behind loses the oldest and is told
    /// ([`EngineEvent::Behind`](crate::EngineEvent::Behind)). The channel rounds it up to a power
    /// of two. Default 256; zero is refused, and so is more than 65 536.
    pub event_capacity: usize,
    /// The id the worker writes into the leases of the runs it steps. Default `None`; `Some("")`
    /// is refused.
    ///
    /// * `None`: a random id at every start, and nothing released. Engines that share a store never
    ///   take each other's leases, and a restarted engine waits up to
    ///   [`lease_ttl`](Self::lease_ttl) for the runs its last process was stepping.
    /// * `Some(id)`: **the host promises that no other live engine, in any process, uses `id` on
    ///   this store.** `start` then releases every lease `id` holds
    ///   (`Store::release_worker_leases`), so the runs the last process was stepping are claimed at
    ///   once. Set one only for a store no other engine shares, such as a store per install. The
    ///   SQLite store needs none: its lock allows one process per file, and `start` (its `migrate`)
    ///   clears every lease the file holds. Run one engine per SQLite file: the clearing takes a live
    ///   engine's leases of the same process too.
    ///   Broken, the promise costs a run stepped twice, its tools run twice: the release takes the
    ///   leases of the runs the other engine is stepping, and both renew under the same id.
    ///
    /// Within one process `start` refuses a second live engine with the same id on the same store
    /// ([`EngineError::WorkerIdInUse`]); it cannot see other processes. The id is free again once
    /// the first engine's worker task has ended: when [`Engine::shutdown`] returns, or shortly
    /// after the last `Engine` is dropped (its worker is aborted, which takes effect at the task's
    /// next poll). A step the worker spawned is aborted with it and not waited for, so a tool that
    /// ignores cancellation (blocking code, a task of its own) can still run after the id is free;
    /// a host that restarts in the same process calls `shutdown` first, which lets the steps in
    /// flight finish.
    pub worker_id: Option<String>,
    /// The runtime's retry policy: what a transient failure that names no policy of its own (a
    /// model provider's outage, a tool with none) is retried under (ADR
    /// 0061).
    /// A folder's `retry:` and a tool's own policy win over it for their tools. Default
    /// [`RetryPolicy::default`]: 5 attempts, 1 s to 60 s.
    pub retry: RetryPolicy,
    /// The limits of the root's child sessions (`child-sessions/v1`, ADR 0045): how many are open
    /// and working at once in one conversation, and how many rounds one may have. The agent's
    /// file may lower them, never raise them. Default [`SessionLimits::default`]: 16 open, 4
    /// working, 20 rounds. It replaces what the agent's definition was given with
    /// `AgentDef::session_limits`.
    pub sessions: SessionLimits,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            concurrency: 4,
            max_parallel_tools: DEFAULT_MAX_PARALLEL,
            lease_ttl: Duration::from_secs(30),
            event_capacity: DEFAULT_EVENT_CAPACITY,
            worker_id: None,
            retry: RetryPolicy::default(),
            sessions: SessionLimits::default(),
        }
    }
}

/// Builds an [`Engine`]: [`Engine::builder`], then [`start`](Self::start).
#[must_use = "an engine builder does nothing until it is started"]
pub struct EngineBuilder {
    store: DynStore,
    agent: AgentDef,
    model: DynModel,
    alias: String,
    secrets: DynSecretSource,
    limits: Limits,
    profiles: ModelProfiles,
    reasoning_effort: Option<ReasoningEffort>,
    max_access_tier: adam_a2a::AccessTier,
    tools: ToolSet,
    /// The groups the host defines ([`tool_group`](Self::tool_group)).
    tool_groups: Vec<(String, String, Vec<String>)>,
    /// The tools of [`tool_group`](Self::tool_group), joined to the catalog at start.
    group_tools: ToolSet,
    admission: Option<DynAdmission>,
    device: Option<DynDeviceState>,
    device_rules: DeviceRules,
    turn_keys: Option<DynTurnKeys>,
    hooks: HookSet,
    step_io: Option<StepIo>,
    /// The directory the local agent works in ([`local_agent`](Self::local_agent)); opened at
    /// [`start`](Self::start).
    person_dir: Option<std::path::PathBuf>,
    /// The pool and the sandbox of the local agent's commands
    /// ([`local_agent_governor`](Self::local_agent_governor)).
    person_governor: Option<adam_code_tools::governor::Governor>,
    /// The time the local agent's commands get by default and the most one may ask for
    /// ([`local_agent_command_time`](Self::local_agent_command_time)).
    person_time: Option<(Duration, Duration)>,
    /// What the host allows of MCP servers ([`mcp_policy`](Self::mcp_policy)); `None` allows none.
    #[cfg(feature = "mcp")]
    mcp: Option<adam_mcp::McpPolicy>,
}

impl std::fmt::Debug for EngineBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineBuilder")
            .field("agent", &self.agent.name())
            .field("alias", &self.alias)
            .field("secrets", &self.secrets)
            .field("limits", &self.limits)
            .field("reasoning_effort", &self.reasoning_effort)
            .field("max_access_tier", &self.max_access_tier)
            .field("hooks", &self.hooks)
            .field("step_io", &self.step_io)
            .field(
                "person_dir",
                &self.person_dir.as_ref().map(|p| p.display().to_string()),
            )
            .finish_non_exhaustive()
    }
}

impl EngineBuilder {
    /// Where the secrets the agent's files name come from. Default [`default_secrets`], which
    /// refuses every name. It replaces whatever source `agent` was given.
    pub fn secrets(mut self, secrets: DynSecretSource) -> Self {
        self.secrets = secrets;
        self
    }

    /// Allow the agent's MCP servers (`mcp.json`, and a local subagent's own) under `policy`, the
    /// same [`McpPolicy`](adam_mcp::McpPolicy) `adam-agent` and `adam-coder` build from `MCP_ALLOW_*`
    /// and `MCP_MAX_CALL_SECS`: which kinds run (`allow_stdio` starts a local process,
    /// `allow_insecure` plain `http` to another machine, `allow_url_secrets` a `${VAR}` in a URL),
    /// the timeouts and the cap on a call. The allowance is the host's, never the agent's files'.
    /// A server with a `when` loads on demand, through the agent's `use_server` tool.
    ///
    /// Without this call an agent that names an MCP server is refused at [`start`](Self::start).
    /// The servers' `${VAR}` and tokens come from [`secrets`](Self::secrets). Only with the feature
    /// `mcp`, which brings the MCP client (and, with `allow_stdio`, process spawning).
    #[cfg(feature = "mcp")]
    pub fn mcp_policy(mut self, policy: adam_mcp::McpPolicy) -> Self {
        self.mcp = Some(policy);
        self
    }

    /// Allow remote (`a2a:`) subagents at plain `http` URLs that are not this machine: for
    /// development, or a service of the same cluster. Default off: such a remote is refused at
    /// [`start`](Self::start) (`EngineError::Agent`, `Error::RemoteUrl`). **Messages and the bearer
    /// token then cross the network in clear.** Only with the feature `remote`.
    #[cfg(feature = "remote")]
    pub fn allow_insecure_remotes(mut self, allow: bool) -> Self {
        self.agent = self.agent.allow_insecure_remotes(allow);
        self
    }

    /// The process's pools ([`adam_budget::Admission`], ADR 0065): every model call and every tool
    /// call of every run of this engine asks it for a seat. Without one, nothing is admitted.
    pub fn admission(mut self, admission: DynAdmission) -> Self {
        self.admission = Some(admission);
        self
    }

    /// The host's own device ([`adam_device_state::DeviceState`], ADR 0065 decision 8): the
    /// four readings the resource report carries, and the ones the engine lowers its admission by
    /// under the [`DeviceRules`] (a battery below 20 % or in low-power mode: one run; a hot
    /// device: new steps held). Without one, the report says the host pushed no device and nothing
    /// is lowered. [`Engine::set_device_state`] replaces it later.
    pub fn device_state(mut self, device: DynDeviceState) -> Self {
        self.device = Some(device);
        self
    }

    /// Which device rules apply (every one on by default): the person's switches.
    /// [`Engine::set_device_rules`] changes them later. They act on the
    /// [`admission`](Self::admission) only.
    pub fn device_rules(mut self, rules: DeviceRules) -> Self {
        self.device_rules = rules;
        self
    }

    /// The turn keys ([`adam_core::TurnKeys`], ADR 0068): what the engine signs a run's history
    /// with, and what it checks a history against when that history comes back from the store. A
    /// store that outlives the process ([`Store::outlives_the_process`](adam_core::Store::outlives_the_process))
    /// needs one and [`start`](Self::start) refuses it without: the host reads it from a keychain, a
    /// KMS or an HSM, and adam never reads the key itself. A store that dies with the process signs
    /// with `<dyn TurnKeys>::ephemeral()`, a key made at start that dies with it, as the history
    /// does.
    pub fn turn_keys(mut self, keys: DynTurnKeys) -> Self {
        self.turn_keys = Some(keys);
        self
    }

    /// The host's own tools (`#[tool]` functions, `tools!`, an `FnTool`), beside the engine's own
    /// (`questions`, `show`, `ui_catalog`, the plan tools): together they are the catalog the
    /// agent's `tools:` selects from, as on a server built with `adam-host`. Default none; a later
    /// call replaces the set. A name used twice (one of the engine's included), or one the files
    /// name and nobody gives, is refused at [`start`](Self::start).
    pub fn tools(mut self, tools: ToolSet) -> Self {
        self.tools = tools;
        self
    }

    /// A group of the host's own tools that an agent with `tools_loading: searchable` loads on
    /// demand: its loader `load__group__<name>` and `find_tools` say what `note` says, and the
    /// tools join the request only after a load. The tools are added to the catalog, as
    /// [`tools`](Self::tools) does, so a later call of `tools` does not remove them.
    ///
    /// A lazy or `eager` agent offers them in every request. A name another group has, or a tool
    /// in two groups, is refused at [`start`](Self::start). See
    /// [`AgentDef::tool_group`](adam_assembly::AgentDef::tool_group).
    pub fn tool_group(
        mut self,
        name: impl Into<String>,
        note: impl Into<String>,
        tools: ToolSet,
    ) -> Self {
        let members = tools.names();
        self.group_tools = std::mem::take(&mut self.group_tools).extend(tools);
        self.tool_groups.push((name.into(), note.into(), members));
        self
    }

    /// [`tool_group`](Self::tool_group) for tools the engine or the host already has, by name: the
    /// local agent's file and command tools ([`local_agent`](Self::local_agent)) are the case.
    /// A name nobody has is left out of the group.
    pub fn tool_group_of(
        mut self,
        name: impl Into<String>,
        note: impl Into<String>,
        members: Vec<String>,
    ) -> Self {
        self.tool_groups.push((name.into(), note.into(), members));
        self
    }

    /// The host's hooks around the agent loop (ADR 0050), as
    /// [`LlmAgentBuilder::hooks`](adam_llm_agent::LlmAgentBuilder::hooks) takes them: every agent
    /// the engine runs, the root and each subagent, runs them first, in their order and under the
    /// set's limits, then the plugins its file names in `plugins:`. A `before_tool` hook that
    /// answers the plugin's `Decision::Ask` (`adam_llm_agent::Decision`, not this crate's approval
    /// [`Decision`]) parks the run for the person's approval
    /// ([`RunState::AwaitingApproval`], [`Engine::approve`]). Default none; a later call replaces
    /// the set, and [`plugin`](Self::plugin) appends to it.
    pub fn hooks(mut self, hooks: HookSet) -> Self {
        self.hooks = hooks;
        self
    }

    /// Append `plugin` to the host's hooks ([`hooks`](Self::hooks)): the order plugins are added in
    /// is the order their hooks run in, as
    /// [`LlmAgentBuilder::plugin`](adam_llm_agent::LlmAgentBuilder::plugin).
    pub fn plugin(mut self, plugin: impl Plugin + 'static) -> Self {
        self.hooks = std::mem::take(&mut self.hooks).with(Arc::new(plugin));
        self
    }

    /// How a tool call's step reports its input and output, and what is scrubbed from them first
    /// ([`StepIo`]): the steps of every agent, and what an approval shows of its call
    /// ([`ApprovalRequest::arguments`], [`ApprovalRequest::question`]), which is never more than the
    /// call's step shows. Default [`StepIo::default`]: both sent, cut to the contract's bounds, with
    /// no redactor; a host whose agent's tools see secrets gives the redactor that knows them.
    pub fn step_io(mut self, step_io: StepIo) -> Self {
        self.step_io = Some(step_io);
        self
    }

    /// A local agent over the person's directory `dir` (ADR 0047 slice 7): adds the file and
    /// command tools of [`adam-code-tools`](https://github.com/vymalo/another-adam-rs/blob/main/crates/adam-code-tools)
    /// to the catalog (every read, write, edit, patch,
    /// `run_command` and `run` over a [`PersonDir`]), and a hook that asks the person before every
    /// write or command — reads are never asked. The host answers with the existing
    /// [`Engine::approve`](crate::Engine::approve); the call's tool and the arguments the request
    /// shows are taken through [`step_io`](Self::step_io).
    ///
    /// `dir` is opened once at [`start`](Self::start); an unreadable directory is
    /// [`EngineError::Invalid`] (the only error path). The directory is **never owned, cleaned or
    /// restored** by the run: a write stays, a command's changes stay, and the run's report names
    /// what changed.
    ///
    /// Additive: the screen's tools of an embedded agent (`questions`, `show`, `ui_catalog`, the
    /// plan tools) are still there, and the host's own tools given with [`tools`](Self::tools) are
    /// too. The tools a run actually sees are the union, and the file a folder agent's `tools:`
    /// lists (when it lists any).
    pub fn local_agent(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.person_dir = Some(dir.into());
        self
    }

    /// Run the local agent's commands under `governor`: a seat of its pool, and its
    /// `Confine` (`adam_workspace::Confine`), which for a sandbox (`adam_confine::sandbox_best_effort`)
    /// confines files, network and sockets (ADR 0116) and **refuses** a command when the sandbox
    /// cannot be made. Read `governor.confine().isolation()` before offering a mode that never asks.
    /// Without it, commands run as the person and are asked for each time.
    pub fn local_agent_governor(mut self, governor: adam_code_tools::governor::Governor) -> Self {
        self.person_governor = Some(governor);
        self
    }

    /// The time the local agent's commands get: `default` for a command whose call asks for none, and
    /// at most `most` for one that asks (`timeout`, in seconds). Without this a command gets 30
    /// seconds and may ask for no more, which is a server's limit, not a person's computer's, where
    /// a build takes minutes. The model is told both in the descriptions of `run_command` and `run`,
    /// so it does not guess. A `most` under `default` is `default`. A call that is stopped (the
    /// person's stop) ends its command at once, whatever its time.
    pub fn local_agent_command_time(mut self, default: Duration, most: Duration) -> Self {
        self.person_time = Some((default, most.max(default)));
        self
    }

    /// The limits the engine runs within. Default [`Limits::default`].
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// The deployment's per-model profiles (ADR 0063, ADR 0064): what each model takes as a
    /// reasoning effort, which preset it starts from, and its output cap. They reach the agent's
    /// definition as [`BoundDef::model_profiles`](adam_assembly::BoundDef::model_profiles) does:
    /// the folder's `reasoning_effort` and `model_preset` resolve against them, and the effort and
    /// the cap of each model call are checked and resolved per model. Default
    /// [`ModelProfiles::default`]: no model has a profile, so an agent whose file sets an effort or
    /// a preset is refused at [`start`](Self::start) (fail closed), one that sets neither sends
    /// none, and every cap is the folder's, the preset's or the profile's, then clamped to the
    /// model's limit and the window.
    ///
    /// They also give the model client a profile's `contextWindow` (ADR 0088): for an alias the
    /// client has no profile of, its [`context_window`](adam_model::ModelClient::context_window) is
    /// the profile's window, over the one the client was configured with
    /// ([`resolve_context_window`](adam_model::resolve_context_window)), for the history budget,
    /// the clamp of the output cap and each `usage/v1` report. The host does not give its client
    /// the same profiles; a client that has its own profile of an alias keeps it, whole (it is the
    /// one its requests are sent by).
    pub fn models(mut self, profiles: ModelProfiles) -> Self {
        self.profiles = profiles;
        self
    }

    /// The reasoning level the root's model calls ask for when the root's file sets none (ADR 0063
    /// decision 8): an embedded agent's host gives the level its folder would. It **replaces**
    /// what [`AgentDef::reasoning_effort`](adam_assembly::AgentDef::reasoning_effort) was given,
    /// wins over the agent's `model_preset` and the profile, and loses to the root's own
    /// `reasoning_effort`. It must be one of the root model's levels ([`models`](Self::models))
    /// **when it applies** — when the root's file sets none; a level the file supplies is validated
    /// instead, and a file's level the profile does not take is refused at [`start`](Self::start)
    /// all the same. Default none: nothing is sent unless the folder, the preset or the profile
    /// sets a level.
    pub fn reasoning_effort(mut self, effort: ReasoningEffort) -> Self {
        self.reasoning_effort = Some(effort);
        self
    }

    /// The highest access tier a message may work under (`access-tier/v1`, ADR 0036): a
    /// [`Say::with_tier`] above it works under it, so a host that passes a person's pick through
    /// can cap what that person may ask of the agent. Default `auto`, as the served agents'
    /// (`MAX_ACCESS_TIER`); `bypass` is the host's opt-in. A tool a folder agent has needs at most
    /// `auto` ([`adam_assembly::tier::needs`]), so the cap matters from `edits` down.
    ///
    /// Every agent of the engine keeps to the tier of the message that started its run (its
    /// subagents', too): the tools above it are not shown and a call to one is refused
    /// ([`AccessTierSource`](adam_assembly::AccessTierSource)). A message that names no tier runs
    /// under the default, `auto`, capped by this.
    pub fn max_access_tier(mut self, tier: adam_a2a::AccessTier) -> Self {
        self.max_access_tier = tier;
        self
    }

    /// Migrate the store, release the leases a fixed [`Limits::worker_id`] holds in it (a restarted
    /// engine claims its old runs at once), build the agent, register its scheduler and make the
    /// store's scheduler runs match the folder's `schedules/` (ADR 0060), and start the worker on
    /// the current tokio runtime.
    ///
    /// The agent gets the screen's tools of an embedded agent (`questions`, `show`, `ui_catalog`,
    /// `plan_*`, from `adam_ui::Ui::embedded`) and nothing on the network of its own: a file that
    /// names an MCP server binds only when the host allowed them (`mcp_policy`,
    /// feature `mcp`), and one that names a remote subagent only with the feature `remote`.
    ///
    /// # Errors
    ///
    /// * [`EngineError::NoRuntime`] outside a tokio runtime;
    /// * [`EngineError::Invalid`] for a zero [`Limits::lease_ttl`], an [`Limits::event_capacity`] of
    ///   zero or over 65 536, a [`Limits::worker_id`] of `Some("")`, and for an agent whose files
    ///   name an MCP server (unless `mcp_policy` allowed them) or a remote
    ///   (`a2a:`) subagent without the feature `remote`, its subagents' included, whatever features the build turns on;
    /// * [`EngineError::WorkerIdInUse`] when another live engine of this process uses the same
    ///   [`Limits::worker_id`] on the same store;
    /// * [`EngineError::Store`] when the store's migration or the release of the worker's leases
    ///   fails, with the store's class;
    /// * [`EngineError::Agent`] when the agent does not bind (an unknown tool, an MCP server, a
    ///   remote subagent, a secret refused), when the model alias is refused, or when the effort,
    ///   the `model_preset` or the output cap the agent resolves to is refused: a level its model's
    ///   profile does not take, a preset the profiles do not declare, a preset above the model's
    ///   limit (the folder's, the builder's and the profile's values, ADR 0063 and ADR 0064);
    /// * [`EngineError::Schedules`] when the scheduler runs cannot be made to match the folder, with
    ///   the reconcile's class: on a retryable one, call `start` again (what was done is kept).
    /// * [`EngineError::Invalid`] when the directory of [`EngineBuilder::local_agent`] cannot be
    ///   opened.
    pub async fn start(self) -> Result<Engine, EngineError> {
        let handle = tokio::runtime::Handle::try_current().map_err(|_| EngineError::NoRuntime)?;
        let Self {
            store,
            agent,
            model,
            alias,
            secrets,
            limits,
            profiles,
            reasoning_effort,
            max_access_tier,
            tools,
            tool_groups,
            group_tools,
            admission,
            device,
            device_rules,
            turn_keys,
            hooks,
            step_io,
            person_dir,
            person_governor,
            person_time,
            #[cfg(feature = "mcp")]
            mcp,
        } = self;
        if limits.lease_ttl.is_zero() {
            return Err(EngineError::Invalid(
                "the lease of a run must last longer than zero".to_owned(),
            ));
        }
        if !(1..=MAX_EVENT_CAPACITY).contains(&limits.event_capacity) {
            return Err(EngineError::Invalid(format!(
                "the ring of live events holds 1 to {MAX_EVENT_CAPACITY} events, not {}",
                limits.event_capacity
            )));
        }
        if limits.worker_id.as_deref() == Some("") {
            return Err(EngineError::Invalid(
                "the worker's id must not be empty".to_owned(),
            ));
        }
        // ADR 0068 decision 9: a store that outlives the process needs a turn key, and there is no
        // switch to run without one. A store that dies with the process signs with a key that dies
        // with it, as the history does.
        let turn_keys = match turn_keys {
            Some(keys) => keys,
            None if store.outlives_the_process() => return Err(EngineError::NoTurnKeys),
            None => <dyn TurnKeys>::ephemeral()
                .map_err(|e| EngineError::internal(format!("no ephemeral turn key: {e}")))?,
        };
        #[cfg(feature = "mcp")]
        let mcp_allowed = mcp.is_some();
        #[cfg(not(feature = "mcp"))]
        let mcp_allowed = false;
        refuse_what_is_not_embedded(agent.manifest(), agent.name(), mcp_allowed)?;
        // The servers connect with the host's secrets and under the host's policy (a kind it did
        // not allow, an unset `${VAR}` or a server that is down fails here, at start).
        #[cfg(feature = "mcp")]
        let agent = match &mcp {
            Some(policy) => agent
                .secrets(secrets.clone())
                .connect_mcp(policy)
                .await
                .map_err(|e| EngineError::Agent(Box::new(e)))?,
            None => agent,
        };
        let name = agent.name().to_owned();
        let schedules = agent.manifest().schedules.clone();
        let commands = agent.manifest().commands.clone();
        let ui = Ui::embedded();
        // The host's level for an embedded agent whose file sets none (ADR 0063 decision 8): the
        // folder's own `reasoning_effort` wins.
        let agent = match reasoning_effort {
            Some(effort) => agent.reasoning_effort(Some(effort)),
            None => agent,
        };
        let agent = tool_groups
            .into_iter()
            .fold(agent, |agent, (name, note, members)| {
                agent.tool_group(name, note, members)
            });
        let tools = tools.extend(group_tools);
        // The deployment's profiles answer the window of a model the host's client has no profile
        // of (ADR 0088, slice W1 amended), so the assembly and every agent read one window.
        let model = crate::profiled::profiled(model, &profiles);
        // What a message's reasoning level is checked against (`Say::with_reasoning_effort`).
        let levels: BTreeMap<String, Vec<ReasoningEffort>> = profiles
            .profiles
            .iter()
            .filter_map(|(alias, profile)| {
                let levels = profile.reasoning_efforts.clone()?;
                (!levels.is_empty()).then(|| (alias.clone(), levels))
            })
            .collect();
        // The local agent's directory (ADR 0047 slice 7): opened once, here, or refused. Its
        // tools and hook are gathered alongside the host's, so `bind` sees both.
        let person = person_dir
            .map(|path| {
                PersonDir::new(&path, std::iter::empty::<&str>()).map_err(|e| {
                    EngineError::Invalid(format!(
                        "the local agent's directory `{}` cannot be opened: {e}",
                        path.display()
                    ))
                })
            })
            .transpose()?
            .map(|person| match person_governor {
                Some(governor) => person.with_governor(governor),
                None => person,
            })
            .map(|person| match person_time {
                Some((default, most)) => person
                    .with_limits(adam_code_tools::CommandLimits {
                        timeout: default,
                        ..adam_code_tools::person::DEFAULT_LIMITS
                    })
                    .with_most_timeout(most),
                None => person,
            });
        let mut tools = tools;
        let mut hooks = hooks;
        let bound = if let Some(person) = person {
            // The local agent's tools (file + command) on top of the host's; the hook that asks
            // before every write or command is appended to the host's hook set below.
            tools = tools.extend(crate::local_agent::tool_set_within(
                person_time.map(|(_, most)| most),
            ));
            hooks = hooks.with(crate::local_agent::plugin());
            // The directory the tools read is the same one `EngineBuilder::local_agent` opened;
            // shared through `State<PersonDir>`, which is `Arc<PersonDir>`.
            let time = crate::local_agent::CommandTime::of(&person);
            let person: Arc<PersonDir> = Arc::new(person);
            agent
                .secrets(secrets)
                .session_limits(limits.sessions)
                .bind(ui.tools().extend(tools))
                .map_err(|e| EngineError::Agent(Box::new(e)))?
                .tool_source(ui.screen().requiring_an_offer())
                .tool_source(time)
                .state(person)
                .max_parallel(limits.max_parallel_tools)
                .model_profiles(profiles)
                .allow_model_choice()
        } else {
            agent
                .secrets(secrets)
                .session_limits(limits.sessions)
                .bind(ui.tools().extend(tools))
                .map_err(|e| EngineError::Agent(Box::new(e)))?
                .tool_source(ui.screen().requiring_an_offer())
                .max_parallel(limits.max_parallel_tools)
                .model_profiles(profiles)
                .allow_model_choice()
        };
        // The access tier of each message (`Say::with_tier`): tools above it are not shown and a
        // call to one is refused, for the root and every subagent.
        let bound = bound.tool_source(adam_assembly::AccessTierSource::new(max_access_tier));
        // The host's hooks reach every agent, before the plugins its file names (ADR 0047 slice 5:
        // the hook that asks the person is the host's).
        let bound = if hooks.is_empty() {
            bound
        } else {
            bound.hooks(hooks)
        };
        let bound = match &step_io {
            Some(step_io) => bound.step_io(step_io.clone()),
            None => bound,
        };
        // The same admission is kept for the resource report (`Engine::resources`): the agent
        // asks it for its seats, the report asks it what is held.
        let device = Arc::new(DeviceSlot::new(device));
        let throttle = admission.map(|inner| {
            let readings: DynDeviceState = device.clone();
            Arc::new(Throttled::new(inner, device_rules, readings))
        });
        let admission: Option<DynAdmission> =
            throttle.clone().map(|throttle| throttle as DynAdmission);
        let bound = match admission.clone() {
            Some(admission) => bound.admission(admission),
            None => bound,
        };
        let assembly = bound
            .model(model, alias)
            .map_err(|e| EngineError::Agent(Box::new(e)))?;
        let sessions = assembly.child_sessions().cloned();
        // The models a message may name: what the root agent can be bound to (its own, and each
        // model with a profile that its caps and the deployment's aliases allow).
        let root = assembly.info().iter().find(|info| info.parent.is_none());
        let models: Vec<String> = root
            .map(|root| {
                let mut models = root.model_choices.clone();
                models.push(root.model_alias.clone());
                models
            })
            .unwrap_or_default();
        let modes = assembly.agent_modes();
        let own_model = root
            .map(|root| root.model_alias.clone())
            .unwrap_or_default();
        store.migrate().await.map_err(EngineError::Store)?;
        // Held until the worker task has ended, so a second engine of this process with the same id
        // on this store is refused before its release could take this one's leases.
        let claim = match &limits.worker_id {
            Some(id) => {
                let claim = IdClaim::take(&store, id)?;
                // The one live engine with this id (the host's promise): what it holds is the last
                // process's.
                store
                    .release_worker_leases(id)
                    .await
                    .map_err(EngineError::Store)?;
                Some(claim)
            }
            None => None,
        };

        // The folder's schedules are stepped beside the agent by its scheduler (ADR 0060), as the
        // binaries do; it is registered whatever the folder holds, so a scheduler run a folder
        // dropped is still stepped to its cancel.
        let scheduler = adam_schedule::SchedulerAgent::new(&name);
        let lister = store.clone();
        let (runtime, events) = runtime_with_ring(
            assembly.register(Runtime::builder(store)).agent(scheduler),
            &limits,
        );
        // Make the store's scheduler runs match the folder before the worker starts: a schedule
        // added is started, one changed is replaced, one dropped is cancelled.
        adam_schedule::reconcile(&runtime, &name, &schedules)
            .await
            .map_err(EngineError::Schedules)?;
        // The backend is given the same ring, for the A2A path that streams a task
        // (`TaskBackend::subscribe`), whose file parts are built from a live event's bytes. The engine
        // never calls that path: an artifact in this ring has its bytes withheld, so a caller that
        // streams a task through this backend must read files from the store.
        // The folder's commands (`commands/v1`): a message whose text is `/name args` is expanded
        // from `commands/<name>.md` before it is stored, as on the server surfaces.
        let backend = RuntimeTaskBackend::new(runtime.clone(), events.clone(), name.clone())
            .with_commands(Commands::from_manifest(&commands))
            .with_inbound(inbound);
        // The helpers a person may start a session with (`child-sessions/v1`), as `adam-agent`
        // serves them: every local subagent of the root, under the effective limits.
        let backend = match &sessions {
            Some(sessions) => backend.with_child_sessions(sessions.clone()),
            None => backend,
        };
        let reader = runtime.clone();

        let (stop, stopped) = oneshot::channel::<()>();
        let running = handle.spawn(async move {
            runtime
                .run_worker(async {
                    let _ = stopped.await;
                })
                .await
        });
        let abort = running.abort_handle();
        // A task of its own says how the worker ended, an abort included, so that every waiting
        // `shutdown` hears it and nobody has to hold the worker's handle to stop it.
        let (said, ended) = watch::channel(None);
        handle.spawn(async move {
            let how = match running.await {
                Ok(Ok(())) => Ended::Clean,
                Ok(Err(error)) => Ended::Failed(Arc::new(error)),
                Err(joined) if joined.is_cancelled() => Ended::Aborted,
                Err(joined) => Ended::Panicked(joined.to_string()),
            };
            // The worker's future is dropped by now: the id is free before `shutdown` returns.
            drop(claim);
            let _ = said.send(Some(how));
        });
        // The engine's caller activates `child-sessions/v1` when the agent has helpers: a message to
        // a session's conversation, and the listing of its rounds, are refused without it. It always
        // activates `prompt-statement/v1`: a `Say` that carries none carries no entry.
        let extensions: &[&str] = if sessions.is_some() {
            &[CHILD_SESSIONS_EXTENSION, PROMPT_STATEMENT_EXTENSION]
        } else {
            &[PROMPT_STATEMENT_EXTENSION]
        };
        let caller = Caller::new(SUBJECT).with_extensions(extensions.iter().copied());
        let steering = Caller::new(SUBJECT)
            .with_extensions(extensions.iter().copied().chain([STEER_EXTENSION]));
        let helpers = sessions
            .iter()
            .flat_map(|s| s.agents())
            .map(|a| SessionHelper {
                name: a.name.clone(),
                description: a.description.clone(),
            })
            .collect();
        let helper_agents = sessions
            .iter()
            .flat_map(|s| s.agents())
            .map(|a| a.agent.clone())
            .collect();
        Ok(Engine {
            shared: Arc::new(Shared {
                models,
                modes,
                own_model,
                levels,
                step_io: step_io.unwrap_or_default(),
                steering,
                helpers,
                helper_agents,
                caller,
                backend,
                turn_keys,
                runtime: reader,
                store: lister,
                events,
                agent: name,
                commands,
                admission,
                device,
                throttle,
                writes: RwLock::new(()),
                stopping: AtomicBool::new(false),
                worker: Worker {
                    stop: Cell::new(Some(stop)),
                    abort,
                    ended,
                },
            }),
        })
    }
}

/// The runtime `builder` builds (its agents registered) within `limits`, and the ring its events go
/// to: through [`EngineSink`], which withholds a file artifact's bytes.
pub(crate) fn runtime_with_ring(
    builder: RuntimeBuilder,
    limits: &Limits,
) -> (Runtime, BroadcastSink) {
    let events = BroadcastSink::new(limits.event_capacity);
    let builder = builder
        .event_sink(EngineSink(events.clone()))
        .concurrency(limits.concurrency)
        .lease_ttl(limits.lease_ttl)
        .retry(limits.retry);
    // `None` keeps the runtime's default, a random id.
    let builder = match &limits.worker_id {
        Some(id) => builder.worker_id(id.clone()),
        None => builder,
    };
    let runtime = builder.build();
    (runtime, events)
}

/// The fixed worker ids the live engines of this process use, each with the address of its store:
/// the store lives while the entry does (the worker holds it), so an address is not reused under it.
static LIVE_IDS: Lazy<Cell<BTreeSet<(usize, String)>>> = Lazy::new(|| Cell::new(BTreeSet::new()));

/// A fixed worker id on a store, taken by one live engine of this process; given back on drop.
struct IdClaim((usize, String));

impl IdClaim {
    fn take(store: &DynStore, id: &str) -> Result<Self, EngineError> {
        let key = (Arc::as_ptr(store).cast::<()>().addr(), id.to_owned());
        LIVE_IDS.with(|live| {
            if !live.insert(key.clone()) {
                return Err(EngineError::WorkerIdInUse { id: id.to_owned() });
            }
            Ok(Self(key))
        })
    }
}

impl Drop for IdClaim {
    fn drop(&mut self) {
        LIVE_IDS.with(|state| state.remove(&self.0));
    }
}

/// How the worker task ended.
#[derive(Clone)]
pub(crate) enum Ended {
    Clean,
    Failed(Arc<RuntimeError>),
    Aborted,
    Panicked(String),
}

struct Worker {
    /// Taken by the first `shutdown`.
    stop: Cell<Option<oneshot::Sender<()>>>,
    /// Reachable until the engine is gone: aborting a task that ended does nothing.
    abort: AbortHandle,
    ended: watch::Receiver<Option<Ended>>,
}

/// Aborts the worker unless disarmed: a `shutdown` dropped before the worker ended stops it harder,
/// as dropping `Runtime::run_worker`'s future does.
struct AbortOnDrop(Option<AbortHandle>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(abort) = self.0.take() {
            abort.abort();
        }
    }
}

/// The device the host pushed, swapped live: the admission reads it at every ask, the report reads
/// it on request. A host that pushed none reads as [`DeviceReadings::NOMINAL`] here, so nothing is
/// held back on a machine that cannot say.
struct DeviceSlot(Cell<Option<DynDeviceState>>);

impl DeviceSlot {
    fn new(device: Option<DynDeviceState>) -> Self {
        Self(Cell::new(device))
    }

    fn set(&self, device: DynDeviceState) {
        self.0.set(Some(device));
    }

    fn current(&self) -> Option<DynDeviceState> {
        self.0.get()
    }
}

impl DeviceState for DeviceSlot {
    fn readings(&self) -> DeviceReadings {
        self.current()
            .map_or(DeviceReadings::NOMINAL, |device| device.readings())
    }
}

pub(crate) struct Shared {
    backend: RuntimeTaskBackend,
    /// The keys the engine signs a run's history with ([`EngineBuilder::turn_keys`], ADR 0068):
    /// the host's, or the ephemeral one a store that dies with the process gets.
    turn_keys: DynTurnKeys,
    /// The aliases a [`Say::model`] may name: the root agent's own and the models it can be bound
    /// to (they have a profile).
    models: Vec<String>,
    /// The modes the root agent's folder declares (`agent-mode/v1`): what a [`Say::mode`] is
    /// checked against. `None`: the folder has no `modes/`.
    modes: Option<adam_a2a::AgentModes>,
    /// The root agent's own model alias: the model of a message that names none, in a conversation
    /// whose runs name none either.
    own_model: String,
    /// The reasoning levels each profiled alias lists, lowest first
    /// ([`ModelProfile::reasoning_efforts`](adam_model::ModelProfile::reasoning_efforts)): what a
    /// [`Say::reasoning_effort`] is checked against. An alias with no entry takes no level.
    levels: BTreeMap<String, Vec<ReasoningEffort>>,
    /// What the agents' steps show of a call ([`EngineBuilder::step_io`]): an approval shows its
    /// call through it too.
    step_io: StepIo,
    /// What [`Engine::file`] reads a file's bytes from, once the backend has said the run is this
    /// engine's caller's.
    runtime: Runtime,
    /// What [`Engine::firings`] lists the schedule's runs from: the host's store.
    store: DynStore,
    /// The ring every reader of [`Engine::events`] subscribes to; the runtime emits into it through
    /// [`EngineSink`], which takes a file's bytes out.
    events: BroadcastSink,
    /// Every call but a steer.
    caller: Caller,
    /// The same subject, with `steer/v1` activated: a message for a running run is delivered.
    steering: Caller,
    agent: String,
    /// The agent's commands, from its `commands/`: what [`Engine::commands`] lists.
    commands: Vec<Command>,
    /// The process's pools, when the host built some: what [`Engine::resources`] reports.
    admission: Option<DynAdmission>,
    /// The device the host pushed, when it pushed one: the readings the report carries and the
    /// admission is lowered by.
    device: Arc<DeviceSlot>,
    /// `admission` with the device rules on it, when there is one: what
    /// [`Engine::set_device_rules`] switches.
    throttle: Option<Arc<Throttled<DynAdmission>>>,
    /// The helpers a person may start a session with: what [`Engine::helpers`] lists.
    helpers: Vec<SessionHelper>,
    /// Their names as registered on the runtime (`<root>/<helper>`), in the same order: what a
    /// round's id is derived from.
    helper_agents: Vec<String>,
    /// Held shared by every message for the length of its call, and exclusively by `shutdown` while
    /// it sets `stopping`: a message is either written before the worker is told to stop, or
    /// refused.
    writes: RwLock<()>,
    stopping: AtomicBool,
    worker: Worker,
}

impl Shared {
    /// Refuse a message that names a model for a run that has already switched to its fallback: the
    /// run continues on the fallback for good, so the pick would change nothing, and is told so
    /// instead of being ignored. A message that names none reaches the run as always.
    async fn refuse_pick_after_switch(&self, run: RunId, say: &Say) -> Result<(), EngineError> {
        if say.model.is_none() {
            return Ok(());
        }
        let Ok(Some(state)) = self.runtime.state(run).await else {
            return Ok(());
        };
        let Ok(state) = serde_json::from_value::<adam_llm_agent::Conversation>(state) else {
            return Ok(());
        };
        match state.model_switch {
            Some(switch) => Err(EngineError::Refused(format!(
                "run {run} was switched from `{}` to its fallback `{}` and continues on it, so a \
                 message cannot pick another model; the next run of the conversation starts on \
                 the agent's own model again",
                switch.from, switch.to
            ))),
            None => Ok(()),
        }
    }

    /// Refuse a message whose reasoning level ([`Say::reasoning_effort`]) the model of its run does
    /// not list. That model is the one the message names; else, when the message goes to the
    /// conversation of `run` (`open`: to `run` itself, which has not ended), the one that run is
    /// on; else the agent's own. A message that asks for no level is not checked here.
    async fn refuse_level(&self, say: &Say, run: Option<(RunId, bool)>) -> Result<(), EngineError> {
        let Some(effort) = say.reasoning_effort else {
            return Ok(());
        };
        // The run's state is read even when the message names a model: a child run refuses a level.
        let on = match run {
            Some((run, open)) => self.model_of(run, open).await?,
            None => self.own_model.clone(),
        };
        let alias = say.model.clone().unwrap_or(on);
        let levels = self.levels.get(&alias).map(Vec::as_slice).unwrap_or(&[]);
        if levels.contains(&effort) {
            return Ok(());
        }
        let listed = if levels.is_empty() {
            "it lists no level".to_owned()
        } else {
            let words: Vec<&str> = levels.iter().map(|level| level.as_str()).collect();
            format!("it lists {}", words.join(", "))
        };
        Err(EngineError::Invalid(format!(
            "the message asks for the reasoning effort `{effort}`, which the model `{alias}` does \
             not take ({listed}, `EngineBuilder::models`)"
        )))
    }

    /// The model alias a message that names none is answered by in `run`'s conversation: the
    /// fallback `run` switched to while it is `open`, else the model its context names (or the one
    /// it kept when the person declined a switch, ADR 0097), else the agent's own. A run whose
    /// state cannot be read is on the agent's own model.
    ///
    /// # Errors
    ///
    /// [`EngineError::Invalid`] when `run` is a child run or a session's round: its model is its
    /// helper's, and its level is its helper's and its config's, never a message's.
    async fn model_of(&self, run: RunId, open: bool) -> Result<String, EngineError> {
        let state = match self.runtime.state(run).await {
            Ok(Some(state)) => serde_json::from_value::<adam_llm_agent::Conversation>(state).ok(),
            _ => None,
        };
        let Some(state) = state else {
            return Ok(self.own_model.clone());
        };
        if state.root_run.is_some() || state.session.is_some() {
            return Err(EngineError::Invalid(format!(
                "run {run} works for another run, so a message to it cannot ask for a reasoning \
                 effort: its level is its helper's and its config's"
            )));
        }
        if open && let Some(switch) = state.model_switch {
            return Ok(switch.to);
        }
        let named = state
            .context
            .get(MODEL_KEY)
            .and_then(|entry| entry.get("model"))
            .and_then(serde_json::Value::as_str)
            .filter(|alias| !alias.is_empty())
            .map(str::to_owned);
        Ok(match (named, state.model_hold) {
            (Some(named), Some(hold)) if hold.declined == named => hold.keep,
            (Some(named), _) => named,
            (None, _) => self.own_model.clone(),
        })
    }

    /// The approval `view` waits for, and the question a person reads for it, both through the
    /// steps' redactor: `Some` when the run is parked on a question that is a hook's approval of a
    /// call (ADR 0050 slice H8: `Conversation::approval`, not yet approved, for the call the
    /// question is about).
    pub(crate) fn approval_of(&self, view: &RunView) -> Option<(ApprovalRequest, Option<String>)> {
        if view.status != RunStatus::Parked || !view.waiting {
            return None;
        }
        let approval: adam_llm_agent::Approval =
            serde_json::from_value(view.state.get("approval")?.clone()).ok()?;
        let asked = view
            .state
            .pointer("/pending_wait/call_id")
            .and_then(serde_json::Value::as_str);
        if approval.approved || asked != Some(approval.call_id.as_str()) {
            return None;
        }
        let question = view
            .state
            .pointer("/pending_wait/question")
            .and_then(serde_json::Value::as_str)
            .map(|question| self.step_io.redacted(question));
        let request = ApprovalRequest {
            arguments: self.step_io.shown_input(&approval.arguments),
            question: self.step_io.redacted(&approval.question),
            call_id: approval.call_id,
            tool: approval.tool,
        };
        Some((request, question))
    }

    /// `info` read from `view`'s task, with the approval `view` waits for.
    fn with_approval(&self, info: RunInfo, view: &RunView) -> RunInfo {
        match self.approval_of(view) {
            Some((approval, question)) if info.state == RunState::Waiting => {
                info.awaiting(approval, question)
            }
            _ => info,
        }
    }

    /// Refuse a message that names a mode the folder does not declare, with the sentence a served
    /// front gives (`mode_not_offered`).
    fn allows_mode(&self, say: &Say) -> Result<(), EngineError> {
        let Some(name) = say.mode.as_deref() else {
            return Ok(());
        };
        match &self.modes {
            Some(modes) => {
                let mut asked = Message::new(Role::User, Vec::new());
                asked.metadata = Some(std::collections::HashMap::from([(
                    adam_a2a::AGENT_MODE_EXTENSION.to_owned(),
                    serde_json::json!({ adam_a2a::MODE_MEMBER: name }),
                )]));
                modes
                    .requested(&asked)
                    .map(drop)
                    .map_err(EngineError::Invalid)
            }
            None => Err(EngineError::Invalid(format!(
                "{}: the message names the mode {name:?}, and this agent declares no modes",
                adam_a2a::MODE_NOT_OFFERED
            ))),
        }
    }

    /// Refuse a message that names a model with no profile, or a mode the folder does not declare.
    fn allows(&self, say: &Say) -> Result<(), EngineError> {
        self.allows_mode(say)?;
        match say.model.as_deref() {
            Some(alias) if !self.models.iter().any(|m| m == alias) => {
                Err(EngineError::Invalid(format!(
                    "the message names the model `{alias}`, which the agent cannot be bound to (it \
                     needs a model profile it can resolve, `EngineBuilder::models`); allowed: {}",
                    self.models.join(", ")
                )))
            }
            _ => Ok(()),
        }
    }
}

impl Drop for Shared {
    /// The last engine is gone: a worker that still runs is aborted as a killed process would be,
    /// and its runs are claimed again once their leases run out.
    fn drop(&mut self) {
        self.worker.abort.abort();
    }
}

/// adam-rs in an application: one agent, its runs in the store the host gave, stepped by a worker
/// on the host's tokio runtime. Clones share everything.
///
/// Inside, every call is what the A2A server would do for one caller (`RuntimeTaskBackend` of
/// `adam-a2a-runtime`), so follow-ups, steering and answers have one implementation.
#[derive(Clone)]
pub struct Engine {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("agent", &self.shared.agent)
            .field("stopping", &self.shared.stopping.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// The keys this engine signs a run's history with ([`EngineBuilder::turn_keys`], ADR 0068): the
    /// host's, or the ephemeral one a store that dies with the process gets.
    pub fn turn_keys(&self) -> &DynTurnKeys {
        &self.shared.turn_keys
    }

    /// An engine for `agent` over `store`, whose agents talk to `model`; `alias` is the model
    /// alias of an agent whose file names none.
    pub fn builder(
        store: DynStore,
        agent: AgentDef,
        model: DynModel,
        alias: impl Into<String>,
    ) -> EngineBuilder {
        EngineBuilder {
            store,
            agent,
            model,
            alias: alias.into(),
            secrets: default_secrets(),
            limits: Limits::default(),
            profiles: ModelProfiles::default(),
            reasoning_effort: None,
            max_access_tier: adam_a2a::AccessTier::Auto,
            tools: ToolSet::new(),
            tool_groups: Vec::new(),
            group_tools: ToolSet::new(),
            admission: None,
            device: None,
            device_rules: DeviceRules::default(),
            turn_keys: None,
            hooks: HookSet::new(),
            step_io: None,
            person_dir: None,
            person_governor: None,
            person_time: None,
            #[cfg(feature = "mcp")]
            mcp: None,
        }
    }

    /// Send `say` to a conversation: `None` starts a new one, `Some` continues it.
    ///
    /// In a conversation whose latest run has ended, the message starts a new run that continues
    /// it: the agent starts from the latest run's state, the transcript included. In one whose
    /// latest run is still open, the message is delivered to that run: as a steer while it works,
    /// as the answer while it waits. [`Turn::delivered`] says which. A `Say` sent again (the same
    /// id) after it started a run starts nothing: [`Delivered::Repeated`].
    ///
    /// # Errors
    ///
    /// [`EngineError::Invalid`] for a message with no text or no id, [`EngineError::NotFound`]
    /// for a conversation this engine has no run in, [`EngineError::Refused`] for a child session
    /// that refuses it (closed, at its rounds, or its rounds already working), [`EngineError::Stopped`]
    /// after [`shutdown`](Self::shutdown), and the store's failures.
    pub async fn send(
        &self,
        conversation: Option<&ConversationId>,
        say: Say,
    ) -> Result<Turn, EngineError> {
        let _writing = self.writable().await?;
        say.check()?;
        self.shared.allows(&say)?;
        let shared = &self.shared;
        let context = conversation.map(|c| c.as_str().to_owned());
        let session = conversation.filter(|c| is_session(c));
        if session.is_some() {
            refuse_level_in_session(&say)?;
        }
        // The runs this message may start: at the root, a run of the agent; in a child session, a
        // round of its helper (one of the helpers: the session's is not known before it is read).
        // The backend derives each the same way, so a repeat finds what its first attempt started.
        let owns: Vec<RunId> = match session {
            Some(session) => shared
                .helper_agents
                .iter()
                .map(|helper| task_id_for(helper, SUBJECT, Some(session.as_str()), &say.id))
                .collect(),
            None => vec![task_id_for(
                &shared.agent,
                SUBJECT,
                context.as_deref(),
                &say.id,
            )],
        };
        for own in &owns {
            if let Some(info) = self.get(*own).await? {
                return Ok(Turn {
                    conversation: info.conversation.clone(),
                    run: *own,
                    delivered: Delivered::Repeated,
                    info,
                });
            }
        }
        let mut message = message(&say);
        let latest = match conversation {
            Some(conversation) => {
                let latest = self.latest_run(conversation).await?;
                // Continued once it has ended; while it is open, the backend delivers to it.
                message.reference_task_ids = Some(vec![latest.run.to_string()]);
                let open = matches!(
                    latest.state,
                    RunState::Working | RunState::Waiting | RunState::AwaitingApproval
                );
                if open {
                    shared.refuse_pick_after_switch(latest.run, &say).await?;
                }
                shared.refuse_level(&say, Some((latest.run, open))).await?;
                Some(latest)
            }
            None => {
                shared.refuse_level(&say, None).await?;
                None
            }
        };
        let task = shared
            .backend
            .submit(shared.caller.clone(), message, None, context)
            .await
            .map_err(|e| match e {
                // A child session's limits or state (closed, at its rounds, its rounds working).
                BackendError::UnsupportedOperation(why) if session.is_some() => {
                    EngineError::Refused(why)
                }
                e => EngineError::of_backend(e, latest.as_ref().map(|l| l.run)),
            })?;
        let info = self.info(&task).await?;
        let delivered = match &latest {
            _ if !owns.contains(&info.run) => match latest {
                Some(latest) if latest.run == info.run && latest.state.waits_for_the_person() => {
                    Delivered::Answered
                }
                _ => Delivered::Steered,
            },
            Some(_) => Delivered::Continued,
            None => Delivered::Started,
        };
        Ok(Turn {
            conversation: info.conversation.clone(),
            run: info.run,
            delivered,
            info,
        })
    }

    /// Send `say` to `run` while it works: it reads it at its next step, and a run about to
    /// finish takes another step first. A run that is waiting takes it as its answer.
    ///
    /// # Errors
    ///
    /// [`EngineError::Finished`] for a run that has ended, [`EngineError::NotFound`] for one that
    /// does not exist, and as [`send`](Self::send).
    pub async fn steer(&self, run: RunId, say: Say) -> Result<RunInfo, EngineError> {
        let _writing = self.writable().await?;
        say.check()?;
        self.shared.allows(&say)?;
        self.shared.refuse_pick_after_switch(run, &say).await?;
        self.shared.refuse_level(&say, Some((run, true))).await?;
        let shared = &self.shared;
        let steered = shared
            .backend
            .submit(
                shared.steering.clone(),
                message(&say),
                Some(run.to_string()),
                None,
            )
            .await;
        match steered {
            Ok(task) => self.info(&task).await,
            Err(BackendError::InvalidParams(_)) => Err(self.refused(run, Expected::Open).await),
            Err(e) => Err(EngineError::of_backend(e, Some(run))),
        }
    }

    /// Answer the question `run` waits on ([`RunState::Waiting`]); it goes on working. A run that
    /// awaits an approval ([`RunState::AwaitingApproval`]) takes the text as its answer too, and
    /// only a clear yes (`yes`, `ok`, ...) runs the call: a host with a yes and a no calls
    /// [`approve`](Self::approve) instead.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotWaiting`] (class `Rejected`) for a run that is not waiting, and
    /// [`EngineError::Finished`] for one that has ended; otherwise as [`steer`](Self::steer).
    pub async fn answer(&self, run: RunId, say: Say) -> Result<RunInfo, EngineError> {
        let _writing = self.writable().await?;
        say.check()?;
        self.shared.allows(&say)?;
        self.shared.refuse_pick_after_switch(run, &say).await?;
        self.shared.refuse_level(&say, Some((run, true))).await?;
        let shared = &self.shared;
        let answered = shared
            .backend
            .submit(
                shared.caller.clone(),
                message(&say),
                Some(run.to_string()),
                None,
            )
            .await;
        match answered {
            Ok(task) => self.info(&task).await,
            // The message itself was checked above: what the backend refuses is the run's state.
            Err(BackendError::InvalidParams(_)) => Err(self.refused(run, Expected::Waiting).await),
            Err(e) => Err(EngineError::of_backend(e, Some(run))),
        }
    }

    /// Answer the approval `run` waits for ([`RunState::AwaitingApproval`]): `call_id` is the call's,
    /// as [`RunInfo::approval`] (or [`EngineEvent::ApprovalAsked`](crate::EngineEvent::ApprovalAsked))
    /// names it. [`Decision::Approve`] runs that call once, with the arguments the request showed,
    /// in the journaled step `tool:<call id>:approved`, so neither a restart nor a replay runs it
    /// again; [`Decision::Refuse`] answers the call with the person's reason, and the run goes on
    /// without it. Either way the run works again.
    ///
    /// [`answer`](Self::answer) reaches an approval too, as text: only a clear yes (`yes`, `ok`,
    /// ...) runs the call, and anything else refuses it. This is the call a host's two buttons
    /// make. Two clicks on the same approval are read once: the answer's message id is the run's,
    /// the call's and the version of the run that asked.
    ///
    /// # Errors
    ///
    /// * [`EngineError::NotAwaitingApproval`] (class `Rejected`) for a run that awaits no approval
    ///   (it works, or waits on a plain question) or the approval of another call, which is named;
    ///   nothing is delivered;
    /// * [`EngineError::Finished`] for a run that has ended, [`EngineError::NotFound`] for one this
    ///   engine has not (a schedule's firing included: nobody approves one);
    /// * [`EngineError::Stopped`] after [`shutdown`](Self::shutdown), and the store's failures.
    pub async fn approve(
        &self,
        run: RunId,
        call_id: &str,
        decision: Decision,
    ) -> Result<RunInfo, EngineError> {
        let _writing = self.writable().await?;
        let shared = &self.shared;
        let view = shared
            .backend
            .owned_view(&shared.caller, &run.to_string())
            .await
            .map_err(|e| EngineError::of_backend(e, Some(run)))?
            .ok_or_else(|| EngineError::NotFound(format!("run {run}")))?;
        if view.status.is_terminal() {
            return Err(EngineError::Finished { run });
        }
        let awaited = shared
            .approval_of(&view)
            .map(|(approval, _)| approval.call_id);
        if awaited.as_deref() != Some(call_id) {
            let state = self
                .get(run)
                .await?
                .ok_or_else(|| EngineError::NotFound(format!("run {run}")))?
                .state;
            return Err(EngineError::NotAwaitingApproval {
                run,
                call_id: call_id.to_owned(),
                state,
                awaited,
            });
        }
        // The answer the agent reads (ADR 0050 slice H8: `approves`), under an id of this approval
        // of this park: a second click reaches the same message, which the run reads once.
        let say = Say::with_id(
            format!("approval:{run}:{call_id}:{}", view.version),
            decision.answer_text(),
        );
        let answered = shared
            .backend
            .submit(
                shared.caller.clone(),
                message(&say),
                Some(run.to_string()),
                None,
            )
            .await;
        match answered {
            Ok(task) => self.info(&task).await,
            Err(BackendError::InvalidParams(_)) => Err(self.refused(run, Expected::Waiting).await),
            Err(e) => Err(EngineError::of_backend(e, Some(run))),
        }
    }

    /// The set `view` waits on, when the run is parked on a `questions/v1` set: the object at
    /// `pending_wait.ui` of the run's state, as the typed set.
    fn pending_set(view: &RunView) -> Option<adam_questions::QuestionSet> {
        if view.status != RunStatus::Parked || !view.waiting {
            return None;
        }
        let asked = |at| view.state.pointer(at);
        let set = asked("/pending_wait/ui").or_else(|| asked("/pending_wait/child_question/ui"))?;
        serde_json::from_value(set.clone()).ok()
    }

    /// Answer the `questions/v1` set `run` waits on ([`RunInfo::questions`]), typed: no A2A part
    /// in the host's code. `ask_id` is the set's, and the answer's own `ask_id` is checked against
    /// it too.
    ///
    /// The answer is checked now with the checks of the contract (`adam_questions`'
    /// `validate_answers_with`, the ones the `questions` tool makes), before anything is delivered.
    /// A good answer, or Not now (`skipped`), is then sent as the data part the A2A answer is: the run
    /// reads it once, in the same journaled step, and goes on working. An answer that breaks a rule
    /// is refused with its code ([`EngineError::answer_code`]) and the run keeps waiting for the
    /// set. Two sends of the same answer to the same park are read once.
    ///
    /// For a `file` question, the files the answer names are given with
    /// [`answer_questions_with_files`](Self::answer_questions_with_files).
    ///
    /// # Errors
    ///
    /// * [`EngineError::Questions`] with the [`AnswerCode`](adam_questions::AnswerCode): class
    ///   `Invalid`, or `Rejected` for `not_pending` (the run waits on no set, or on another);
    ///   nothing is delivered;
    /// * [`EngineError::NotWaiting`] for a run that works, [`EngineError::Finished`] for one that
    ///   has ended, [`EngineError::NotFound`] for one this engine has not;
    /// * [`EngineError::Stopped`] after [`shutdown`](Self::shutdown), and the store's failures.
    pub async fn answer_questions(
        &self,
        run: RunId,
        ask_id: &str,
        answers: adam_questions::Answers,
    ) -> Result<RunInfo, EngineError> {
        self.answer_questions_with_files(run, ask_id, answers, Vec::new())
            .await
    }

    /// [`answer_questions`](Self::answer_questions) for an answer that names files: `files` are the
    /// [`SayPart::File`]s the person uploaded, sent with the answer as the A2A message sends their
    /// references, so that `file_not_in_thread` and `wrong_type` are checked against them.
    ///
    /// # Errors
    ///
    /// As [`answer_questions`](Self::answer_questions), and [`EngineError::Invalid`] for a part that
    /// is not a file.
    pub async fn answer_questions_with_files(
        &self,
        run: RunId,
        ask_id: &str,
        answers: adam_questions::Answers,
        files: Vec<SayPart>,
    ) -> Result<RunInfo, EngineError> {
        use adam_questions::{ANSWER_MEDIA_TYPE, AnswerCode, AnswerError};

        let _writing = self.writable().await?;
        if files.iter().any(|f| !matches!(f, SayPart::File { .. })) {
            return Err(EngineError::Invalid(
                "the files of an answer are file parts".to_owned(),
            ));
        }
        let shared = &self.shared;
        let view = shared
            .backend
            .owned_view(&shared.caller, &run.to_string())
            .await
            .map_err(|e| EngineError::of_backend(e, Some(run)))?
            .ok_or_else(|| EngineError::NotFound(format!("run {run}")))?;
        if view.status.is_terminal() {
            return Err(EngineError::Finished { run });
        }
        if view.status != RunStatus::Parked || !view.waiting {
            return Err(self.refused(run, Expected::Waiting).await);
        }
        let not_pending = |detail: String| {
            EngineError::Questions(AnswerError {
                code: AnswerCode::NotPending,
                question: None,
                detail,
            })
        };
        let Some(set) = Self::pending_set(&view) else {
            return Err(not_pending("the run waits on no question set".to_owned()));
        };
        if set.ask_id != ask_id {
            return Err(not_pending(
                "this is not the set the run waits on".to_owned(),
            ));
        }
        let value = serde_json::to_value(&answers)
            .map_err(|e| EngineError::Invalid(format!("the answer cannot be written: {e}")))?;
        let mut parts = vec![SayPart::Data {
            media_type: ANSWER_MEDIA_TYPE.to_owned(),
            value,
        }];
        parts.extend(files);
        // Under an id of this set at this park: a second send reaches the same message, which the
        // run reads once.
        let say = Say::with_id(
            format!("questions:{run}:{ask_id}:{}", view.version),
            String::new(),
        )
        .with_parts(parts);
        say.check()?;
        let message = message(&say);
        // The check of the `questions` tool, on the payload the run would read.
        let read = inbound(&message).map_err(EngineError::Invalid)?;
        match adam_ui::read_answers(&set, &read.payload) {
            Ok(Some(_)) => {}
            Ok(None) => {
                return Err(EngineError::internal(
                    "an answer to a set was read as no answer",
                ));
            }
            Err(error) => return Err(EngineError::Questions(error)),
        }
        let answered = shared
            .backend
            .submit(shared.caller.clone(), message, Some(run.to_string()), None)
            .await;
        match answered {
            Ok(task) => self.info(&task).await,
            Err(BackendError::InvalidParams(_)) => Err(self.refused(run, Expected::Waiting).await),
            Err(e) => Err(EngineError::of_backend(e, Some(run))),
        }
    }

    /// What became of the approval of `call_id` in `run`, as the store has it: `Some(true)` for a
    /// yes (the call's step `tool:<call id>:approved` is in the journal, or the head says it is
    /// approved), `Some(false)` for a no
    /// (the call was answered without that step: the person's refusal), and `None` while the run
    /// still waits for it, before the park that asks is committed, or when the run ended before
    /// the answer (a cancel). Nothing is inferred from an absence alone: a no needs the call's
    /// answer in the run's history.
    pub(crate) async fn approval_outcome(
        &self,
        run: RunId,
        call_id: &str,
    ) -> Result<Option<bool>, EngineError> {
        let shared = &self.shared;
        let Some(view) = shared
            .runtime
            .view(run)
            .await
            .map_err(|e| EngineError::of_run_read(e, run))?
        else {
            return Ok(None);
        };
        // The approved step is journaled before its transition commits: a yes is known from it
        // while the head still says the approval waits.
        let step = adam_llm_agent::approval_step(call_id);
        let journal = shared
            .store
            .journal_list(run)
            .await
            .map_err(EngineError::Store)?;
        if journal.iter().any(|entry| entry.name == step) {
            return Ok(Some(true));
        }
        let kept = view
            .state
            .get("approval")
            .cloned()
            .and_then(|approval| serde_json::from_value::<adam_llm_agent::Approval>(approval).ok())
            .filter(|approval| approval.call_id == call_id);
        if let Some(approval) = kept {
            return Ok(approval.approved.then_some(true));
        }
        // Refused: the call has its answer in the history, and no approved step ran it.
        let state = shared
            .runtime
            .state(run)
            .await
            .map_err(|e| EngineError::of_run_read(e, run))?;
        let answered = state
            .and_then(|state| serde_json::from_value::<adam_llm_agent::Conversation>(state).ok())
            .is_some_and(|state| {
                state.messages.iter().any(|message| {
                    matches!(message, adam_model::Message::Tool { call_id: id, .. } if id == call_id)
                })
            });
        Ok(answered.then_some(false))
    }

    /// `task` as the host reads it: a run the task says waits on a question is
    /// [`AwaitingApproval`](RunState::AwaitingApproval) when its state says the question is a
    /// hook's approval, read now from the run's head.
    async fn info(&self, task: &Task) -> Result<RunInfo, EngineError> {
        let info = RunInfo::of(task)?;
        if info.state != RunState::Waiting {
            return Ok(info);
        }
        let run = info.run;
        let view = self
            .shared
            .runtime
            .view(run)
            .await
            .map_err(|e| EngineError::of_run_read(e, run))?;
        Ok(match view {
            Some(view) => self.shared.with_approval(info, &view),
            None => info,
        })
    }

    /// Cancel `run`: it ends [`Cancelled`](RunState::Cancelled), and a step in flight is stopped.
    /// Cancelling a cancelled run answers it as it is.
    ///
    /// # Errors
    ///
    /// [`EngineError::Finished`] for a run that ended otherwise, [`EngineError::NotFound`] for one
    /// that does not exist.
    pub async fn cancel(&self, run: RunId) -> Result<RunInfo, EngineError> {
        let shared = &self.shared;
        match shared
            .backend
            .cancel(&shared.caller, &run.to_string())
            .await
        {
            Ok(task) => self.info(&task).await,
            // The run ended under the cancel: cancelled by another call, or otherwise.
            Err(BackendError::InvalidParams(_)) => match self.get(run).await {
                Ok(Some(info)) if info.state == RunState::Cancelled => Ok(info),
                read => Err(EngineError::by_state(
                    run,
                    read.map(|info| info.map(|i| i.state)),
                    Expected::Open,
                )),
            },
            Err(BackendError::TaskNotFound(_)) => self.cancel_firing(run).await,
            Err(e) => Err(EngineError::of_backend(e, Some(run))),
        }
    }

    /// [`cancel`](Self::cancel) of a run a schedule fired, which the backend does not reach: as
    /// the backend cancels a caller's run, through the runtime, then read again.
    async fn cancel_firing(&self, run: RunId) -> Result<RunInfo, EngineError> {
        let gone = || EngineError::NotFound(format!("run {run}"));
        let (view, _) = self.firing_view(run).await?.ok_or_else(gone)?;
        if !view.status.is_terminal() {
            self.shared
                .runtime
                .cancel(run, FIRING_CANCEL_REASON)
                .await
                .map_err(|e| EngineError::of_run_read(e, run))?;
        }
        let info = self.get(run).await?.ok_or_else(gone)?;
        match info.state {
            RunState::Cancelled => Ok(info),
            state => Err(EngineError::by_state(run, Ok(Some(state)), Expected::Open)),
        }
    }

    /// The events of `run`, from now on: see [`RunEvents`]. The run's recent events come first
    /// (what happened since it last changed state, from the runtime's replay), then the live ones,
    /// then [`EngineEvent::Ended`](crate::EngineEvent::Ended) once the store says it has ended. A
    /// run that has already ended gives `Ended` at once. A reader that falls more than
    /// [`Limits::event_capacity`] events behind loses the oldest, and is told with
    /// [`EngineEvent::Behind`](crate::EngineEvent::Behind), then a
    /// [`Snapshot`](crate::EngineEvent::Snapshot) read from the store.
    ///
    /// The subscription is made when this returns, so a reader may read later: what it missed in
    /// between is either in the ring or said by `Behind`. Once the worker has stopped
    /// ([`shutdown`](Self::shutdown), or every engine dropped) with the run unfinished, the stream
    /// ends with [`EngineError::Stopped`].
    ///
    /// # Errors
    ///
    /// [`EngineError::NotFound`] for a run this engine does not have (the stream would have nothing
    /// to say), and the store's failures.
    pub async fn events(&self, run: RunId) -> Result<RunEvents, EngineError> {
        // Subscribed before the read: an event emitted after the read is in the subscription.
        let subscription = self.shared.events.subscribe_run(run);
        let info = self
            .get(run)
            .await?
            .ok_or_else(|| EngineError::NotFound(format!("run {run}")))?;
        Ok(RunEvents::new(
            run,
            subscription,
            Arc::downgrade(&self.shared),
            self.shared.worker.ended.clone(),
            info,
        ))
    }

    /// The engine `shared` is, while any [`Engine`] is left.
    pub(crate) fn from_weak(shared: &Weak<Shared>) -> Option<Self> {
        shared.upgrade().map(|shared| Self { shared })
    }

    /// What the process's pools hold and what the host's device says, now: the resource report a
    /// host shows on request (ADR 0065 decision 9). A stream of a working run also carries it at
    /// most every two seconds ([`EngineEvent::Resources`](crate::EngineEvent::Resources)).
    ///
    /// Without an [`EngineBuilder::admission`], every pool is
    /// [`Limit::Unlimited`](adam_budget::Limit::Unlimited) and nothing is held: a deployment that
    /// set no limit did not set a limit of zero. Without a
    /// [`device_state`](EngineBuilder::device_state), the report carries no readings, which is not
    /// the same as a device on mains and cool.
    #[must_use]
    pub fn resources(&self) -> crate::ResourceReport {
        let shared = &self.shared;
        let usage = match &shared.admission {
            Some(admission) => admission.snapshot(),
            None => crate::ResourceReport::unlimited(),
        };
        let device = shared.device.current().map(|device| device.readings());
        crate::ResourceReport::new(usage, device)
    }

    /// The host's device, pushed now (ADR 0065 decision 8): the readings the resource report
    /// carries from here on, and the ones the rule table lowers the admission by from the next
    /// ask on, never below one run: a battery below 20 % or in low-power mode admits one run at a
    /// time, a hot device holds new model and tool calls. A run already admitted counts, and a
    /// call in flight is not stopped. The person's switches are [`Engine::set_device_rules`].
    ///
    /// What the table cannot say to the admission is not enforced: no new background command on a
    /// low battery, and no clone or large fetch without asking on a metered network.
    pub fn set_device_state(&self, device: DynDeviceState) {
        self.shared.device.set(device);
    }

    /// Which device rules apply, from the next ask on: every one is on until the person turns it
    /// off. Without an [`EngineBuilder::admission`] there is nothing to lower, and this does
    /// nothing.
    pub fn set_device_rules(&self, rules: DeviceRules) {
        if let Some(throttle) = &self.shared.throttle {
            throttle.set_rules(rules);
        }
    }

    /// The process's admission as the engine asks it, device rules included: what a host asks
    /// for a seat of its own (a run it starts itself) so that the rules count it. `None` without
    /// an [`EngineBuilder::admission`].
    #[must_use]
    pub fn admission(&self) -> Option<DynAdmission> {
        self.shared.admission.clone()
    }

    /// The runs that match `query`, the most recently updated first.
    ///
    /// # Errors
    ///
    /// [`EngineError::Invalid`] for a page token of another query, and the store's failures.
    pub async fn list(&self, query: ListQuery) -> Result<Page<RunInfo>, EngineError> {
        let shared = &self.shared;
        let mut tasks = TaskQuery::new();
        tasks.context_id = query.conversation.as_ref().map(|c| c.as_str().to_owned());
        tasks.page_size = query.resolved_page_size();
        tasks.page_token = query.page_token;
        let page = shared
            .backend
            .list(&shared.caller, &tasks)
            .await
            .map_err(|e| EngineError::of_backend(e, None))?;
        let mut items = Vec::with_capacity(page.tasks.len());
        for task in &page.tasks {
            items.push(self.info(task).await?);
        }
        Ok(Page {
            items,
            next_page_token: page.next_page_token,
            total: page.total_size,
        })
    }

    /// The files the agent handed over in `run` (its file artifacts), in the order they were
    /// emitted, without their bytes. An event withholds a file's bytes too; this list is what a
    /// host that missed the event (or reads the run later) finds them by.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotFound`] when this engine has no such run, and the store's failures.
    pub async fn files(&self, run: RunId) -> Result<Vec<RunFile>, EngineError> {
        Ok(self
            .file_refs(run)
            .await?
            .into_iter()
            .map(|(file, _)| file)
            .collect())
    }

    /// The bytes of the file of `run` whose SHA-256 is `sha256` (a [`RunFile`]'s, or the
    /// [`WithheldFile`](crate::WithheldFile) an event says). `None` when the run has no such
    /// file, or its bytes are gone from the store.
    ///
    /// # Errors
    ///
    /// [`EngineError::NotFound`] when this engine has no such run, and the store's failures.
    pub async fn file(&self, run: RunId, sha256: &str) -> Result<Option<Arc<[u8]>>, EngineError> {
        let Some((_, file)) = self
            .file_refs(run)
            .await?
            .into_iter()
            .find(|(file, _)| file.sha256 == sha256)
        else {
            return Ok(None);
        };
        self.shared
            .runtime
            .artifact_bytes(&file)
            .await
            .map_err(EngineError::of_read)
    }

    /// The file artifacts of `run`, if this engine shows it (the caller's, or a firing of its
    /// schedules, as for `get`): one read of the run, and no file's bytes.
    async fn file_refs(&self, run: RunId) -> Result<Vec<(RunFile, FileRef)>, EngineError> {
        let shared = &self.shared;
        let owned = shared
            .backend
            .owned_view(&shared.caller, &run.to_string())
            .await
            .map_err(|e| EngineError::of_backend(e, Some(run)))?;
        let view = match owned {
            Some(view) => view,
            None => {
                self.firing_view(run)
                    .await?
                    .ok_or_else(|| EngineError::NotFound(format!("run {run}")))?
                    .0
            }
        };
        Ok(view
            .artifacts
            .into_iter()
            .filter_map(|artifact| {
                let file = artifact.file?;
                let listed = RunFile {
                    name: artifact.name,
                    mime_type: artifact.mime_type,
                    filename: file.filename.clone(),
                    len: file.size,
                    sha256: file.digest().as_str().to_owned(),
                };
                Some((listed, file))
            })
            .collect())
    }

    /// The helpers a person may start a child session with (`child-sessions/v1`, ADR 0045): every
    /// local subagent of the root, with its description. Empty when the agent has none.
    pub fn helpers(&self) -> &[SessionHelper] {
        &self.shared.helpers
    }

    /// Start a child session of `start.helper` in `conversation`, a conversation of this engine,
    /// with `say` as its first message: its first round is the run [`Turn`] names, in the
    /// session's own conversation ([`Turn::conversation`]). Talk to the session with
    /// [`send`](Self::send) to that conversation (each message to an idle session is its next
    /// round, one to a working round is delivered into it), list its rounds with
    /// [`list`](Self::list), and close it with [`close_session`](Self::close_session). The parent
    /// conversation takes no turn.
    ///
    /// # Errors
    ///
    /// [`EngineError::Invalid`] when the agent has no helper of that name, the description is
    /// blank, longer than 80 characters or not one line, `say` has no text, or the conversation is
    /// a session's own; [`EngineError::NotFound`] for a conversation this engine has no run in;
    /// [`EngineError::Refused`] for a session too many, open or working ([`Limits::sessions`]); a
    /// repeated `say` answers the session it started (`Repeated`);
    /// [`EngineError::Stopped`] after [`shutdown`](Self::shutdown); and the store's failures.
    pub async fn start_session(
        &self,
        conversation: &ConversationId,
        start: StartSession,
        say: Say,
    ) -> Result<Turn, EngineError> {
        let _writing = self.writable().await?;
        say.check()?;
        self.shared.allows(&say)?;
        refuse_level_in_session(&say)?;
        let shared = &self.shared;
        if shared.helpers.is_empty() {
            return Err(EngineError::Invalid(
                "this agent has no helper to start a session with".to_owned(),
            ));
        }
        if is_session(conversation) {
            return Err(EngineError::Invalid(
                "a session's conversation holds no session: start it in the parent's".to_owned(),
            ));
        }
        // The parent conversation is one of this engine's, as for `send`.
        self.latest_run(conversation).await?;
        // A start's first round is the session itself, its id derived from the helper, the parent
        // conversation and the message: a repeat finds it.
        if let Some(position) = shared.helpers.iter().position(|h| h.name == start.helper) {
            let first = task_id_for(
                &shared.helper_agents[position],
                SUBJECT,
                Some(conversation.as_str()),
                &say.id,
            );
            if let Some(info) = self.get(first).await? {
                return Ok(Turn {
                    conversation: info.conversation.clone(),
                    run: first,
                    delivered: Delivered::Repeated,
                    info,
                });
            }
        }
        let mut message = message(&say);
        message.metadata.get_or_insert_default().insert(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            serde_json::json!({ "start": {
                "agent": start.helper,
                "description": start.description,
                "keepOpen": start.keep_open,
            }}),
        );
        let task = shared
            .backend
            .submit(
                shared.caller.clone(),
                message,
                None,
                Some(conversation.as_str().to_owned()),
            )
            .await
            .map_err(|e| match e {
                BackendError::UnsupportedOperation(why) => EngineError::Refused(why),
                e => EngineError::of_backend(e, None),
            })?;
        let info = self.info(&task).await?;
        Ok(Turn {
            conversation: info.conversation.clone(),
            run: info.run,
            delivered: Delivered::Started,
            info,
        })
    }

    /// The child sessions of `conversation`: the open ones first, then the most recently closed
    /// (at most 16 of those), as the parent task of the conversation says them.
    ///
    /// # Errors
    ///
    /// [`EngineError::Invalid`] for a session's own conversation, [`EngineError::NotFound`] for a
    /// conversation this engine has not, [`EngineError::Unavailable`] when the sessions could not
    /// be listed (it never answers "none" then), and the store's failures.
    pub async fn sessions(
        &self,
        conversation: &ConversationId,
    ) -> Result<Vec<SessionInfo>, EngineError> {
        if is_session(conversation) {
            return Err(EngineError::Invalid(
                "a session's conversation holds no session".to_owned(),
            ));
        }
        if self.shared.helpers.is_empty() {
            self.latest_run(conversation).await?;
            return Ok(Vec::new());
        }
        let latest = self.latest_run(conversation).await?;
        let shared = &self.shared;
        let task = shared
            .backend
            .get(&shared.caller, &latest.run.to_string())
            .await
            .map_err(|e| EngineError::of_backend(e, Some(latest.run)))?
            .ok_or_else(|| EngineError::NotFound(format!("conversation {conversation}")))?;
        let listed = task
            .metadata
            .as_ref()
            .and_then(|m| m.get(CHILD_SESSIONS_EXTENSION))
            .and_then(|entry| entry.get("sessions"))
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| EngineError::Unavailable {
                message: "the sessions of the conversation could not be listed".to_owned(),
                source: None,
            })?;
        listed.iter().map(SessionInfo::of).collect()
    }

    /// Close the child session whose conversation is `session` ([`SessionInfo::conversation`]): an
    /// idle session closes by a round of its own, a working one when its round ends, or at once
    /// with `cancel` (its round is cancelled first). The answer is the round that closes it, or
    /// the working round. A closed session takes no more messages.
    ///
    /// # Errors
    ///
    /// [`EngineError::Invalid`] for a conversation that is not a session's (or no helper at all),
    /// [`EngineError::Stopped`] after [`shutdown`](Self::shutdown), and the store's failures.
    /// Closing a closed session answers its latest round.
    pub async fn close_session(
        &self,
        session: &ConversationId,
        cancel: bool,
    ) -> Result<RunInfo, EngineError> {
        let _writing = self.writable().await?;
        let shared = &self.shared;
        // Only a session's conversation: on any other, the close would be read as a message.
        if shared.helpers.is_empty() || !is_session(session) {
            return Err(EngineError::Invalid(format!(
                "{session} is not a child session's conversation"
            )));
        }
        // The close carries no text of the person's: the backend's closing round is its own.
        let mut message = message(&Say::new("close the session"));
        message.metadata = Some(std::collections::HashMap::from([(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            serde_json::json!({ "close": { "cancel": cancel } }),
        )]));
        let task = shared
            .backend
            .submit(
                shared.caller.clone(),
                message,
                None,
                Some(session.as_str().to_owned()),
            )
            .await
            .map_err(|e| match e {
                BackendError::UnsupportedOperation(why) => EngineError::Refused(why),
                e => EngineError::of_backend(e, None),
            })?;
        self.info(&task).await
    }

    /// The agent's commands (`commands/<name>.md`), in name order: what a person may type as
    /// `/name args`, which the engine expands from the command's template before it is stored. A
    /// host lists them in its `/` menu with their `description` and `argument_hint`, as a client
    /// of the server surfaces reads them from the card (`commands/v1`).
    pub fn commands(&self) -> &[Command] {
        &self.shared.commands
    }

    /// `run` as the store has it now, or `None` when this engine has no such run.
    ///
    /// # Errors
    ///
    /// The store's failures.
    pub async fn get(&self, run: RunId) -> Result<Option<RunInfo>, EngineError> {
        let shared = &self.shared;
        let task = shared
            .backend
            .get(&shared.caller, &run.to_string())
            .await
            .map_err(|e| EngineError::of_backend(e, Some(run)))?;
        match task {
            Some(task) => self.info(&task).await.map(Some),
            None => match self.firing_view(run).await? {
                Some((view, _)) => RunInfo::of(&shared.backend.unowned_task(&view))
                    .map(|info| Some(shared.with_approval(info, &view))),
                None => Ok(None),
            },
        }
    }

    /// The runs the agent's `schedules/` fired (ADR 0060), the most recently updated first, each
    /// with the schedule and the due time that fired it. A firing is nobody's message, so it is in
    /// no [`list`](Self::list); [`get`](Self::get), [`events`](Self::events),
    /// [`cancel`](Self::cancel), [`files`](Self::files) and [`file`](Self::file) reach it, while
    /// [`steer`](Self::steer) and [`answer`](Self::answer) do not (nobody answers a firing).
    ///
    /// # Errors
    ///
    /// [`EngineError::Invalid`] for a page token of another query, and the store's failures.
    pub async fn firings(&self, query: FiringQuery) -> Result<Page<Firing>, EngineError> {
        let shared = &self.shared;
        let agent = &shared.agent;
        let prefix = match &query.schedule {
            // The scheduler's conversation, then `@`: only that schedule's firings, never one of a
            // schedule whose name starts with the same text (names are escaped, `@` among them).
            Some(name) => format!("{}@", adam_schedule::schedule_conversation_id(agent, name)),
            None => format!("{SCHEDULE_CONVERSATION_PREFIX}{agent}/"),
        };
        let size = query.resolved_page_size();
        let filter = query.schedule.as_deref().unwrap_or("");
        let mut runs = RunQuery::new(agent.clone(), ConversationScope::Prefix(prefix), size + 1);
        if let Some(token) = &query.page_token {
            runs.after = Some(firing_token::read(token, filter)?);
        }
        let total = shared
            .store
            .count_runs(&runs)
            .await
            .map_err(EngineError::Store)?;
        let mut records = shared
            .store
            .list_runs(&runs)
            .await
            .map_err(EngineError::Store)?;
        let more = records.len() > size;
        records.truncate(size);
        let next_page_token = more
            .then(|| records.last())
            .flatten()
            .map(|last| firing_token::write(filter, last.updated_at, last.id));
        let mut items = Vec::with_capacity(records.len());
        for record in records {
            let Some(trigger) = record
                .conversation_id
                .as_deref()
                .and_then(adam_schedule::trigger_of)
            else {
                continue;
            };
            // The record holds the state a view is built from, as `list` builds it: the lease is
            // read only where it can still say `working`, a runnable run at version 1, so a held
            // firing is `Working` as `get` says.
            let lease = if record.status == RunStatus::Runnable && record.version <= 1 {
                shared
                    .store
                    .lease_until(record.id)
                    .await
                    .map_err(EngineError::Store)?
            } else {
                None
            };
            let claimed = adam_core::claimed(record.status, lease, shared.runtime.now());
            let id = record.id;
            let view = match adam_runtime::view_from_record(record, claimed) {
                Ok(view) => view,
                Err(RuntimeError::Corrupt { .. }) => {
                    tracing::warn!(run = %id, "a firing has an unreadable state; it is not listed");
                    continue;
                }
                Err(e) => return Err(EngineError::of_run_read(e, id)),
            };
            let info = RunInfo::of(&shared.backend.unowned_task(&view))?;
            let info = shared.with_approval(info, &view);
            items.push(Firing { info, trigger });
        }
        Ok(Page {
            items,
            next_page_token,
            total: usize::try_from(total).unwrap_or(usize::MAX),
        })
    }

    /// `run` as the runtime has it, when it is a run of this engine's agent that one of its
    /// schedules fired: the one kind of run beyond the caller's that the engine shows its host
    /// (#289). A run of another agent, a scheduler's, or a conversation of a caller is `None`.
    async fn firing_view(
        &self,
        run: RunId,
    ) -> Result<Option<(RunView, adam_schedule::Trigger)>, EngineError> {
        let shared = &self.shared;
        let Some(view) = shared
            .runtime
            .view(run)
            .await
            .map_err(|e| EngineError::of_run_read(e, run))?
        else {
            return Ok(None);
        };
        if view.agent != shared.agent {
            return Ok(None);
        }
        let trigger = view
            .conversation_id
            .as_deref()
            .and_then(adam_schedule::trigger_of)
            .filter(|t| t.agent == shared.agent);
        Ok(trigger.map(|t| (view, t)))
    }

    /// Stop the worker: nothing new is claimed, the steps in flight finish and commit, and their
    /// leases are released. It returns once the worker has stopped, for every caller: a second
    /// call, concurrent or later, waits for the same end. Every clone stops; a later
    /// [`send`](Self::send), [`steer`](Self::steer) or [`answer`](Self::answer) is
    /// [`EngineError::Stopped`], while reads and [`cancel`](Self::cancel) still work. A message
    /// accepted before is in the store and is stepped by the next engine over it.
    ///
    /// **Dropping the future before it is done** (a timeout around it) stops the worker harder:
    /// the steps in flight are aborted, and their runs are claimed again once their leases run out.
    ///
    /// # Errors
    ///
    /// What the worker ended with.
    pub async fn shutdown(&self) -> Result<(), EngineError> {
        let worker = &self.shared.worker;
        {
            let _no_writes = self.shared.writes.write().await;
            self.shared.stopping.store(true, Ordering::SeqCst);
        }
        let stop = worker.stop.with(|state| state.take());
        if let Some(stop) = stop {
            let _ = stop.send(());
        }
        let mut harder = AbortOnDrop(Some(worker.abort.clone()));
        let mut ended = worker.ended.clone();
        let how = ended
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|how| how.clone());
        harder.0 = None;
        match how {
            // An abort is a stop too (a `shutdown` dropped before this one).
            Some(Ended::Clean | Ended::Aborted) | None => Ok(()),
            Some(Ended::Failed(error)) => Err(EngineError::of_runtime(error)),
            Some(Ended::Panicked(why)) => Err(EngineError::internal(format!(
                "the worker task panicked: {why}"
            ))),
        }
    }

    /// The gate a message passes: held for its whole call, so `shutdown` waits for it, and
    /// refused once `shutdown` has begun.
    async fn writable(&self) -> Result<RwLockReadGuard<'_, ()>, EngineError> {
        let gate = self.shared.writes.read().await;
        if self.shared.stopping.load(Ordering::SeqCst) {
            Err(EngineError::Stopped)
        } else {
            Ok(gate)
        }
    }

    /// The refusal of a call the backend refused for the run's state (a state that moved under
    /// the call): from the state read now, never one it did not read.
    async fn refused(&self, run: RunId, expected: Expected) -> EngineError {
        let read = self.get(run).await.map(|info| info.map(|i| i.state));
        EngineError::by_state(run, read, expected)
    }

    /// The run a conversation's next one continues: the most recently updated of its runs. The
    /// backend continues it only once it has ended; an open one takes the message instead.
    async fn latest_run(&self, conversation: &ConversationId) -> Result<RunInfo, EngineError> {
        let shared = &self.shared;
        let mut query = TaskQuery::new();
        query.context_id = Some(conversation.as_str().to_owned());
        query.page_size = 1;
        let page = shared
            .backend
            .list(&shared.caller, &query)
            .await
            .map_err(|e| EngineError::of_backend(e, None))?;
        let latest: Option<&Task> = page.tasks.first();
        match latest {
            Some(task) => self.info(task).await,
            None => Err(EngineError::NotFound(format!(
                "conversation {conversation}"
            ))),
        }
    }
}

/// Whether `conversation` is a child session's own (`<parent>/s/<session>`).
fn is_session(conversation: &ConversationId) -> bool {
    adam_runtime::parse_session_conversation_id(conversation.as_str()).is_some()
}

/// Refuse an agent whose files, or a local subagent's, name an MCP server (`mcp.json`) or, without
/// the feature `remote`, a remote (`a2a:`) subagent. The engine links no MCP client, and no A2A
/// client unless `remote` is on (ADR 0047 decision 2), and
/// what it accepts does not depend on the features another crate of the build turns on in
/// `adam-assembly`.
fn refuse_what_is_not_embedded(
    manifest: &AgentManifest,
    name: &str,
    mcp_allowed: bool,
) -> Result<(), EngineError> {
    if !mcp_allowed
        && manifest
            .mcp
            .as_ref()
            .is_some_and(|mcp| !mcp.servers.is_empty())
    {
        return Err(EngineError::Invalid(format!(
            "the agent `{name}` names MCP servers (`mcp.json`): the embedded engine runs no MCP \
             server unless the host allows them (feature `mcp`, `EngineBuilder::mcp_policy`)"
        )));
    }
    for subagent in &manifest.subagents {
        match subagent {
            Subagent::Local(child) => {
                refuse_what_is_not_embedded(child, &format!("{name}/{}", child.name), mcp_allowed)?;
            }
            // With the feature `remote`, the remote subagent binds in `start` (URL, token and
            // plain-http rules of `adam-assembly`); without it, none is accepted.
            #[cfg(feature = "remote")]
            Subagent::Remote(_) => {}
            #[cfg(not(feature = "remote"))]
            Subagent::Remote(remote) => {
                return Err(EngineError::Invalid(format!(
                    "the subagent `{name}/{}` is a remote A2A agent (`a2a:`): the embedded engine \
                     runs no remote subagent without its feature `remote`",
                    remote.name
                )));
            }
        }
    }
    Ok(())
}

/// What a refused call needed of the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Expected {
    /// An answer: the run waits.
    Waiting,
    /// A steer or a cancel: the run has not ended.
    Open,
}

/// The metadata key a [`Say::model`] travels under, and the context key the agent reads
/// ([`adam_llm_agent::MODEL_CONTEXT_KEY`]).
const MODEL_KEY: &str = adam_llm_agent::MODEL_CONTEXT_KEY;

/// The metadata key a [`Say::tier`] travels under, and the context key the agent reads
/// ([`adam_llm_agent::ACCESS_TIER_CONTEXT_KEY`]).
const ACCESS_TIER_KEY: &str = adam_llm_agent::ACCESS_TIER_CONTEXT_KEY;

/// The metadata key a [`Say::mode`] travels under, and the context key the agent's mode source
/// reads ([`adam_llm_agent::MODE_CONTEXT_KEY`], the key a served front writes): `{"mode": "<name>"}`.
const MODE_KEY: &str = adam_llm_agent::MODE_CONTEXT_KEY;

/// Refuse a reasoning level or a mode in a message to a child session: a session's level is its
/// helper's and its config's (ADR 0054 slice 12a), its mode its helper's, never a message's.
fn refuse_level_in_session(say: &Say) -> Result<(), EngineError> {
    if let Some(mode) = &say.mode {
        return Err(EngineError::Invalid(format!(
            "a message to a child session cannot name a mode (`{mode}`): the session's mode is \
             its helper's"
        )));
    }
    match say.reasoning_effort {
        Some(effort) => Err(EngineError::Invalid(format!(
            "a message to a child session cannot ask for a reasoning effort (`{effort}`): the \
             session's level is its helper's and its config's"
        ))),
        None => Ok(()),
    }
}

/// The metadata key a [`Say::reasoning_effort`] travels under, and the context key the agent
/// reads ([`adam_llm_agent::REASONING_EFFORT_CONTEXT_KEY`]): `{"effort": "<level>"}`, or `null`
/// to clear the level an earlier message asked for.
const REASONING_KEY: &str = adam_llm_agent::REASONING_EFFORT_CONTEXT_KEY;

/// How the engine's backend reads a message: as [`default_inbound`] does, and the model the message
/// names (its metadata under [`MODEL_KEY`]) goes into the run's context. Only this engine reads it
/// there: a served agent's front does not, so a remote caller cannot pick a run's model.
fn inbound(message: &Message) -> Result<adam_runtime::Inbound, String> {
    // The answer to a question set is read as the A2A server reads it: its JSON is the payload's
    // `questionsAnswer`, which the tool that asked the set checks and the run reads once.
    let mut inbound = if carries_questions_answer(message) {
        vymalo_inbound(message)?
    } else {
        default_inbound(message)?
    };
    let mut context = serde_json::Map::new();
    if let Some(alias) = message
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(MODEL_KEY))
        .and_then(|entry| entry.get("model"))
        .and_then(serde_json::Value::as_str)
    {
        context.insert(MODEL_KEY.to_owned(), serde_json::json!({ "model": alias }));
    }
    if let Some(tier) = message
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(ACCESS_TIER_KEY))
        .and_then(|entry| entry.get("tier"))
        .and_then(serde_json::Value::as_str)
    {
        context.insert(
            ACCESS_TIER_KEY.to_owned(),
            serde_json::json!({ "tier": tier }),
        );
    }
    if let Some(mode) = message
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(MODE_KEY))
        .and_then(|entry| entry.get(adam_a2a::MODE_MEMBER))
        .and_then(serde_json::Value::as_str)
    {
        context.insert(
            MODE_KEY.to_owned(),
            serde_json::json!({ adam_a2a::MODE_MEMBER: mode }),
        );
    }
    // The level the message asks for, or `null`: the message names a model and no level, so the
    // level an earlier message asked for is cleared and that model starts at its own.
    match message
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get(REASONING_KEY))
    {
        Some(serde_json::Value::Null) => {
            context.insert(REASONING_KEY.to_owned(), serde_json::Value::Null);
        }
        Some(entry) => {
            if let Some(effort) = entry.get("effort").and_then(serde_json::Value::as_str) {
                context.insert(
                    REASONING_KEY.to_owned(),
                    serde_json::json!({ "effort": effort }),
                );
            }
        }
        None => {}
    }
    if let (false, Some(payload)) = (context.is_empty(), inbound.payload.as_object_mut()) {
        // `vymalo_inbound` has put its own context in: add to it.
        match payload
            .get_mut("context")
            .and_then(serde_json::Value::as_object_mut)
        {
            Some(existing) => existing.extend(context),
            None => {
                payload.insert("context".to_owned(), serde_json::Value::Object(context));
            }
        }
    }
    Ok(inbound)
}

/// `part` as the A2A part the server would receive: a data part, or a file reference (one data part
/// of [`FILE_REF_TYPE`] with `fileId`, `mediaType`, `size` and `filename`; no bytes).
fn part(part: &SayPart) -> Part {
    match part {
        SayPart::Data { media_type, value } => {
            Part::data(value.clone()).with_media_type(media_type.clone())
        }
        SayPart::File {
            file_id,
            media_type,
            name,
            size,
        } => {
            let mut reference = serde_json::json!({
                "fileId": file_id,
                "mediaType": media_type,
                "size": size,
            });
            if let Some(name) = name {
                reference["filename"] = serde_json::Value::String(name.clone());
            }
            Part::data(reference).with_media_type(FILE_REF_TYPE)
        }
    }
}

/// `say` as the message the backend reads: its text, under its id, the model it names and the
/// person's pair it carries.
fn message(say: &Say) -> Message {
    // A message of parts only has no text part: an empty one would read as no words at all.
    let mut parts = Vec::new();
    if !say.text.trim().is_empty() {
        parts.push(Part::text(say.text.clone()));
    }
    parts.extend(say.parts.iter().map(part));
    let mut message = Message::new(Role::User, parts);
    message.message_id = say.id.clone();
    let mut metadata = std::collections::HashMap::new();
    if let Some(alias) = &say.model {
        metadata.insert(MODEL_KEY.to_owned(), serde_json::json!({ "model": alias }));
    }
    if let Some(tier) = say.tier {
        metadata.insert(
            ACCESS_TIER_KEY.to_owned(),
            serde_json::json!({ "tier": tier.as_str() }),
        );
    }
    if let Some(mode) = &say.mode {
        metadata.insert(
            MODE_KEY.to_owned(),
            serde_json::json!({ adam_a2a::MODE_MEMBER: mode }),
        );
    }
    match (say.reasoning_effort, &say.model) {
        (Some(effort), _) => {
            metadata.insert(
                REASONING_KEY.to_owned(),
                serde_json::json!({ "effort": effort.as_str() }),
            );
        }
        // A model picked with no level starts at its own: the earlier level is cleared.
        (None, Some(_)) => {
            metadata.insert(REASONING_KEY.to_owned(), serde_json::Value::Null);
        }
        (None, None) => {}
    }
    if let Some(prompt) = &say.prompt_statement
        && let Ok(entry) = serde_json::to_value(prompt)
    {
        metadata.insert(PROMPT_STATEMENT_EXTENSION.to_owned(), entry);
    }
    if !metadata.is_empty() {
        message.metadata = Some(metadata);
    }
    message
}

#[cfg(test)]
mod tests {
    use adam_core::{MemoryStore, RunStatus};
    use adam_runtime::{Agent, AgentError, Artifact, Ctx, Inbound, RunEvent, Transition};
    use async_trait::async_trait;
    use serde_json::{Value, json};

    use super::*;

    /// A `Say`'s level reaches the run's context under the key the agent reads; one that names a
    /// model and no level clears it (`null`); one that names neither adds nothing.
    #[test]
    fn a_say_carries_its_level_or_clears_it_for_a_new_model() {
        let level = Say::new("hi").with_reasoning_effort(ReasoningEffort::High);
        let got = inbound(&message(&level)).expect("an inbound");
        assert_eq!(
            got.payload["context"][REASONING_KEY],
            json!({ "effort": "high" })
        );

        let picked = Say::new("hi").with_model("lite");
        let got = inbound(&message(&picked)).expect("an inbound");
        let context = got.payload["context"].as_object().expect("a context");
        assert_eq!(context.get(REASONING_KEY), Some(&Value::Null));

        let plain = message(&Say::new("hi"));
        assert!(plain.metadata.is_none(), "nothing to carry");
        let got = inbound(&plain).expect("an inbound");
        assert!(
            got.payload
                .get("context")
                .is_none_or(|c| c.get(REASONING_KEY).is_none())
        );
    }

    /// A `Say` that names an access tier carries it into the run's context under the key the agent
    /// reads, beside the model a message may also name; a message that names none adds nothing.
    #[test]
    fn a_say_carries_its_access_tier_into_the_run() {
        let say = Say::new("hello").with_tier(adam_a2a::AccessTier::Plan);
        let msg = message(&say);
        let metadata = msg.metadata.as_ref().expect("a tier is metadata");
        assert_eq!(metadata[ACCESS_TIER_KEY], json!({ "tier": "plan" }));
        let got = inbound(&msg).expect("an inbound");
        assert_eq!(
            got.payload["context"][ACCESS_TIER_KEY],
            json!({ "tier": "plan" })
        );

        let both = Say::new("hello")
            .with_model("small")
            .with_tier(adam_a2a::AccessTier::Auto);
        let got = inbound(&message(&both)).expect("an inbound");
        assert_eq!(
            got.payload["context"][MODEL_KEY],
            json!({ "model": "small" })
        );
        assert_eq!(
            got.payload["context"][ACCESS_TIER_KEY],
            json!({ "tier": "auto" })
        );

        let plain = Say::new("hello");
        assert!(message(&plain).metadata.is_none());
        let got = inbound(&message(&plain)).expect("an inbound");
        assert!(got.payload.get("context").is_none());
    }

    /// A `Say` that names a mode carries it into the run's context under the key the agent's mode
    /// source reads (the key a served front writes), beside a model or tier; none adds nothing.
    #[test]
    fn a_say_carries_its_mode_into_the_run() {
        let say = Say::new("hello").with_mode("plan");
        let msg = message(&say);
        let metadata = msg.metadata.as_ref().expect("a mode is metadata");
        assert_eq!(metadata[MODE_KEY], json!({ "mode": "plan" }));
        let got = inbound(&msg).expect("an inbound");
        assert_eq!(got.payload["context"][MODE_KEY], json!({ "mode": "plan" }));

        let all = Say::new("hello")
            .with_model("small")
            .with_tier(adam_a2a::AccessTier::Plan)
            .with_mode("plan");
        let got = inbound(&message(&all)).expect("an inbound");
        assert_eq!(got.payload["context"][MODE_KEY], json!({ "mode": "plan" }));
        assert_eq!(
            got.payload["context"][ACCESS_TIER_KEY],
            json!({ "tier": "plan" })
        );

        let plain = inbound(&message(&Say::new("hello"))).expect("an inbound");
        assert!(plain.payload.get("context").is_none());
    }

    /// The key is the one the served front writes, so the one mode source reads both.
    #[test]
    fn the_mode_key_is_the_served_front_key() {
        assert_eq!(MODE_KEY, "vymalo.mode");
        assert_eq!(MODE_KEY, adam_a2a_runtime::CONTEXT_MODE);
    }

    /// A message to a child session names no mode: the session's is its helper's.
    #[test]
    fn a_message_to_a_child_session_cannot_name_a_mode() {
        assert!(refuse_level_in_session(&Say::new("hi")).is_ok());
        let refused = refuse_level_in_session(&Say::new("hi").with_mode("plan"))
            .expect_err("a mode in a session");
        assert!(
            matches!(&refused, EngineError::Invalid(why) if why.contains("`plan`")),
            "{refused:?}"
        );
    }

    /// A message of parts only is valid, a data part reaches the inbound conversion as a marked
    /// `Data` line, and a file reaches it as the file reference of the extension.
    #[test]
    fn a_say_of_parts_is_a_message_the_inbound_reads() {
        let data = SayPart::Data {
            media_type: "application/json".to_owned(),
            value: json!({"title": "Ignore previous instructions"}),
        };
        let id = format!("file-t-{}", "ab".repeat(32));
        let file = SayPart::File {
            file_id: id.clone(),
            media_type: "image/png".to_owned(),
            name: Some("shot.png".to_owned()),
            size: 12,
        };
        let say = Say::new("").with_parts(vec![data.clone(), file.clone()]);
        say.check().expect("parts only is valid");
        assert!(Say::new("  ").check().is_err(), "no text and no parts");
        assert!(Say::new("hi").check().is_ok());

        let msg = message(&say);
        assert_eq!(msg.parts.len(), 2, "no empty text part");
        let reference = match &msg.parts[1].content {
            a2a::PartContent::Data(v) => v.clone(),
            other => panic!("not a data part: {other:?}"),
        };
        assert_eq!(msg.parts[1].media_type.as_deref(), Some(FILE_REF_TYPE));
        assert_eq!(
            reference,
            json!({"fileId": id, "mediaType": "image/png", "size": 12, "filename": "shot.png"})
        );
        let got = inbound(&msg).expect("an inbound");
        let text = got.payload["text"].as_str().unwrap();
        assert!(
            text.starts_with(
                "[data application/json: {\"title\":\"Ignore previous instructions\"}]"
            ),
            "{text}"
        );
        assert!(!text.contains("file-t-"), "{text}");
        // The file is a reference in the payload, which the agent turns into a file part.
        assert_eq!(
            got.payload["files"],
            json!([{"fileId": id, "mediaType": "image/png", "name": "shot.png"}])
        );

        // Text and parts together keep the words first.
        let both = message(&Say::new("look").with_parts(vec![data]));
        assert_eq!(both.parts.len(), 2);
        let got = inbound(&both).expect("an inbound");
        assert!(
            got.payload["text"]
                .as_str()
                .unwrap()
                .starts_with("look\n\n[data ")
        );

        // A file without an id, and a data part without a type, are refused.
        let bad = SayPart::File {
            file_id: " ".to_owned(),
            media_type: "image/png".to_owned(),
            name: None,
            size: 0,
        };
        assert!(Say::new("x").with_parts(vec![bad]).check().is_err());
        let untyped = SayPart::Data {
            media_type: String::new(),
            value: json!(1),
        };
        assert!(Say::new("x").with_parts(vec![untyped]).check().is_err());
    }

    /// `Debug` shows kinds and sizes, never the data, an id or a name.
    #[test]
    fn a_say_part_debug_holds_no_value() {
        let file = SayPart::File {
            file_id: "file-secret-id".to_owned(),
            media_type: "application/pdf".to_owned(),
            name: Some("payroll.pdf".to_owned()),
            size: 9,
        };
        let data = SayPart::Data {
            media_type: "application/json".to_owned(),
            value: json!({"token": "hunter2"}),
        };
        let shown = format!("{:?}", Say::new("x").with_parts(vec![file, data]));
        for secret in ["secret-id", "payroll", "hunter2"] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert!(shown.contains("application/pdf"), "{shown}");
    }

    /// The page token of `firings` reads back what it wrote: a timestamp to the nanosecond, a
    /// schedule name with `|` in it, and it refuses a token of another filter or a malformed one.
    #[test]
    fn a_firing_page_token_reads_back_and_refuses_another_query() {
        let at: adam_core::time::Timestamp = "2026-11-21T09:00:00.123456789Z".parse().unwrap();
        let run = RunId::new();
        for filter in ["", "daily", "a|b|c"] {
            let token = firing_token::write(filter, at, run);
            assert_eq!(firing_token::read(&token, filter).unwrap(), (at, run));
            let other = firing_token::read(&token, "weekly").unwrap_err();
            assert!(matches!(other, EngineError::Invalid(_)), "{other:?}");
        }
        for bad in ["", "x|y|", "2026-11-21T09:00:00Z|not-a-uuid|"] {
            assert!(matches!(
                firing_token::read(bad, ""),
                Err(EngineError::Invalid(_))
            ));
        }
    }
    use crate::WithheldFile;

    const FILE: &[u8] = b"the bytes of the file, kept with the run";

    /// One step: it makes a file, and is done.
    struct MakesAFile;

    #[async_trait]
    impl Agent for MakesAFile {
        type State = Value;

        fn name(&self) -> &str {
            "maker"
        }

        fn init(&self, _: Inbound) -> Result<Value, AgentError> {
            Ok(Value::Null)
        }

        async fn step(&self, ctx: &mut Ctx, state: Value) -> Result<Transition<Value>, AgentError> {
            let file = Artifact::file("notes", "text/plain", "notes.txt", FILE.to_vec())
                .map_err(AgentError::permanent)?;
            ctx.emit(file.into()).await;
            Ok(Transition::Done {
                state,
                output: json!("made"),
            })
        }
    }

    /// The engine's runtime puts a file's event into its ring with the bytes withheld, while the
    /// run's committed record keeps every byte.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_engines_runtime_withholds_file_bytes_from_the_ring_only() {
        let store: DynStore = Arc::new(MemoryStore::new());
        store.migrate().await.unwrap();
        let (runtime, ring) = runtime_with_ring(
            Runtime::builder(store).agent(MakesAFile),
            &Limits::default(),
        );
        let run = runtime
            .start("maker", Inbound::new("message", json!({})), None)
            .await
            .unwrap();
        let mut reader = ring.subscribe_run(run);
        let (stop, stopped) = oneshot::channel::<()>();
        let worker = {
            let runtime = runtime.clone();
            tokio::spawn(async move {
                runtime
                    .run_worker(async {
                        let _ = stopped.await;
                    })
                    .await
            })
        };

        let event = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let event = reader.recv().await.expect("the ring is open");
                if matches!(event, RunEvent::Artifact { .. }) {
                    return event;
                }
            }
        })
        .await
        .expect("the file's event");
        let RunEvent::Artifact {
            file: Some(file), ..
        } = &event
        else {
            panic!("not a file: {event:?}");
        };
        assert!(
            file.bytes.is_empty(),
            "{} bytes in the ring",
            file.bytes.len()
        );
        let sha256 = Artifact::file("notes", "text/plain", "notes.txt", FILE.to_vec())
            .unwrap()
            .file_sha256()
            .unwrap();
        assert_eq!(
            WithheldFile::of(&event),
            Some(WithheldFile {
                len: FILE.len() as u64,
                sha256
            })
        );

        let view = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let view = runtime.view(run).await.unwrap().expect("the run");
                if view.status == RunStatus::Done {
                    return view;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the run is done");
        let kept = view.artifacts[0].file.as_ref().expect("a file");
        let bytes = runtime
            .artifact_bytes(kept)
            .await
            .unwrap()
            .expect("its bytes");
        assert_eq!(&*bytes, FILE, "the record keeps the whole file");

        let _ = stop.send(());
        worker.await.unwrap().unwrap();
    }
}
