//! [`LlmAgent`]: the durable model <-> tools loop.

use adam_cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use adam_budget::{Admission, Ask, ConversationId, DynAdmission, Permit, Pool, Refused};
use adam_core::time::Timestamp;
use adam_core::turn::DynTurnKeys;
use adam_core::{RunId, RunStatus};
use adam_error::report;
use adam_model::{
    Classify, DynModel, FinishReason, JobKey, JobPoll, JobScope, Mechanism, Message, ModelError,
    ModelRequest, ModelResponse, PeakHours, PromptStatement, ReasoningEffort, ToolCall, ToolChoice,
    ToolSpec, Urgency, UrgencyNote, UrgencyPolicy,
};
use adam_plugin::{
    Decision, DeclarationError, EventSpec, HookSet, HookedCall, HookedCompaction, HookedEnd,
    HookedMessage, HookedModelRequest, HookedText, MessageFile, ModelCallKind, Plugin,
};
use adam_runtime::{
    AGENT_TEXT_KIND, Agent, AgentError, AgentStarter, CHILD_PARKED_KIND, CHILD_REPORTED_KIND,
    CallUrgency, CancelToken, ChildLook, ChildStarter, ChildStatus, Ctx, Emitter, Inbound,
    MAX_RUN_FILE_BYTES, MAX_SESSION_PAGE, RUN_FINISHED_KIND, ReservedStep, RetryPolicy, RunEvent,
    SESSION_CLOSE_KIND, SESSION_EDIT_KIND, SandboxUsage, SessionEditRequest, SessionHeader,
    SessionState, SessionSummary, StepEvent, StepIcon, StepKind, StepState, Transition, UsageEvent,
    UsageTotals, child_run_id,
};
use async_trait::async_trait;
use futures::FutureExt;
use futures::StreamExt;
use futures::future::BoxFuture;
use futures::stream::FuturesUnordered;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tracing::Instrument as _;

use crate::access::ToolAccess;
use crate::catalog::{DynSkillCatalog, SkillCatalog, system_prompt};
use crate::compaction::{
    self, COMPACTION_TURN, CompactionReason, MAX_COMPACTIONS, OVERFLOW_OUTPUT_CHARS, PromptSize,
    RETRY_AFTER_TURNS,
};
use crate::conversation::{
    ArtifactRef, ChildQuestion, Conversation, FixedSystem, LOCALE_CONTEXT_KEY, LimitHit, LimitKind,
    Loaded, Loader, MODEL_CONTEXT_KEY, ModelSwitch, PendingQuestion, PendingRemote, PendingRun,
    PendingSession, PendingWait, REASONING_EFFORT_CONTEXT_KEY, Repeats, asks_to_close,
    asks_to_edit, parse_context, parse_model_run, parse_prompt_statement, parse_root_run,
    parse_root_step, parse_session, parse_user_text,
};
use crate::events::EventRegistry;
use crate::history::{RunChars, record_shortenings_from};
use crate::images::{
    ImageCache, ImageGate, ImageStore, InboundImage, Item, KeptImage,
    MAX_RUN_JOURNALED_IMAGE_BYTES, admit_inbound, answer_with, described, for_sending, image_data,
    image_scope, image_step, parse_inbound_images, parts_of, state_bytes,
};
use crate::kept::{KeptOutput, MAX_RUN_KEPT_BYTES};
use crate::model_job::{DEFAULT_JOB_POLL, ModelJob, RecordedJob};
use crate::model_wait::{
    BUSY_REASON, BusyWait, MODEL_RESUME_KIND, ModelPark, ModelParking, ModelWait, RecordedPark,
    backoff, detail_of, reason_of,
};
use crate::order;
use crate::paging::backstop;
use crate::plan::Plan;
use crate::request::RecordedRequest;
use crate::schedule::{self, Entry, Ordered, Queue, Segment};
use crate::session_tools::{SessionNarrowing, narrowing_of};
use crate::sessions::{
    DueFacts, MAX_REPORT_CORRECTIONS, REPORT_MISMATCH, ReportVerdict, SUBAGENT_CLOSE,
    SUBAGENT_READ, SUBAGENT_SEND, SUBAGENT_START, check_report, is_due, report_call_id,
    report_correction,
};
use crate::switch::{
    CallBinding, LastCall, MODEL_SWITCH_TOOL, PendingSwitch, SwitchDecision, SwitchKind,
    SwitchOrigin, SwitchRecord, classify,
};

use crate::source::{
    DynToolSource, SourceCtx, ToolNote, ToolSource, Withheld, appended_by, instructed, offered,
    refined, withheld,
};
use crate::state::Extensions;
use crate::step_io::StepIo;
use crate::text_stream;
use crate::tool::{
    AnswerCheck, DEFAULT_TOOL_TIME_LIMIT, DynTool, HookDecision, HookedOutput, MessageDecision,
    Refusal, RemotePoll, StepStyle, TOOL_STOP_GRACE, Tool, ToolCtx, ToolError, ToolOutput,
};
use crate::toolset::ToolSet;

#[cfg(test)]
mod tests;

mod builder;
mod compacting;
mod facts;
mod failure;
mod inbox;
mod limits;
mod model_turn;
mod observe;
mod parking;
mod plan;
mod reports;
mod settings;
mod sources;
mod start;
mod step;
mod tool_call;
mod tool_rules;
mod tools;

pub use builder::*;
pub(crate) use facts::*;
use failure::*;
pub use limits::*;
use plan::*;
use sources::*;
pub use start::*;
pub use tool_call::*;
pub use tool_rules::*;

/// A durable LLM tool-calling agent: instructions + a model + a toolset.
///
/// Implements [`adam_runtime::Agent`] with [`Conversation`] as its state.
/// Register it on a `Runtime` and start runs with a user message (see
/// [`user_message`](crate::user_message)).
///
/// # One step is one model turn
///
/// 1. Inbox messages are appended to the history (or, when the run was parked
///    on a question, the first one answers it). A run parked on a child run
///    looks at the child instead (see "Child runs" below).
/// 2. The model is called in a journaled step `model:<turn>` with the history
///    and tool specs.
/// 3. Each requested tool runs as its own journaled step `tool:<call id>` and
///    its result is appended, in the order of the calls. The calls of the turn run at the same
///    time, up to [`LlmAgentBuilder::max_parallel`], except where [`Tool::access`] says two
///    conflict: a tool that declares nothing runs alone, after the calls before it (ADR 0049). Then
///    the step returns `Continue`, so every
///    turn is committed before the next begins. A turn without tool calls
///    returns `Done` with `{"text": <final text>, "artifacts": [{name,
///    mime_type}...]}`. When a tool announced the answer
///    ([`ToolOutput::announcing`](crate::ToolOutput::announcing)) in this turn of the conversation, the
///    text is the last announcement and not the model's closing words (see "Announced answers").
///
/// Because steps are journaled, a restarted worker replays recorded model and
/// tool results instead of repeating them.
///
/// # Events
///
/// All best effort, through `Ctx::emit`:
/// * `TextDelta` while a model turn that streams ([`LlmAgentBuilder::stream_text`], on by default) writes: the
///   pieces of its words, in a stream whose id is made inside the journaled step and recorded with the answer
///   (see "Streamed text" below);
/// * `Custom { kind: "agent_text", payload: {text, turn} }` for each model turn with text, with `stream` (the
///   id of the stream the words were sent as) for a turn that goes on to call tools;
/// * `Step` for each tool call: a [`StepEvent`](adam_runtime::StepEvent) with the id `tool:<call id>`, the
///   kind, label and icon of [`Tool::step_style`] (the tool's name by default), `running` before
///   the tool runs and, after it, `completed` (a result), `failed` (an error result, or a failure
///   the run retries), or `waiting` (the tool asked the person a question, or the run parked on a
///   child run or a remote task: the end comes when the answer does). The `running` report carries
///   the call's arguments (`input`) and the report that ends the step the result, or the error it
///   ended with (`output`), scrubbed and cut by the agent's [`StepIo`](crate::StepIo) (ADR 0011);
/// * `Step` again from [`ToolCtx::emit_progress`] (an update of the call's own step, the text in its
///   detail) and from [`ToolCtx::report_step`] (steps that run under the call's: a command, a tool
///   of the agent the call drives);
/// * `Usage` for each model call that completed (the provider answered, with or without usage): its
///   tokens ([`Usage::accounted`](adam_model::Usage::accounted)), the alias, the provider and the
///   context window the model client says, and an id made inside the journaled step and recorded with
///   the answer, so a replay reports the call under the same id. It is an event of the **root** run
///   ([`ToolCtx::root_run_id`]): a child run's report names the root's step it works under
///   (`Conversation::root_step`), so the task's client counts a subagent apart. The tokens are also
///   counted in [`Conversation::usage_totals`], and a child's totals are added to its parent's when it
///   answers, with what it still owed of its own helpers if it ended without counting them
///   (ADR 0032);
/// * `Artifact` for each artifact a tool returns (also durable);
/// * `Custom { kind: "input_required", payload: {question, call_id} }` before parking;
/// * `Custom { kind: "answer_refused", payload: {call_id, question, rule} }` when the tool that asked read the
///   answer and refused it ([`Tool::read_answer`]): the run stays parked on the question the tool asked in its
///   place, and the model hears nothing (`question` is what the rule was about, `*` for the whole answer);
/// * `Custom { kind: "awaiting_run", payload: {call_id, run} }` before parking on a child run,
///   followed by the call's step `waiting` (not final), and later by the final `completed` or
///   `failed` when the child's outcome becomes the result;
/// * `Custom { kind: "awaiting_remote", payload: {call_id, task} }` before parking on a remote
///   task, with the same step sequence.
///
/// `Step` replaces the `Custom` events `tool_start` and `tool_end` that earlier versions emitted
/// (`tool_end`'s `status` words: `ok` is `completed`, `error` and `transient_error` are `failed`,
/// `needs_input` and `waiting` are `waiting`), and `Progress` from `emit_progress`.
///
/// # Streamed text
///
/// A model turn is asked for as a stream ([`ModelClient::stream`](adam_model::ModelClient::stream)) unless
/// [`LlmAgentBuilder::stream_text`] says otherwise, and what the model writes is sent as it arrives
/// ([`RunEvent::TextDelta`]): a piece when 200 bytes have gathered or 100 ms have passed since the last, at most
/// [`MAX_TEXT_DELTA_BYTES`](adam_runtime::MAX_TEXT_DELTA_BYTES) at a time, in a stream that opens on the first word
/// that is not blank and ends with a piece marked `last` (`abandoned` when the model failed). The turn is still one
/// journaled step whose outcome is the assembled response, recorded with the stream's id (a journal written before
/// reads as one with no stream): a replay calls no model and sends no piece, but names the same stream, and a
/// failure, in the middle of the answer too, is the same failure as a failed
/// [`complete`](adam_model::ModelClient::complete). The answer that ends the run names its stream in the run's output
/// (`stream`), as `agent_text` does for the words before a tool call.
///
/// # Announced answers
///
/// A tool can say "this is my answer" before the model is done: [`ToolOutput::announcing`]. The words
/// are kept in [`Conversation::announced`] (journaled with the call's result, so a replay announces the
/// same ones), a later announcement replaces them, and an error result announces nothing. When the run
/// finishes, they are the output's `text`, and so the text of the A2A `completed` status, whatever the
/// model closes with; the closing words are still said, as `agent_text` with their `stream`, and the
/// output names no stream. A message that reaches the run ends the turn and clears the announcement.
///
/// A tool can also **end the turn with its announcement** ([`ToolOutput::final_answer`]): once the
/// calls of that model turn are answered, the run finishes with the announced text and the model is
/// not called again, so there are no closing words to say after an answer that was already handed
/// over ([`Conversation::announced_final`]). A message that reached the run meanwhile is read first.
///
/// # Child runs
///
/// A tool that returns [`ToolError::AwaitRun`] has started a child run (with
/// `Runtime::start_child`, under [`ToolCtx::child_run_id`]) whose outcome is
/// the answer. The run parks with a timer ([`LlmAgentBuilder::wait_poll`],
/// 60 s by default) and records the wait in [`Conversation::pending_wait`].
/// When the child finishes, the runtime delivers an `adam.run.finished`
/// message and the parent wakes at once; if that message is lost, the timer
/// wakes it and it reads the child (`Ctx::child_status`), so a lost message
/// costs at most one interval. The outcome becomes the tool result: the
/// child's `text` (or its output as JSON), or, for a child that failed or was
/// cancelled, an error result saying so. The message is matched to the wait by
/// the child's run id, and one that matches nothing (a copy of a message
/// already used, or a stray one) is dropped. User messages that arrive
/// meanwhile queue behind the owed result. Cancelling the parent does not
/// cancel the child.
///
/// # Remote tasks
///
/// A tool that starts a task on another system (an A2A agent) returns
/// [`ToolError::AwaitRemote`]. The run records a [`PendingWait::Remote`] and parks with the same
/// timer as for a child run, but nothing tells it when the task is over, so every time the timer
/// fires it asks the tool ([`Tool::poll_remote`]) in a journaled step named `poll:<call id>`, and
/// parks again until the answer is [`RemotePoll::Ready`]. A replay after a crash sees the recorded
/// answers, so the tool is not asked twice for one wake, and the call that started the task is
/// not repeated. If the tool gave a timeout, the call is answered with an error result once it has
/// passed (measured by the journaled clock). Cancelling the run does not cancel the remote task.
///
/// # A run parked on the model
///
/// A model call the endpoint refused, when its provider parks the run on the refusal
/// ([`ModelCredentials::parks`](adam_model::ModelCredentials::parks), ADR 0067), does not fail the
/// run. The conversation is kept as it was before the call, [`Conversation::model_wait`] says why
/// ([`ModelWait`]: the reason, the status, the slug, how it wakes, and since when), and the run
/// parks. When it wakes, the **same call** is made again, in a new journaled step; the summary call
/// of a compaction parks and is made again the same way. The first call that is answered clears the
/// wait.
///
/// * **On a timer** (a lease not bound yet, a busy gateway, one that cannot be reached): the run
///   wakes on its own after 30 s, doubling at each park in a row up to [`MAX_MODEL_BACKOFF`](crate::MAX_MODEL_BACKOFF), and
///   never sooner than the provider asked (`Retry-After`). Parks on a timer in a row are bounded by
///   [`ModelParking::limit`] from the first of them, on the journaled clock: past it the run fails
///   with the last reason, and no wait goes past it. A timer counts against a child run's time
///   limit, as any timer does.
/// * **Until woken** (a usage limit reached): the run waits like a question, with no timer and its
///   deadline paused, and never fails on its own. A run nobody can wake fails instead: a schedule's
///   firing ([`is_unattended`]). A local subagent waits for the resume its parent forwards (ADR 0067
///   decision 5); a parent that is not an `LlmAgent` forwards none, so the child waits until a cancel.
///   A firing also fails on a refusal of status 401 or 403, since nothing binds a firing at the
///   gateway yet.
/// * **Waking.** A message wakes either kind: its text is the person's turn, added before the call. A
///   message of kind [`MODEL_RESUME_KIND`] wakes it and adds nothing (and one that lands while the
///   run works is no arrival). A run parked on its summary call takes its inbox, the words kept in
///   [`Conversation::deferred`] for after the summary. A cancel ends the park as it ends any wait.
///
/// The journal, the run's error and what a front shows hold the reason, the status and the slug,
/// never a header, a body or a credential.
///
///
/// # Failure handling
///
/// * Retryable model error (`ModelError::is_retryable`), [`ToolError::Transient`] or
///   [`ToolError::Retryable`]: `AgentError::Transient` of the error's class, retried by the
///   runtime, under the tool's policy for a tool that has one ([`Tool::retry_policy`],
///   [`LlmAgentBuilder::tool_retry`], counted under [`tool_retry_key`]).
///   A `ModelError::RateLimited` that carries a `retry_after` becomes an
///   `AgentError::Transient` with that hint (`with_retry_after`), so the
///   retry waits at least that long
///   (the runtime's backoff still applies when it is longer).
/// * A model that answered busy (`ModelError::ModelBusy`, HTTP `429` with a `Retry-After`): the run parks on a
///   timer for exactly that wait and makes the same call again, at most [`ModelParking::busy_attempts`] times
///   and [`ModelParking::busy_cap`] in all; with no wait, or past a bound, it fails with "the model is busy ...;
///   try again in a moment". [`Conversation::model_wait`] holds `busy` while it waits (README, *A busy model*).
/// * A refusal whose provider parks the run (`ModelError::Refused`), and, with
///   [`ModelParking::when_unreachable`], an endpoint that cannot be reached once the step's retries
///   are spent: the run parks on the model (below), and fails only past [`ModelParking::limit`], or
///   on a park until woken in a run nobody can wake (a schedule's firing). A refusal of status
///   `402` (the person's usage limit reached) first tries the fallback once, as a locked model
///   does, and parks only when no model is left.
/// * Other model error, `ModelError::ModelLocked` (naming the model) among them: the run fails
///   (`model call failed: ...`). So does a refusal under a provider that does not park
///   (`StaticBearer`'s `401` is `ModelError::Auth`).
/// * [`ToolError::Permanent`], `ToolOutput { is_error: true }` and unknown
///   tool names: an error tool result for the model; the run goes on. So does
///   a child run that failed, was cancelled or no longer exists.
/// * A call whose arguments were not JSON ([`ToolCall::invalid_arguments`]): an error tool result
///   quoting what was sent; nothing runs; the run goes on.
/// * A tripped `max_turns` or `max_tool_calls`: one closing model call in which no tool may be
///   called ([`CLOSING_TURN`]), and the run ends `Done` with its answer marked `limited`; the run
///   fails only if that answer has no words.
#[derive(Clone)]
pub struct LlmAgent {
    name: String,
    model: DynModel,
    model_alias: String,
    instructions: Option<String>,
    /// The skills section, rendered per request for the session's selection ([`SkillCatalog`]),
    /// when the agent has skills.
    catalog: Option<DynSkillCatalog>,
    /// What follows the skills section in every request: the session tools' guide, when the agent
    /// has them.
    tail: Option<String>,
    /// What a summary request ends with: [`COMPACTION_TURN`], or the agent's own
    /// ([`LlmAgentBuilder::compaction_prompt`]).
    compaction_prompt: Arc<str>,
    tools: Vec<DynTool>,
    sources: Vec<DynToolSource>,
    index: HashMap<String, usize>,
    specs: Vec<ToolSpec>,
    /// The characters of the instructions and the specs as a request shows them: what a request
    /// holds besides the history. Counted once at build; the toolset never changes after it.
    fixed_chars: usize,
    limits: Limits,
    extensions: Arc<Extensions>,
    wait_poll: Duration,
    stream_text: bool,
    step_io: StepIo,
    /// The registered names of the subagents whose sessions the turn-end wait looks at.
    session_agents: Arc<[String]>,
    /// The mode a `subagent_start` naming none gives each subagent, by the model's name for it.
    session_default_modes: Arc<[(String, adam_runtime::SessionMode)]>,
    /// Whether a report of a session that ended reaches the model without a read of its own.
    session_reports: bool,
    /// The most tool calls of a turn that run at the same time.
    max_parallel: usize,
    /// The retry policies set per tool by name ([`LlmAgentBuilder::tool_retry`]).
    tool_retry: BTreeMap<String, RetryPolicy>,
    /// The effort every turn asks for unless the run's context names one
    /// ([`LlmAgentBuilder::reasoning_effort`]).
    reasoning_effort: Option<ReasoningEffort>,
    /// How a run waits on a model that refused it ([`LlmAgentBuilder::model_parking`]).
    model_parking: ModelParking,
    /// How long an approval waits for its answer ([`LlmAgentBuilder::approval_limit`]).
    approval_limit: Option<Duration>,
    /// The urgency the code that built the agent asks for, for every run ([`LlmAgentBuilder::urgency`]).
    urgency: Option<Urgency>,
    /// The urgency the agent's folder asks for, for a run nobody waits on
    /// ([`LlmAgentBuilder::folder_urgency`]).
    folder_urgency: Option<Urgency>,
    /// Whether every request names today's date ([`LlmAgentBuilder::current_date`]).
    current_date: bool,
    /// What the deployment allows of an urgency ([`LlmAgentBuilder::urgency_policy`]).
    urgency_policy: UrgencyPolicy,
    /// The floor between two polls of a job ([`LlmAgentBuilder::job_poll`]).
    job_poll: Duration,
    /// Whether a run asks before it calls another model, gateway or wire ([`LlmAgentBuilder::model_switch_confirm`]).
    switch_confirm: adam_model::SwitchConfirm,
    /// The model a run continues on when its model is locked ([`LlmAgentBuilder::model_fallback`]).
    fallback: Option<ModelBinding>,
    /// The models a message may pick ([`LlmAgentBuilder::model_choices`]).
    choices: Arc<[ModelBinding]>,
    /// The bytes of the images already read and checked, by SHA-256, shared by every run of this
    /// agent: a turn reads an image file once, not once per model call.
    images_cache: Arc<Cell<ImageCache>>,
    /// The characters of each run's history as this worker last counted it: a turn counts only the
    /// messages appended since, not the whole transcript again.
    run_chars: Arc<Cell<RunChars>>,
    /// The process's pools, when the deployment built some: every model call takes a seat of
    /// [`Pool::ModelCalls`] and every tool call one of [`Pool::ToolCalls`] (ADR 0065).
    admission: Option<DynAdmission>,
    /// The compiled hooks around every tool call (ADR 0050, slice H1). Shared, because a run's calls
    /// of one segment read the same set from several futures, and a hook's plugin is written once.
    hooks: Arc<HookSet>,
    /// The most times `run.ending` hooks may keep one run going (ADR 0050, decision 10).
    max_run_continuations: u32,
    /// The keys that sign each assistant and tool turn at commit ([`LlmAgentBuilder::turn_keys`]).
    turn_keys: Option<DynTurnKeys>,
    /// The custom events the agent declares, and what each tool may emit (ADR 0050, slice H5).
    events: Arc<EventRegistry>,
}

impl std::fmt::Debug for LlmAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmAgent")
            .field("name", &self.name)
            .field("model_alias", &self.model_alias)
            .field(
                "tools",
                &self
                    .specs
                    .iter()
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>(),
            )
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// Send a step report, unless `silent`: the system behind the tool's source reports its calls itself.
async fn say(ctx: &Ctx, silent: bool, event: RunEvent) {
    if !silent {
        ctx.emit(event).await;
    }
}

/// [`say`] through an [`Emitter`], for the calls of a segment, which run while the `Ctx` is not at hand.
async fn say_with(emitter: &Emitter, silent: bool, event: RunEvent) {
    if !silent {
        emitter.emit(event).await;
    }
}

/// Whether the call of tool `name` goes unreported by the agent: the tool is a source's and its
/// listing said the system behind the source reports its calls.
fn silent_call(agent: &LlmAgent, state: &Conversation, name: &str) -> bool {
    agent
        .source_note(&state.source_notes, name)
        .is_some_and(|n| n.reports_step)
}

/// What the run made of the messages that arrived: see [`LlmAgent::absorb_inbox`].
struct Absorbed {
    /// The run is parked on a question and nothing answered it.
    waiting: bool,
    /// The answers a tool refused (`Tool::read_answer`), each with the call it was for.
    refusals: Vec<(String, Refusal)>,
    /// The id of the first message the run read, if it read any: what a resume it forwards to a
    /// child parked on the model derives its own id from (ADR 0067 decision 5).
    read: Option<String>,
    /// The approvals the person answered (ADR 0050, slice H8), in the order they were answered.
    approvals: Vec<ApprovalAnswer>,
    /// The switches of model, gateway or wire the person answered (ADR 0097), decided.
    switches: Vec<SwitchRecord>,
}

/// A person's answer to an approval, as [`Absorbed`] reports it.
struct ApprovalAnswer {
    /// The call the approval was for, and its tool.
    call_id: String,
    tool: String,
    /// The answer was a yes: the call runs next.
    approved: bool,
    /// The message that answered: the key of its `approval.answered`.
    inbound: String,
}

/// What [`LlmAgent::compact_if_due`] did.
enum Compacted {
    /// Nothing: no compaction was due, or none could be made.
    No,
    /// The history was compacted: the model is asked in the next transition.
    Made,
    /// The summary call parked the run on the model (a [`Flow::Park`], [`Flow::Sleep`] or
    /// [`Flow::Fail`]).
    Parked(Flow),
}

/// What a part of a step decided.
enum Flow {
    /// Nothing terminal happened; carry on.
    Next,
    /// Wait for the user (a tool asked a question).
    Park,
    /// Wait for a child run, with a timer.
    Wait,
    /// Wait on the model until this time (a park on a timer, ADR 0067).
    Sleep(Timestamp),
    /// The model finished.
    Done(Value),
    /// Fail the run.
    Fail(String),
}

impl LlmAgent {
    /// A cancelled run that was parked on a remote task ([`ToolError::AwaitRemote`]) tells the tool
    /// that started it to stop the task ([`Tool::cancel_remote`]). Best effort, bounded, and said in
    /// the log either way. A run that waits on anything else, or whose tool is gone, does nothing.
    async fn cancel_remote_wait(&self, run: RunId, state: &Value) {
        let Some(PendingWait::Remote(wait)) = state
            .get("pending_wait")
            .and_then(|v| serde_json::from_value::<PendingWait>(v.clone()).ok())
        else {
            return;
        };
        let Some(tool) = self.tool(&wait.tool).cloned() else {
            tracing::warn!(%run, "a cancelled run waits on a remote task, and the tool that started it is gone");
            return;
        };
        match tokio::time::timeout(CANCEL_REMOTE_TIME, tool.cancel_remote(&wait.task)).await {
            Ok(()) => tracing::info!(%run, "the cancelled run's remote task was asked to stop"),
            Err(_) => {
                tracing::warn!(%run, "asking the remote task of a cancelled run to stop took too long")
            }
        }
    }

    /// Start building an agent called `name` that talks to `model` under the
    /// gateway alias `model_alias`.
    pub fn builder(
        name: impl Into<String>,
        model: DynModel,
        model_alias: impl Into<String>,
    ) -> LlmAgentBuilder {
        LlmAgentBuilder {
            name: name.into(),
            model,
            model_alias: model_alias.into(),
            instructions: None,
            catalog: None,
            tail: None,
            compaction_prompt: Arc::from(COMPACTION_TURN),
            tools: Vec::new(),
            sources: Vec::new(),
            limits: Limits::default(),
            extensions: Extensions::new(),
            wait_poll: DEFAULT_WAIT_POLL,
            stream_text: true,
            step_io: StepIo::default(),
            session_agents: Vec::new(),
            session_default_modes: Vec::new(),
            session_reports: true,
            max_parallel: DEFAULT_MAX_PARALLEL,
            tool_retry: BTreeMap::new(),
            reasoning_effort: None,
            model_parking: ModelParking::default(),
            approval_limit: None,
            urgency: None,
            folder_urgency: None,
            current_date: false,
            urgency_policy: UrgencyPolicy::default(),
            job_poll: DEFAULT_JOB_POLL,
            switch_confirm: adam_model::SwitchConfirm::default(),
            fallback: None,
            choices: Vec::new(),
            admission: None,
            hooks: HookSet::new(),
            max_run_continuations: DEFAULT_RUN_CONTINUATIONS,
            turn_keys: None,
            events: Vec::new(),
        }
    }

    /// Whether a run of this agent asks before it switches model, gateway or wire
    /// ([`LlmAgentBuilder::model_switch_confirm`]).
    pub fn model_switch_confirm(&self) -> adam_model::SwitchConfirm {
        self.switch_confirm
    }

    /// How a run of this agent waits on a model that refused it ([`LlmAgentBuilder::model_parking`]).
    pub fn model_parking(&self) -> ModelParking {
        self.model_parking
    }

    /// The limits in force.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The system prompt of a request ([`system_prompt`]): the folder's own text, the skills
    /// section for the session's `skills` (the folder's own when it names none), the tail, then
    /// the session's `instructions` under their heading ([`with_session_instructions`]).
    fn system_for(&self, config: Option<&adam_runtime::SessionConfig>) -> Option<String> {
        let selected = config.and_then(|c| c.skills.as_deref());
        let catalog = self
            .catalog
            .as_ref()
            .map(|catalog| catalog.section(selected));
        let system = system_prompt(
            self.instructions.as_deref(),
            catalog.as_deref(),
            self.tail.as_deref(),
        );
        with_session_instructions(system, config)
    }

    /// The most tool calls of a turn that run at the same time
    /// ([`LlmAgentBuilder::max_parallel`]).
    pub fn max_parallel(&self) -> usize {
        self.max_parallel
    }

    fn tool(&self, name: &str) -> Option<&DynTool> {
        self.index.get(name).map(|&i| &self.tools[i])
    }

    /// The names of the agent's own tools, loaders included: what a session's `tools` selects
    /// among, and the group loaders a session keeps ([`SessionNarrowing`], ANR-1304).
    fn own_names(&self) -> Vec<&str> {
        self.specs.iter().map(|spec| spec.name.as_str()).collect()
    }

    /// The retry policy of the tool `name`, first found: the one set by name
    /// ([`LlmAgentBuilder::tool_retry`]), the tool's own ([`Tool::retry_policy`]); `None`: the
    /// runtime's (ADR 0061, decision 3).
    fn tool_retry_policy(&self, name: &str) -> Option<RetryPolicy> {
        self.tool_retry
            .get(name)
            .copied()
            .or_else(|| self.tool(name).and_then(|tool| tool.retry_policy()))
    }

    /// The runtime's error for a retryable failure of the tool `tool`: `context` and the reason,
    /// of `class`, under the tool's policy when it has one (ADR 0061).
    fn tool_retry_error(
        &self,
        tool: &str,
        message: String,
        class: adam_error::ErrorClass,
    ) -> AgentError {
        tool_transient(
            message,
            class,
            self.tool_retry_policy(tool).map(|p| (tool, p)),
        )
    }

    /// Whether the tool `name` pages its results: it says so ([`Tool::paged`]). Never inferred
    /// from its schema, which an unrelated tool may give an `offset` argument.
    fn pages(&self, name: &str) -> bool {
        self.tool(name).is_some_and(|t| t.paged())
    }
}

#[async_trait]
impl Agent for LlmAgent {
    type State = Conversation;

    fn name(&self) -> &str {
        &self.name
    }

    /// The input is the first user message: payload `{"text": "..."}` or a bare
    /// JSON string (see [`user_message`](crate::user_message)); its `kind` is
    /// not inspected. The same as [`LlmStarter::init`].
    fn init(&self, input: Inbound) -> Result<Conversation, AgentError> {
        start_conversation(input)
    }

    /// The prior run's conversation with the input as its newest user message, see
    /// [`Conversation::continued`] for what is carried, dropped and reset. The same as
    /// [`LlmStarter::init_continuing`].
    fn init_continuing(
        &self,
        input: Inbound,
        prior: &Conversation,
        prior_run: RunId,
    ) -> Result<Conversation, AgentError> {
        continue_conversation(&input, prior, prior_run)
    }

    fn split(&self, state: &Conversation) -> Option<(Conversation, Vec<Value>)> {
        Some(state.split())
    }

    fn join(&self, head: Conversation, rows: Vec<Value>) -> Result<Conversation, AgentError> {
        Conversation::join(head, rows)
    }

    /// A cancelled run cancels the provider job it waits on, so nobody pays for an answer nobody
    /// will read (ADR 0098 slice D3). Best effort, as the hook is: a failure is logged.
    async fn on_cancelled(&self, run: RunId, state: Value) {
        self.cancel_remote_wait(run, &state).await;
        let Some(job) = state
            .get("model_job")
            .and_then(|v| serde_json::from_value::<ModelJob>(v.clone()).ok())
        else {
            return;
        };
        let Some(jobs) = self.model.jobs() else {
            tracing::warn!(%run, id = %job.id, "a cancelled run waits on a provider job, and this client offers no jobs to cancel it");
            return;
        };
        match jobs.cancel(&job.id, &job.scope).await {
            Ok(()) => {
                tracing::info!(%run, id = %job.id, "the cancelled run's provider job is cancelled")
            }
            Err(error) => {
                tracing::warn!(%run, id = %job.id, %error, "cancelling the provider job of a cancelled run failed");
            }
        }
    }

    #[tracing::instrument(skip_all, fields(run = %ctx.run_id(), agent = %self.name))]
    async fn step(
        &self,
        ctx: &mut Ctx,
        state: Conversation,
    ) -> Result<Transition<Conversation>, AgentError> {
        let transition = self.step_unsigned_boxed(ctx, state).await?;
        self.sign_transition(ctx, transition).await
    }
}
