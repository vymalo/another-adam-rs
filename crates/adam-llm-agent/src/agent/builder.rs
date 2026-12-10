//! [`LlmAgentBuilder`] and its errors.

use super::*;

/// Configures an [`LlmAgent`]. Start with [`LlmAgent::builder`].
pub struct LlmAgentBuilder {
    pub(super) name: String,
    pub(super) model: DynModel,
    pub(super) model_alias: String,
    pub(super) instructions: Option<String>,
    /// The skills section, rendered per request for the session's selection ([`SkillCatalog`]).
    pub(super) catalog: Option<DynSkillCatalog>,
    /// What follows the skills section in every request (the session tools' guide), when there is
    /// one.
    pub(super) tail: Option<String>,
    pub(super) tools: Vec<DynTool>,
    pub(super) sources: Vec<DynToolSource>,
    pub(super) limits: Limits,
    pub(super) extensions: Extensions,
    pub(super) wait_poll: Duration,
    pub(super) stream_text: bool,
    pub(super) step_io: StepIo,
    pub(super) session_agents: Vec<String>,
    pub(super) session_default_modes: Vec<(String, adam_runtime::SessionMode)>,
    pub(super) session_reports: bool,
    pub(super) max_parallel: usize,
    pub(super) tool_retry: BTreeMap<String, RetryPolicy>,
    pub(super) reasoning_effort: Option<ReasoningEffort>,
    pub(super) model_parking: ModelParking,
    pub(super) urgency: Option<Urgency>,
    pub(super) folder_urgency: Option<Urgency>,
    pub(super) urgency_policy: UrgencyPolicy,
    pub(super) job_poll: Duration,
    pub(super) switch_confirm: adam_model::SwitchConfirm,
    pub(super) fallback: Option<ModelBinding>,
    pub(super) choices: Vec<ModelBinding>,
    pub(super) admission: Option<DynAdmission>,
    pub(super) hooks: HookSet,
    pub(super) max_run_continuations: u32,
    pub(super) turn_keys: Option<DynTurnKeys>,
    pub(super) events: Vec<EventSpec>,
}

/// How long a run waiting for a child run sleeps before it looks at the child itself, unless
/// [`LlmAgentBuilder::wait_poll`] says otherwise.
pub const DEFAULT_WAIT_POLL: Duration = Duration::from_secs(60);

/// How long a tool call waits for the process's tool pool ([`LlmAgentBuilder::admission`]) before it
/// runs anyway, with a warning: a run never fails because a slot was busy (ADR 0065 decision 4).
pub const TOOL_ADMISSION_WAIT: Duration = Duration::from_secs(60);

/// Why [`LlmAgentBuilder::try_build`] refused to build an agent.
///
/// A mistake in how the agent is put together, found at startup.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BuildError {
    /// A tool needs shared state the agent was not given.
    #[error("tool `{tool}` needs shared state `{state}`: register it with LlmAgentBuilder::state")]
    MissingState {
        /// The tool that declared the need ([`Tool::required_state`]).
        tool: String,
        /// The type of the missing state.
        state: String,
    },
    /// Two tools have the same name, and the model could not tell them apart.
    #[error("two tools are called `{name}`")]
    DuplicateTool {
        /// The repeated name.
        name: String,
    },
    /// A tool's own schema (a compiled tool's: not one whose [`Tool::schema_is_foreign`], such as an
    /// MCP server's) has a property called `after_previous`, which the loop reserves for the
    /// order of the calls of a turn ([`AFTER_PREVIOUS`](crate::AFTER_PREVIOUS)) whenever more than
    /// one call may run at once. Rename the property, or build the agent with `max_parallel(1)`.
    #[error(
        "tool `{tool}` has a property called `{argument}`, which the agent reserves for the order of \
         parallel tool calls: rename it, or use max_parallel(1)"
    )]
    ReservedArgument {
        /// The tool.
        tool: String,
        /// The reserved name.
        argument: String,
    },
    /// A custom event is declared wrongly (ADR 0050, decision 6): a name that is not `ns.name`, a
    /// name in a core namespace, two declarations of one name that differ, or a plugin subscription
    /// that can never match. A binary exits 78 on it.
    #[error("custom events: {0}")]
    Event(#[from] DeclarationError),
}

impl Classify for BuildError {
    fn class(&self) -> adam_model::ErrorClass {
        adam_model::ErrorClass::Invalid
    }
}

impl LlmAgentBuilder {
    /// The system prompt.
    pub fn instructions(mut self, instructions: impl Into<String>) -> Self {
        self.instructions = Some(instructions.into());
        self
    }

    /// The agent's skills section ([`SkillCatalog`]), rendered for each request with the session's
    /// `skills` when it has one (ADR 0054, slice 7): the catalog of the skills left to load, and
    /// the bodies of the preloaded ones.
    ///
    /// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
    pub fn skill_catalog(mut self, catalog: impl SkillCatalog + 'static) -> Self {
        self.catalog = Some(Arc::new(catalog));
        self
    }

    /// An already shared [`SkillCatalog`] ([`LlmAgentBuilder::skill_catalog`]).
    pub fn dyn_skill_catalog(mut self, catalog: DynSkillCatalog) -> Self {
        self.catalog = Some(catalog);
        self
    }

    /// Text that follows the skills section in every request, after a blank line: the session
    /// tools' guide, when the agent has them. It never varies, so the prefix ADR 0044's cache
    /// relies on holds.
    ///
    /// [ADR 0044]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md
    pub fn prompt_tail(mut self, text: impl Into<String>) -> Self {
        self.tail = Some(text.into());
        self
    }

    /// Register a tool. A second tool with the same name replaces the first.
    pub fn tool(self, tool: impl Tool) -> Self {
        self.dyn_tool(Arc::new(tool))
    }

    /// Register an already shared tool.
    pub fn dyn_tool(mut self, tool: DynTool) -> Self {
        self.tools.push(tool);
        self
    }

    /// Register every tool of a [`ToolSet`], in order.
    pub fn tools(self, tools: ToolSet) -> Self {
        tools
            .into_iter()
            .fold(self, |builder, tool| builder.dyn_tool(tool))
    }

    /// Add a [`ToolSource`]: tools the agent learns about while it runs, offered to the model on
    /// every turn after the agent's own tools. Sources are asked in the order they were added.
    pub fn tool_source(self, source: impl ToolSource) -> Self {
        self.dyn_tool_source(Arc::new(source))
    }

    /// Add an already shared [`ToolSource`].
    pub fn dyn_tool_source(mut self, source: DynToolSource) -> Self {
        self.sources.push(source);
        self
    }

    /// Share `value` with the tools: they read it with
    /// [`ToolCtx::state`] (as `State<T>`), and
    /// [`try_build`](Self::try_build) checks it exists for every tool that
    /// declares it in [`Tool::required_state`]. One value per type; a second
    /// call with the same `T` replaces the first.
    pub fn state<T: Send + Sync + 'static>(mut self, value: Arc<T>) -> Self {
        self.extensions.insert(value);
        self
    }

    /// Replace the [`Limits`] (default: [`Limits::default`]).
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// How long a run that waits for a child run (a tool returned [`ToolError::AwaitRun`]) sleeps
    /// before it reads the child itself (default [`DEFAULT_WAIT_POLL`], 60 s).
    ///
    /// The child normally tells the parent when it finishes, and the parent wakes at once. The
    /// timer is the fallback for a message that never arrived (the child's process died between
    /// its commit and the message), so it bounds how late the parent can be, not how often it
    /// runs: each wake without the message is one store read. A zero interval is raised to one
    /// millisecond.
    ///
    /// A run that waits for a task on another system ([`ToolError::AwaitRemote`]) is told nothing
    /// when the task ends, so for it this is how often the task is looked at, and the longest a
    /// finished task waits to be noticed.
    pub fn wait_poll(mut self, every: Duration) -> Self {
        self.wait_poll = every.max(Duration::from_millis(1));
        self
    }

    /// Whether a model turn is asked for as a stream (the default) and its words are sent as they are
    /// written ([`RunEvent::TextDelta`]), or as one answer ([`ModelClient::complete`](adam_model::ModelClient::complete))
    /// that is told when it is whole, as it was before.
    ///
    /// Streaming changes what observers see, not what the run does: the turn is still one journaled
    /// step and the answer is the assembled response, so the history, the tools and the outcome are
    /// the same. A client of the model that cannot stream, or a provider that answers a stream
    /// request with an error, is a reason to turn it off. See "Streamed text" on [`LlmAgent`].
    pub fn stream_text(mut self, on: bool) -> Self {
        self.stream_text = on;
        self
    }

    /// Make the agent wait, at the end of a turn, for the sessions it started in this task
    /// ([ADR 0045]): `agents` are the registration names of the subagents the session tools
    /// ([`SessionTools`](crate::SessionTools)) can start. A model answer with no tool call, while a
    /// session of one of them that this run started still works, does not end the run: the run
    /// parks on the session as if the model had called `subagent_read` with `wait: true`, and the
    /// report reaches the model before the run ends. The agent needs the tools of
    /// [`SessionTools::tools`](crate::SessionTools::tools) registered, or the wait has nothing to
    /// read the report with and is skipped. The default is none, which waits for nothing.
    ///
    /// [ADR 0045]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0045-a-subagent-can-run-in-the-background-as-a-session.md
    #[must_use]
    pub fn session_agents(mut self, agents: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.session_agents = agents.into_iter().map(Into::into).collect();
        self
    }

    /// The mode `subagent_start` gives each subagent when a call names none ([ADR 0089] slice C3:
    /// the `session.mode` of its file), by the name the model writes in `agent`:
    /// [`SessionTools::default_modes`](crate::SessionTools::default_modes). Only the
    /// `session.started` event of a start that waits reads it, which is said when the call parks,
    /// from the call's arguments; a subagent not listed here is `one_shot` there. The default is
    /// none.
    ///
    /// [ADR 0089]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0089-every-child-is-a-session-and-the-one-shot-subagent-tool-goes.md
    #[must_use]
    pub fn session_default_modes(
        mut self,
        modes: impl IntoIterator<Item = (String, adam_runtime::SessionMode)>,
    ) -> Self {
        self.session_default_modes = modes.into_iter().collect();
        self
    }

    /// Build the agent as one that predates the reports a model is told during a turn: it never
    /// lists the sessions before a model call, so a journal it writes has none of their records.
    /// For the test that proves such a journal still replays.
    #[doc(hidden)]
    #[must_use]
    pub fn without_session_reports(mut self) -> Self {
        self.session_reports = false;
        self
    }

    /// The most tool calls of one model turn that run at the same time: `10` by default, and
    /// `n` clamped to `1..=32`. The calls of a turn run together as far as their
    /// [`Tool::access`] allows (a tool that declares nothing runs alone), the ones over the limit wait
    /// in a queue and start in call order, and the results go back to the model in call order. `1`
    /// runs the calls one after another. It is not a field of [`Limits`]: those are built by literals.
    /// See [ADR 0049](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0049-the-tool-calls-of-a-turn-run-at-the-same-time.md).
    #[must_use]
    pub fn max_parallel(mut self, n: usize) -> Self {
        self.max_parallel = n.clamp(1, MAX_PARALLEL_LIMIT);
        self
    }

    /// The retry policy of the tool `name`'s retryable failures, which wins over the tool's own
    /// ([`Tool::retry_policy`]): what an agent folder's `retry:` sets ([ADR 0061]). A tool that
    /// another system offers (an MCP server's `<server>__<tool>`) has no policy of its own, so this
    /// is the only way to give it one. The failures count under the key `tool:<name>`
    /// ([`tool_retry_key`]). A policy for a name the agent never calls is never used.
    ///
    /// [ADR 0061]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0061-a-step-names-its-retry-policy.md
    #[must_use]
    pub fn tool_retry(mut self, name: impl Into<String>, policy: RetryPolicy) -> Self {
        self.tool_retry.insert(name.into(), policy);
        self
    }

    /// The process's pools ([`Admission`], [ADR 0065]): every model call takes a seat of
    /// [`Pool::ModelCalls`] and every tool call one of [`Pool::ToolCalls`], so four runs at once
    /// never start more calls than the deployment allows. `None` (the default) admits everything:
    /// a host that sets no ceiling is the ceiling.
    ///
    /// * A model call waits five seconds for its seat, then parks the run on the refusal's
    ///   `retry_after`, as it parks on a provider's `429` (ADR 0061, ADR 0067).
    /// * A tool call waits up to `TOOL_ADMISSION_WAIT` and then runs anyway, with a warning: a
    ///   run never fails because a slot was busy (ADR 0065 decision 4).
    ///
    /// [ADR 0061]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0061-a-step-names-its-retry-policy.md
    /// [ADR 0065]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0065-resource-governance-admission-pools-and-os-limits.md
    /// [ADR 0067]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md
    #[must_use]
    pub fn admission(mut self, admission: DynAdmission) -> Self {
        self.admission = Some(admission);
        self
    }

    /// Install a compiled hook set around every tool call ([ADR 0050], slice H1): `before_tool` runs
    /// inside the call's journaled step, after a source's `withhold` and before the tool, and
    /// `after_tool` runs there once the tool answered.
    ///
    /// A hook may rewrite the arguments or the text the model reads, deny the call, ask a person
    /// (until approval is built the call is not run, and its result says it awaits approval), or stop
    /// the run: the call's result is the reason and the run fails `stopped by a plugin: <reason>`.
    /// A hook that fails never lets a call through. The verdict is recorded in the step's record
    /// ([`HookedOutput`](crate::HookedOutput)), so a replay that finds the step recorded asks no hook
    /// again, and adding or removing a plugin never changes a step's name or seq.
    ///
    /// A `before_tool` rewrite that would change what the call touches (`Tool::access` of the new
    /// arguments differs from the one the schedule used, ADR 0049) is refused and the call denied. A
    /// call that takes no step (arguments that are not JSON, a tool nobody has) runs no hook: a
    /// decision is recorded in the step it would have changed, and there is none.
    ///
    /// [ADR 0050]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0050-hooks-around-the-agent-loop-compiled-first-and-programs-second.md
    #[must_use]
    pub fn hooks(mut self, hooks: HookSet) -> Self {
        self.hooks = hooks;
        self
    }

    /// The most times the `run.ending` hooks may keep one run going (ADR 0050, decision 10; default
    /// `DEFAULT_RUN_CONTINUATIONS`, at most `MAX_RUN_CONTINUATIONS`). Past it the run ends and
    /// the step `end:<turn>` records `capped`; `0` never lets a hook keep a run going.
    #[must_use]
    pub fn max_run_continuations(mut self, max: u32) -> Self {
        self.max_run_continuations = max;
        self
    }

    /// The keys that sign every assistant and tool turn this agent commits ([ADR 0068], slice
    /// T3a-1): each carries `extra_content.adam.turn_signature`, bound to its run, conversation,
    /// position and the chain of every message before it. A person's message is chained, never
    /// signed. Without keys (the default) nothing is signed and a run commits as it always did.
    /// Nothing is verified here (re-entry is slice T3a-3), and the signature is never sent to a
    /// model.
    ///
    /// [ADR 0068]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0068-adam-signs-its-own-history.md
    #[must_use]
    pub fn turn_keys(mut self, keys: DynTurnKeys) -> Self {
        self.turn_keys = Some(keys);
        self
    }

    /// Declare a custom event the agent's tools may emit, beside the ones each tool declares itself
    /// ([`Tool::events`]) (ADR 0050, decision 6). Every tool of the agent may emit it. A name in a core
    /// namespace, one that is not `ns.name`, or a second declaration of it that differs is a
    /// [`BuildError::Event`] from [`try_build`](Self::try_build).
    #[must_use]
    pub fn event(mut self, spec: EventSpec) -> Self {
        self.events.push(spec);
        self
    }

    /// Append one plugin to the hook set ([`LlmAgentBuilder::hooks`]); the order plugins are added in
    /// is the order their hooks run in.
    #[must_use]
    pub fn plugin(mut self, plugin: impl Plugin + 'static) -> Self {
        self.hooks = std::mem::take(&mut self.hooks).with(Arc::new(plugin));
        self
    }

    /// The reasoning effort every model call of this agent asks for unless the run's context names
    /// one ([`REASONING_EFFORT_CONTEXT_KEY`], ADR 0063): what an agent folder, its `model_preset`
    /// or its model profile resolves to. `None` (the default) sends nothing, which is the model's
    /// own default and may reason. The loop sets it on the request of each turn, never on the
    /// summary call.
    #[must_use]
    pub fn reasoning_effort(mut self, effort: Option<ReasoningEffort>) -> Self {
        self.reasoning_effort = effort;
        self
    }

    /// The model the run continues on, once, when a model call of it is refused with
    /// [`ModelError::ModelLocked`] or over the person's limit ([`ModelError::Refused`] of status
    /// `402`, ADR 0064 amended 2026-11-23 and 2026-11-25): an agent folder's `model_fallback`,
    /// resolved by the assembly with its profile. The run says so as a step, reports the calls after
    /// it under this alias, and never switches back; a second `ModelLocked` fails the run naming
    /// both models, and a second `402` parks it as over limit. Without one, a locked model fails the
    /// run as before, and a 402 parks it.
    #[must_use]
    pub fn model_fallback(mut self, fallback: ModelBinding) -> Self {
        self.fallback = Some(fallback);
        self
    }

    /// The models a message may pick for its run ([`MODEL_CONTEXT_KEY`]), each with its resolved
    /// profile values. A context that names another alias, or an agent given none, is ignored: the
    /// agent's own model answers. The assembly gives them to an embedding engine only, never to a
    /// served agent, whose callers may not choose what a run costs.
    #[must_use]
    pub fn model_choices(mut self, choices: Vec<ModelBinding>) -> Self {
        self.choices = choices;
        self
    }

    /// How a run waits on a model that refused it or could not be reached ([ADR 0067]): how long
    /// parks on a timer in a row may last (24 hours by default), and whether an unreachable
    /// endpoint parks at all (no, by default). See "A run parked on the model" on [`LlmAgent`].
    ///
    /// [ADR 0067]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md
    #[must_use]
    pub fn model_parking(mut self, parking: ModelParking) -> Self {
        self.model_parking = parking;
        self
    }

    /// The urgency the **code** that builds this agent asks for, for every run of it, a person's turn
    /// too ([ADR 0098], slices D3 and D10): [`Urgency::Interactive`] streams as always; a lazier one is
    /// served as a **job** the run parks on, when the client can
    /// ([`ModelClient::jobs`](adam_model::ModelClient::jobs)). What the client cannot serve runs more
    /// immediately, with a log line and a note in the usage report ([`adam_model::resolve`]), or fails
    /// with class `Unsupported` under [`urgency_policy`](Self::urgency_policy).
    ///
    /// This is the most specific setting there is, so it is for a host whose code knows nobody waits
    /// (a batch worker). An **agent folder** says its urgency with
    /// [`folder_urgency`](Self::folder_urgency), which never defers a person's turn. Without either, a
    /// person's turn is [`Urgency::Interactive`] and a firing of a schedule is
    /// [`UNATTENDED_URGENCY`].
    ///
    /// [ADR 0098]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0098-a-model-call-has-an-urgency-and-each-provider-declares-which-urgencies-it-can-serve.md
    #[must_use]
    pub fn urgency(mut self, urgency: Urgency) -> Self {
        self.urgency = Some(urgency);
        self
    }

    /// The urgency the agent's **folder** asks for (`urgency:` of its file, [ADR 0098] decision 2): it
    /// applies to a run nobody waits on (a firing of a schedule and its children,
    /// [`is_unattended`]) and replaces [`UNATTENDED_URGENCY`] there. **It never applies to a person's
    /// turn**: that is the floor, a turn is deferred only by the code that builds the agent
    /// ([`urgency`](Self::urgency)), never by a folder. `None` (the default) leaves the default.
    ///
    /// [ADR 0098]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0098-a-model-call-has-an-urgency-and-each-provider-declares-which-urgencies-it-can-serve.md
    #[must_use]
    pub fn folder_urgency(mut self, urgency: Option<Urgency>) -> Self {
        self.folder_urgency = urgency;
        self
    }

    /// What the deployment allows of an urgency: a ceiling, the fallback, and whether a mechanism
    /// that keeps data at the provider may be used ([`UrgencyPolicy`]). The default asks nothing.
    #[must_use]
    pub fn urgency_policy(mut self, policy: UrgencyPolicy) -> Self {
        self.urgency_policy = policy;
        self
    }

    /// The least a run waits between two polls of a provider job (60 seconds by default, never
    /// less than a millisecond). A provider that suggests a longer wait is obeyed.
    #[must_use]
    pub fn job_poll(mut self, every: Duration) -> Self {
        self.job_poll = every.max(Duration::from_millis(1));
        self
    }

    /// Whether a run asks its person before its first call on another model, gateway or wire than
    /// its last call's ([ADR 0097], decision 5): `On` (the default) parks the run on a question and
    /// calls the new binding after a yes; `Off` says what the switch costs and goes on. A switch
    /// nobody chose (the locked-model fallback) and a run nobody can answer never wait. See
    /// [`crate::switch`].
    ///
    /// [ADR 0097]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md
    #[must_use]
    pub fn model_switch_confirm(mut self, confirm: adam_model::SwitchConfirm) -> Self {
        self.switch_confirm = confirm;
        self
    }

    /// How the step of a tool call reports what the tool was given and what it answered: the
    /// arguments on the report that starts the step, the result (or the error) on the one that ends
    /// it, each scrubbed by [`StepIo::redact`] and then cut to the contract's bounds (4 KiB in, 8 KiB
    /// out). The default sends both, with no redactor; [`StepIo::off`] sends neither. See "Events"
    /// on [`LlmAgent`] and ADR 0011.
    pub fn step_io(mut self, step_io: StepIo) -> Self {
        self.step_io = step_io;
        self
    }

    /// Build the agent, or say what is wrong with how it was put together:
    /// a tool whose [`Tool::required_state`] was not registered with
    /// [`state`](Self::state), or two tools with one name.
    ///
    /// [`build`](Self::build) keeps accepting both (the last duplicate wins,
    /// with a warning; a missing state shows up when the tool runs), for
    /// compatibility. Prefer this one.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use adam_llm_agent::{BuildError, LlmAgent, Tool, ToolCtx, ToolError, ToolOutput, StateKey};
    /// use adam_model::{MockModel, ToolSpec};
    /// use async_trait::async_trait;
    /// use serde_json::{Value, json};
    ///
    /// struct Db;
    /// struct Lookup;
    ///
    /// #[async_trait]
    /// impl Tool for Lookup {
    ///     fn spec(&self) -> ToolSpec {
    ///         ToolSpec { name: "lookup".into(), description: "Look up.".into(),
    ///                    parameters: json!({"type": "object", "properties": {}}) }
    ///     }
    ///     fn required_state(&self) -> Vec<StateKey> { vec![StateKey::of::<Db>()] }
    ///     async fn call(&self, ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
    ///         let _db = ctx.require_state::<Db>()?;
    ///         Ok(ToolOutput::text("found"))
    ///     }
    /// }
    ///
    /// let model = Arc::new(MockModel::new());
    /// let missing = LlmAgent::builder("a", model.clone(), "m").tool(Lookup).try_build();
    /// assert!(matches!(missing, Err(BuildError::MissingState { .. })));
    /// let ok = LlmAgent::builder("a", model, "m").state(Arc::new(Db)).tool(Lookup).try_build();
    /// assert!(ok.is_ok());
    /// ```
    pub fn try_build(self) -> Result<LlmAgent, BuildError> {
        let mut names = HashSet::new();
        for tool in &self.tools {
            let name = tool.spec().name;
            for key in tool.required_state() {
                if !self.extensions.contains(key) {
                    return Err(BuildError::MissingState {
                        tool: name,
                        state: key.to_string(),
                    });
                }
            }
            if self.max_parallel > 1 && !tool.schema_is_foreign() && order::has_own(&tool.spec()) {
                return Err(BuildError::ReservedArgument {
                    tool: name,
                    argument: order::AFTER_PREVIOUS.to_owned(),
                });
            }
            if !names.insert(name.clone()) {
                return Err(BuildError::DuplicateTool { name });
            }
        }
        // The custom events (ADR 0050, slice H5): every declaration is valid and agrees with the
        // others, and no plugin subscribes to a namespace nobody declares.
        EventRegistry::build(&self.tools, &self.events, &self.hooks.declared_events())?;
        let mut declared_here: Vec<EventSpec> =
            self.tools.iter().flat_map(|t| t.events()).collect();
        declared_here.extend(self.events.iter().cloned());
        self.hooks.check_events(&declared_here)?;
        Ok(self.build())
    }

    /// Build the agent.
    pub fn build(mut self) -> LlmAgent {
        // Every agent has `current_time`, after its own tools; a tool the agent registered under
        // that name stays, and is not a duplicate.
        if !self
            .tools
            .iter()
            .any(|tool| tool.spec().name == crate::clock::CURRENT_TIME_TOOL)
        {
            self.tools.push(Arc::new(crate::clock::CurrentTime));
        }
        let mut specs: Vec<ToolSpec> = Vec::new();
        let mut tools: Vec<DynTool> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for tool in self.tools {
            let spec = tool.spec();
            match index.get(&spec.name) {
                Some(&i) => {
                    tracing::warn!(tool = %spec.name, "tool registered twice, keeping the last");
                    specs[i] = spec;
                    tools[i] = tool;
                }
                None => {
                    index.insert(spec.name.clone(), tools.len());
                    specs.push(spec);
                    tools.push(tool);
                }
            }
        }
        // A declaration `build` cannot judge (`try_build` refuses it) leaves the agent with no custom
        // event at all: an event nobody checked is never sent.
        let events = EventRegistry::build(&tools, &self.events, &self.hooks.declared_events())
            .unwrap_or_else(|error| {
                tracing::error!(%error, "the custom events are refused: the agent emits none");
                EventRegistry::default()
            });
        // Above a limit of one the model is told what `after_previous` means.
        let instructions = if self.max_parallel > 1 {
            Some(match self.instructions {
                Some(own) if !own.trim().is_empty() => {
                    format!("{own}\n\n{}", order::INSTRUCTION)
                }
                _ => order::INSTRUCTION.to_owned(),
            })
        } else {
            self.instructions
        };
        // The toolset never changes after the build, so what a request holds besides the history
        // (the instructions and the specs as the request shows them) is counted once, here, and
        // never cloned or serialised again to answer `fixed_chars`. The skills section is counted
        // for the folder's own selection, the widest one a run can have: a session's narrows it.
        let mut shown = specs.clone();
        order::prepare(&mut shown, self.max_parallel > 1);
        let fixed_catalog = self.catalog.as_ref().map(|catalog| catalog.section(None));
        let fixed_system = system_prompt(
            instructions.as_deref(),
            fixed_catalog.as_deref(),
            self.tail.as_deref(),
        );
        let fixed_chars = fixed_system.as_deref().map_or(0, |s| s.chars().count())
            + serde_json::to_string(&shown).map_or(0, |s| s.chars().count());
        let model = crate::gate::admitted(self.model, self.admission.as_ref(), &self.name);
        LlmAgent {
            name: self.name,
            model,
            model_alias: self.model_alias,
            instructions,
            catalog: self.catalog,
            tail: self.tail,
            tools,
            sources: self.sources,
            index,
            specs,
            fixed_chars,
            limits: self.limits,
            extensions: Arc::new(self.extensions),
            wait_poll: self.wait_poll,
            stream_text: self.stream_text,
            step_io: self.step_io,
            session_agents: self.session_agents.into(),
            session_default_modes: self.session_default_modes.into(),
            session_reports: self.session_reports,
            max_parallel: self.max_parallel,
            tool_retry: self.tool_retry,
            reasoning_effort: self.reasoning_effort,
            model_parking: self.model_parking,
            urgency: self.urgency,
            folder_urgency: self.folder_urgency,
            urgency_policy: self.urgency_policy,
            job_poll: self.job_poll,
            switch_confirm: self.switch_confirm,
            fallback: self.fallback,
            choices: self.choices.into(),
            images_cache: Arc::new(Cell::new(ImageCache::new())),
            run_chars: Arc::new(Cell::new(RunChars::default())),
            admission: self.admission,
            hooks: Arc::new(self.hooks),
            max_run_continuations: self.max_run_continuations.min(MAX_RUN_CONTINUATIONS),
            turn_keys: self.turn_keys,
            events: Arc::new(events),
        }
    }
}
