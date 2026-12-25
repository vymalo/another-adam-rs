//! The [`Tool`] trait and the values that flow through it.

use adam_cell::Cell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use adam_core::RunId;
use adam_error::{Classify, ErrorClass};
use adam_model::{ImageRef, ToolSpec};
use adam_plugin::EventSpec;
use adam_runtime::{
    Artifact, CancelToken, ChildStarter, DynEventSink, Emitter, Inbound, MAX_RUN_FILE_BYTES,
    RetryPolicy, RunEvent, SandboxUsage, StepEvent, StepIcon, StepKind, StepState,
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::access::ToolAccess;
use crate::conversation::{
    Loaded, MODEL_RUN_KEY, PROMPT_STATEMENT_KEY, PROTECTED_CONTEXT_KEYS, ROOT_RUN_KEY,
    ROOT_STEP_KEY, user_message,
};
use crate::events::{EmitError, EventScope, RecordedEvent};
use crate::images::{ImageGate, ImageOutcome, ImagePolicy, ImageStore, KeptImage};
use crate::kept::KeptOutput;
use crate::plan::Plan;
use crate::source::ToolNote;
use crate::state::{Extensions, State, StateKey};

/// The prefix of a group loader's tool name: `load__group__<name>`.
pub const GROUP_LOADER_PREFIX: &str = "load__group__";

/// The prefix the group loaders reserve: `load__group__<name>` (ADR 0066, decision 2). A tool of an
/// MCP server or of a conversation
/// whose full name starts with it is left out with a warning, and a registered tool whose name
/// starts with it is refused at bind, because an MCP tool is `<server>__<tool>` and the names would
/// collide.
pub const RESERVED_LOADER_PREFIX: &str = "load__";

/// The longest a call of a tool that declares no [`Tool::time_limit`] may run: 300 s.
pub const DEFAULT_TOOL_TIME_LIMIT: Duration = Duration::from_secs(300);

/// How long a call that is past its time limit has to stop by itself, once its
/// [`ToolCtx::cancelled`] token has fired, before its future is dropped.
pub const TOOL_STOP_GRACE: Duration = Duration::from_secs(5);

/// A capability the model may call.
///
/// The agent runs every call inside a journaled step: once a call has
/// returned, its result is recorded and never recomputed, even across a crash
/// or a change of worker. A call that dies *before* it is recorded (a crash
/// mid-call, or [`ToolError::Transient`]) runs again, and so does every call
/// of the same model turn that started in the failed attempt: the calls of a
/// turn run at the same time, up to the agent's limit
/// ([`LlmAgentBuilder::max_parallel`](crate::LlmAgentBuilder::max_parallel)), except where
/// [`access`](Self::access) says they may not. A tool with side effects must
/// therefore be safe to retry: idempotent, or guarded by a key derived from
/// [`ToolCtx::call_id`].
#[async_trait]
pub trait Tool: Send + Sync + 'static {
    /// Name, description and JSON Schema of the arguments, as shown to the
    /// model. The name must be unique among the agent's tools and stable.
    fn spec(&self) -> ToolSpec;

    /// Run the tool. `args` is the model's argument object (already parsed as
    /// JSON, not validated against the schema: validate it and report bad
    /// input as [`ToolOutput::error`] so the model can correct itself).
    ///
    /// Runs inside a journaled step; must be safe to retry if it fails before
    /// being recorded.
    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError>;

    /// The shared state this tool reads with [`ToolCtx::state`], by type.
    ///
    /// [`LlmAgentBuilder::try_build`](crate::LlmAgentBuilder::try_build)
    /// checks that the agent was given each one (with
    /// [`LlmAgentBuilder::state`](crate::LlmAgentBuilder::state)), so a
    /// missing dependency fails at startup and not in the middle of a run.
    /// The default is none, which is what a tool written before this method
    /// existed declares.
    fn required_state(&self) -> Vec<StateKey> {
        Vec::new()
    }

    /// The custom events this tool emits with [`ToolCtx::emit_event`] (ADR 0050, slice H5): each
    /// is declared here, with its name, version, schema and who may see it, before the tool can emit
    /// it. A name outside `ns.name`, or in a core namespace (`tool`, `run`, `adam`, ...), is a build
    /// error, as is a second declaration of a name that differs; a tool may emit only what it (or the
    /// agent) declared. The default declares none, which is what a tool written before custom events
    /// existed declares. A tool that wraps another (see [`ToolSet::wrap`](crate::ToolSet::wrap)) must
    /// forward it, as it forwards [`required_state`](Self::required_state): one that does not hides
    /// the events of the tool it wraps, and the wrapped tool's emits are refused as undeclared.
    fn events(&self) -> Vec<EventSpec> {
        Vec::new()
    }

    /// Whether this tool can end a call with [`ToolError::NeedsInput`]: it asks the person who
    /// started the run a question, and the run parks until someone answers.
    ///
    /// Declare it (`true`) on every tool that can: the loop reads it to run such a call alone.
    /// Whether the person can be asked is decided **per run** (ADR 0045 decision 9): a root run
    /// asks, a round of an `open` session a client shows asks, and any other child run is
    /// answered that nobody can answer it (`NOT_ASKABLE`) instead of parking for ever. The default
    /// is `false`, which is what a tool written before this method existed declares.
    /// `#[tool(asks_user)]` and [`FnTool::asking_user`](crate::FnTool::asking_user) set it.
    ///
    /// It is a declaration, not a guard: nothing stops a tool that says `false` from returning
    /// `NeedsInput` anyway, and the run would park. A tool that wraps another (see
    /// [`ToolSet::wrap`](crate::ToolSet::wrap)) must forward it, as it forwards
    /// [`required_state`](Self::required_state).
    fn asks_user(&self) -> bool {
        false
    }

    /// Whether this tool's results are pages in the [paging convention](crate::paging): the tool
    /// takes `offset` and `limit` and ends every result with one final line that says where the
    /// next page starts. The loop's cap on a result (64 KiB) then tells the model to call again
    /// with a later `offset`. The default is `false`, and it is **a declaration of the tool**, never
    /// inferred from its schema: a tool that merely has an `offset` argument (an MCP tool, say) is
    /// not paged. `#[tool(paged)]` sets it. A tool that wraps another must forward it.
    fn paged(&self) -> bool {
        false
    }

    /// The longest one call of this tool may run. Past it the agent fires the call's
    /// [`ToolCtx::cancelled`] token, gives the tool [`TOOL_STOP_GRACE`] to stop, drops it, and
    /// answers the model with an error result that says the call did not finish (the result is
    /// journaled, so a replay never waits). `None`, the default, is [`DEFAULT_TOOL_TIME_LIMIT`].
    ///
    /// Declare it when a call can reasonably take longer (a build, a deployment's command limit) or
    /// must be quicker. A tool that waits on something else, a question or a child run, returns at
    /// once and is not affected. A tool that wraps another (see
    /// [`ToolSet::wrap`](crate::ToolSet::wrap)) must forward it, as it forwards
    /// [`required_state`](Self::required_state).
    fn time_limit(&self) -> Option<Duration> {
        None
    }

    /// [`time_limit`](Self::time_limit) for a call that asks for `args`: the same by default. A tool
    /// whose bound depends on what the call asks for (a call that runs several commands at once,
    /// each of which may be run again) says so here; the loop asks this one. A tool that wraps
    /// another must forward it, as it forwards `time_limit`.
    fn time_limit_for(&self, _args: &Value) -> Option<Duration> {
        self.time_limit()
    }

    /// The retry policy of this tool's retryable failures ([`ToolError::Transient`],
    /// [`ToolError::Retryable`]), counted under the key `tool:<name>` apart from the other steps
    /// of the run (ADR 0061). `None`, the default, leaves them to the runtime's policy. A policy
    /// set for the tool by name ([`LlmAgentBuilder::tool_retry`](crate::LlmAgentBuilder::tool_retry),
    /// an agent folder's `retry:`) wins over this one. `#[tool(retry(attempts = 3, backoff = "1s"))]`
    /// writes it for a function. A tool that wraps another (see
    /// [`ToolSet::wrap`](crate::ToolSet::wrap)) must forward it, as it forwards
    /// [`time_limit`](Self::time_limit).
    fn retry_policy(&self) -> Option<RetryPolicy> {
        None
    }

    /// How a call of this tool is drawn as a step ([`RunEvent::Step`]): its kind, the label (the
    /// tool's name when it says none) and an icon. The default is a plain tool: kind `tool`, the
    /// name as the label, no icon. A tool that hands its work to another agent says
    /// [`StepKind::Subagent`] here, so that the steps it reports nest under it
    /// (`#[tool(step = "subagent", label = "Helper", icon = "agent")]` writes it for a function).
    /// A tool that wraps another (see [`ToolSet::wrap`](crate::ToolSet::wrap)) must forward it, as
    /// it forwards [`required_state`](Self::required_state).
    fn step_style(&self) -> StepStyle {
        StepStyle::default()
    }

    /// What a call with these `args` shares with the other calls of its model turn: the loop runs
    /// the calls of a turn at the same time and keeps the model's order only between calls that
    /// conflict ([`ToolAccess`]). `args` are the call's arguments as the model made them, so the
    /// answer is a function of the recorded turn and the same on every replay.
    ///
    /// The default is [`ToolAccess::Alone`]: the call runs by itself, after every call before it,
    /// which is what a tool that declares nothing needs, because adam cannot know what it shares.
    /// Declare what the tool really uses (`#[tool(parallel = "read", path = "path")]` writes it
    /// for a function, [`FnTool::with_access`](crate::FnTool::with_access) for a closure). A tool
    /// whose [`asks_user`](Self::asks_user) is `true`, the session tools (but a `subagent_start` that does not wait says what it shares), and a tool that can park
    /// the run on a child or a remote task run alone whatever they say here.
    ///
    /// A tool that wraps another (see [`ToolSet::wrap`](crate::ToolSet::wrap)) must forward it, as
    /// it forwards [`required_state`](Self::required_state): one that does not makes the tool
    /// `Alone`, which is safe.
    fn access(&self, args: &Value) -> ToolAccess {
        let _ = args;
        ToolAccess::Alone
    }

    /// Whether the tool's schema is another system's (an MCP server's) and not this program's own.
    /// A property called `after_previous` in such a schema is that system's: the agent keeps it and
    /// never strips it, where a schema of its own with that name is a build error
    /// ([`BuildError::ReservedArgument`](crate::BuildError::ReservedArgument)). The default is
    /// `false`. A tool that wraps another must forward it.
    fn schema_is_foreign(&self) -> bool {
        false
    }

    /// Whether the answer to this tool's own question may be acted on: the loop asks before it
    /// hands the answer to the model.
    ///
    /// The run is parked on a [`ToolError::NeedsInput`] of this tool and a message has arrived.
    /// `call_id` and `args` are the call that asked, as the model made it (the history already
    /// holds them, so the question needs no field of its own to be rebuilt), `ui` is the interface
    /// that went with the question, and `payload` is the inbound message's payload: when the person
    /// answered a form, its `form` member holds the form's `surface` and the action's `context`
    /// (`adam_a2a_runtime::PAYLOAD_FORM`). Words alone, and a question that went out as text, carry
    /// no `form`.
    ///
    /// [`AnswerCheck::Accept`], the default, hands the answer over as it came. [`AnswerCheck::Read`]
    /// hands over the words the tool read it as. [`AnswerCheck::Refuse`] keeps the run parked on a
    /// new question (the refusal's words and interface) and gives the model nothing: it never sees
    /// the refused answer, and no result is recorded for the call. [`AnswerCheck::End`] stops
    /// asking: the call ends with an error result and the model carries on.
    /// The check is a pure function of its arguments, so a replay refuses what it refused.
    /// A tool that wraps another (see [`ToolSet::wrap`](crate::ToolSet::wrap)) must forward it.
    fn read_answer(
        &self,
        call_id: &str,
        args: &Value,
        ui: Option<&Value>,
        payload: &Value,
    ) -> AnswerCheck {
        let _ = (call_id, args, ui, payload);
        AnswerCheck::Accept
    }

    /// How a task this tool started on another system stands. Only a tool that returns
    /// [`ToolError::AwaitRemote`] implements it.
    ///
    /// The agent calls it, in a journaled step, each time the timer of a run parked on
    /// [`AwaitRemote`](ToolError::AwaitRemote) fires, with the `task` the tool returned. The tool
    /// looks (a `GetTask` to an A2A agent) and answers [`RemotePoll::Ready`] with the tool result,
    /// or [`RemotePoll::Working`] to be asked again after the next interval. An `Err` is handled
    /// as for [`call`](Self::call): [`Transient`](ToolError::Transient) or
    /// [`Retryable`](ToolError::Retryable) retries the step, under the tool's policy,
    /// [`Permanent`](ToolError::Permanent) becomes an error result for the model, and the waiting
    /// variants are refused as an error result.
    ///
    /// It has no arguments of the call: what it needs to look must be in `task`. The default
    /// refuses, which is right for a tool that never waits on a remote task. A tool that wraps
    /// another (see [`ToolSet::wrap`](crate::ToolSet::wrap)) must forward it.
    async fn poll_remote(&self, ctx: &ToolCtx, task: &str) -> Result<RemotePoll, ToolError> {
        let _ = (ctx, task);
        Err(ToolError::Permanent(format!(
            "tool `{}` does not wait on remote tasks",
            self.spec().name
        )))
    }

    /// Stop a task this tool started on another system, because the run that waits for it was
    /// cancelled. Only a tool that returns [`ToolError::AwaitRemote`] implements it.
    ///
    /// The agent calls it once, after the cancel has committed (see
    /// [`Agent::on_cancelled`](adam_runtime::Agent::on_cancelled): best effort, on a task of its
    /// own, not retried, and the process may end first), for a run that was parked on
    /// [`AwaitRemote`](ToolError::AwaitRemote), with the `task` the tool returned. The tool asks
    /// the remote system to stop it (a `CancelTask` to an A2A agent). It has no [`ToolCtx`]: the
    /// run is over, so what it needs to reach the task must be in `task` or in the tool.
    ///
    /// **A new method with a default that does nothing**, so no implementer breaks, and a tool that
    /// never waits on a remote task ignores it. A tool that wraps another (see
    /// [`ToolSet::wrap`](crate::ToolSet::wrap)) must forward it.
    async fn cancel_remote(&self, task: &str) {
        let _ = task;
    }

    /// Reads the arguments of the call `call_id` **while the model writes them**, to draw what is
    /// ready before the call can run. `context` is the run's inbound context. `None`, the default, is
    /// a tool with nothing to draw early; so is one that would have to wait for something to know.
    ///
    /// It is a look ahead and nothing else: it must change nothing, because the call may never run.
    /// **A new method with a default**, so no implementer breaks. A tool that wraps another (see
    /// [`ToolSet::wrap`](crate::ToolSet::wrap)) should forward it, scrubbed if it scrubs
    /// ([`Preview::scrubbed`]); one that does not only loses the early drawing.
    fn preview(&self, call_id: &str, context: &Map<String, Value>) -> Option<Preview> {
        let _ = (call_id, context);
        None
    }
}

/// Reads the arguments of one call as they arrive: see [`Tool::preview`].
pub trait ReadArguments: Send {
    /// `arguments` is the argument text so far, from its start: the interface messages that draw what
    /// is new in it since the last time, or none.
    fn read(&mut self, arguments: &str) -> Vec<Value>;

    /// The arguments are whole: the messages that are left, or `None` when the call cannot be drawn
    /// and what was drawn of it must go.
    fn end(&mut self, arguments: &Value) -> Option<Vec<Value>>;
}

/// Cleans one drawn message in place.
type Scrub = Box<dyn Fn(&mut Value) + Send>;

/// A [`ReadArguments`], and what its messages pass through on the way out.
pub struct Preview {
    reader: Box<dyn ReadArguments>,
    scrubs: Vec<Scrub>,
}

impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Preview")
            .field("scrubs", &self.scrubs.len())
            .finish_non_exhaustive()
    }
}

impl Preview {
    /// A preview made by `reader`.
    pub fn new(reader: impl ReadArguments + 'static) -> Self {
        Self {
            reader: Box::new(reader),
            scrubs: Vec::new(),
        }
    }

    /// The same preview with every message passed through `scrub`: for a wrapper that hides secrets.
    #[must_use]
    pub fn scrubbed(mut self, scrub: impl Fn(&mut Value) + Send + 'static) -> Self {
        self.scrubs.push(Box::new(scrub));
        self
    }

    fn clean(&self, mut messages: Vec<Value>) -> Vec<Value> {
        for message in &mut messages {
            self.scrubs.iter().for_each(|scrub| scrub(message));
        }
        messages
    }

    /// [`ReadArguments::read`], scrubbed.
    pub fn read(&mut self, arguments: &str) -> Vec<Value> {
        let messages = self.reader.read(arguments);
        self.clean(messages)
    }

    /// [`ReadArguments::end`], scrubbed.
    pub fn end(&mut self, arguments: &Value) -> Option<Vec<Value>> {
        let messages = self.reader.end(arguments)?;
        Some(self.clean(messages))
    }
}

/// What a tool says about an answer to its own question: see [`Tool::read_answer`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AnswerCheck {
    /// Hand the answer to the model as the result of the call.
    Accept,
    /// Hand the model these words as the result of the call, in place of the answer's own: what the
    /// tool read the answer as.
    Read(String),
    /// The answer is not used: ask again.
    Refuse(Refusal),
    /// The answer is not used and the question is not asked again: the call ends with
    /// `Refusal::question` as its error result, which the model reads, and the run carries on.
    /// `Refusal::ui` is not used. The refusal is journaled like any other.
    End(Refusal),
}

impl AnswerCheck {
    /// The same check with every text the person or the model will read passed through `text`, and
    /// every interface through `ui`: for a wrapper that hides secrets (a [`Refusal`] is made from the
    /// call's own arguments, which a scrub has not seen).
    #[must_use]
    pub fn scrubbed(
        self,
        mut text: impl FnMut(String) -> String,
        mut ui: impl FnMut(&mut Value),
    ) -> Self {
        let mut scrub_refusal = |refusal: Refusal, text: &mut dyn FnMut(String) -> String| {
            let Refusal {
                question,
                ui: mut interface,
                rule,
                subject,
            } = refusal;
            if let Some(interface) = &mut interface {
                ui(interface);
            }
            Refusal {
                question: text(question),
                ui: interface,
                rule,
                subject,
            }
        };
        match self {
            Self::Accept => Self::Accept,
            Self::Read(said) => Self::Read(text(said)),
            Self::Refuse(refusal) => Self::Refuse(scrub_refusal(refusal, &mut text)),
            Self::End(refusal) => Self::End(scrub_refusal(refusal, &mut text)),
        }
    }
}

/// Why an answer is not used, and the question that takes its place: see [`AnswerCheck::Refuse`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Refusal {
    /// The new question the person reads: what was wrong, then the question.
    pub question: String,
    /// The interface of the new question ([`ToolError::NeedsInput::ui`]).
    pub ui: Option<Value>,
    /// The rule that failed, short and stable: journaled as `answer_refused`.
    pub rule: String,
    /// What the rule was about (a question's id), when it was about one thing.
    pub subject: Option<String>,
}

impl Refusal {
    /// A refusal that asks `question` again, under the interface `ui`, because of `rule`.
    pub fn new(question: impl Into<String>, ui: Option<Value>, rule: impl Into<String>) -> Self {
        Self {
            question: question.into(),
            ui,
            rule: rule.into(),
            subject: None,
        }
    }

    /// Say what the rule was about.
    #[must_use]
    pub fn about(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }
}

/// How a tool call is drawn as a step: see [`Tool::step_style`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StepStyle {
    /// What kind of work the call is.
    pub kind: StepKind,
    /// The label; `None` is the tool's name.
    pub label: Option<String>,
    /// The picture; `None` is none.
    pub icon: Option<StepIcon>,
}

impl StepStyle {
    /// A step of `kind`, labelled with the tool's name, with no icon.
    pub fn new(kind: StepKind) -> Self {
        Self {
            kind,
            label: None,
            icon: None,
        }
    }

    /// Label the step `label` instead of the tool's name.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Draw the step with `icon`.
    #[must_use]
    pub fn with_icon(mut self, icon: StepIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The report that says the call `call_id` of the tool `tool` is in `state`: id `tool:<call id>`,
    /// at the top, with this style.
    pub(crate) fn event(&self, tool: &str, call_id: &str, state: StepState) -> StepEvent {
        let label = self.label.as_deref().unwrap_or(tool);
        let step = StepEvent::new(step_id(call_id), self.kind, label, state);
        match self.icon {
            Some(icon) => step.with_icon(icon),
            None => step,
        }
    }
}

/// The line that says the files `names` were not shared because the run has shared `used` bytes of
/// its [`MAX_RUN_FILE_BYTES`] already: the same words whether a tool or the loop refused them.
pub(crate) fn files_not_shared(names: &[String], used: u64) -> String {
    format!(
        "\nNot shared: {}. A run may share at most {} MiB of files in all, and it has shared \
         {} KiB so far.",
        names.join(", "),
        MAX_RUN_FILE_BYTES / (1024 * 1024),
        used / 1024
    )
}

/// The id of the step of the call `call_id`: `tool:<call id>`.
pub(crate) fn step_id(call_id: &str) -> String {
    format!("tool:{call_id}")
}

/// What [`Tool::poll_remote`] found. Journaled, hence serializable.
//
// A `ToolOutput` is the run's own record of a call (the history, the journal and the step all hold
// one), so a poll answers with it by value; boxing it would make every tool that polls allocate for
// a result it already owns. The enum is the size of the result it carries.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RemotePoll {
    /// The task is over: this is the tool result (an error result if it failed).
    Ready(ToolOutput),
    /// Still going. Ask again after the next interval.
    Working,
}

/// A shared, type-erased [`Tool`].
pub type DynTool = Arc<dyn Tool>;

/// What a successful tool call returns.
///
/// Journaled, hence serializable.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ToolOutput {
    /// Text handed back to the model as the tool result.
    pub content: String,
    /// Whether the tool reports failure. The model still sees `content` (the
    /// run does not fail); the tool message is marked `is_error`.
    #[serde(default)]
    pub is_error: bool,
    /// Outputs of the run, emitted as [`RunEvent::Artifact`] (durable, see
    /// `RunView::artifacts`).
    #[serde(default)]
    pub artifacts: Vec<Artifact>,
    /// Words the tool announces as **the run's answer**: when the run finishes, they are its
    /// output's `text` (the A2A `completed` status message), not the closing words of the model.
    /// See [`announcing`](Self::announcing). Never read from an error result.
    ///
    /// Journaled with the result, so a replay announces the same words; absent from a journal
    /// written before it existed, and not written while it is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// The announced [`answer`](Self::answer) is also **the end of the turn**: once the calls the
    /// model asked for in this turn are answered, the run finishes with it and the model is not
    /// called again. See [`final_answer`](Self::final_answer). Ignored without an answer, and never
    /// read from an error result.
    ///
    /// Absent from a journal written before it existed, and not written while it is `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ends_turn: bool,
    /// The time the call's commands ran in a sandbox, as the call reported it
    /// ([`ToolCtx::report_sandbox`]); the agent loop fills it in from what the call reported. Journaled
    /// with the result, so the run counts it once, and a replay counts the same.
    ///
    /// Absent from a journal written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "SandboxUsage::is_empty")]
    pub sandbox: SandboxUsage,
    /// What the tool says makes two results of the same call **the same result for the
    /// repeated-call rule** (`doom_loop`): two answers of one call (same tool, same arguments) that
    /// carry the same key count as equal, whatever their text says. A command that fails the same way
    /// twice prints a different duration or path each time, so its text never repeats to the byte; the
    /// key (`exit:2`) does (boxed, so that a `Result<_, ToolOutput>` stays small). See [`with_repeat_key`](Self::with_repeat_key).
    ///
    /// Journaled with the result, so a replay decides the same; absent from a journal written before
    /// it existed, and not written while it is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_key: Option<Box<String>>,
    /// The conversation's plan as it is after this call ([`Plan`]): the whole plan, not a change.
    /// The loop makes it the run's plan when the result is not an error, in the same commit as the
    /// result; a replay takes it from the journal. Read the plan a call starts from with
    /// [`ToolCtx::plan`]. Never read from an error result.
    ///
    /// Absent from a journal written before it existed, and not written while it is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Box<Plan>>,
    /// A long text the tool wants the run to keep **in its own state**, for
    /// [`read_output`](crate::ReadOutput) to page through ([`keep_long`](crate::keep_long) makes it,
    /// and only when the agent has no [`KeptStore`](crate::KeptStore)). The loop moves it into
    /// [`Conversation::kept_outputs`](crate::Conversation::kept_outputs); it is journaled with the
    /// result, so a replay keeps the same text.
    ///
    /// Absent from a journal written before it existed, and not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<Box<KeptOutput>>,
    /// The rounds of child sessions whose reports this result gives the model (ADR 0045), as run
    /// ids. A result that gives one is the moment the loop counts the tokens of the rounds **this
    /// run started** that have ended, in the run's totals, once each
    /// ([`Conversation::rounds_started`](crate::Conversation::rounds_started)); only whether the list
    /// is empty is read, because a run id differs between a run and a copy of its journal. Set by
    /// the session tools only. Never read from an error result.
    ///
    /// Absent from a journal written before it existed, and not written while empty.
    ///
    /// **Honoured only from a tool that runs alone.** The loop reads the rounds in a journaled step of
    /// its own right after the call; beside other calls (ADR 0049) that step has no place between
    /// them, so a call of a segment of several that reports rounds is answered with an error that
    /// tells the model to call the tool alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reported: Vec<adam_core::RunId>,
    /// The result is **pinned**: a compaction that drops it from the history copies it into the
    /// marker that stands in for what was dropped (up to 32 KiB, and 64 KiB for all the results that
    /// were pinned), so what the model must keep knowing (a workspace's path and branch, the
    /// instructions of a repository) outlives the summary. Set it only for a small result that is
    /// the tool's own and whose loss would leave the model not knowing where it is: it is copied as
    /// text into a user message. Never read from an error result.
    ///
    /// Absent from a journal written before it existed, and not written while it is `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    /// Images the result returns, by reference: [`keep_image`](crate::keep_image) admits and keeps
    /// them, [`with_image`](Self::with_image) adds one. The history holds them on the tool's message,
    /// and a model that sees is sent them after the run of tool messages; the references hold no
    /// byte. Never read from an error result.
    ///
    /// Absent from a journal written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageRef>,
    /// The groups and tools the run has loaded, as this result says: the whole list the call saw,
    /// with the one it loaded, in the order they were loaded. The loop applies it to the run's
    /// state ([`Conversation::loaded`](crate::Conversation::loaded)) when the result is not an
    /// error, in the same commit as the result, and records the turn of the next request in
    /// [`Conversation::tools_appended`](crate::Conversation::tools_appended); a replay takes the
    /// list from the journal. A load appends its tools to the tools array, never inserts them (ADR
    /// 0044, decision 1). Only a group loader (`load__group__…`) sets it. Never read from
    /// an error result.
    ///
    /// Absent from a journal written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loaded: Vec<Loaded>,
    /// The bytes of [`images`](Self::images), for the run to keep **in its own state**: only when
    /// the agent has no [`ImageStore`](crate::ImageStore) ([`keep_image`](crate::keep_image) says
    /// which). Journaled with the result, like [`kept`](Self::kept), so a replay keeps the same
    /// images.
    ///
    /// Absent from a journal written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "no_kept_images")]
    pub kept_images: Box<[KeptImage]>,
    /// The call's **step is drawn failed** (`StepState::Failed`) though the result is not an error
    /// to the model: a command that ran and exited non-zero is a result the model reads and acts
    /// on (`is_error` stays `false`: its answer is not marked as an error, its artifacts, plan and
    /// images are kept), yet the person must not see a green "completed" for it. Set it with
    /// [`failing_step`](Self::failing_step). It changes the step's state and nothing else.
    ///
    /// Absent from a journal written before it existed, and not written while it is `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub failed_step: bool,
}

/// `kept_images` is a boxed slice, which keeps a [`ToolOutput`] small: most results return none.
fn no_kept_images(kept: &[KeptImage]) -> bool {
    kept.is_empty()
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Replace every NUL of `text` with U+FFFD, in place.
fn clean_text(text: &mut String) {
    if let std::borrow::Cow::Owned(clean) = adam_core::storable_text(text) {
        *text = clean;
    }
}

impl ToolOutput {
    /// The result as the loop keeps and shows it: every text the tool wrote has a NUL replaced by
    /// U+FFFD ([`adam_core::storable_text`], the same rule every store applies), so a command that
    /// printed one neither fails a store that cannot hold it nor replays differently from what the
    /// live run showed. Applied once, where a call's output becomes its journaled step and its model
    /// message (ADR 0051); a value without a NUL is unchanged.
    pub(crate) fn sanitized(mut self) -> Self {
        clean_text(&mut self.content);
        if let Some(answer) = &mut self.answer {
            clean_text(answer);
        }
        if let Some(key) = &mut self.repeat_key {
            clean_text(key);
        }
        if let Some(kept) = &mut self.kept {
            clean_text(&mut kept.text);
        }
        if let Some(plan) = &mut self.plan {
            if let Some(title) = &mut plan.title {
                clean_text(title);
            }
            for item in &mut plan.items {
                clean_text(&mut item.text);
                if let Some(note) = &mut item.note {
                    clean_text(note);
                }
            }
        }
        for one in &mut self.loaded {
            clean_text(&mut one.loader);
            clean_text(&mut one.note);
            for tool in &mut one.tools {
                clean_text(tool);
            }
        }
        for artifact in &mut self.artifacts {
            clean_text(&mut artifact.name);
            if let Some(mime) = &mut artifact.mime_type {
                clean_text(mime);
            }
            artifact.data = adam_core::storable(&artifact.data).into_owned();
            if let Some(file) = &mut artifact.file {
                clean_text(&mut file.filename);
            }
        }
        self
    }

    /// A successful result with no artifacts.
    pub fn text(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: false,
            artifacts: Vec::new(),
            answer: None,
            ends_turn: false,
            sandbox: SandboxUsage::new(),
            repeat_key: None,
            plan: None,
            kept: None,
            reported: Vec::new(),
            pinned: false,
            images: Vec::new(),
            loaded: Vec::new(),
            kept_images: Box::default(),
            failed_step: false,
        }
    }

    /// A failed result the model should see and react to (for example invalid
    /// arguments). It does not fail the run.
    pub fn error(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            is_error: true,
            artifacts: Vec::new(),
            answer: None,
            ends_turn: false,
            sandbox: SandboxUsage::new(),
            repeat_key: None,
            plan: None,
            kept: None,
            reported: Vec::new(),
            pinned: false,
            images: Vec::new(),
            loaded: Vec::new(),
            kept_images: Box::default(),
            failed_step: false,
        }
    }

    /// Add the image `outcome` admitted ([`keep_image`](crate::keep_image)) to the result. An image
    /// that was not admitted adds nothing: its line is `ImageOutcome::stand_in`, for the text.
    #[must_use]
    pub fn with_image(mut self, outcome: ImageOutcome) -> Self {
        self.images.extend(outcome.image);
        if let Some(kept) = outcome.kept {
            let mut all = std::mem::take(&mut self.kept_images).into_vec();
            all.push(*kept);
            self.kept_images = all.into_boxed_slice();
        }
        self
    }

    /// Say what the run has loaded ([`loaded`](Self::loaded)): the whole list this call saw, with
    /// its own entry added, in the order they were loaded. The next model call is the first whose
    /// tools array has the loaded groups' tools appended.
    #[must_use]
    pub fn with_loaded(mut self, loaded: impl IntoIterator<Item = Loaded>) -> Self {
        self.loaded = loaded.into_iter().collect();
        self
    }

    /// Announce `text` as the run's answer: once the run finishes, `text` is what it answered, and
    /// what the model says in its last turn is not. A later call that announces replaces it (the
    /// last announcement wins), and one that fails announces nothing: an error result's `answer`
    /// is ignored. The announcement lasts until a new message reaches the run.
    ///
    /// For a tool that hands the final answer over by another route (the thread tool
    /// `turn_output` of `adam-ui` does), so that a client that reads only the run's output reads the
    /// same answer the person was shown.
    #[must_use]
    pub fn announcing(mut self, text: impl Into<String>) -> Self {
        self.answer = Some(text.into());
        self
    }

    /// Announce `text` as the run's answer **and end the turn with it**: like
    /// [`announcing`](Self::announcing), and once the calls of this model turn are answered the run
    /// finishes with `text` as its output, with no further model call, so the model has no closing
    /// line to write after an answer the person has already read. A message that reached the run
    /// meanwhile is read first: the model is called again with it, and the announcement ends there
    /// as a new turn's would. A call that fails ends nothing.
    ///
    /// For a tool whose call *is* the model's answer (`turn_output` of `adam-ui`).
    #[must_use]
    pub fn final_answer(mut self, text: impl Into<String>) -> Self {
        self.answer = Some(text.into());
        self.ends_turn = true;
        self
    }

    /// Say what makes this result the same as another of the same call for the repeated-call rule:
    /// three calls in a row with the same tool and arguments are refused when the two before carried
    /// the same key (or gave equal results, or both were errors). Set it only for a **failure** whose
    /// text varies and whose cause does not (`exit:2`), never on a success: a poll that succeeds with
    /// a changing text must keep running.
    #[must_use]
    pub fn with_repeat_key(mut self, key: impl Into<String>) -> Self {
        self.repeat_key = Some(Box::new(key.into()));
        self
    }

    /// Draw the call's step as failed, though the result is not an error: see
    /// [`failed_step`](Self::failed_step).
    #[must_use]
    pub fn failing_step(mut self) -> Self {
        self.failed_step = true;
        self
    }

    /// The state the call's step ends in: failed for an error result or a [`failing_step`](Self::failing_step),
    /// completed otherwise.
    pub(crate) fn step_state(&self) -> StepState {
        if self.is_error || self.failed_step {
            StepState::Failed
        } else {
            StepState::Completed
        }
    }

    /// Pin the result: see [`pinned`](Self::pinned).
    #[must_use]
    pub fn pinned(mut self) -> Self {
        self.pinned = true;
        self
    }

    /// Make `plan` the conversation's plan, when this result is not an error: see
    /// [`plan`](Self::plan).
    #[must_use]
    pub fn with_plan(mut self, plan: Plan) -> Self {
        self.plan = Some(Box::new(plan));
        self
    }

    /// Add an artifact.
    pub fn with_artifact(mut self, artifact: Artifact) -> Self {
        self.artifacts.push(artifact);
        self
    }
}

/// One decision a hook set made about a call, as the call's step records it
/// (ADR 0050,
/// decision 2).
///
/// The point and the verdict are words, not closed enums, because the journal is read by whatever
/// build finds it: a later build that adds a verdict or a point writes a record this one reads as
/// "some hook decided", instead of failing the replay that reads it. Only a verdict other than
/// `Continue` is recorded; a rewrite is recorded as the arguments the call ran with
/// ([`HookedOutput::args`]) or as the output it produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookDecision {
    /// The point the hook ran at: [`TOOL_BEFORE`](Self::TOOL_BEFORE) or [`TOOL_AFTER`](Self::TOOL_AFTER).
    pub point: String,
    /// What it said: [`DENY`](Self::DENY), [`ASK`](Self::ASK), [`STOP`](Self::STOP), or
    /// [`FAILED`](Self::FAILED) when it could not decide.
    pub verdict: String,
    /// Why, as a person reads it. Absent when the verdict carries no words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The plugin that could not decide, for a `failed` decision. Absent otherwise:
    /// [`HookSet`](adam_plugin::HookSet) answers a verdict without saying which plugin gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
}

impl HookDecision {
    /// The point before the call runs.
    pub const TOOL_BEFORE: &str = "tool.before";
    /// The point after the tool answered.
    pub const TOOL_AFTER: &str = "tool.after";
    /// The point where a person's message is about to reach a model (ADR 0050, decision 9).
    pub const MESSAGE_RECEIVED: &str = adam_plugin::MESSAGE_RECEIVED;
    /// The call is refused, and the reason is its result.
    pub const DENY: &str = "deny";
    /// A person is asked first (ADR 0050, decision 12, slice H8). A record written since H8 says
    /// so in [`HookedOutput::approval`] too, and the run parks on the question; a record written
    /// before it (no `approval`) left the call unrun, and a replay reads it the same way.
    pub const ASK: &str = "ask";
    /// The run ends after this call, with the reason.
    pub const STOP: &str = "stop";
    /// The hook could not decide: the call is denied, or the result becomes an error. Never a pass.
    pub const FAILED: &str = "failed";

    /// A decision at `point` that said `verdict`.
    #[must_use]
    pub fn new(point: &str, verdict: &str, reason: Option<&str>) -> Self {
        HookDecision {
            point: point.to_owned(),
            verdict: verdict.to_owned(),
            reason: reason.map(str::to_owned),
            plugin: None,
        }
    }

    /// The same decision, naming the plugin that could not decide.
    #[must_use]
    pub fn by(mut self, plugin: &str) -> Self {
        self.plugin = Some(plugin.to_owned());
        self
    }
}

/// What the journaled step `tool:<call id>` records: what the call answered, beside what the hooks
/// decided about it (ADR 0050, decision 2).
///
/// The output is **flattened**, so a record written before hooks existed is exactly a
/// [`ToolOutput`] and reads here as one with no decision and no rewritten arguments. An older build
/// reads a record written now as the output, ignoring the members it does not know. The verdict is
/// in the record, so a replay that finds the step recorded calls no hook again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HookedOutput {
    /// What the call answered.
    #[serde(flatten)]
    pub output: ToolOutput,
    /// What the hooks decided, in the order they decided. Empty when none did, and absent from a
    /// record written before hooks existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<HookDecision>,
    /// The arguments the call ran with, when a `before_tool` hook rewrote them. Absent when the model's
    /// arguments are the ones that ran, and from a record written before hooks existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    /// The custom events the call emitted, in the order it emitted them (ADR 0050, decision 6).
    /// Delivery reads them from here, after the step, so a replay that finds the step recorded
    /// delivers them again with the same keys. Absent when the call emitted none, and from a record
    /// written before custom events existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<RecordedEvent>,
    /// The question a `before_tool` hook asked a person to approve, when the call waits for that
    /// approval (ADR 0050, decision 12, slice H8): the run parks on it, and on yes the call runs in
    /// the step `tool:<call id>:approved` with the arguments recorded here ([`args`](Self::args),
    /// or the model's own). Absent when no hook asked, from a record written before H8 (whose `ask`
    /// left the call unrun) and from a run that cannot ask a person (its `ask` is recorded as a
    /// `deny`). The [`output`](Self::output) beside it is the error `awaiting approval: <question>`,
    /// so a build that predates H8 reads the call as unrun.
    ///
    /// **Breaking:** a new public field of a struct that is not `#[non_exhaustive]`: a literal
    /// outside the crate names it (`approval: None`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<String>,
    /// The action a deciding hook asked for (ADR 0050, decision 11, slice H1d), recorded in the
    /// step itself: a replay that finds the step recorded asks no hook again, and the loop
    /// performs the action as its own journaled step after this one (`Compact` as the next
    /// `compact:<n>:<turn>`, a declared action as `action:<turn>:<i>`). Absent when no hook asked
    /// for one, and from a record written before H1d.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<adam_plugin::HookAction>,
}

impl HookedOutput {
    /// A call no hook touched.
    #[must_use]
    pub fn plain(output: ToolOutput) -> Self {
        HookedOutput {
            output,
            hooks: Vec::new(),
            args: None,
            events: Vec::new(),
            approval: None,
            action: None,
        }
    }

    /// The question the call waits on, when a hook asked a person to approve it (slice H8).
    #[must_use]
    pub fn awaits_approval(&self) -> Option<&str> {
        self.approval.as_deref()
    }

    /// The reason a hook stopped the run, when one did; `None` otherwise.
    #[must_use]
    pub fn stopped(&self) -> Option<&str> {
        self.hooks
            .iter()
            .find(|decision| decision.verdict == HookDecision::STOP)
            .map(|decision| decision.reason.as_deref().unwrap_or_default())
    }

    /// The action a hook asked for (slice H1d), recorded in the step so a replay asks no hook
    /// again. The loop performs it as its own journaled step after this one.
    #[must_use]
    pub fn action(&self) -> Option<&adam_plugin::HookAction> {
        self.action.as_ref()
    }
}

/// What the step that takes a person's message in records (`message.received`, ADR 0050 decision 9).
///
/// A rewrite is recorded as the text the message takes; a refusal as the decision that carried it.
/// Both absent: the hook allowed the message as it was. The record is what a replay applies, so no
/// hook is asked again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageDecision {
    /// The text the hook rewrote the message to. Absent when the text is the one the person sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The refusal, when the message does not reach a model. It is a `deny`, a `stop`, or a
    /// `failed` hook (a hook that cannot decide never lets a message through).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook: Option<HookDecision>,
    /// The action a deciding hook asked for (ADR 0050, decision 11, slice H1d), recorded in the
    /// step itself: a replay that finds the step recorded asks no hook again, and the loop
    /// performs the action as its own journaled step after this one. Absent when no hook asked
    /// for one, and from a record written before H1d.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<adam_plugin::HookAction>,
}

impl MessageDecision {
    /// Whether the message is refused, and the decision that refused it.
    #[must_use]
    pub fn refusal(&self) -> Option<&HookDecision> {
        self.hook.as_ref().filter(|hook| {
            matches!(
                hook.verdict.as_str(),
                HookDecision::DENY | HookDecision::STOP | HookDecision::FAILED
            )
        })
    }
}

/// Why a tool call did not produce an output.
///
/// Journaled, hence serializable: the strings are the record and the serde shape is frozen, so
/// old journals stay replayable. That is why it carries no `source`: a tool flattens its own
/// cause into the message (with [`adam_error::report`]) before returning it.
///
/// Classes: `Transient` is [`ErrorClass::Transient`], `Retryable` is its own class (`RateLimited` or
/// `Conflict`), `Permanent` is [`ErrorClass::Invalid`]
/// (the model asked for something that cannot work, and is told so), and `NeedsInput`, `AwaitRun`
/// and `AwaitRemote` are [`ErrorClass::Rejected`] (valid, but they need the user, a child run, or a
/// remote task, first).
///
/// The enum only grows: a variant added later decodes in journals written before it existed
/// (they never contain it), and a journal that contains a new variant is not readable by a
/// build that predates it, so the tool that returns `AwaitRun` or `AwaitRemote` ships with the
/// build that understands it.
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ToolError {
    /// Worth retrying (a timeout, a busy backend). The run's step fails with
    /// `AgentError::Transient` and the runtime retries it with backoff.
    #[error("transient tool error: {0}")]
    Transient(String),
    /// Worth retrying, of a retryable class that is not `Transient`: a rate limit, a lost race
    /// (ADR 0061). The run's step fails with an `AgentError::Transient` of that class, which a
    /// policy that names its classes may retry or not. [`from_classified`](Self::from_classified)
    /// and [`retryable`](Self::retryable) build it; a class this build does not know reads as
    /// `transient`. A build older than the one that wrote it cannot read the journal entry: roll a
    /// deployment forward, not back.
    #[error("retryable tool error: {message}")]
    Retryable {
        /// What happened.
        message: String,
        /// Its retryable class, written by name (`rate-limited`, `conflict`).
        #[serde(with = "retryable_class")]
        class: ErrorClass,
    },
    /// Not worth retrying. The run continues: the message becomes an error
    /// tool result for the model.
    #[error("permanent tool error: {0}")]
    Permanent(String),
    /// The tool cannot go on without an answer from the user. The agent emits
    /// the question and parks; the next inbound message becomes this call's
    /// result.
    #[error("tool needs input: {question}")]
    NeedsInput {
        /// What to ask the user.
        question: String,
        /// An interface the question comes with: an array of A2UI messages (a surface with the
        /// choices to draw), which the A2A server sends beside the question in the
        /// `input-required` status. `None` for a question that is only text. The agent does not
        /// read it: it keeps it with the question ([`PendingQuestion::ui`](crate::PendingQuestion::ui))
        /// and whoever serves the run draws it. Absent from journals written before it existed,
        /// which decode as `None`, and not written while it is `None`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ui: Option<Value>,
    },
    /// The answer is the result of a child run this tool started (or found: see below). The agent
    /// parks with a timer, and the child's outcome becomes this call's result, as text, or as an
    /// error result when the child failed.
    ///
    /// The tool starts the child with `Runtime::start_child`, under an id it derives from the
    /// call ([`ToolCtx::child_run_id`]), so that running the tool again, after a crash or a
    /// retry, finds the child it already started. The error is journaled like any other result,
    /// and the tool is not called again for this call: the wait is settled from the run's state.
    #[error("tool awaits run {run}")]
    AwaitRun {
        /// The child run whose outcome is the result.
        run: RunId,
    },
    /// The answer is the outcome of a task the tool started on another system (an A2A agent, a
    /// job queue). The agent parks with a timer
    /// ([`LlmAgentBuilder::wait_poll`](crate::LlmAgentBuilder::wait_poll)) and, each time it
    /// fires, asks the tool how the task
    /// stands with [`Tool::poll_remote`], as a journaled step. The tool's answer becomes this
    /// call's result.
    ///
    /// The tool starts the task in the same journaled step that returns this error, and must make
    /// the start idempotent, keyed by the call ([`ToolCtx::call_id`], [`ToolCtx::child_run_id`]),
    /// so that a step which ran but was not recorded does not start a second task. The error is
    /// journaled, and the tool is not called again for this call.
    #[error("tool awaits remote task {task}")]
    AwaitRemote {
        /// The tool's own name for the task, handed back to [`Tool::poll_remote`]. It is
        /// stored in the run's state and visible to whoever can read it: put no secret in it.
        task: String,
        /// Give up after this many milliseconds of waiting: the call is answered with an error
        /// result and the task is left where it is. `None`: wait for ever.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    /// The answer is the report of the round a child session is working on (ADR 0045). The agent
    /// parks with a timer, records a [`PendingWait::Session`](crate::PendingWait::Session), and each
    /// time it wakes (the round's end wakes it, the timer is the fallback) asks the tool how the
    /// session stands with [`Tool::poll_remote`], the session id as the `task`, in a journaled step,
    /// until the tool answers [`RemotePoll::Ready`] with the report.
    #[error("tool awaits session {session}")]
    AwaitSession {
        /// The session whose round is awaited: the run id of its first round.
        session: RunId,
    },
}

impl ToolError {
    /// A question for the user that is only text: [`ToolError::NeedsInput`] with no interface.
    pub fn needs_input(question: impl Into<String>) -> Self {
        Self::NeedsInput {
            question: question.into(),
            ui: None,
        }
    }

    /// A question for the user that comes with an interface (`ui`, an array of A2UI messages):
    /// [`ToolError::NeedsInput`].
    pub fn needs_input_with_ui(question: impl Into<String>, ui: Value) -> Self {
        Self::NeedsInput {
            question: question.into(),
            ui: Some(ui),
        }
    }

    /// A failure of `class` with `message`: [`Transient`](Self::Transient) for `Transient`,
    /// [`Retryable`](Self::Retryable) for another retryable class (`RateLimited`, `Conflict`), and
    /// [`Permanent`](Self::Permanent) for a class that is not retryable.
    pub fn retryable(message: impl Into<String>, class: ErrorClass) -> Self {
        let message = message.into();
        match class {
            ErrorClass::Transient => Self::Transient(message),
            class if class.is_retryable() => Self::Retryable { message, class },
            _ => Self::Permanent(message),
        }
    }

    /// The message and the class of a failure worth retrying ([`Transient`](Self::Transient) or
    /// [`Retryable`](Self::Retryable)); `None` for any other.
    pub fn retry_parts(&self) -> Option<(&str, ErrorClass)> {
        match self {
            Self::Transient(message) => Some((message, ErrorClass::Transient)),
            // Only a retryable class: one built by hand with another is not worth retrying.
            Self::Retryable { message, class } if class.is_retryable() => Some((message, *class)),
            _ => None,
        }
    }

    /// Turn a classified error into a tool error: a retryable one
    /// ([`ErrorClass::is_retryable`]) becomes [`Transient`](Self::Transient), or
    /// [`Retryable`](Self::Retryable) with its class when that is not `Transient`,
    /// anything else [`Permanent`](Self::Permanent). The message is the error
    /// and its whole source chain ([`adam_error::report`]), because a
    /// `ToolError` is journaled as text.
    ///
    /// ```
    /// use adam_error::{Classify, ErrorClass};
    /// use adam_llm_agent::ToolError;
    ///
    /// #[derive(Debug, thiserror::Error)]
    /// #[error("backend busy")]
    /// struct Busy;
    /// impl Classify for Busy {
    ///     fn class(&self) -> ErrorClass {
    ///         ErrorClass::Transient
    ///     }
    /// }
    ///
    /// assert_eq!(ToolError::from_classified(&Busy), ToolError::Transient("backend busy".into()));
    /// ```
    pub fn from_classified<E: Classify + 'static>(err: &E) -> Self {
        Self::retryable(adam_error::report(err), err.class())
    }
}

/// A [`ToolError::Retryable`]'s class, by the name a retry policy writes it with.
mod retryable_class {
    use adam_error::ErrorClass;
    use adam_runtime::RetryClasses;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(class: &ErrorClass, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(RetryClasses::name_of(*class).unwrap_or("transient"))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ErrorClass, D::Error> {
        let name = String::deserialize(d)?;
        Ok(RetryClasses::class_named(&name).unwrap_or(ErrorClass::Transient))
    }
}

impl Classify for ToolError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Transient(_) => ErrorClass::Transient,
            Self::Retryable { class, .. } => *class,
            Self::Permanent(_) => ErrorClass::Invalid,
            Self::NeedsInput { .. }
            | Self::AwaitRun { .. }
            | Self::AwaitRemote { .. }
            | Self::AwaitSession { .. } => ErrorClass::Rejected,
        }
    }
}

/// What a tool sees of the run it executes in.
///
/// Owned and cheap to clone (the runtime's `Ctx` is borrowed mutably while a
/// step runs, so a tool cannot hold it).
#[derive(Debug, Clone)]
pub struct ToolCtx {
    run_id: RunId,
    conversation_id: Option<String>,
    attempt: u32,
    call_id: String,
    tool_name: String,
    emitter: Emitter,
    cancel: CancelToken,
    extensions: Arc<Extensions>,
    children: Option<ChildStarter>,
    context: Arc<Map<String, Value>>,
    root_run: RunId,
    /// The run whose workspace this run's rounds read (ADR 0045 slice 7): what
    /// [`workspace_run_id`](Self::workspace_run_id) answers. Its own root unless its session's
    /// header names another.
    workspace_run: RunId,
    /// The run this run's model calls name (ADR 0067), handed to its children and its sessions.
    model_run: RunId,
    /// The run's person envelope and its binding (ADR 0104), handed to its children and
    /// its sessions' rounds. Its `Debug` holds no value.
    prompt_statement: Option<adam_model::PromptStatement>,
    /// The step of the root run this run works under, when it is a child (see
    /// `Conversation::root_step`); `None` for a run that is nobody's child.
    root_step: Option<String>,
    /// The step of this call (id, kind, label, icon): what [`emit_progress`](Self::emit_progress)
    /// updates and [`report_step`](Self::report_step) nests under.
    step: StepEvent,
    /// What the [`ToolSource`](crate::ToolSource) that offered this tool said about it when it listed
    /// it; `None` for the agent's own tools and for a listing that said nothing.
    note: Option<ToolNote>,
    /// The bytes of files the run may still share ([`files_left`](Self::files_left)).
    files_left: Arc<std::sync::atomic::AtomicU64>,
    /// What the call reported with [`report_sandbox`](Self::report_sandbox). Shared by the clones of
    /// the context, so a tool may hand one to a task it spawns.
    sandbox: Arc<Cell<SandboxUsage>>,
    /// The bytes the run may still keep in its own state ([`kept_left`](Self::kept_left)). Shared by
    /// the clones of the context and spent by whatever the call keeps there, an image included.
    kept_left: Arc<std::sync::atomic::AtomicUsize>,
    /// Taken by the calls of one segment that check a limit and then act on it (`subagent_start`
    /// counts the open sessions, then starts one), so that two of them cannot both pass a check
    /// that only one may. One for the calls that run together, as the budgets are.
    start_gate: Arc<tokio::sync::Mutex<()>>,
    /// The outputs the run keeps in its own state ([`kept_text`](Self::kept_text)).
    kept: Arc<BTreeMap<String, String>>,
    /// The conversation's plan as the call starts ([`plan`](Self::plan)).
    plan: Option<Arc<Plan>>,
    /// What the run has loaded as the call starts ([`loaded`](Self::loaded)).
    loaded: Arc<[Loaded]>,
    /// The loaded tools the run no longer holds
    /// ([`Conversation::removed_tools`](crate::Conversation::removed_tools)): a member its group
    /// shrank out of, or a task-loaded member the tier hid. An explicit load's tier-hidden member
    /// is not one. A loader refuses to offer one again, and a call to one is refused.
    removed_tools: Arc<[String]>,
    /// The words the run was started with ([`task`](Self::task)).
    task: Option<Arc<str>>,
    /// The skills the run's session lists ([`skills`](Self::skills)), when it narrowed the
    /// catalog: a skills tool refuses one outside it (ADR 0054, slice 7).
    skills: Option<Arc<[String]>>,
    /// The header of the session this run is a round of ([`session`](Self::session)), when it is
    /// one: what a tool reads the session's own switches from (`session_send`, card C11).
    session: Option<Arc<adam_runtime::SessionHeader>>,
    /// What scrubs secrets out of a text ([`scrub`](Self::scrub)); `None` scrubs nothing.
    scrub: Option<Scrubber>,
    /// What the call needs to admit images ([`keep_image`](crate::keep_image)); `None` for a
    /// detached context, which admits none.
    images: Option<Arc<ImagePolicy>>,
    /// What the call may emit with [`emit_event`](Self::emit_event), and what it has emitted;
    /// `None` for a context that declares no event.
    events: Option<EventScope>,
}

/// A function from a text to the same text with its secrets replaced.
#[derive(Clone)]
struct Scrubber(
    Arc<dyn Fn(&str) -> String + Send + Sync>,
    Option<Arc<dyn Fn() -> usize + Send + Sync>>,
);

impl std::fmt::Debug for Scrubber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Scrubber")
    }
}

impl ToolCtx {
    #[allow(clippy::too_many_arguments)] // built in one place, from the pieces of a `Ctx`
    pub(crate) fn new(
        conversation_id: Option<String>,
        attempt: u32,
        call_id: String,
        tool_name: String,
        emitter: Emitter,
        cancel: CancelToken,
        extensions: Arc<Extensions>,
        children: Option<ChildStarter>,
        context: Arc<Map<String, Value>>,
        root_run: Option<RunId>,
        root_step: Option<String>,
        step: StepEvent,
    ) -> Self {
        let run_id = emitter.run_id();
        Self {
            run_id,
            conversation_id,
            attempt,
            call_id,
            tool_name,
            emitter,
            cancel,
            extensions,
            children,
            context,
            root_run: root_run.unwrap_or(run_id),
            workspace_run: root_run.unwrap_or(run_id),
            model_run: root_run.unwrap_or(run_id),
            prompt_statement: None,
            root_step,
            step,
            note: None,
            files_left: Arc::new(std::sync::atomic::AtomicU64::new(MAX_RUN_FILE_BYTES as u64)),
            sandbox: Arc::default(),
            plan: None,
            loaded: Arc::default(),
            removed_tools: Arc::default(),
            task: None,
            skills: None,
            session: None,
            scrub: None,
            kept_left: Arc::default(),
            start_gate: Arc::default(),
            kept: Arc::default(),
            images: None,
            events: None,
        }
    }

    /// Say what the call may emit: its tool's declarations and the agent's, and the transition's
    /// counter, which every call of the transition spends from. The loop does it for every call.
    #[must_use]
    pub(crate) fn with_event_scope(mut self, scope: Option<EventScope>) -> Self {
        self.events = scope;
        self
    }

    /// Declare `events` on this context, with a budget of its own: for a context made outside a run
    /// (a test of a tool that emits). The agent loop declares what the tool's own
    /// [`Tool::events`] and the agent say. Read what the call emitted with
    /// [`emitted_events`](Self::emitted_events).
    #[must_use]
    pub fn with_events(mut self, events: impl IntoIterator<Item = EventSpec>) -> Self {
        let allowed = events
            .into_iter()
            .map(|spec| (spec.name.clone(), spec))
            .collect();
        self.events = Some(EventScope::new(Arc::new(allowed), Arc::default()));
        self
    }

    /// Emit the custom event `name` with `data` (ADR 0050, decision 6).
    ///
    /// The event must be declared by this tool ([`Tool::events`]) or by the agent; `data` is scrubbed
    /// like the rest of the call's output and may serialize to at most 4 KiB; a call emits at most 16
    /// events and a transition at most 256. An event that is refused is not recorded and is never
    /// sent. An accepted one is **recorded** with the call's result, and delivered from the record
    /// after the step: to observers that subscribe to it, and, if it is declared for clients, to
    /// them as a `RunEvent::Custom`. A replay that finds the step recorded delivers it again with the
    /// same key and does not run the tool.
    ///
    /// # Errors
    /// [`EmitError`], whose class is `Invalid`.
    pub fn emit_event(&self, name: &str, data: Value) -> Result<(), EmitError> {
        match &self.events {
            Some(scope) => scope.emit(name, data, &|text| self.scrub(text)),
            None => Err(EmitError::Unavailable),
        }
    }

    /// The events the call has emitted so far, in order (what the step will record).
    pub fn emitted_events(&self) -> Vec<RecordedEvent> {
        self.events
            .as_ref()
            .map(EventScope::emitted)
            .unwrap_or_default()
    }

    /// Say how the run admits images: the gate for the model, the conversation's scope for the
    /// keeper, and the keeper in the agent's state. The agent loop does it for every call.
    #[must_use]
    pub(crate) fn with_images(mut self, gate: ImageGate, scope: String, root_run: String) -> Self {
        let store = self.state::<ImageStore>().map(|s| (*s).clone());
        self.images = Some(Arc::new(ImagePolicy {
            gate: Cell::new(gate),
            store,
            scope,
            root_run,
        }));
        self
    }

    /// The gate the calls of one segment take around a check of a limit and the act it guards.
    pub(crate) fn start_gate(&self) -> &tokio::sync::Mutex<()> {
        &self.start_gate
    }

    /// Make this call spend the budgets of `first`, a call of the same segment: the room for kept
    /// outputs, the room for files and the image gate are one for all the calls that run together.
    #[must_use]
    pub(crate) fn sharing_budgets_of(mut self, first: &ToolCtx) -> Self {
        self.kept_left = Arc::clone(&first.kept_left);
        self.start_gate = Arc::clone(&first.start_gate);
        self.files_left = Arc::clone(&first.files_left);
        self.images.clone_from(&first.images);
        self
    }

    /// Say that the model of the call sees images within `limits`, with an empty history and no room
    /// to count in a run's state: for a context made outside a run (a test of a tool that offers
    /// images, [`keep_image`](crate::keep_image)). The agent loop does the same for every call, from
    /// the model's own word and what the history holds.
    #[must_use]
    pub fn with_image_limits(self, limits: adam_model::ImageLimits) -> Self {
        let root = self.root_run.to_string();
        let scope = crate::images::image_scope(None, &root);
        self.with_images(ImageGate::new(Some(limits), 0, None), scope, root)
    }

    /// Whether the model of this run can see images at all: a tool that would read or fetch an
    /// image only to have it replaced by a line may say so instead, and not read it.
    pub fn sees_images(&self) -> bool {
        self.images
            .as_ref()
            .is_some_and(|p| p.gate.with(|state| state.sees()))
    }

    /// Whether the model sees images that come from `origin`: it sees them and the deployment
    /// sends that source.
    pub fn sees_images_from(&self, origin: adam_model::ImageOrigin) -> bool {
        self.images
            .as_ref()
            .is_some_and(|p| p.gate.with(|state| state.sees_from(origin)))
    }

    pub(crate) fn image_policy(&self) -> Option<&ImagePolicy> {
        self.images.as_deref()
    }

    /// Give the call a function that scrubs secrets out of a text. A layer that scrubs the results
    /// of the tools it wraps (the coder's `Redacting`) sets it, so a tool can scrub **before** it
    /// cuts, truncates, hashes or splits a text it makes: a secret cut in half is no longer a secret
    /// the scrubber recognises, and the half that is left is durable. See [`scrub`](Self::scrub).
    #[must_use]
    pub fn with_scrub(mut self, scrub: impl Fn(&str) -> String + Send + Sync + 'static) -> Self {
        self.scrub = Some(Scrubber(Arc::new(scrub), None));
        self
    }

    /// [`with_scrub`](Self::with_scrub), and a function that says how long the longest value the
    /// scrubber replaces is, in bytes. A tool that cuts a text it may only half have (the first part
    /// of a result) keeps back [`scrub_margin`](Self::scrub_margin) bytes of its end: a scrubber
    /// that holds a value longer than [`SCRUB_OVERLAP`](crate::SCRUB_OVERLAP) must say so here, and
    /// one that does not is taken to hold none.
    #[must_use]
    pub fn with_scrub_longest(
        mut self,
        scrub: impl Fn(&str) -> String + Send + Sync + 'static,
        longest: impl Fn() -> usize + Send + Sync + 'static,
    ) -> Self {
        self.scrub = Some(Scrubber(Arc::new(scrub), Some(Arc::new(longest))));
        self
    }

    /// How many bytes at the open end of a cut text may be the start of a secret:
    /// [`SCRUB_OVERLAP`](crate::SCRUB_OVERLAP), or the longest value the scrubber says it holds when
    /// that is more.
    pub fn scrub_margin(&self) -> usize {
        let longest = self
            .scrub
            .as_ref()
            .and_then(|s| s.1.as_ref())
            .map_or(0, |f| f());
        longest.max(crate::SCRUB_OVERLAP)
    }

    /// `text` with its secrets replaced, as the layer around this tool would; `text` itself when
    /// there is no such layer.
    ///
    /// **The rule for a tool that shortens a text it puts in its result** (a label cut to a
    /// limit, a line cut to a width): call this on the whole text first, then shorten what it
    /// returns. The layer scrubs the finished result as well, but only a secret still whole in it.
    pub fn scrub(&self, text: &str) -> String {
        match &self.scrub {
            Some(scrubber) => (scrubber.0)(text),
            None => text.to_owned(),
        }
    }

    /// Give the call the plan the conversation has when it starts: what [`plan`](Self::plan)
    /// answers. The agent does it for every call; a test of a plan tool does it to say what the
    /// plan was.
    #[must_use]
    pub fn with_plan(mut self, plan: impl Into<Option<Plan>>) -> Self {
        self.plan = plan.into().map(Arc::new);
        self
    }

    /// Say what the run has loaded as this call starts ([`loaded`](Self::loaded)); the agent loop
    /// does it for every call.
    #[must_use]
    pub fn with_loaded(mut self, loaded: impl Into<Arc<[Loaded]>>) -> Self {
        self.loaded = loaded.into();
        self
    }

    /// Say which loaded tools a request did not carry
    /// ([`Conversation::removed_tools`](crate::Conversation::removed_tools)); the agent loop does
    /// it for every call.
    #[must_use]
    pub fn with_removed_tools(mut self, removed: impl Into<Arc<[String]>>) -> Self {
        self.removed_tools = removed.into();
        self
    }

    /// Say what the run was started with ([`task`](Self::task)); the agent loop does it for every
    /// call.
    #[must_use]
    pub fn with_task(mut self, task: Option<Arc<str>>) -> Self {
        self.task = task;
        self
    }

    /// The context of a **part of a call**: a tool that runs several things at once gives each part
    /// the call's id and a suffix of its own, so that an output each part keeps has its own id
    /// ([`output_id_of`](crate::output_id_of)). Everything else — the run, the step, the state, the
    /// cancel token — is the call's.
    #[must_use]
    pub fn with_call_id(mut self, call_id: impl Into<String>) -> Self {
        self.call_id = call_id.into();
        self
    }

    /// The conversation's plan as this call starts: the one a tool before it in the same turn left,
    /// since calls run one after the other. `None` while there is none. Return the new plan with
    /// [`ToolOutput::with_plan`]; this value is a copy, and changing nothing here changes nothing
    /// there.
    pub fn plan(&self) -> Option<&Plan> {
        self.plan.as_deref()
    }

    /// What the run has loaded as this call starts, in the order it loaded it
    /// ([`Conversation::loaded`](crate::Conversation::loaded)): the whole list, not a change. A
    /// loader reads it to refuse a second load, and a source that withholds a group's tools reads
    /// [`SourceCtx::loaded`](crate::SourceCtx::loaded) instead.
    pub fn loaded(&self) -> &[Loaded] {
        &self.loaded
    }

    /// The loaded tools the run no longer holds
    /// ([`Conversation::removed_tools`](crate::Conversation::removed_tools)): a member its group
    /// shrank out of, or a task-loaded member the tier hid. A call to one is refused, and a loader
    /// does not offer it again.
    pub fn removed_tools(&self) -> &[String] {
        &self.removed_tools
    }

    /// The words the run was started with ([`Conversation::task`](crate::Conversation::task)):
    /// the first part of its first message, the same text at every call of the run.
    pub fn task(&self) -> Option<&str> {
        self.task.as_deref()
    }

    /// Say which skills the run's session lists ([`skills`](Self::skills)); the agent loop does it
    /// for every call, from the round's header.
    #[must_use]
    pub fn with_skills(mut self, skills: Option<Arc<[String]>>) -> Self {
        self.skills = skills;
        self
    }

    /// The skills the run's session lists (ADR 0054, slice 7), or `None` when it names none and
    /// the folder's whole selection stands: a skills tool refuses a skill outside this list, so a
    /// session sees the catalog it asked for and nothing more.
    pub fn skills(&self) -> Option<&[String]> {
        self.skills.as_deref()
    }

    /// The header of the session this run is a round of, or `None` for a run that is nobody's
    /// round. The agent loop sets it for every call of a round; a test may set it on a detached
    /// context with [`with_session`](Self::with_session).
    pub fn session(&self) -> Option<&adam_runtime::SessionHeader> {
        self.session.as_deref()
    }

    /// Say which session this run is a round of: [`session`](Self::session). The agent loop does it
    /// for every call of a round.
    #[must_use]
    pub fn with_session(mut self, session: Option<Arc<adam_runtime::SessionHeader>>) -> Self {
        self.session = session;
        self
    }

    /// Say how many bytes the run may still keep in its own state and what it keeps there:
    /// [`kept_left`](Self::kept_left) and [`kept_text`](Self::kept_text). The agent loop does it for
    /// every call.
    #[must_use]
    pub fn with_kept(mut self, left: usize, kept: Arc<BTreeMap<String, String>>) -> Self {
        self.kept_left = Arc::new(std::sync::atomic::AtomicUsize::new(left));
        self.kept = kept;
        self
    }

    /// The bytes a tool may still hand back in [`ToolOutput::kept`]: [`MAX_RUN_KEPT_BYTES`](crate::MAX_RUN_KEPT_BYTES)
    /// less what the run keeps already (none for a detached context).
    pub fn kept_left(&self) -> usize {
        self.kept_left.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// `bytes` of the room were used: what a call keeps takes from what it may still keep.
    pub(crate) fn spend_kept(&self, bytes: usize) {
        use std::sync::atomic::Ordering::SeqCst;
        // A compare-and-swap loop: `fetch_update` is deprecated from Rust 1.99 and its
        // replacement is newer than the minimum version this workspace builds with.
        let mut left = self.kept_left.load(SeqCst);
        while let Err(now) =
            self.kept_left
                .compare_exchange_weak(left, left.saturating_sub(bytes), SeqCst, SeqCst)
        {
            left = now;
        }
    }

    /// The text the run keeps under the output id `id` in its own state.
    pub fn kept_text(&self, id: &str) -> Option<&str> {
        self.kept.get(id).map(String::as_str)
    }

    /// Say how many bytes of files the run may still share: what [`files_left`](Self::files_left)
    /// answers. The agent loop does it for every call.
    #[must_use]
    pub fn with_files_left(mut self, bytes: u64) -> Self {
        self.files_left = Arc::new(std::sync::atomic::AtomicU64::new(
            bytes.min(MAX_RUN_FILE_BYTES as u64),
        ));
        self
    }

    /// The bytes of files the run may still share: `MAX_RUN_FILE_BYTES` (6 MiB) less what it kept
    /// so far, as the turn's call began (the whole cap for a detached context). The loop refuses a
    /// file of a result that would go over, but only after the result is journaled; a tool that
    /// returns files it did not choose (an MCP server's images, a remote agent's file parts) keeps
    /// its result within this, so that one journal entry stays within the run's cap.
    pub fn files_left(&self) -> u64 {
        self.files_left.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// `bytes` of the room for files are taken: call it when the call decides to return files of
    /// that size. The calls of one segment that run together share the room, so a call that starts
    /// after this one reads a smaller [`files_left`](Self::files_left). The loop still refuses, when
    /// the results are applied, a file that would go over the run's cap.
    pub fn spend_files(&self, bytes: u64) {
        use std::sync::atomic::Ordering::SeqCst;
        // A compare-and-swap loop: `fetch_update` is deprecated from Rust 1.99.
        let mut left = self.files_left.load(SeqCst);
        while let Err(now) =
            self.files_left
                .compare_exchange_weak(left, left.saturating_sub(bytes), SeqCst, SeqCst)
        {
            left = now;
        }
    }

    /// Take `bytes` of the room for files if they fit, at once: `false` (and nothing taken) when
    /// fewer are left. The calls of one segment share the room, so of two calls that both read
    /// enough room before either took it, only one gets it.
    pub fn try_spend_files(&self, bytes: u64) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        let mut left = self.files_left.load(SeqCst);
        loop {
            let Some(after) = left.checked_sub(bytes) else {
                return false;
            };
            match self
                .files_left
                .compare_exchange_weak(left, after, SeqCst, SeqCst)
            {
                Ok(_) => return true,
                Err(now) => left = now,
            }
        }
    }

    /// Take the room for the files of `output` the moment the tool has them, file by file
    /// ([`try_spend_files`](Self::try_spend_files)): a file that does not fit is dropped from the
    /// output, which becomes an error result that says so, in the words the loop uses when it
    /// refuses a file. What a tool that returns files it did not choose (an MCP server's, a remote
    /// agent's) calls with its result, so that two calls that run together never journal more than
    /// the run may share.
    pub fn spend_files_of(&self, output: &mut ToolOutput) {
        let before = self.files_left();
        let mut refused: Vec<String> = Vec::new();
        output.artifacts.retain(|a| {
            let Some(file) = &a.file else {
                return true;
            };
            let len = u64::try_from(file.bytes.len()).unwrap_or(u64::MAX);
            if self.try_spend_files(len) {
                true
            } else {
                refused.push(a.name.clone());
                false
            }
        });
        if !refused.is_empty() {
            output.is_error = true;
            let used = (MAX_RUN_FILE_BYTES as u64).saturating_sub(before);
            output.content.push_str(&files_not_shared(&refused, used));
        }
    }

    /// Give the call the note its source made about the tool when it listed it
    /// ([`ToolNote`]): what [`note`](Self::note) answers. The agent does it for the calls of a
    /// source's tools; a test of a source does it to say what a listing said.
    #[must_use]
    pub fn with_note(mut self, note: impl Into<Option<ToolNote>>) -> Self {
        self.note = note.into();
        self
    }

    /// What the source that offered this tool said about it when it listed it: whether the system
    /// behind the source reports each call as a step itself, and how long a call may run. `None`
    /// for the agent's own tools and when the listing said nothing.
    pub fn note(&self) -> Option<&ToolNote> {
        self.note.as_ref()
    }

    /// Say that this call runs under the step `parent` (reported earlier): what
    /// [`parent_step_id`](Self::parent_step_id) answers. For a call made on behalf of a step the caller
    /// reported; a call of the model's own, from the agent loop, has none.
    #[must_use]
    pub fn under_step(mut self, parent: impl Into<String>) -> Self {
        self.step = self.step.under(parent);
        self
    }

    /// The step this call runs under, if one was reported for it ([`under_step`](Self::under_step)):
    /// `None` for a call the model asked for, which is at the top.
    pub fn parent_step_id(&self) -> Option<&str> {
        self.step.parent.as_deref()
    }

    /// A context detached from any run, for unit-testing a tool: a fresh run
    /// id, attempt 0, no conversation, and events sent to `sink`.
    pub fn detached(
        tool_name: impl Into<String>,
        call_id: impl Into<String>,
        sink: DynEventSink,
    ) -> Self {
        let tool_name = tool_name.into();
        let call_id = call_id.into();
        let emitter = Emitter::new(RunId::new(), "detached", sink);
        let step = StepStyle::default().event(&tool_name, &call_id, StepState::Running);
        Self::new(
            None,
            0,
            call_id,
            tool_name,
            emitter,
            CancelToken::new(),
            Arc::default(),
            None,
            Arc::default(),
            None,
            None,
            step,
        )
    }

    /// Make the context the one of a child run that works for `root`, as a run started with
    /// [`start_child`](Self::start_child) is. The workspace it reads is the root's too, unless
    /// [`with_workspace_run`](Self::with_workspace_run) says otherwise (a session's header does).
    #[must_use]
    pub fn with_root_run(mut self, root: RunId) -> Self {
        self.root_run = root;
        self.workspace_run = root;
        self.model_run = root;
        self
    }

    /// Say which run's workspace this run reads, when it is not
    /// [`root_run_id`](Self::root_run_id): the run a session's header names (ADR 0045 slice 7), so
    /// that a round a person started works in the worktree of the task it was opened in. The agent
    /// does it for the calls of a round whose header says one; a test may set it on a detached
    /// context.
    #[must_use]
    pub fn with_workspace_run(mut self, run: RunId) -> Self {
        self.workspace_run = run;
        self
    }

    /// Say which run this run's model calls name (ADR 0067), when it is not
    /// [`root_run_id`](Self::root_run_id): a session's round names what its header says, and
    /// everything under it names the same.
    #[must_use]
    pub(crate) fn with_model_run(mut self, run: RunId) -> Self {
        self.model_run = run;
        self
    }

    /// With the run's person envelope and its binding (ADR 0104), which a child this
    /// call starts, and a round of a session it opens or sends to, start with.
    #[must_use]
    pub(crate) fn with_prompt_statement(
        mut self,
        prompt_statement: Option<adam_model::PromptStatement>,
    ) -> Self {
        self.prompt_statement = prompt_statement;
        self
    }

    /// The run this run's model calls name ([`ModelRequest::run`](adam_model::ModelRequest::run),
    /// ADR 0067), which an injector in front of the model looks the run's credential up by: the
    /// [`root_run_id`](Self::root_run_id) of a task, the root a session's round names. A child this
    /// call starts, and a session it opens or sends to, name it too.
    pub fn model_run_id(&self) -> RunId {
        self.model_run
    }

    /// Give the tool under test the inbound context of a run
    /// ([`Conversation::context`](crate::Conversation::context)), as it would read it with
    /// [`context`](Self::context) in a real one.
    pub fn with_context(mut self, context: Map<String, Value>) -> Self {
        self.context = Arc::new(context);
        self
    }

    /// Make `value` available to the tool under test through
    /// [`state`](Self::state), as
    /// [`LlmAgentBuilder::state`](crate::LlmAgentBuilder::state) does for a
    /// real run.
    pub fn with_state<T: Send + Sync + 'static>(mut self, value: Arc<T>) -> Self {
        Arc::make_mut(&mut self.extensions).insert(value);
        self
    }

    /// Replace the cancellation token, so a test can fire it
    /// ([`CancelToken::cancel`]) and check that the tool stops. Contexts
    /// built by the agent already carry the run's own token.
    pub fn with_cancel_token(mut self, cancel: CancelToken) -> Self {
        self.cancel = cancel;
        self
    }

    /// The run this call belongs to.
    pub fn run_id(&self) -> RunId {
        self.run_id
    }

    /// The run whose work this one serves: the top of the chain of parents when this run is a child
    /// started with [`start_child`](Self::start_child) (a subagent), this run itself when it is
    /// nobody's child. A tool that keeps something for the whole task, such as a workspace or a
    /// budget, keys it by this id, so that a subagent shares what its root run made.
    ///
    /// The id travels in the child's first message and its stored state, so it is the same after a
    /// restart and costs no store read.
    pub fn root_run_id(&self) -> RunId {
        self.root_run
    }

    /// The run whose workspace this run works in: what a tool that keeps a worktree, an environment
    /// session or a scratch project keys by. It is [`root_run_id`](Self::root_run_id) unless the
    /// run's session names another ([`SessionHeader::workspace`](adam_runtime::SessionHeader)),
    /// which is how a round a person started reads the repository of the task it was opened in
    /// (ADR 0045 slice 7).
    ///
    /// The **notes** of the task — the checks, the budgets, the gates, the repositories a person
    /// agreed to — stay on [`root_run_id`](Self::root_run_id): a helper writes none of them.
    pub fn workspace_run_id(&self) -> RunId {
        self.workspace_run
    }

    /// The conversation the run belongs to, if any.
    pub fn conversation_id(&self) -> Option<&str> {
        self.conversation_id.as_deref()
    }

    /// How many earlier tries of the current transition failed transiently
    /// (`0` on the first try). See `Ctx::attempt`.
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    /// The model's identifier for this call (`ToolCall::id`); stable across
    /// retries and replays, so usable as an idempotency key.
    pub fn call_id(&self) -> &str {
        &self.call_id
    }

    /// The id of the child run this call starts: [`adam_runtime::child_run_id`] of this run and
    /// [`call_id`](Self::call_id). The same on every replay of the call, so it is the id to pass to
    /// `Runtime::start_child` and to [`ToolError::AwaitRun`].
    pub fn child_run_id(&self) -> RunId {
        adam_runtime::child_run_id(self.run_id, &self.call_id)
    }

    /// Start `agent` as a child run of this run, with `message` as its first user message, under
    /// [`child_run_id`](Self::child_run_id), and return that id: what to put in
    /// [`ToolError::AwaitRun`]. The child starts on the runtime that steps this run, so the agent
    /// must be registered on it (as an agent or a starter).
    ///
    /// The first message also names the run and the step the child works under, the **root** run's
    /// ([`root_run_id`](Self::root_run_id), and this call's own step when this run is the root): the
    /// child reports its model calls to the root's task under that step (`usage/v1`), and hands both
    /// down to its own children.
    ///
    /// Idempotent: a call that runs again (a replay, a retry) finds the child it started. One child
    /// per call: starting a second one from the same call would find the first.
    ///
    /// # Errors
    ///
    /// [`ToolError::Permanent`] for an agent the runtime does not know, and for a context made by
    /// [`detached`](Self::detached), which belongs to no runtime; [`ToolError::Transient`] for a
    /// store failure worth retrying.
    pub async fn start_child(&self, agent: &str, message: &str) -> Result<RunId, ToolError> {
        self.start_child_within(agent, message, None).await
    }

    /// [`start_child`](Self::start_child) for a child that must finish within `within` (`None`: no
    /// limit). The runtime stores the deadline from its own clock; a child past it is failed with
    /// `cancelled: time limit: the run did not finish within N min`, which the parent reads as the
    /// child's error ("the run failed: ..."). See `Runtime::start_child_within`.
    ///
    /// # Errors
    ///
    /// As [`start_child`](Self::start_child).
    pub async fn start_child_within(
        &self,
        agent: &str,
        message: &str,
        within: Option<Duration>,
    ) -> Result<RunId, ToolError> {
        let children = self.child_starter()?;
        let child = self.child_run_id();
        let first = self.child_message(message);
        children
            .start_within(child, agent, first, within)
            .await
            .map_err(|e| ToolError::from_classified(&e))?;
        Ok(child)
    }

    /// Start `agent` as a **one-shot session** of this run (ADR 0089 slice C1) and return its
    /// id, what to put in [`ToolError::AwaitRun`]: what a host's own tool that waits on a child does
    /// (a subagent's own tool did until ADR 0089 slice C4 removed it). It is
    /// [`start_child_within`](Self::start_child_within) for a child that is round 1 of a session of
    /// this run's conversation instead of a run with no conversation:
    ///
    /// * the id is [`child_run_id`](Self::child_run_id), the same as `start_child`'s, so a replay
    ///   finds the child it started (one started as a plain child before C1 included);
    /// * the child has a session's conversation id (`<parent escaped>/s/<id>`,
    ///   [`adam_runtime::session_conversation_id`]), so a session listing shows it (`subagent_list`,
    ///   `child-sessions/v1`) and the exporter of ADR 0087 reaches it;
    /// * the session is **closed from the start**: it closes when its round ends, and a message to
    ///   it, from the parent's `subagent_send` or from a person, is refused while it works;
    /// * its first message is [`start_child`](Self::start_child)'s, plus the session's header, and
    ///   no session limit (open, working) is checked.
    ///
    /// The parent's loop counts the round as reported when the wait on it ends, so the end of the
    /// child is told to the model once, as the call's result, and never again as a session report.
    ///
    /// # Errors
    ///
    /// As [`start_child`](Self::start_child).
    pub async fn start_one_shot_session(
        &self,
        agent: &str,
        message: &str,
        within: Option<Duration>,
    ) -> Result<RunId, ToolError> {
        crate::sessions::start_one_shot(self, agent, message, within).await
    }

    /// The handle for starting children and reading sessions on the runtime that steps this run.
    pub(crate) fn child_starter(&self) -> Result<&ChildStarter, ToolError> {
        self.children.as_ref().ok_or_else(|| {
            ToolError::Permanent(
                "this tool context belongs to no runtime, so it cannot start a child run".into(),
            )
        })
    }

    /// Whether a tool of this run may ask the person, as [`Conversation::may_ask`] says it from the
    /// state: read from what the call was given.
    pub(crate) fn may_ask(&self) -> bool {
        if crate::conversation::asks_through(&self.context, self.run_id) {
            return true;
        }
        self.context.get(crate::CANNOT_ASK_CONTEXT_KEY) != Some(&Value::Bool(true))
            && match &self.session {
                Some(header) => header.mode.takes_person_messages() && header.visible,
                None => {
                    self.root_run == self.run_id
                        && self.conversation_id.as_deref().is_none_or(|c| {
                            adam_runtime::parse_session_conversation_id(c).is_none()
                        })
                }
            }
    }

    /// The first message of a child of this run (or of a session's round): `message`, the run and
    /// step the child works under, and the protected context keys of this run.
    pub(crate) fn child_message(&self, message: &str) -> Inbound {
        let mut first = user_message(message);
        if let Some(payload) = first.payload.as_object_mut() {
            payload.insert(
                ROOT_RUN_KEY.to_owned(),
                Value::String(self.root_run.to_string()),
            );
            // The run the child's model calls name: this run's, so the tree names one (ADR 0067).
            payload.insert(
                MODEL_RUN_KEY.to_owned(),
                Value::String(self.model_run.to_string()),
            );
            // The step of the root the child works under: this call's own when this run is the
            // root, the one this run works under when it is a child itself.
            // The person's pair of this run is the child's: its model calls carry the same
            // headers (ADR 0104).
            if let Some(prompt) = &self.prompt_statement
                && let Ok(value) = serde_json::to_value(prompt)
            {
                payload.insert(PROMPT_STATEMENT_KEY.to_owned(), value);
            }
            let root_step = self.root_step.as_deref().unwrap_or(&self.step.id);
            payload.insert(
                ROOT_STEP_KEY.to_owned(),
                Value::String(root_step.to_owned()),
            );
            // A limit on this run (the access tier, who it was sent for, the reasoning effort) and
            // the language it is speaking are the child's too, and its own children's: the child's
            // context starts with the protected keys of this one.
            let inherited: Map<String, Value> = PROTECTED_CONTEXT_KEYS
                .iter()
                .filter_map(|key| {
                    self.context
                        .get(*key)
                        .map(|value| ((*key).to_owned(), value.clone()))
                })
                .collect();
            if !inherited.is_empty() {
                payload.insert("context".to_owned(), Value::Object(inherited));
            }
        }
        first
    }

    /// A value of the run's inbound context ([`Conversation::context`](crate::Conversation::context)):
    /// what the caller said about itself in the messages it sent, under the key it used. The
    /// context is the same for every call of one model turn and changes only when a message
    /// arrives, so a tool that reads it is repeatable.
    ///
    /// Treat a value as input from whoever sent the message, and a secret in it (a token) as a
    /// secret: do not put it in a result the model reads.
    pub fn context(&self, key: &str) -> Option<&Value> {
        self.context.get(key)
    }

    /// The whole inbound context, for a tool that wants more than one key.
    pub fn context_map(&self) -> &Map<String, Value> {
        &self.context
    }

    /// What a [`ToolSource`](crate::ToolSource) would see of the run at this call: the same run,
    /// root, workspace run, conversation, inbound context, task, loaded set and removals. For a
    /// source that answers a call of its own (a loader) and must read its listing, which takes a
    /// [`SourceCtx`](crate::SourceCtx).
    pub fn source_ctx(&self) -> crate::SourceCtx {
        crate::SourceCtx::new(
            self.run_id,
            self.root_run,
            self.conversation_id.clone(),
            Arc::clone(&self.context),
        )
        .with_task(self.task.as_deref())
        .with_workspace_run(self.workspace_run)
        .with_loaded(Arc::clone(&self.loaded))
        .with_removed_tools(Arc::clone(&self.removed_tools))
    }

    /// The shared value of type `T` the agent was given, if any.
    pub fn state<T: Send + Sync + 'static>(&self) -> Option<State<T>> {
        self.extensions.get::<T>().map(State::from)
    }

    /// Like [`state`](Self::state), but a missing value is a
    /// [`ToolError::Permanent`] naming the type, for a tool that cannot go on
    /// without it. A tool that lists the type in
    /// [`Tool::required_state`] can only see this error when the agent was
    /// built with [`build`](crate::LlmAgentBuilder::build) instead of
    /// [`try_build`](crate::LlmAgentBuilder::try_build).
    pub fn require_state<T: Send + Sync + 'static>(&self) -> Result<State<T>, ToolError> {
        self.state::<T>().ok_or_else(|| {
            ToolError::Permanent(format!(
                "missing shared state `{}`: register it with LlmAgentBuilder::state",
                StateKey::of::<T>()
            ))
        })
    }

    /// The name this tool was called by.
    pub fn tool_name(&self) -> &str {
        &self.tool_name
    }

    /// Whether the run was cancelled (or finished by someone else) while this
    /// call runs. See [`ToolCtx::cancelled`].
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Resolves when the run is cancelled; never resolves for a run that is
    /// not. A tool with long-running work (a subprocess, a remote job, a
    /// stream) `select!`s on it to stop early:
    ///
    /// ```ignore
    /// tokio::select! {
    ///     out = child.wait() => out,
    ///     () = ctx.cancelled() => { child.kill().await?; Err(ToolError::Permanent("cancelled".into())) }
    /// }
    /// ```
    ///
    /// Cancelling commits the run as `Failed`, so whatever the tool returns
    /// afterwards is dropped: stop fast, clean up, and return anything (an
    /// `Err(ToolError::Permanent(..))` reads best in logs). Nothing here
    /// aborts the call; a tool that ignores the signal simply runs to its end.
    /// See [`adam_runtime::CancelToken`].
    pub async fn cancelled(&self) {
        self.cancel.cancelled().await;
    }

    /// The token behind [`cancelled`](Self::cancelled), for handing to code
    /// that takes one (for example a spawned task).
    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    /// Say what the call is doing now: an update of its own step ([`step_id`](Self::step_id)),
    /// whose detail is `message`. Best effort and not durable, like every event. A client that
    /// asked for steps gets a bounded number of them (the orchestration layer keeps a few updates
    /// per step); one that did not gets `message` as a line of text, as it always did.
    pub async fn emit_progress(&self, message: impl Into<String>) {
        let update = self.step.clone().with_detail(message.into());
        self.emitter.emit(RunEvent::Step(update)).await;
    }

    /// Report that this call's commands ran in a sandbox (or that the run's environment was asked
    /// for): the usage is added to what the call has reported so far.
    ///
    /// The loop takes it when the call returns and adds it to the run's
    /// [`sandbox_usage`](crate::Conversation::sandbox_usage), in the same commit as the result: a
    /// result it journaled carries it ([`ToolOutput::sandbox`]), so it is counted once and kept
    /// across a restart. A call that returns [`ToolError::Permanent`] (a cancel, for one) is counted
    /// too; one that fails with [`ToolError::Transient`] is tried again and counts only the try that
    /// is kept.
    pub fn report_sandbox(&self, usage: &SandboxUsage) {
        self.sandbox.with(|state| state.merge(usage));
    }

    /// What the call has reported with [`report_sandbox`](Self::report_sandbox) so far.
    pub fn reported_sandbox(&self) -> SandboxUsage {
        self.sandbox.get()
    }

    /// The id of this call's own step: `tool:<call id>`. The agent reports its start before the
    /// tool runs and its end after, so a tool that wants to say more about its work reports steps
    /// that run under it ([`report_step`](Self::report_step)).
    pub fn step_id(&self) -> &str {
        &self.step.id
    }

    /// Report a step of the work this call does: a command it ran, a tool of the agent it drove.
    /// It runs under this call's step unless `step` says it runs under another one
    /// ([`StepEvent::under`]) the call reported before. The first report of an id starts the step,
    /// the ones after update it, and a report whose state ends it ends it; a step the call leaves
    /// open when it returns is closed by whoever shows the tree.
    ///
    /// Ids must be unique within the run: put the call id in them (`acp:<call id>:<n>`). Best effort
    /// and not durable, like every event.
    pub async fn report_step(&self, step: StepEvent) {
        let step = if step.parent.is_some() {
            step
        } else {
            step.under(self.step.id.clone())
        };
        self.emitter.emit(RunEvent::Step(step)).await;
    }
}

#[cfg(test)]
mod tests {
    use adam_error::{Classify, ErrorClass};
    use serde_json::json;

    use super::*;

    #[test]
    fn sanitized_replaces_a_nul_in_every_text_a_tool_can_write() {
        use crate::plan::{PlanItem, PlanStatus};

        let output = ToolOutput::text("a\u{0}b")
            .announcing("c\u{0}d")
            .with_repeat_key("e\u{0}f")
            .with_artifact(Artifact::new(
                "g\u{0}h",
                Some("i\u{0}j".into()),
                json!({"k\u{0}": "v\u{0}"}),
            ))
            .with_plan(Plan {
                title: Some("t\u{0}".into()),
                items: vec![PlanItem {
                    id: 1,
                    text: "x\u{0}".into(),
                    status: PlanStatus::Pending,
                    note: Some("n\u{0}".into()),
                }],
            })
            .sanitized();
        assert_eq!(output.content, "a\u{FFFD}b");
        assert_eq!(output.answer.as_deref(), Some("c\u{FFFD}d"));
        assert_eq!(
            output.repeat_key.as_deref().map(String::as_str),
            Some("e\u{FFFD}f")
        );
        assert_eq!(output.artifacts[0].name, "g\u{FFFD}h");
        assert_eq!(output.artifacts[0].mime_type.as_deref(), Some("i\u{FFFD}j"));
        assert_eq!(output.artifacts[0].data, json!({"k\u{FFFD}": "v\u{FFFD}"}));
        let plan = output.plan.as_ref().unwrap();
        assert_eq!(plan.title.as_deref(), Some("t\u{FFFD}"));
        assert_eq!(plan.items[0].text, "x\u{FFFD}");
        assert_eq!(plan.items[0].note.as_deref(), Some("n\u{FFFD}"));
    }

    #[test]
    fn sanitized_leaves_a_clean_output_as_it_was() {
        let clean = ToolOutput::text("a\u{1}b").announcing("c");
        let content = clean.content.clone();
        let answer = clean.answer.clone();
        let sanitized = clean.sanitized();
        assert_eq!(sanitized.content, content);
        assert_eq!(sanitized.answer, answer);
    }

    #[derive(Debug, thiserror::Error)]
    #[error("outer")]
    struct Classed(ErrorClass, #[source] Inner);

    #[derive(Debug, thiserror::Error)]
    #[error("inner")]
    struct Inner;

    impl Classify for Classed {
        fn class(&self) -> ErrorClass {
            self.0
        }
    }

    /// Journal entries as older builds wrote them, by hand: every shape that existed before
    /// `AwaitRun` still decodes to the same value.
    #[test]
    fn an_output_journaled_before_repeat_keys_decodes_and_a_key_round_trips() {
        let old: ToolOutput =
            serde_json::from_value(serde_json::json!({"content": "x", "is_error": false})).unwrap();
        assert_eq!(old.repeat_key, None);
        assert!(
            serde_json::to_value(&old)
                .unwrap()
                .get("repeat_key")
                .is_none()
        );
        let keyed = ToolOutput::text("x").with_repeat_key("exit:2");
        let back: ToolOutput =
            serde_json::from_value(serde_json::to_value(&keyed).unwrap()).unwrap();
        assert_eq!(
            back.repeat_key.as_deref().map(String::as_str),
            Some("exit:2")
        );
    }

    #[test]
    fn journals_written_before_await_run_still_decode() {
        let old = [
            (
                r#"{"Transient":"timed out"}"#,
                ToolError::Transient("timed out".into()),
            ),
            (
                r#"{"Permanent":"bad input"}"#,
                ToolError::Permanent("bad input".into()),
            ),
            (
                r#"{"NeedsInput":{"question":"which one?"}}"#,
                ToolError::needs_input("which one?"),
            ),
        ];
        for (json, expected) in old {
            let decoded: ToolError = serde_json::from_str(json).unwrap();
            assert_eq!(decoded, expected, "{json}");
            assert_eq!(
                serde_json::to_string(&expected).unwrap(),
                json,
                "the shape is frozen"
            );
        }
        // And a successful output, as recorded before, is not touched either.
        let out: ToolOutput = serde_json::from_str(r#"{"content":"ok"}"#).unwrap();
        assert_eq!(out, ToolOutput::text("ok"));
    }

    #[test]
    fn await_run_has_a_frozen_shape_and_is_rejected_by_class() {
        let run: RunId = serde_json::from_str(r#""0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b""#).unwrap();
        let e = ToolError::AwaitRun { run };
        let json = r#"{"AwaitRun":{"run":"0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b"}}"#;
        assert_eq!(serde_json::to_string(&e).unwrap(), json);
        assert_eq!(serde_json::from_str::<ToolError>(json).unwrap(), e);
        assert_eq!(e.class(), ErrorClass::Rejected);
        assert!(!e.is_retryable());
        assert_eq!(
            e.to_string(),
            "tool awaits run 0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b"
        );
    }

    #[test]
    fn await_remote_has_a_frozen_shape_and_is_rejected_by_class() {
        let e = ToolError::AwaitRemote {
            task: "t-9".into(),
            timeout_ms: None,
        };
        let json = r#"{"AwaitRemote":{"task":"t-9"}}"#;
        assert_eq!(serde_json::to_string(&e).unwrap(), json);
        assert_eq!(serde_json::from_str::<ToolError>(json).unwrap(), e);
        let limited = ToolError::AwaitRemote {
            task: "t-9".into(),
            timeout_ms: Some(1500),
        };
        let json = r#"{"AwaitRemote":{"task":"t-9","timeout_ms":1500}}"#;
        assert_eq!(serde_json::to_string(&limited).unwrap(), json);
        assert_eq!(serde_json::from_str::<ToolError>(json).unwrap(), limited);
        assert_eq!(e.class(), ErrorClass::Rejected);
        assert!(!e.is_retryable());
        assert_eq!(e.to_string(), "tool awaits remote task t-9");
    }

    #[test]
    fn a_poll_result_round_trips() {
        for poll in [
            RemotePoll::Working,
            RemotePoll::Ready(ToolOutput::error("it failed")),
        ] {
            let json = serde_json::to_value(&poll).unwrap();
            assert_eq!(serde_json::from_value::<RemotePoll>(json).unwrap(), poll);
        }
    }

    #[test]
    fn the_calls_of_a_segment_spend_one_room_for_kept_outputs_and_one_image_gate() {
        let sink: DynEventSink = Arc::new(adam_runtime::NoopSink);
        let limits = adam_model::ImageLimits {
            max_bytes: 1024,
            max_count: 4,
            max_side: 100,
            sources: std::collections::BTreeSet::from([adam_model::ImageOrigin::Mcp]),
        };
        let one = ToolCtx::detached("a", "c1", sink.clone())
            .with_kept(1000, Arc::default())
            .with_image_limits(limits);
        let two = ToolCtx::detached("b", "c2", sink.clone())
            .with_kept(1000, Arc::default())
            .sharing_budgets_of(&one);
        one.spend_kept(300);
        assert_eq!(
            two.kept_left(),
            700,
            "what one call keeps is gone for the other"
        );
        two.spend_kept(500);
        assert_eq!(one.kept_left(), 200);
        assert!(two.sees_images(), "the image gate is the first call's");
        let alone = ToolCtx::detached("c", "c3", sink).with_kept(1000, Arc::default());
        assert_eq!(
            alone.kept_left(),
            1000,
            "a call outside the segment has its own"
        );
    }

    #[test]
    fn a_call_starts_the_same_child_on_every_replay() {
        use adam_runtime::NoopSink;
        let sink: DynEventSink = Arc::new(NoopSink);
        let ctx = ToolCtx::detached("t", "call_1", sink.clone());
        assert_eq!(ctx.child_run_id(), ctx.child_run_id());
        assert_eq!(
            ctx.child_run_id(),
            adam_runtime::child_run_id(ctx.run_id(), "call_1")
        );
        let other = ToolCtx::detached("t", "call_2", sink);
        assert_ne!(ctx.child_run_id(), other.child_run_id());
    }

    #[tokio::test]
    async fn a_detached_context_cannot_start_a_child() {
        use adam_runtime::NoopSink;
        let ctx = ToolCtx::detached("t", "call_1", Arc::new(NoopSink));
        let error = ctx.start_child("child", "go").await.unwrap_err();
        assert!(
            matches!(&error, ToolError::Permanent(m) if m.contains("belongs to no runtime")),
            "{error:?}"
        );
    }

    #[test]
    fn from_classified_splits_on_retryability_and_keeps_the_chain() {
        assert_eq!(
            ToolError::from_classified(&Classed(ErrorClass::Transient, Inner)),
            ToolError::Transient("outer: inner".into()),
        );
        // Another retryable class is kept (ADR 0061).
        for class in [ErrorClass::RateLimited, ErrorClass::Conflict] {
            let e = ToolError::from_classified(&Classed(class, Inner));
            assert_eq!(
                e,
                ToolError::Retryable {
                    message: "outer: inner".into(),
                    class
                },
                "{class:?}"
            );
            assert_eq!(
                (e.class(), e.retry_parts()),
                (class, Some(("outer: inner", class)))
            );
        }
        for class in [
            ErrorClass::Invalid,
            ErrorClass::NotFound,
            ErrorClass::Internal,
        ] {
            assert_eq!(
                ToolError::from_classified(&Classed(class, Inner)),
                ToolError::Permanent("outer: inner".into()),
                "{class:?}"
            );
        }
    }

    /// A retryable class is journaled by its name, and a journal written before keeps decoding as
    /// it did; a class this build does not know is a transient error.
    #[test]
    fn a_retryable_error_is_journaled_by_its_class_name() {
        let e = ToolError::retryable("slow down", ErrorClass::RateLimited);
        let json = serde_json::to_value(&e).expect("serialises");
        assert_eq!(
            json,
            serde_json::json!({"Retryable": {"message": "slow down", "class": "rate-limited"}})
        );
        assert_eq!(
            serde_json::from_value::<ToolError>(json).expect("decodes"),
            e
        );
        let newer = serde_json::json!({"Retryable": {"message": "x", "class": "overloaded"}});
        assert_eq!(
            serde_json::from_value::<ToolError>(newer).expect("decodes"),
            ToolError::Retryable {
                message: "x".into(),
                class: ErrorClass::Transient
            }
        );
        let old = serde_json::json!({"Transient": "timeout"});
        assert_eq!(
            serde_json::from_value::<ToolError>(old).expect("decodes"),
            ToolError::Transient("timeout".into())
        );
        assert_eq!(
            ToolError::retryable("t", ErrorClass::Transient),
            ToolError::Transient("t".into())
        );
        assert_eq!(
            ToolError::retryable("p", ErrorClass::Invalid),
            ToolError::Permanent("p".into())
        );
        assert_eq!(ToolError::Permanent("p".into()).retry_parts(), None);
        let by_hand = ToolError::Retryable {
            message: "bad".into(),
            class: ErrorClass::Invalid,
        };
        assert_eq!(by_hand.retry_parts(), None, "a class that is not retryable");
    }
}
