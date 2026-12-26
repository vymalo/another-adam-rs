//! The agent's durable state and the inbound message format.

use std::collections::BTreeMap;
use std::sync::Arc;

use adam_core::RunId;
use adam_core::time::Timestamp;
use adam_model::{Message, ToolCall, ToolSpec, Usage};
use adam_runtime::{
    AgentError, Inbound, SESSION_STATE_KEY, SandboxUsage, SessionHeader, ShorteningUsage,
    UsageTotals,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::compaction::{Compaction, CompactionReason, PromptSize};
use crate::images::{InboundImage, KeptImage, StateImage};
use crate::plan::Plan;
use crate::request::RecordedRequest;
use crate::source::ToolNote;

/// Recommended [`Inbound::kind`] of a user message. The agent does not inspect
/// the kind: anything whose payload parses (see [`user_message`]) is a user
/// message.
pub const MESSAGE_KIND: &str = "message";

/// An inbound user message: kind [`MESSAGE_KIND`], payload `{"text": "..."}`.
///
/// This is the format of [`LlmAgent::init`](crate::LlmAgent) input, of every
/// message delivered to a running run with `Runtime::deliver`, and of the
/// answer to a [`ToolError::NeedsInput`](crate::ToolError::NeedsInput)
/// question. A bare JSON string payload is accepted too.
pub fn user_message(text: impl Into<String>) -> Inbound {
    Inbound::new(MESSAGE_KIND, json!({ "text": text.into() }))
}

/// The key of the payload of a child's first message that names the run the child works for: the top
/// of its parent chain ([`ToolCtx::root_run_id`](crate::ToolCtx::root_run_id)). Only code in the
/// process writes it ([`ToolCtx::start_child`](crate::ToolCtx::start_child)): the A2A front builds
/// a payload of `text` and `context` only.
pub(crate) const ROOT_RUN_KEY: &str = "root_run";

/// The run named by [`ROOT_RUN_KEY`] in an inbound payload, if it is there and is a run id.
pub(crate) fn parse_root_run(payload: &Value) -> Option<RunId> {
    serde_json::from_value(payload.get(ROOT_RUN_KEY)?.clone()).ok()
}

/// The key of the payload of a child's first message that names the run its model calls name
/// ([`Conversation::model_run`], ADR 0067): the run its parent's calls name, so the whole tree
/// under a task, or under a session's round, names one run. Only code in the process writes it
/// ([`ToolCtx::start_child`](crate::ToolCtx::start_child) and the session tools), like
/// [`ROOT_RUN_KEY`].
pub(crate) const MODEL_RUN_KEY: &str = "model_run";

/// The run named by [`MODEL_RUN_KEY`] in an inbound payload, if it is there and is a run id.
pub(crate) fn parse_model_run(payload: &Value) -> Option<RunId> {
    serde_json::from_value(payload.get(MODEL_RUN_KEY)?.clone()).ok()
}

/// The key of an inbound payload that carries the person's envelope and its binding
/// (`prompt-statement/v1`, ADR 0104): `{"user": "<envelope>", "binding": "<binding>"}`. The A2A front
/// writes it from a message whose request activated the extension (and removes it otherwise), and
/// [`ToolCtx::start_child`](crate::ToolCtx::start_child) and the session tools write the run's own
/// into a child's or a round's first message. The run keeps it in
/// [`Conversation::prompt_statement`], never in its context.
pub const PROMPT_STATEMENT_KEY: &str = "prompt_statement";

/// The values named by [`PROMPT_STATEMENT_KEY`] in an inbound payload, when they are there and
/// valid ([`PromptStatement`](adam_model::PromptStatement) checks them again).
pub(crate) fn parse_prompt_statement(payload: &Value) -> Option<adam_model::PromptStatement> {
    serde_json::from_value(payload.get(PROMPT_STATEMENT_KEY)?.clone()).ok()
}

/// The pair a stored state holds, or `None` when it holds one of the first shape (a `statement`
/// member, ADR 0077): such a state still loads, and the run sends no pair until the person's next
/// signed message brings one. A gateway that requires a pair refuses the calls in between
/// (`prompt_signature_required`), and the run fails.
fn lenient_prompt_statement<'de, D>(
    deserializer: D,
) -> Result<Option<adam_model::PromptStatement>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = <Option<Value> as serde::Deserialize>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// The key of the payload of a child's first message that names the step of the **root** run the
/// child's work is under: the root's call that started the child (`tool:<call id>`), handed down to a
/// child's own children. Written by [`ToolCtx::start_child`](crate::ToolCtx::start_child) only, like
/// [`ROOT_RUN_KEY`].
pub(crate) const ROOT_STEP_KEY: &str = "root_step";

/// The step named by [`ROOT_STEP_KEY`] in an inbound payload, if it is there and is a string that is
/// not empty.
pub(crate) fn parse_root_step(payload: &Value) -> Option<String> {
    payload
        .get(ROOT_STEP_KEY)
        .and_then(Value::as_str)
        .filter(|step| !step.is_empty())
        .map(str::to_owned)
}

/// The session header a round's first message carries under [`SESSION_STATE_KEY`], if it is there
/// and reads as one. Written by the session tools only, like [`ROOT_RUN_KEY`].
pub(crate) fn parse_session(payload: &Value) -> Option<SessionHeader> {
    serde_json::from_value(payload.get(SESSION_STATE_KEY)?.clone()).ok()
}

/// Whether an inbound payload asks for a round that only closes its session: `close_session: true`,
/// which only `subagent_close` writes.
pub(crate) fn asks_to_close(payload: &Value) -> bool {
    payload
        .get(adam_runtime::SESSION_CLOSE_ROUND_KEY)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Whether a round's first message asks for a round that only **edits** its session (ADR 0054,
/// decision 11): it calls no model and has no report either, so it carries the header and no
/// message.
pub(crate) fn asks_to_edit(payload: &Value) -> bool {
    payload
        .get(adam_runtime::SESSION_EDIT_ROUND_KEY)
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// The text of an inbound payload: `{"text": "..."}` or a bare JSON string.
pub(crate) fn parse_user_text(payload: &Value) -> Result<String, String> {
    match payload {
        Value::String(s) => Ok(s.clone()),
        Value::Object(o) => match o.get("text") {
            Some(Value::String(s)) => Ok(s.clone()),
            // A message that is only an image has no words.
            None if !crate::images::parse_inbound_images(payload).is_empty()
                || !crate::files::parse_inbound_files(payload).is_empty() =>
            {
                Ok(String::new())
            }
            _ => Err("payload object has no string field \"text\"".into()),
        },
        _ => Err("payload must be {\"text\": \"...\"} or a JSON string".into()),
    }
}

/// The most serialized JSON, in bytes, that a conversation's [`context`](Conversation::context)
/// may hold: 256 KiB. A message whose context would take it over is read for its text and its
/// context is dropped, with a warning.
pub const MAX_CONTEXT_BYTES: usize = 256 * 1024;

/// A run's switch to its agent's fallback model: the model the endpoint refused, the one the run
/// continues on, and the turn the refusal came at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSwitch {
    /// The alias the endpoint refused as locked.
    pub from: String,
    /// The alias the run continues on, for the rest of the run.
    pub to: String,
    /// The turn the refused call belonged to ([`Conversation::turns`]).
    pub turn: u32,
}

/// The context key under which a message carries the access tier the person picked for it
/// (`access-tier/v1`): `{"tier": "plan" | "edits" | "auto" | "bypass"}`.
pub const ACCESS_TIER_CONTEXT_KEY: &str = "vymalo.accessTier";

/// The context key under which a message carries the reasoning effort it activated
/// (`reasoning/v1`, ADR 0063): `{"effort": "none" | "minimal" | "low" | "medium" | "high" |
/// "xhigh" | "max"}`. The newest message's value is the run's effort from the next model call;
/// a continuing task and a child run inherit it. A value that is not that shape is ignored here:
/// the front refuses it before anything is written.
pub const REASONING_EFFORT_CONTEXT_KEY: &str = "vymalo.reasoningEffort";

/// The context key under which a message names the model its run is asked of: `{"model":
/// "<alias>"}`, an alias the agent was given a profile for ([`LlmAgentBuilder::model_choices`]); the
/// engine's `Say::model` sets it. It holds for the run until a later message names another. Not a
/// protected key, and ignored by an agent given no choices (ADR 0064, amended 2026-11-23).
///
/// [`LlmAgentBuilder::model_choices`]: crate::LlmAgentBuilder::model_choices
pub const MODEL_CONTEXT_KEY: &str = "vymalo.model";

/// The context key under which a message picks the mode its run works in (`agent-mode/v1`, ADR
/// 0039 decision 3): `{"mode": "<name>"}`, one of the modes the agent's folder declares. It holds
/// for the run until a later message picks another, and a mode only narrows: the tools it does not
/// list are withheld, and the access tier still caps every one it does.
pub const MODE_CONTEXT_KEY: &str = "vymalo.mode";

/// The context key under which a session's round carries the tools its `config` narrows (ADR 0054
/// slice 3): `{"tools": [..], "denyTools": [..]}`, only the members the config sets, and an empty
/// object when it sets neither, so a round never inherits another round's value. Written by
/// `subagent_start` and `subagent_send` (and the A2A front) from the header's clamped config.
///
/// **A second reading, not the truth**: the loop reads the lists from the run's session header
/// (`Conversation::session`), which is committed with the run, and from this key too, holding back
/// a tool when either says so (`read_output` is never held back). The key cannot be the truth: an
/// oversized context is dropped, and a narrowing must not go with it.
///
/// **Not one of [`PROTECTED_CONTEXT_KEYS`]**: a child of the session must not inherit its parent's
/// narrowing, so the key is not copied into a child run
/// ([`ToolCtx::start_child`](crate::ToolCtx::start_child)); it speaks for the round that carries it.
pub const SESSION_TOOLS_CONTEXT_KEY: &str = "vymalo.session.tools";

/// The context key under which a message says **who it was sent for** (`thread-tools/v1`): the
/// thread's addressed agent, `{"caller": "main"}`, or an agent another agent asked, `{"caller":
/// "ask:<n>", ..}`, read from the claims of the grant's token. A run of an asked agent has no person
/// behind it, which is a limit on what it may ask for.
pub const CALLER_CONTEXT_KEY: &str = "vymalo.caller";

/// The context key under which a message carries the person's **interface language**
/// (`locale/v1`, ADR 0069): the BCP 47 tag the client sent with that message, as a string
/// (`"fr-FR"`). It is the language the agent's own words are written in, unless the person writes
/// in another one. A message that names none clears it, so a run never answers in the language of
/// a message that is no longer the newest.
pub const LOCALE_CONTEXT_KEY: &str = "vymalo.locale";

/// The context key under which a message carries **who it was verified to be sent for**
/// (`identity/v1`, ADR 0072): `{"sub": "<pseudonym>", "links"?: {"github": {..}}}`, the facts of the
/// assertion the front checked, never the assertion. The newest message wins, and a message with no
/// valid assertion clears it (`null`), so a run never goes on acting as a person an earlier message
/// named. Protected: a context too large to keep a message's keys neither loses the person nor keeps
/// an earlier one, and a child run starts with its parent's. Not `vymalo.person`, which holds what the
/// person said.
pub const VERIFIED_PERSON_CONTEXT_KEY: &str = "vymalo.verifiedPerson";

/// The context key a session tool writes into every round of a **copy** of its parent (`general`,
/// ADR 0115): `true` means the round never asks the person, in any mode, not even
/// through the run that waits on it ([`ASK_THROUGH_CONTEXT_KEY`]). A declared helper has no such key
/// ([`Conversation::may_ask`]). Protected, so a large context never loses
/// it and a child run keeps it.
pub const CANNOT_ASK_CONTEXT_KEY: &str = "vymalo.cannotAsk";

/// The context key a `subagent_start` that waits writes into the round it starts, when the run that
/// starts it may itself ask the person: the id of that round. A question of the round is then shown
/// on the run that waits on it ([`PendingSession::child_question`]), and the person's answer to that
/// run is handed down. The value names the round, so nothing the round starts, and no later round of
/// its session, may ask by it.
pub const ASK_THROUGH_CONTEXT_KEY: &str = "vymalo.askThrough";

/// The context key under which a message says its client **shows child sessions**
/// (`child-sessions/v1` activated): `true`, written by the A2A front, and cleared by a message that
/// did not activate the extension. It is what lets a session the model starts be one the person
/// sees: a round of an `open` session asks the person only when the header says they see it
/// ([`SessionHeader::visible`](adam_runtime::SessionHeader::visible), ADR 0045 decision 9). Not one
/// of [`PROTECTED_CONTEXT_KEYS`]: a context too large to keep it makes a child unable to ask, which
/// is the safe way to lose it.
pub const CHILD_SESSIONS_CONTEXT_KEY: &str = "vymalo.childSessions";

/// The context keys that must survive a context the run drops: the **limits on the agent** (the
/// access tier the person picked, the mode it works in, who the message was sent for, the reasoning
/// effort it activated, and that nobody answers the run,
/// `adam_runtime::UNATTENDED_CONTEXT_KEY`) and the **interface
/// language** the person is speaking ([`LOCALE_CONTEXT_KEY`]) and **who the person is**
/// ([`VERIFIED_PERSON_CONTEXT_KEY`]). A message always sets them, even
/// when the rest of its context is over [`MAX_CONTEXT_BYTES`] and dropped (otherwise a large
/// catalog next to a `plan` tier would lift the limit, or the agent would answer in a language it
/// picked itself), and a child run starts with the ones its parent has
/// ([`ToolCtx::start_child`](crate::ToolCtx::start_child)). Each value is at most
/// [`MAX_PROTECTED_VALUE_BYTES`]; a larger one is ignored.
pub const PROTECTED_CONTEXT_KEYS: &[&str] = &[
    ACCESS_TIER_CONTEXT_KEY,
    MODE_CONTEXT_KEY,
    CALLER_CONTEXT_KEY,
    REASONING_EFFORT_CONTEXT_KEY,
    LOCALE_CONTEXT_KEY,
    adam_runtime::UNATTENDED_CONTEXT_KEY,
    CANNOT_ASK_CONTEXT_KEY,
    VERIFIED_PERSON_CONTEXT_KEY,
];

/// The context key under which a message says what its renderer offers this turn (A2UI v1.0
/// `a2uiRendererCapabilities`): `{"catalogIds": [...]}`.
pub const RENDERER_OFFER_CONTEXT_KEY: &str = "vymalo.a2ui.renderer";

/// The context key under which a message says what its client reads of a question set beyond the first
/// version of `questions/v1`: `{"optionCode": true}`.
pub const QUESTIONS_OFFER_CONTEXT_KEY: &str = "vymalo.questions";

/// The context keys that speak for **one message only**: a message sets them or, by saying nothing,
/// clears them. When a message's context is over [`MAX_CONTEXT_BYTES`] and dropped, these are
/// **deleted** (neither the earlier value nor the update stays), so a run never acts on what an
/// earlier message offered: a turn whose offer was lost draws nothing.
pub const PER_MESSAGE_CONTEXT_KEYS: &[&str] =
    &[RENDERER_OFFER_CONTEXT_KEY, QUESTIONS_OFFER_CONTEXT_KEY];

/// The most serialized JSON, in bytes, that the value of a [`PROTECTED_CONTEXT_KEYS`] key may hold.
pub const MAX_PROTECTED_VALUE_BYTES: usize = 1024;

/// The context an inbound payload carries: the object under its `"context"` key, or nothing.
pub(crate) fn parse_context(payload: &Value) -> Option<&Map<String, Value>> {
    payload.get("context").and_then(Value::as_object)
}

/// Whether `context` lets the tools of `run` ask the person through the run that waits on it
/// ([`ASK_THROUGH_CONTEXT_KEY`]).
pub(crate) fn asks_through(context: &Map<String, Value>, run: RunId) -> bool {
    context.get(CANNOT_ASK_CONTEXT_KEY) != Some(&Value::Bool(true))
        && context.get(ASK_THROUGH_CONTEXT_KEY).and_then(Value::as_str)
            == Some(run.to_string().as_str())
}

/// A tool call that asked the user a question and waits for the answer.
///
/// One kind of [`PendingWait`], stored in [`Conversation::pending_wait`], so it
/// is visible in the durable run view (`RunView::state`, the head) while the run
/// is parked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingQuestion {
    /// The tool call the answer will be returned for.
    pub call_id: String,
    /// The tool that asked.
    pub tool: String,
    /// The question.
    pub question: String,
    /// The interface that came with it ([`ToolError::NeedsInput::ui`](crate::ToolError::NeedsInput)):
    /// an array of A2UI messages, which the A2A server sends beside the question in the
    /// `input-required` status. Absent from state written before it existed, and not written
    /// while it is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<Value>,
    /// The stream the question's words were sent as ([`RunEvent::TextDelta`](adam_runtime::RunEvent)),
    /// when the question **is** the words the model wrote (an agent that turns a model's reply into a
    /// question to the person, as the coder does with a reply that delivers nothing), so that the A2A
    /// server states them under that stream's id and a client that read the pieces knows this text
    /// for what they were. Absent from state written before it existed, and not written while it is
    /// `None`; a tool's own question (`questions`) has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
}

/// A tool call a `before_tool` hook asked a person to approve (ADR 0050, decision 12, slice H8).
///
/// Stored in [`Conversation::approval`] beside the [`PendingQuestion`] the run parks on, which is
/// the question the person reads and answers through the path every question takes. While it is
/// not [`approved`](Self::approved) the run waits; a yes sets it, and the next call of the loop runs
/// the call in the journaled step `tool:<call id>:approved` with [`arguments`](Self::arguments),
/// exactly once; a no answers the call with the person's words and clears it. The step that asked is
/// recorded, so the hooks are never asked again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    /// The call that waits.
    pub call_id: String,
    /// Its tool.
    pub tool: String,
    /// What the hook asked, in its own words.
    pub question: String,
    /// The arguments the call runs with when approved: the model's, as the hooks before the ask
    /// left them (the step `tool:<call id>` recorded them).
    pub arguments: Value,
    /// The person said yes: the call runs at the next turn of the loop.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approved: bool,
    /// What a client that answers by the call's id is shown (`approvals/v1`). `None` when the call
    /// can only be asked about in words, and in state written before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<crate::ApprovalShown>,
    /// When the call is refused if nobody has answered
    /// ([`LlmAgentBuilder::approval_limit`](crate::LlmAgentBuilder::approval_limit)). `None`: the run
    /// waits as long as it takes, and state written before it existed does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
}

/// A tool call that waits for a child run to finish.
///
/// One kind of [`PendingWait`]. The run is parked with a timer, and the call is
/// answered by the child's `adam.run.finished` message, or, when the timer fires
/// first, by reading the child.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingRun {
    /// The tool call the child's result will be returned for.
    pub call_id: String,
    /// The tool that started the child.
    pub tool: String,
    /// The child run.
    pub run: RunId,
    /// The model wait the child had when this run last looked (ADR 0067 decision 5), copied
    /// from the child's head: `Some` while the child is parked on the model. The run waits on an
    /// until-woken child with **no timer**, as it waits on a question, and keeps its 60 s look at
    /// a timer park. Cleared when the run forwards a resume to the child, and rewritten at the
    /// next look. In the head, so a front reads it at `/pending_wait/model_wait`; absent from
    /// state written before it existed, and not written while `None`.
    ///
    /// **Breaking:** a new public field of a struct that is not `#[non_exhaustive]`: a
    /// `PendingRun` built with a struct literal outside the workspace names it.
    #[serde(
        default,
        deserialize_with = "crate::model_wait::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub model_wait: Option<crate::ModelWait>,
}

/// A tool call that waits for a task on another system to finish.
///
/// One kind of [`PendingWait`]. The run is parked with a timer; each time the timer fires the
/// agent asks the tool that made the call how the task stands
/// ([`Tool::poll_remote`](crate::Tool::poll_remote)) as a journaled step, until it has an answer
/// or `deadline` has passed. See [`ToolError::AwaitRemote`](crate::ToolError::AwaitRemote).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingRemote {
    /// The tool call the task's outcome will be returned for.
    pub call_id: String,
    /// The tool that started the task, and that is asked how it stands.
    pub tool: String,
    /// The tool's own name for the task (for an A2A agent, the remote task id). The agent does
    /// not read it.
    pub task: String,
    /// When the agent gives up waiting and answers the call with an error result, if the tool
    /// asked for a limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<Timestamp>,
}

/// A tool call that waits for the round of a child session to end (ADR 0045).
///
/// One kind of [`PendingWait`]. The run is parked with a timer. The round's end tells the run
/// ([`CHILD_REPORTED_KIND`](adam_runtime::CHILD_REPORTED_KIND)), which only wakes it: what it
/// does next is ask the tool that made the call how the session stands
/// ([`Tool::poll_remote`](crate::Tool::poll_remote), with the session id as the `task`), in a
/// journaled step `poll:<call id>`, until the tool answers with the report. The timer is the
/// guarantee, as for a child run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingSession {
    /// The tool call the report will be returned for.
    pub call_id: String,
    /// The tool that waits (`subagent_read`), and that is asked how the session stands.
    pub tool: String,
    /// The session: the run id of its first round.
    pub session: RunId,
    /// The model wait of round 1 when this run last looked, for a `subagent_start` that waits
    /// (ADR 0067 decision 5, as [`PendingRun::model_wait`]; ADR 0089 slice C4): `Some` while the
    /// round is parked on the model. The run waits on an until-woken round with **no timer**, and
    /// forwards a resume to it. In the head at `/pending_wait/model_wait`; absent from state
    /// written before it existed, and not written while `None`. A read that waits keeps none.
    ///
    /// **Breaking:** a new public field of a struct that is not `#[non_exhaustive]`: a
    /// `PendingSession` built with a struct literal outside the workspace names it.
    #[serde(
        default,
        deserialize_with = "crate::model_wait::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub model_wait: Option<crate::ModelWait>,
    /// The question round 1 waits on, for a `subagent_start` that waits
    /// ([`ASK_THROUGH_CONTEXT_KEY`]): `Some` while the round is parked on it. This run then waits
    /// with **no timer** and shows the question as its own; the next message a person sends it goes
    /// down to the round. In the head at `/pending_wait/child_question`; absent from state written
    /// before it existed, and not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_question: Option<ChildQuestion>,
}

/// The question of a child that asks the person through the run that waits on it: what a front shows
/// of a [`PendingQuestion`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChildQuestion {
    /// The question.
    pub question: String,
    /// The interface that came with it ([`PendingQuestion::ui`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<Value>,
}

/// What a parked run is waiting for, so that one result can complete the call
/// that owes it.
///
/// Serialized without a tag, by its fields: `{call_id, tool, question}` for a
/// [`Question`](Self::Question) (the shape the field had when it could only hold
/// a question), `{call_id, tool, run}` for a [`Run`](Self::Run) and
/// `{call_id, tool, task}` for a [`Remote`](Self::Remote) and `{call_id, tool, session}` for a
/// [`Session`](Self::Session).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PendingWait {
    /// The tool started a child run; its outcome is the tool result.
    Run(PendingRun),
    /// The tool needs the user's answer; the next message is the tool result.
    Question(PendingQuestion),
    /// The tool started a task on another system; polling it gives the tool result.
    Remote(PendingRemote),
    /// The tool waits for the round of a child session to end; its report is the tool result.
    Session(PendingSession),
}

impl PendingWait {
    /// The tool call the wait is for.
    pub fn call_id(&self) -> &str {
        match self {
            Self::Run(w) => &w.call_id,
            Self::Question(w) => &w.call_id,
            Self::Remote(w) => &w.call_id,
            Self::Session(w) => &w.call_id,
        }
    }
}

/// Name and media type of an artifact a tool produced (the content itself
/// lives in `RunView::artifacts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactRef {
    /// The id the artifact is kept under, if it has one ([`Artifact::id`](adam_runtime::Artifact::id)):
    /// a later artifact with the same id replaces this one in the list. Absent from state written
    /// before ids existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Artifact name.
    pub name: String,
    /// Media type, if known.
    pub mime_type: Option<String>,
    /// The size of the file, for a file artifact; absent for any other. The loop adds these up to
    /// keep the files of one run within [`MAX_RUN_FILE_BYTES`](adam_runtime::MAX_RUN_FILE_BYTES).
    /// Absent from state written before files existed, and not written for a JSON artifact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// Which [`Limits`](crate::Limits) bound a run reached. Serialised as the bound's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitKind {
    /// `max_turns`.
    MaxTurns,
    /// `max_tool_calls`.
    MaxToolCalls,
    /// The model called the same tool, with the same arguments and the same result before, over
    /// and over (`doom_loop`): the third call in a row was refused twice.
    RepeatedCall,
    /// The session spent its `token_budget` (ADR 0054, decision 6): the next model call was its
    /// closing turn.
    TokenBudget,
}

impl LimitKind {
    /// The bound's name, as the output's `limit` says it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MaxTurns => "max_turns",
            Self::MaxToolCalls => "max_tool_calls",
            Self::RepeatedCall => "repeated_call",
            Self::TokenBudget => "token_budget",
        }
    }
}

/// The last tool call of a run and how often in a row it has given the same answer: what the
/// `doom_loop` rule reads. Both fields are hashes (the call's tool name and canonical arguments,
/// and the result's content and error flag), so the state holds no copy of either.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repeats {
    /// Hash of the tool name and the canonical arguments.
    pub key: String,
    /// Hash of the result's content and `is_error`.
    pub answer: String,
    /// How many calls in a row had this key and this answer.
    pub count: u32,
    /// How many times the call has been refused since.
    #[serde(default)]
    pub refused: u32,
    /// How many calls in a row with this key ended in an error result, whatever the error said.
    #[serde(default)]
    pub failing: u32,
    /// The repeat key ([`ToolOutput::repeat_key`](crate::ToolOutput::repeat_key)) of the last call, when
    /// it carried one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marked_with: Option<String>,
    /// How many calls in a row with this key carried that same repeat key.
    #[serde(default)]
    pub marked: u32,
}

/// One group of tools a run has loaded, as the loader that loaded it recorded it.
///
/// A **loader** is an own tool of the agent named `load__group__<name>`:
/// its call returns the whole list of what the run has loaded, with its own entry added, and the
/// loop makes that the run's durable list ([`Conversation::loaded`]) in the same commit as the
/// result. The tools arrive on the next request, appended after every other tool of it (ADR 0044,
/// decision 1 and ADR 0066).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loaded {
    /// The loader's tool name, as the call that loaded it named it: `load__group__bash`.
    pub loader: String,
    /// The tools it made available, in the order the request offers them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// The group's note, in one line, at most [`MAX_LOADED_NOTE_BYTES`]: what its tools are for.
    /// A compaction copies it into its marker, so it is text a reader of the conversation keeps.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The note is an MCP **server's own words** (a `when` server's instructions), not the agent's:
    /// the compaction's recap labels it so a reader does not take third-party text for the loop's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub note_is_server: bool,
}

/// A loader the run may still call: its name, and the tools a call would make available.
///
/// Recorded in [`Conversation::loaders`] on the run's first turn, so a compaction's marker can say
/// what is still there to load without asking the live sources (ADR 0066, decision 6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loader {
    /// The loader's tool name: `load__group__bash`.
    pub name: String,
    /// The tools a call would make available, in the order the request would offer them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<String>,
    /// The group's one-line note, so a seeded resume fills the recap's note too (a loader that
    /// does not say leaves it empty).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The note is the MCP server's own words.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub note_is_server: bool,
}

/// The most bytes a [`Loaded::note`] holds: one line of the marker a compaction writes.
pub const MAX_LOADED_NOTE_BYTES: usize = 200;

/// `note` as a [`Loaded`] keeps it: one line (a line break or a Unicode line separator could forge
/// a line of a compaction's marker), at most [`MAX_LOADED_NOTE_BYTES`] bytes, ending with an
/// ellipsis when it was cut. `adam-assembly`'s groups use it, and the loop applies it to a note a
/// custom loader wrote.
pub fn loaded_note(note: &str) -> String {
    let flat: String = note
        .chars()
        .map(|c| {
            if matches!(
                c,
                '\n' | '\r' | '\u{0085}' | '\u{000B}' | '\u{2028}' | '\u{2029}'
            ) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let flat = flat.trim();
    if flat.len() <= MAX_LOADED_NOTE_BYTES {
        return flat.to_owned();
    }
    let mut end = MAX_LOADED_NOTE_BYTES.saturating_sub('…'.len_utf8());
    while !flat.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", flat[..end].trim_end())
}

/// A [`Limits`](crate::Limits) bound a run reached.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LimitHit {
    /// The bound.
    pub limit: LimitKind,
    /// The closing turn has answered.
    pub answered: bool,
    /// The output the closing answer ended the run with, kept so that a run reopened with no new
    /// message ends with exactly it again. Cleared when a message makes another closing turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Value>,
}

/// The system prompt a run fixed at its first model call, and the words in force after it (ADR
/// 0097, slice W3b). The text is what every request of the run sends as `system`; the words that
/// came later are in the history as [`Message::WordsAdded`], and `words` says which are in force,
/// so a later call records only what changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixedSystem {
    /// The system prompt, byte for byte: the agent's own text, then the words the sources gave at
    /// the first call, each part set apart by a blank line.
    pub text: String,
    /// How many bytes of [`text`](Self::text) are the agent's own text (the folder's instructions,
    /// the skills section, the tail, the session's instructions). A call whose own text is no
    /// longer these bytes (another session configuration) fixes the prompt anew, once.
    pub base_len: usize,
    /// The parts of words in force after the last [`Message::WordsAdded`] (or the first call): what
    /// the sources say now is compared with them, and only the difference is recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
}

impl FixedSystem {
    /// The prompt of a first call: `base`, then `words`, each part set apart by a blank line.
    pub fn first(base: Option<&str>, words: Vec<String>) -> Self {
        let base = base.filter(|b| !b.trim().is_empty()).unwrap_or_default();
        Self {
            text: Self::compose(base, &words),
            base_len: base.len(),
            words,
        }
    }

    fn compose(base: &str, words: &[String]) -> String {
        let mut text = base.to_owned();
        for part in words {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(part);
        }
        text
    }

    /// The agent's own text of the prompt.
    pub fn base(&self) -> &str {
        self.text.get(..self.base_len).unwrap_or_default()
    }

    /// Whether `base` is the agent's own text this prompt was made from.
    pub fn is_of(&self, base: Option<&str>) -> bool {
        self.base() == base.filter(|b| !b.trim().is_empty()).unwrap_or_default()
    }

    /// The prompt as a request sends it: `None` when it is empty.
    pub fn sent(&self) -> Option<String> {
        (!self.text.is_empty()).then(|| self.text.clone())
    }

    /// Say the words in force in the text again: the text is rebuilt from the agent's own text and
    /// the words in force. Called at a compaction, which rewrites the prefix anyway.
    fn fold(&mut self) {
        self.text = Self::compose(self.base(), &self.words);
    }
}

/// The state of an [`LlmAgent`](crate::LlmAgent) run: the persisted history
/// plus the bookkeeping the loop needs to resume from any commit.
///
/// It is the run's durable record: `Runtime::state(run)` deserializes into
/// it. `Runtime::view(run).state` is its **head** (ADR 0055), the same shape
/// with `messages` empty. Every field has a serde default, so state written by
/// an older version still loads.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Conversation {
    /// The history, oldest first. Nothing is removed from it while the run goes on, but **old tool
    /// outputs are shortened in it** once the history goes over
    /// [`Limits::max_history_tokens`](crate::Limits): down to three quarters of the budget, oldest
    /// first, each keeping its head and a marker ([`TRUNCATION_MARKER_PREFIX`](crate::TRUNCATION_MARKER_PREFIX)),
    /// the turn recorded in [`shortenings`](Self::shortenings). So the history is what the model
    /// is sent (a request is this, then at most the closing turn), and each request starts with the
    /// one before; the journal still holds the original outputs of the steps that ran the tools.
    /// A run that continues another starts from a bounded copy of the earlier history instead
    /// ([`Conversation::continued`]: old tool outputs shortened, and as a last resort old turns left
    /// out).
    /// Shared behind an `Arc` so that a model request carries this history without copying it: the
    /// request clones the `Arc`, and a turn that appends copies once (`Arc::make_mut`), which is the
    /// only copy left. It reads as a slice through `Deref` and serializes as a `Vec` (the wire shape
    /// did not change).
    #[serde(default)]
    pub messages: Arc<Vec<Message>>,
    /// The turns (the value of [`turns`](Self::turns) when the model was asked) at whose request the
    /// history was shortened ([`messages`](Self::messages)): the only requests of a run that do not
    /// start with the one before. Absent from state written before it existed, and not written
    /// while empty, so a run that never shortens writes the bytes it always did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shortenings: Vec<u32>,
    /// **The legacy field of the MCP servers a run loaded**: before ADR 0066 a server whose `when`
    /// the task did not match was loaded by a call to `use_server`, and its name was kept here. The
    /// live set is [`loaded`](Self::loaded); this field is read only to seed it.
    ///
    /// **Decoded, never written** since ADR 0066: `use_server` folded into the group loaders, and
    /// the loaded set is [`loaded`](Self::loaded). State written before it still reads; any turn
    /// that finds [`loaded`](Self::loaded) empty seeds it from here, and a continuation carries the
    /// field so its first turn can.
    #[serde(default, skip_serializing)]
    pub loaded_servers: Vec<String>,
    /// The groups and tools the run has loaded **during itself**, in the order it loaded them: one
    /// entry per loader, with the tools the load made available and the group's one-line note. The
    /// loop applies the whole list a loader returns ([`ToolOutput::loaded`](crate::ToolOutput::loaded))
    /// in the same commit as its result, so a resumed run builds the same request, byte for byte
    /// (ADR 0066, decision 5). A load appends its tools after every other tool of the request, never
    /// inserts one, and the turns where the array grew are [`tools_appended`](Self::tools_appended).
    /// A run that continues this one carries the list. Absent from state written before it existed,
    /// and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loaded: Vec<Loaded>,
    /// The loaders the agent still offered on the run's **first turn**, recomputed there so a dev
    /// reload's new catalogue replaces a stale one: what a compaction's marker says is still there
    /// to load, without asking the live sources. A loader the run loaded is taken out of the
    /// marker's "available" lines ([`loaded`](Self::loaded)). Absent from state written before it
    /// existed, and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loaders: Vec<Loader>,
    /// The loaded tools the run no longer holds: a member its group shrank out of, or a
    /// **task-loaded** member the access tier hid (that one is permanent for the run, because it
    /// would otherwise appear later at its registration position). An **explicit** load's
    /// tier-hidden member is **not** here: the tier is per message, and its loader appends it again.
    /// The turn transition journals the difference, so a replay decides the same; a compaction
    /// leaves them out of its recap, and a call to one is refused. Absent from state written before
    /// it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_tools: Vec<String>,
    /// How many custom events this transition's calls have emitted (ADR 0050, decision 6): one
    /// counter for all of them. Not part of the record: it is skipped when serialized, new on every
    /// load, and ignored by `==`.
    #[serde(skip)]
    #[doc(hidden)]
    pub event_budget: crate::events::TransitionBudget,
    /// The loaded tools the last request carried, so a load records a growth once: the first
    /// request that carries its tools, not every request after. Not carried by a continuation
    /// (its first request has no request before it). Absent from state written before it existed,
    /// and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub carried_tools: Vec<String>,
    /// The turns (the value of [`turns`](Self::turns) when the model was asked) at whose request the
    /// tools array grew by a group the run loaded ([`loaded`](Self::loaded)): the
    /// only requests whose head (`system` and `tools`) is not the one before, beside
    /// [`shortenings`](Self::shortenings) and [`compactions`](Self::compactions), and the only ones
    /// where it may grow (by a suffix). A run that never loads a server records none. Absent from
    /// state written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools_appended: Vec<u32>,
    /// The tools array of the run, **decided at its first model call and never edited after**
    /// (ADR 0097, decision 4): every request of the run sends these tools, in this order, byte
    /// for byte. What the run was given later is not here but in the history, as
    /// [`Message::ToolsAdded`] where it happened ([`added_tools`](Self::added_tools)); a
    /// compaction folds those back into this list (`fold_added_tools`).
    /// A tool the access tier or a mode restricts is **in** it: the restriction is the call's
    /// refusal and the request's allowed set, not an edit. Empty before the first call, and in
    /// state written before it existed (the run's next call then fixes it, once). A run that
    /// continues this one carries it. Stored with each `parameters` as JSON text
    /// ([`adam_model::stored_tools`]): PostgreSQL keeps state as `jsonb`, which re-orders keys.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        with = "adam_model::stored_tools"
    )]
    pub fixed_tools: Vec<ToolSpec>,
    /// The system prompt of the run, **decided at its first model call and never edited after**
    /// (ADR 0097, slice W3b): every request of the run sends [`FixedSystem::text`], byte for byte.
    /// The words a group the run loads or a mode a message picks adds later are in the history,
    /// as [`Message::WordsAdded`] where they came; a compaction folds them back into the text.
    /// `None` before the first call and in state written before it existed (the run's next call
    /// then fixes it, once). A run that continues this one carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_system: Option<FixedSystem>,
    /// Model calls made so far.
    #[serde(default)]
    pub turns: u32,
    /// Tool calls requested by the model so far.
    #[serde(default)]
    pub tool_calls: u32,
    /// Token usage summed over this run's own model calls (not its children's: see
    /// [`usage_totals`](Self::usage_totals)).
    #[serde(default)]
    pub usage: Usage,
    /// The tokens of the session this run is a round of, so far (ADR 0054, decision 6): the
    /// earlier rounds', carried by the header ([`SessionHeader::spent`](adam_runtime::SessionHeader)),
    /// plus this round's own model calls, input and output as `usage/v1` counts them. The loop
    /// writes it into the header at every commit, so the runtime's listing reads it from the
    /// round's record, and a send refuses a session that spent its budget without another store
    /// read. `0` for a run that is no round of a session, and what state written before it existed
    /// reads; not written while `0`.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub spent: u64,
    /// The tokens of every model call of the task, one entry per provider and model: this run's own
    /// calls and, once each child run has answered, the children's (theirs, and their own children's).
    /// What the A2A server writes on the task as the `usage/v1` totals when it ends or waits. Absent
    /// from state written before it existed, and not written while empty; a run that continues
    /// another starts with none (a new task).
    #[serde(default, skip_serializing_if = "UsageTotals::is_empty")]
    pub usage_totals: UsageTotals,
    /// The time the commands of the task ran in a sandbox (a run pod), one entry per shape of sandbox,
    /// and the environment they ran in: what the tools reported ([`ToolCtx::report_sandbox`](crate::ToolCtx::report_sandbox))
    /// in the calls of this run and, once each child run has answered, the children's. What the A2A
    /// server writes on the task as the `sandbox` member of the `usage/v1` totals when it ends or waits
    /// (ADR 0043). Absent from state written before it existed, and not written while empty; a run
    /// that continues another starts with none (a new task).
    #[serde(default, skip_serializing_if = "SandboxUsage::is_empty")]
    pub sandbox_usage: SandboxUsage,
    /// How many times this run's history was shortened ([`shortenings`](Self::shortenings)) and the
    /// characters that took out of it: what the A2A server writes on the task as the `shortenings`
    /// member of the `usage/v1` totals when it ends or waits (ADR 0090), so a deployment sees what
    /// moved the cached prompt prefix. This run's own history only, never a child's. Absent from
    /// state written before it existed, and not written while empty, so a run that never shortens
    /// writes the bytes it always did; a run that continues another starts with none.
    #[serde(default, skip_serializing_if = "ShorteningUsage::is_empty")]
    pub shortening_usage: ShorteningUsage,
    /// The links the tools gave in the turns a compaction removed, so that an answer written after it
    /// can still name its sources ([`OUTPUT_SOURCES`](adam_runtime::OUTPUT_SOURCES)): the newest 200, at most
    /// 64 KiB. Absent from state written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seen_links: Vec<crate::Source>,
    /// The long outputs this run keeps in its own state, by output id, for
    /// [`read_output`](crate::ReadOutput): what a tool handed back in
    /// [`ToolOutput::kept`](crate::ToolOutput::kept) when its agent has no
    /// [`KeptStore`](crate::KeptStore) (an agent that is only a folder). At most
    /// [`MAX_RUN_KEPT_BYTES`](crate::MAX_RUN_KEPT_BYTES) in all. Absent from state written before it
    /// existed, and not written while empty; a run that continues another starts with none (its
    /// history names outputs of the run before, which are not kept for it).
    ///
    /// Shared behind an `Arc` (the calls of a turn read it without a copy; a write makes the one
    /// copy when something still holds the old). **One write of the state can cost up to
    /// [`MAX_RUN_KEPT_BYTES`](crate::MAX_RUN_KEPT_BYTES) (4 MiB) beside the history**, and the step
    /// of the call that kept a text journals it once more (in its result).
    #[serde(default, skip_serializing_if = "is_empty_map")]
    pub kept_outputs: Arc<BTreeMap<String, String>>,
    /// The bytes of the images this run's history names, by SHA-256, **when the agent has no
    /// [`ImageStore`](crate::ImageStore)** (an agent that is only a folder): base64, and counted
    /// with [`kept_outputs`](Self::kept_outputs) against [`MAX_RUN_KEPT_BYTES`](crate::MAX_RUN_KEPT_BYTES),
    /// so the worst-case state is what it was. An agent with a store has none here: the state holds
    /// references only. A run that continues another carries the ones its carried history still
    /// names. Absent from state written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "is_empty_images")]
    pub images: Arc<BTreeMap<String, StateImage>>,
    /// The images of the message that started the run, until the first step admits them (the start
    /// of a run is synchronous and cannot keep a file). At most
    /// [`MAX_INBOUND_IMAGES`](crate::MAX_INBOUND_IMAGES) and
    /// [`MAX_INBOUND_IMAGE_BYTES`](crate::MAX_INBOUND_IMAGE_BYTES), once, in one state. Absent from
    /// state written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_images: Vec<InboundImage>,
    /// The SHA-256 of the images that a model request carried and the provider took: the ones the
    /// history names and that a refusal of a later request is therefore not blamed on. Absent from
    /// state written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub sent_images: std::collections::BTreeSet<String>,
    /// The bytes of images that the tool steps of this run journaled, for an agent with no image
    /// store. Never freed: what was journaled stays journaled. Bounded by
    /// [`MAX_RUN_JOURNALED_IMAGE_BYTES`](crate::MAX_RUN_JOURNALED_IMAGE_BYTES). Absent from state
    /// written before it existed, and not written while 0.
    #[serde(default, skip_serializing_if = "is_zero_bytes")]
    pub journaled_image_bytes: usize,
    /// Calls of the last assistant message that have no result yet, in order.
    /// Only non-empty while a step is in flight or the run is parked on
    /// [`pending_wait`](Self::pending_wait).
    #[serde(default)]
    pub pending_calls: Vec<ToolCall>,
    /// The ids of the calls in [`pending_calls`](Self::pending_calls) whose model set
    /// `after_previous: true`: each starts when every call before it has finished. The argument itself
    /// is taken out of the pending call (ADR 0049).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ordered_calls: Vec<String>,
    /// Set while the run is parked waiting for the user's answer or for a child
    /// run. Before child runs existed this field was `pending_question` and held
    /// only a question; state stored under that name still loads.
    #[serde(default, alias = "pending_question")]
    pub pending_wait: Option<PendingWait>,
    /// Set while the run is parked on the model (ADR 0067 decision 4): the model call the endpoint
    /// refused (or could not reach) is made again when the run wakes, from the conversation as it
    /// was before it. Beside [`pending_wait`](Self::pending_wait), not one of its kinds: it is tied
    /// to no tool call. Cleared by the next call that is answered. In the head, so a front reads
    /// it at `/model_wait`. Not carried to a later task; absent from state written before it
    /// existed, and not written while `None`.
    ///
    ///
    /// A wait this build cannot read (a kind of park a later build added) reads as `None`, and the
    /// rest of the state still loads.
    ///
    /// **Breaking:** a new public field of a struct that is not `#[non_exhaustive]`: a
    /// `Conversation` built with a struct literal outside the workspace needs it (or
    /// `..Default::default()`).
    #[serde(
        default,
        deserialize_with = "crate::model_wait::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub model_wait: Option<crate::ModelWait>,
    /// Set while the run is parked on a provider's job: the model call of this turn was submitted
    /// as one ([`ModelJobs`](adam_model::ModelJobs), ADR 0098 slice D3) and the run polls it when
    /// it wakes, never submitting it again. In the head, so a front reads it at `/model_job` and
    /// a cancel finds the job to cancel. Cleared by the call's answer; absent from state written
    /// before it existed, and not written while `None`. A job this build cannot read reads as none.
    ///
    /// **Breaking:** a new public field of a struct that is not `#[non_exhaustive]`: a
    /// `Conversation` built with a struct literal outside the workspace needs it (or
    /// `..Default::default()`).
    #[serde(
        default,
        deserialize_with = "crate::model_job::lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub model_job: Option<crate::ModelJob>,
    /// User messages that arrived while tool results were still owed. They are
    /// appended once the last owed result is in (a user message between an
    /// assistant tool call and its result would break the protocol).
    #[serde(default)]
    pub deferred: Vec<Message>,
    /// Artifacts produced so far, summarised in the final output.
    #[serde(default)]
    pub artifacts: Vec<ArtifactRef>,
    /// The words a tool announced as the run's answer ([`ToolOutput::announcing`](crate::ToolOutput::announcing)):
    /// the last announcement of the turn in progress, which is the `text` of the run's output when it
    /// finishes. A new message that reaches the run ends the turn and clears it. Absent from state
    /// written before it existed, and not written while it is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announced: Option<String>,
    /// The announcement is also the end of the turn
    /// ([`ToolOutput::final_answer`](crate::ToolOutput::final_answer)): when the calls owed are
    /// answered the run finishes with [`announced`](Self::announced) and calls no model. Cleared
    /// with it. Absent from state written before it existed, and not written while `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub announced_final: bool,
    /// How many times a `run.ending` hook has kept this run going (ADR 0050, decision 10), against
    /// the deployment's cap. Absent from state written before it existed, and not written at `0`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub end_continuations: u32,
    /// The call a hook asked a person to approve, while the run waits for the answer or has it and
    /// has not yet run the call (ADR 0050, slice H8). Absent from state written before it existed,
    /// and not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
    /// The ids of the calls this run asked an approval for, oldest first. An id asked about twice is
    /// put to the person in words the second time, so a late answer to the first never decides the
    /// second. Absent from state written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approvals_asked: Vec<String>,
    /// The plan of the conversation ([`Plan`]): written by a tool with
    /// [`ToolOutput::with_plan`](crate::ToolOutput::with_plan), applied only from a result that is not
    /// an error, and carried into a run that continues this one. It is never put in the system
    /// prompt, and no earlier message is rewritten with it. Absent from state written before it
    /// existed, and not written while it is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Plan>,
    /// Turns in a row that stopped at the output limit with reasoning only (no words, no call): the
    /// loop continues them and fails the run past [`MAX_THINKING_CUTS`](crate::MAX_THINKING_CUTS).
    /// Absent from state written before it existed, and not written while `0`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub thinking_cuts: u32,
    /// How many corrective turns the round's final answer has been given because it did not match
    /// the session's `report_schema` (ADR 0054, slice 9): two at most, counted in `max_turns`, then
    /// the round fails. Reset when a message reaches the run. Absent from state written before it
    /// existed, and not written while `0`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub report_corrections: u32,
    /// The latest model turn stopped at the output limit (`FinishReason::Length`): a call of it whose
    /// arguments are not JSON is most likely cut off, and its error says so. Absent from state
    /// written before it existed, and not written while `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub output_cut: bool,
    /// The limit this run hit, once it has: the next model call is the closing turn (no tool may be
    /// called), and once that has answered the run finishes with the answer marked limited. Absent
    /// from state written before it existed, and not written while `None`; a run that continues
    /// another starts without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<LimitHit>,
    /// The last call that ran and how often in a row it gave the same answer (`doom_loop`).
    /// Absent from state written before it existed, and not written while `None`; a call that waits
    /// (a question, a child run) and a run that continues another leave it `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeats: Option<Repeats>,
    /// What the tool sources said about the tools they offered on the latest model turn
    /// ([`ToolNote`](crate::ToolNote)): which calls the system behind a source reports as steps itself
    /// (the agent reports none) and how long a call may run. It is the notes of **that turn's
    /// listing only**, replaced at every model call, because the calls to make are the ones that turn
    /// asked for; recorded with the model's answer, so a replay, another worker and a restart read the
    /// same notes without listing again. Absent from state written before it existed (every call then
    /// has a step of the agent's own, as it had), and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_notes: Vec<ToolNote>,
    /// The run whose conversation this one carries on, for a run started with
    /// `Runtime::start_with_id_continuing` (see [`Conversation::continued`]); `None` for a run that
    /// began from nothing. Only for whoever reads the durable state: the loop never looks at it.
    /// Absent from state written before it existed, and not written while it is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continued_from: Option<RunId>,
    /// How many turns of earlier conversation were left out to keep a continued run's carried
    /// history within [`MAX_CARRIED_BYTES`], summed over every continuation in the chain. While it
    /// is not zero the **second text part of the first user message** is a marker that says so
    /// (it starts with [`OMITTED_MARKER_PREFIX`]); this count, and not the text, is what says the
    /// part is a marker. Absent from state written before it existed, and not written while it is
    /// zero.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted_turns: u32,
    /// What the caller has said about itself, key by key: the objects under `"context"` of the
    /// inbound payloads the run has read (the start message and every later one), merged in the
    /// order they arrived. A key a message sets replaces the one before; a key set to `null`
    /// deletes it. Tools read it with [`ToolCtx::context`](crate::ToolCtx::context).
    ///
    /// The A2A server fills it from the extensions a message carries (the screen's UI catalog,
    /// the endpoint for the thread's tools): see `adam-a2a-runtime`. It is part of the durable
    /// state, so it survives a restart and a change of worker, and a run that continues another
    /// starts with the context of the run before ([`Conversation::continued`]).
    ///
    /// It is bounded: a message whose context would take the total over [`MAX_CONTEXT_BYTES`]
    /// has its context dropped, with a warning. An entry that is an object with an `expiresAt`
    /// (RFC 3339) is **removed once that time has passed**, the next time the run steps
    /// ([`drop_expired_context`](Self::drop_expired_context)): a credential does not outlive its
    /// expiry in the store. Absent from state written before it existed, and not written while it
    /// is empty.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub context: Map<String, Value>,
    /// The run this one works for, when it is a child run: the top of its parent chain, put in its
    /// first message by the tool that started it ([`ToolCtx::start_child`](crate::ToolCtx::start_child)).
    /// `None` for a run that is nobody's child. Tools read it as
    /// [`ToolCtx::root_run_id`](crate::ToolCtx::root_run_id). Part of the durable state, so it
    /// survives a restart and a change of worker; a run that continues another does not inherit it.
    /// Absent from state written before it existed, and not written while it is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_run: Option<RunId>,
    /// The run this run's model calls name ([`ModelRequest::run`](adam_model::ModelRequest::run),
    /// ADR 0067), when the run that started it said one: the run its parent's calls name, put in
    /// its first message by in-process code only. `None` for a run nobody started that way; its
    /// calls then name its session's root, else [`root_run`](Self::root_run), else itself. Absent
    /// from state written before it existed, and not written while it is `None`; a run that
    /// continues another does not inherit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_run: Option<RunId>,
    /// The person's envelope and its binding, which every model call of this run carries
    /// ([`ModelRequest::prompt_statement`](adam_model::ModelRequest::prompt_statement), ADR 0104):
    /// set by the message the run starts with, **replaced** by a later message of the task that
    /// brings new ones and **kept** by one that brings none. A child run and a session's round start
    /// with their parent's. Not in [`context`](Self::context), so no tool reads it; its `Debug`
    /// holds no value. Part of the durable state, so a restart or another worker sends the same; a
    /// run that continues another (a later task) does not inherit it. Absent from state written
    /// before it existed, and not written while it is `None`. State written with the first shape
    /// (a `statement` member, ADR 0077) reads as absent: a gateway that requires a pair then refuses
    /// the call (`prompt_signature_required`) and the run fails.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_prompt_statement"
    )]
    pub prompt_statement: Option<adam_model::PromptStatement>,
    /// The step of the [`root_run`](Self::root_run) this child run works under: the root's call that
    /// started the child (`tool:<call id>`), put in the child's first message by the tool that started it
    /// and handed down to the child's own children. The report of each of this run's model calls
    /// names it, so the task's client counts a subagent's tokens apart. `None` for a run that is
    /// nobody's child. Absent from state written before it existed, and not written while it is
    /// `None`; a run that continues another does not inherit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_step: Option<String>,
    /// What this round says about its session, when it is a round of one (ADR 0045): the header the
    /// parent's `subagent_start` put in the round's first message, carried into every later round.
    /// **The truth about a session is its latest round's header.** Absent from state written before
    /// it existed, and not written while it is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionHeader>,
    /// The config **this round** runs with, when an edit changed it after the round started
    /// (ADR 0054, decision 11): the header's config with the edit's *next model call* options
    /// applied and the *next round* ones still the round's own, which the header holds as pending.
    /// `None` when the round read no edit, and what state written before it existed reads: the
    /// round then runs with [`session`](Self::session)'s config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round_config: Option<adam_runtime::SessionConfig>,
    /// The call ids of the `subagent_start` and `subagent_send` calls of **this task** whose round's
    /// tokens are not yet in [`usage_totals`](Self::usage_totals) (ADR 0045): the round of a call
    /// is `child_run_id(run, call id)`, so a replay names the same ones. A round is counted once,
    /// when the report of it is read or, at the latest, when the run ends, in a journaled step
    /// `usage:<call id>`, and then leaves this list: a report read twice, or never, counts once.
    /// A call that started no round (a refusal, a steer) names a run that does not exist and leaves
    /// the list uncounted. Not carried to a later task, which counts afresh. Absent from state
    /// written before it existed, and not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rounds_started: Vec<String>,
    /// The ids (`Inbound::id`, an A2A `messageId`) of the messages the run has read after its first,
    /// and of the resumes it has read (the forwarded resume's id, ADR 0067 decision 5), the last
    /// [`MAX_READ_IDS`] of them, oldest first: a message that arrives again with one of them (the
    /// same one sent twice, as the orchestration layer does after a lost lease) is not read a second
    /// time, whether it is still in the inbox or was read transitions ago, and a copy of a resume is
    /// no wake. The window is shared by both: a burst of resumes can evict an old message id, which
    /// fails open (the old message, delivered again, is read once more, never lost), and an evicted
    /// resume id makes the copy a kept resume, so it costs one extra call (and its step). Part of
    /// the durable state, so another worker and
    /// a restart keep it. Absent from state written before it existed, and not written while empty;
    /// a run that continues another starts with none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read_ids: Vec<String>,
    /// Whether the message the run started with has been decided by the `message.received` hooks
    /// (ADR 0050, slice H1b). It is set in the state the decision is taken in, so the decision is
    /// made once even when the transition that made it fails or parks before a model call. Absent
    /// from state written before it existed (a run in flight reads `false`), and not written while
    /// `false`: a run with no hook set never writes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub start_decided: bool,
    /// How big the last model call's prompt was, as the provider reported it, and how many messages
    /// the history held then: the estimate that says when the run is compacted starts from it. `None`
    /// until a call reported its prompt, and again after a compaction or a shortening changed the
    /// history. Absent from state written before it existed, and not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_prompt: Option<PromptSize>,
    /// The body of the marker of a compacted history (its summary and the lines code wrote after it),
    /// which a run that continues this one carries into the marker of its own first message. Absent
    /// from state written before it existed, and not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The compactions of this run, oldest first (at most [`MAX_COMPACTIONS`](crate::MAX_COMPACTIONS)): the requests that
    /// start a new prefix, beside [`shortenings`](Self::shortenings). A run that continues another
    /// has one more in front, [`carried`](crate::Compaction::carried): what the runs before it
    /// compacted, folded into one. Absent from state written before it existed, and not written
    /// while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compactions: Vec<Compaction>,
    /// The one switch the run made from its model to the agent's fallback, after the endpoint refused
    /// the model as locked ([`ModelSwitch`]). Once set, every call of the run names the fallback and
    /// a second `ModelLocked` fails the run. Absent from state written before it existed, and not
    /// written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_switch: Option<ModelSwitch>,
    /// What the last model call was made to and how big its prompt was (ADR 0097, decision 5): the
    /// base a switch of model, gateway or wire is found against. A run that continues this one
    /// carries it. Absent from state written before it existed (no switch is found against nothing),
    /// and not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_call: Option<crate::switch::LastCall>,
    /// The switches of this run, oldest first, each with its decision: the record a replay and a
    /// reader find. Not written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub switches: Vec<crate::switch::SwitchRecord>,
    /// The switch the run asked about and waits on: its question is [`pending_wait`](Self::pending_wait).
    /// Not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_switch: Option<crate::switch::PendingSwitch>,
    /// The model a refused switch keeps the run on while its context still names the refused one.
    /// Carried by a continuation. Not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_hold: Option<crate::switch::ModelHold>,
    /// The turn whose prompt the provider rejected as too long, once: a second rejection of the same
    /// turn fails the run. Absent from state written before it existed, and not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overflow_turn: Option<u32>,
    /// What the provider said of the rejection in [`overflow_turn`](Self::overflow_turn), until the
    /// compaction it caused has recorded it ([`Compaction::rejected`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overflow_message: Option<String>,
    /// A compaction the next transition makes before anything else (set when a prompt was rejected as
    /// too long). Absent from state written before it existed, and not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_next: Option<CompactionReason>,
    /// The turn at which a summary could not be made: the run is only shortened for
    /// a few turns, and tries again after. Absent from state written before it existed, and not
    /// written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_failed: Option<u32>,
    /// The ids of the calls whose results a tool pinned ([`ToolOutput::pinned`](crate::ToolOutput::pinned)),
    /// while their results are in the history. Absent from state written before it existed, and not
    /// written while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned_calls: Vec<String>,
    /// The rounds of sessions whose report the model has been given (ADR 0045, slice 3), in the
    /// order it was, the last [`MAX_REPORTED_ROUNDS`]: by a read of its own or by the loop, which
    /// tells the model of a round that ended while it worked. A round in it is not reported
    /// again. **Carried** by [`continued`](Self::continued), so a later task of the conversation
    /// does not repeat a report. Absent from state written before it existed, and not written
    /// while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reported_rounds: Vec<RunId>,
    /// Whether a round of a session of this conversation may still end and be reported: the last
    /// listing saw a session that is not closed, or a call has started or sent to one since. While
    /// it is set the loop lists the sessions before every model call; while it is not, only before
    /// the first of a run. Not carried to a later task. Absent from state written before it
    /// existed, and not written while `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sessions_open: bool,
    /// When the chain of tasks this run belongs to began, by the runtime's clock, set at the run's
    /// first model call and **carried** by [`continued`](Self::continued): a person's round that
    /// ended before it is not told to a run that does not continue the task that was told of it
    /// (nothing records that it was). Absent from state written before it existed, and not written
    /// while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain_started: Option<Timestamp>,
    /// The system prompt and tools of the run's last model call, by content address
    /// ([`RecordedRequest`], ADR 0087 decision 7): what an export attaches as the exact request the
    /// run's answers were made from. Set by every turn's model call: `None` when that call recorded
    /// none (the store keeps no blobs, or a put failed: recording is fail-open), so a stale record
    /// never stands for a later call. A call that failed leaves it as it was. Not carried to a later
    /// task. Absent from state written before it existed, and not written while `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<RecordedRequest>,
    /// The distinct requests of the run's model calls, oldest first (ADR 0087, slice E5): an entry
    /// is appended when a call recorded its request ([`request`](Self::request)) and the request's
    /// system prompt or tools are not the ones the entry before names, so a run whose tools never
    /// change has one entry, and a run whose tools change (a group loaded, a tool removed) has one
    /// more per change. The request of turn `n` is the entry with the latest `turn` at or before
    /// `n`. Derived from the journaled answer of each call and the state before it, so a replay
    /// writes the same list. At most [`MAX_RECORDED_REQUESTS`]: the oldest entry is given up. A
    /// call that recorded nothing (fail-open) appends nothing. Not carried to a later task. Absent
    /// from state written before it existed, and not written while empty.
    ///
    /// **Breaking:** a new public field of a struct that is not `#[non_exhaustive]`: a
    /// `Conversation` built with a struct literal outside the workspace needs it (or
    /// `..Default::default()`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<RecordedRequest>,
}

/// How many distinct requests a run remembers ([`Conversation::requests`]): the oldest is given
/// up. A run's tools change a few times (a group loaded, a tool removed), not at every turn.
pub const MAX_RECORDED_REQUESTS: usize = 64;

/// How many rounds a run remembers having reported ([`Conversation::reported_rounds`]): the oldest
/// is given up. A round given up that is still due is not told again if its report is still in the
/// history (its call id is there); one whose report was compacted away may be told once more.
pub const MAX_REPORTED_ROUNDS: usize = 128;

/// How many ids a run remembers having read ([`Conversation::read_ids`]: messages and forwarded
/// resumes together). A person does not steer a task a hundred times, and the oldest id is the one
/// given up, so a retry of an old message is the only thing this can let through.
pub const MAX_READ_IDS: usize = 128;

impl Conversation {
    /// Whether a message with this id has been read (an empty id is nobody's).
    pub(crate) fn has_read(&self, id: &str) -> bool {
        !id.is_empty() && self.read_ids.iter().any(|read| read == id)
    }

    /// Remember that the message with this id was read, giving up the oldest id past
    /// [`MAX_READ_IDS`].
    pub(crate) fn note_read(&mut self, id: &str) {
        if id.is_empty() {
            return;
        }
        self.read_ids.push(id.to_owned());
        let extra = self.read_ids.len().saturating_sub(MAX_READ_IDS);
        self.read_ids.drain(..extra);
    }

    /// Keep what a model call recorded of its request: it is the last call's
    /// ([`request`](Self::request), `None` when the call recorded none), and it is appended to
    /// [`requests`](Self::requests) when its system prompt, tools or date are not the ones the
    /// last entry names, giving up the oldest entry past [`MAX_RECORDED_REQUESTS`].
    pub(crate) fn note_request(&mut self, request: Option<RecordedRequest>) {
        if let Some(recorded) = &request {
            let same = self.requests.last().is_some_and(|last| {
                last.system == recorded.system
                    && last.tools == recorded.tools
                    && last.date == recorded.date
            });
            if !same {
                self.requests.push(recorded.clone());
                let extra = self.requests.len().saturating_sub(MAX_RECORDED_REQUESTS);
                self.requests.drain(..extra);
            }
        }
        self.request = request;
    }
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

/// Whether `value` is an object whose `expiresAt` (RFC 3339) is not after `now`.
fn has_expired(value: &Value, now: Timestamp) -> bool {
    value
        .get("expiresAt")
        .and_then(Value::as_str)
        .and_then(|at| at.parse::<Timestamp>().ok())
        .is_some_and(|at| at <= now)
}

/// The most serialized JSON, in bytes, of messages that a continued conversation carries from the
/// conversation it continues ([`Conversation::continued`]): 256 KiB.
///
/// Why a cap at all: every continuation copies the carried history into the new run's state, which
/// is one JSON value in the store, so without a bound each task in a long-lived context would
/// store, and each model call would re-read, everything said before. Why this size: it was about
/// what `Limits::max_history_tokens` let through to the model at its first default (100 000 tokens
/// of about 4 characters); the default is [`DEFAULT_MAX_HISTORY_TOKENS`](crate::DEFAULT_MAX_HISTORY_TOKENS)
/// since ADR 0088, and the cap was not raised with it. Bytes of JSON, not tokens: the cap has to be checkable without a tokenizer, and it
/// over-counts the JSON's own punctuation, which only makes it stricter.
///
/// What is given up to meet it, in this order, and only as far as needed:
///
/// 1. **The tool outputs of the turns older than the newest are shortened**, oldest first, each
///    keeping its head and ending in the
///    [`TRUNCATION_MARKER_PREFIX`](crate::TRUNCATION_MARKER_PREFIX) marker: what a run does to its
///    own history when it goes over [`Limits::max_history_tokens`](crate::Limits), and the output of
///    a tool is the bulk of a coding run. No call loses its result.
/// 2. **Whole old turns are dropped**, oldest first (a turn is a user message and everything that
///    followed it up to the next user message), and one marker text
///    ([`OMITTED_MARKER_PREFIX`]) says how many. This is what the model is *not* already shown in
///    full.
/// 3. **The tool outputs of the newest prior turn are shortened, last**, oldest first, only if the
///    cap is still exceeded. The newest turn is what the new message most likely follows up on, so
///    its output is the last thing given up: older turns go before it is touched.
///
/// Two things are never dropped: **the first user message of the chain** (the task the whole
/// conversation is about, kept verbatim as the first text part of the first message) and **the
/// newest prior turn** (only step 3 shortens its tool outputs). A newest turn whose own assistant
/// text and tool-call arguments are larger than the cap is therefore carried over the cap: one
/// run's own limits bound it, and the next continuation shortens or drops it.
pub const MAX_CARRIED_BYTES: usize = 256 * 1024;

/// How the text of the marker that stands in for dropped turns begins. The marker is the second
/// text part of the first user message ([`Conversation::omitted_turns`] says it is there), so a
/// reader that looks at what the user said, such as the coder's rule about which repositories a
/// task named, can skip it by this prefix.
pub const OMITTED_MARKER_PREFIX: &str = "[earlier conversation omitted";

fn omission_marker(turns: u32, summary: Option<&str>) -> Message {
    match summary {
        // The body was written by code (`compaction::marker_body`): its summary is escaped, and so is
        // every line it copied.
        Some(body) => Message::user_text(format!(
            "{}\n{body}",
            crate::compaction::summarised_header(turns)
        )),
        None => Message::user_text(format!(
            "{OMITTED_MARKER_PREFIX}: {turns} earlier turn(s) left out to keep the carried history within its limit]"
        )),
    }
}

fn json_len(message: &Message) -> usize {
    serde_json::to_vec(message).map_or(0, |bytes| bytes.len())
}

/// What a tool call that was still owed when its run ended is told, in a continued conversation:
/// the result the model reads in place of the one it never got.
pub const STOPPED_BY_THE_PERSON: &str = "Stopped by the person: the run ended before this call finished, so it gave no result. \
     Whatever it had already done was not undone; look at the world again before relying on it.";

/// Answers the tool calls of the last assistant message that never got a result, each with
/// [`STOPPED_BY_THE_PERSON`] as an error result, after the results that did arrive.
///
/// A run that ended mid-turn (was cancelled, failed on a limit, or died while parked on a
/// question) leaves such a message, and a provider rejects a history in which a call has no
/// result. The model keeps what it asked for and what came back, and is told which calls were
/// stopped. The loop answers every call of a message before it asks the model again, so only the
/// last message with calls can be in this state.
fn answer_owed_calls(messages: &mut Vec<Message>) {
    let Some(at) = messages.iter().rposition(
        |m| matches!(m, Message::Assistant { tool_calls, .. } if !tool_calls.is_empty()),
    ) else {
        return;
    };
    let Message::Assistant { tool_calls, .. } = &messages[at] else {
        return;
    };
    let owed: Vec<String> = tool_calls
        .iter()
        .filter(|call| {
            !messages[at + 1..]
                .iter()
                .any(|m| matches!(m, Message::Tool { call_id, .. } if *call_id == call.id))
        })
        .map(|call| call.id.clone())
        .collect();
    messages.extend(
        owed.into_iter()
            .map(|id| Message::tool_error(id, STOPPED_BY_THE_PERSON)),
    );
}

/// Brings the first message into the one shape the rest of [`carry`] relies on: **exactly one text
/// part, the task**, with whatever else it holds in a user message of its own after it.
///
/// A first message can have several parts for two reasons. The last continuation merged into it
/// the marker that says turns were left out (its second part, which `omitted` says is there) and
/// what followed the marker. Or it was made so before anything was left out: a run that ended before
/// the model answered, or a message that arrived before the first step, leaves `[task, next]` with
/// `omitted == 0` (see [`merge_adjacent_users`]). In both cases the marker is taken out (only when
/// `omitted` says it is there and it looks like one), and the rest goes back to being a user message
/// of its own, so that its turns can be dropped and so that a marker put in later is **always the
/// second part of the first message**: what [`Conversation::is_omission_marker`] and every reader
/// of what the user said assume. A count that finds no marker where it should be (state edited by
/// hand) counts for nothing.
fn split_head(prior: &mut Vec<Message>, omitted: u32) -> u32 {
    let Some(Message::User { content }) = prior.first_mut() else {
        return 0;
    };
    let marked = omitted > 0
        && content
            .get(1)
            .is_some_and(|part| part.as_text().starts_with(OMITTED_MARKER_PREFIX));
    if content.len() > 1 {
        let mut rest = content.split_off(1);
        if marked {
            rest.remove(0);
        }
        if !rest.is_empty() {
            prior.insert(1, Message::User { content: rest });
        }
    }
    if marked { omitted } else { 0 }
}

/// Adjacent user messages become one message with all their parts, in order. Chat templates that
/// require the roles to alternate (and some providers) reject two user messages in a row, which
/// the carried history would otherwise have after a marker, after a prior run that ended before
/// the model answered, and after user messages that were waiting behind a tool result.
fn merge_adjacent_users(messages: Vec<Message>) -> Vec<Message> {
    let mut out: Vec<Message> = Vec::with_capacity(messages.len());
    for message in messages {
        match message {
            Message::User { content } => match out.last_mut() {
                Some(Message::User { content: before }) => before.extend(content),
                _ => out.push(Message::User { content }),
            },
            other => out.push(other),
        }
    }
    out
}

/// The history a continued run starts from: `prior`, then `tail` (user messages that are never
/// cut), within `cap` bytes of JSON where that can be done without giving up what
/// [`MAX_CARRIED_BYTES`] says is never given up. Returns the messages and the total number of turns
/// left out so far (`omitted` and what this call drops).
fn carry(
    mut prior: Vec<Message>,
    omitted: u32,
    tail: Vec<Message>,
    cap: usize,
    summary: Option<&str>,
) -> (Vec<Message>, u32) {
    let omitted = split_head(&mut prior, omitted);
    let mut sizes: Vec<usize> = prior.iter().map(json_len).collect();
    let tail_len: usize = tail.iter().map(json_len).sum();
    let mut total = sizes.iter().sum::<usize>() + tail_len;
    // What the marker can take, for any count.
    let marker_len = json_len(&omission_marker(u32::MAX, summary));
    let reserve = |omitted_now: u32| if omitted_now > 0 { marker_len } else { 0 };
    // The newest prior turn starts at the last user message.
    let newest = prior
        .iter()
        .rposition(|m| matches!(m, Message::User { .. }))
        .unwrap_or(0);

    // 1. Shorten the tool outputs of the turns older than the newest, oldest first, as far as
    //    needed. The newest turn is what the new message most likely follows up on: its outputs
    //    are the last thing to be shortened.
    shorten_outputs(
        &mut prior[..newest],
        &mut sizes[..newest],
        &mut total,
        cap,
        reserve(omitted),
    );

    // 2. Drop whole turns, oldest first, never the first user message or the newest turn. The
    //    turns are consecutive, so what goes is one stretch after the first user message.
    let starts: Vec<usize> = prior
        .iter()
        .enumerate()
        .filter(|(_, m)| matches!(m, Message::User { .. }))
        .map(|(i, _)| i)
        .collect();
    let mut dropped_turns = 0;
    if let Some(&first) = starts.first() {
        let mut cut = first + 1;
        for &end in &starts[1..] {
            if total + reserve(omitted + dropped_turns) <= cap {
                break;
            }
            let size: usize = sizes[cut..end].iter().sum();
            if end > cut {
                total -= size;
                dropped_turns += 1;
            }
            cut = end;
        }
        prior.drain(first + 1..cut);
        sizes.drain(first + 1..cut);
        let omitted_now = omitted + dropped_turns;
        if omitted_now > 0 {
            let marker = omission_marker(omitted_now, summary);
            let size = json_len(&marker);
            prior.insert(first + 1, marker);
            sizes.insert(first + 1, size);
            // The room that was kept for the marker is now its real size.
            total += size;
        }
    }

    // 3. Only now shorten the outputs of the newest turn, oldest first, if the cap is still
    //    exceeded. (The marker is in `total` by now, so nothing is reserved for it.)
    let newest = prior
        .iter()
        .rposition(|m| matches!(m, Message::User { .. }))
        .unwrap_or(0);
    let len = prior.len();
    shorten_outputs(
        &mut prior[newest..len],
        &mut sizes[newest..len],
        &mut total,
        cap,
        0,
    );

    prior.extend(tail);
    (merge_adjacent_users(prior), omitted + dropped_turns)
}

/// Shortens the tool outputs of `messages`, oldest first and only as far as `total` (the bytes
/// of the whole carried history, `reserve` for a marker still to come) needs to get within `cap`.
/// `sizes` are the JSON sizes of `messages` and are kept up to date, and so is `total`.
fn shorten_outputs(
    messages: &mut [Message],
    sizes: &mut [usize],
    total: &mut usize,
    cap: usize,
    reserve: usize,
) {
    for (message, size) in messages.iter_mut().zip(sizes.iter_mut()) {
        let needed = *total + reserve;
        if needed <= cap {
            break;
        }
        let Message::Tool { content, .. } = &mut *message else {
            continue;
        };
        // Two characters more than needed: the marker starts with a newline, which JSON writes
        // as two bytes, and this way one output is enough where one can be.
        let Some(shortened) = crate::history::shorten_output(content, needed - cap + 2, None)
        else {
            continue;
        };
        *content = shortened;
        let now = json_len(message);
        *total = *total - *size + now;
        *size = now;
    }
}

impl Conversation {
    /// The config this round runs with (ADR 0054, decision 11): [`round_config`](Self::round_config)
    /// when an edit changed it, else the header's. A run that is no round of a session has none.
    #[must_use]
    pub fn config(&self) -> Option<&adam_runtime::SessionConfig> {
        self.round_config
            .as_ref()
            .or_else(|| self.session.as_ref().and_then(|h| h.config.as_ref()))
    }

    /// A conversation that starts with one user message.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            messages: Arc::new(vec![Message::user_text(text)]),
            ..Self::default()
        }
    }

    /// The task the run was started with: the words of the first part of its first message.
    ///
    /// It is the same text at every step of the run and in a run that continues it: a compaction
    /// keeps it first (the second part is the marker, the third the person's later words), and a
    /// continued run carries its first message. `None` when the first message has no words (a
    /// round that only closes a session, or an image with no text); `Some("")` when the person sent
    /// an empty one.
    #[must_use]
    pub fn task(&self) -> Option<&str> {
        match self.messages.first() {
            Some(Message::User { content }) => Some(content.first().map_or("", |p| p.as_text())),
            _ => None,
        }
    }

    /// The head and the transcript rows of this state: what
    /// [`Agent::split`](adam_runtime::Agent::split) declares.
    ///
    /// The head is this conversation with [`messages`](Self::messages) emptied; the rows are the
    /// messages as JSON, oldest first. Everything else — the shortenings, the counters, the
    /// usage, the pending wait, the artifacts — stays in the head, because none of it grows with
    /// the transcript. [`join`](Self::join) puts the messages back, and the round trip re-encodes
    /// to the same bytes.
    pub fn split(&self) -> (Self, Vec<Value>) {
        // The head is every field but the history, cloned field by field: `self.clone()` would
        // deep-copy the messages first and `std::mem::take` would then throw that copy away.
        // Measured on 100 messages of ~1 KB (ANR-1698): the whole clone is 23 us of the 290 us a
        // split costs, the JSON that follows it 267 us — so this removes the smaller half, and it
        // is the half that is pure waste. The literal is deliberate: a field added to the struct
        // fails to compile here until it is listed.
        let head = Self {
            messages: Arc::default(),
            shortenings: self.shortenings.clone(),
            loaded_servers: self.loaded_servers.clone(),
            loaded: self.loaded.clone(),
            loaders: self.loaders.clone(),
            removed_tools: self.removed_tools.clone(),
            fixed_tools: self.fixed_tools.clone(),
            fixed_system: self.fixed_system.clone(),
            event_budget: self.event_budget.clone(),
            carried_tools: self.carried_tools.clone(),
            tools_appended: self.tools_appended.clone(),
            turns: self.turns,
            tool_calls: self.tool_calls,
            usage: self.usage.clone(),
            spent: self.spent,
            usage_totals: self.usage_totals.clone(),
            sandbox_usage: self.sandbox_usage.clone(),
            shortening_usage: self.shortening_usage,
            seen_links: self.seen_links.clone(),
            kept_outputs: self.kept_outputs.clone(),
            images: self.images.clone(),
            pending_images: self.pending_images.clone(),
            sent_images: self.sent_images.clone(),
            journaled_image_bytes: self.journaled_image_bytes,
            pending_calls: self.pending_calls.clone(),
            ordered_calls: self.ordered_calls.clone(),
            pending_wait: self.pending_wait.clone(),
            model_wait: self.model_wait.clone(),
            model_job: self.model_job.clone(),
            deferred: self.deferred.clone(),
            artifacts: self.artifacts.clone(),
            announced: self.announced.clone(),
            announced_final: self.announced_final,
            end_continuations: self.end_continuations,
            approval: self.approval.clone(),
            approvals_asked: self.approvals_asked.clone(),
            plan: self.plan.clone(),
            thinking_cuts: self.thinking_cuts,
            report_corrections: self.report_corrections,
            output_cut: self.output_cut,
            limit: self.limit.clone(),
            repeats: self.repeats.clone(),
            source_notes: self.source_notes.clone(),
            continued_from: self.continued_from,
            omitted_turns: self.omitted_turns,
            context: self.context.clone(),
            root_run: self.root_run,
            model_run: self.model_run,
            prompt_statement: self.prompt_statement.clone(),
            root_step: self.root_step.clone(),
            session: self.session.clone(),
            round_config: self.round_config.clone(),
            rounds_started: self.rounds_started.clone(),
            read_ids: self.read_ids.clone(),
            start_decided: self.start_decided,
            last_prompt: self.last_prompt,
            summary: self.summary.clone(),
            compactions: self.compactions.clone(),
            model_switch: self.model_switch.clone(),
            last_call: self.last_call.clone(),
            switches: self.switches.clone(),
            pending_switch: self.pending_switch.clone(),
            model_hold: self.model_hold.clone(),
            overflow_turn: self.overflow_turn,
            overflow_message: self.overflow_message.clone(),
            compact_next: self.compact_next,
            compact_failed: self.compact_failed,
            pinned_calls: self.pinned_calls.clone(),
            reported_rounds: self.reported_rounds.clone(),
            sessions_open: self.sessions_open,
            chain_started: self.chain_started,
            request: self.request.clone(),
            requests: self.requests.clone(),
        };
        let messages = &self.messages;
        let rows = messages
            .iter()
            // A `Message` is plain JSON: this cannot fail. If it ever did, the runtime's
            // reconstruction check would refuse the split and the run would stay v4.
            .map(|message| serde_json::to_value(message).unwrap_or(Value::Null))
            .collect();
        (head, rows)
    }

    /// `head` with `rows` as its messages: the inverse of [`split`](Self::split).
    ///
    /// The messages are **replaced**, never appended: the head a commit writes has none, and a
    /// row that does not decode fails the join rather than producing a state that differs from
    /// the one it was split from.
    pub fn join(head: Self, rows: Vec<Value>) -> Result<Self, AgentError> {
        let messages = rows
            .into_iter()
            .map(serde_json::from_value::<Message>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| {
                AgentError::permanent("a transcript row does not decode as a message")
                    .with_source(e)
            })?;
        Ok(Self {
            messages: messages.into(),
            ..head
        })
    }

    /// Merge the `update` of one inbound message into [`context`](Self::context): a key it sets
    /// replaces the one before, a key set to `null` is deleted.
    ///
    /// Returns `false` when the merged context would be larger than [`MAX_CONTEXT_BYTES`] (a warning
    /// says so: the message is still read for its text). Then **only the update's
    /// [`PROTECTED_CONTEXT_KEYS`] are merged** and the [`PER_MESSAGE_CONTEXT_KEYS`] are deleted;
    /// nothing else changes: a limit the person set is never lost to a large context, and an
    /// earlier message's offer is never taken for this one's. The protected keys do not count
    /// toward the limit.
    pub fn merge_context(&mut self, update: &Map<String, Value>) -> bool {
        if update.is_empty() {
            return true;
        }
        let protected = |key: &str, value: &Value| {
            PROTECTED_CONTEXT_KEYS.contains(&key)
                && (value.is_null()
                    || serde_json::to_vec(value).map_or(usize::MAX, |b| b.len())
                        <= MAX_PROTECTED_VALUE_BYTES)
        };
        let is_protected_key = |key: &String| PROTECTED_CONTEXT_KEYS.contains(&key.as_str());
        let apply = |context: &mut Map<String, Value>, only_protected: bool| {
            for (key, value) in update {
                if is_protected_key(key) && !protected(key, value) {
                    continue;
                }
                if only_protected && !is_protected_key(key) {
                    continue;
                }
                if value.is_null() {
                    context.remove(key);
                } else {
                    context.insert(key.clone(), value.clone());
                }
            }
        };
        let mut merged = self.context.clone();
        apply(&mut merged, false);
        let rest: Map<String, Value> = merged
            .iter()
            .filter(|(key, _)| !is_protected_key(key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let size = serde_json::to_vec(&rest).map_or(usize::MAX, |bytes| bytes.len());
        if size > MAX_CONTEXT_BYTES {
            tracing::warn!(
                limit = MAX_CONTEXT_BYTES,
                keys = update.len(),
                "the context of an inbound message would take the run's context over its limit: it is dropped, but for the keys that carry a limit the person set"
            );
            apply(&mut self.context, true);
            for key in PER_MESSAGE_CONTEXT_KEYS {
                self.context.remove(*key);
            }
            return false;
        }
        self.context = merged;
        true
    }

    /// Remove the [`context`](Self::context) entries that have expired at `now`: an object with an
    /// `expiresAt` that is an RFC 3339 time not after `now`. An entry with no `expiresAt`, or one
    /// that does not parse, stays. Returns how many were removed; the agent calls it at the start
    /// of every step.
    pub fn drop_expired_context(&mut self, now: Timestamp) -> usize {
        let before = self.context.len();
        self.context.retain(|_, value| !has_expired(value, now));
        before - self.context.len()
    }

    /// Whether the client that started or last wrote to this run **shows child sessions**
    /// ([`CHILD_SESSIONS_CONTEXT_KEY`]): `true` when its request activated `child-sessions/v1`. A
    /// session this run starts is then one the person sees, so a round of it may ask them (ADR 0045
    /// decision 9); the session tools write it into the session's header.
    #[must_use]
    pub fn shows_child_sessions(&self) -> bool {
        self.context.get(CHILD_SESSIONS_CONTEXT_KEY) == Some(&Value::Bool(true))
    }

    /// Whether the person can answer this run **itself** ([`ToolError::NeedsInput`], ADR 0045
    /// decision 9), which an approval needs and a tool's question does not
    /// ([`may_ask`](Self::may_ask)): a root run always; a round of a session only when the session is `open`, so the
    /// person may write to it ([`SessionMode::Open`](adam_runtime::SessionMode::Open), ADR 0089: a
    /// `sealed` or `one_shot` round cannot be answered), and a client shows it
    /// ([`SessionHeader::visible`](adam_runtime::SessionHeader::visible)); and no
    /// other child run at all, because nobody would answer it and it would wait for ever. A round
    /// of a session that carries no header (one an embedder made with
    /// `Runtime::start_child_continuing`) is no root either: nobody sees it.
    ///
    /// [`ToolError::NeedsInput`]: crate::ToolError::NeedsInput
    #[must_use]
    pub fn may_ask_person(&self, conversation_id: Option<&str>) -> bool {
        if self.context.get(CANNOT_ASK_CONTEXT_KEY) == Some(&Value::Bool(true)) {
            return false;
        }
        match &self.session {
            Some(header) => header.mode.takes_person_messages() && header.visible,
            None => {
                self.root_run.is_none()
                    && conversation_id
                        .is_none_or(|c| adam_runtime::parse_session_conversation_id(c).is_none())
            }
        }
    }

    /// Whether a **tool** of this run may ask the person: [`may_ask_person`](Self::may_ask_person),
    /// or the run that waits on this one shows its questions ([`ASK_THROUGH_CONTEXT_KEY`]). A hook's
    /// approval is not asked that way. The agent refuses the question in words instead of parking
    /// when this is `false`.
    #[must_use]
    pub fn may_ask(&self, run: RunId, conversation_id: Option<&str>) -> bool {
        self.may_ask_person(conversation_id) || asks_through(&self.context, run)
    }

    /// Whether text part `part` of message `message` is the marker that says turns were left out
    /// ([`omitted_turns`](Self::omitted_turns)): the second part of the first message, while turns
    /// have been omitted. Anything else that merely starts like the marker is not one, so a rule
    /// that reads what the user said can skip exactly the marker and nothing the user wrote.
    #[must_use]
    pub fn is_omission_marker(&self, message: usize, part: usize) -> bool {
        self.omitted_turns > 0
            && message == 0
            && part == 1
            && matches!(
                self.messages.first(),
                Some(Message::User { content })
                    if content.get(1).is_some_and(|p| p.as_text().starts_with(OMITTED_MARKER_PREFIX))
            )
    }

    /// The conversation of a new run that carries on this one (the run `from`) with one more
    /// user message: what [`LlmAgent`](crate::LlmAgent) and [`LlmStarter`](crate::LlmStarter)
    /// start a run with when the runtime says it continues another.
    ///
    /// * **Carried:** the history, oldest first, and the user messages that were still waiting
    ///   behind an owed tool result ([`deferred`](Self::deferred)), in the order they arrived,
    ///   then `text` as the newest user message.
    /// * **Answered:** the tool calls of a last assistant message that never got their results
    ///   (the run that made them ended mid-turn: it was cancelled, or failed, or was parked on a
    ///   question, and a model provider rejects a call without a result) each get an error result,
    ///   [`STOPPED_BY_THE_PERSON`], after the results that did arrive. The model keeps what it
    ///   asked for and is told which calls did not finish. The wait the run was parked on goes:
    ///   `pending_wait` and `pending_calls` are always empty here, so a continued run never
    ///   answers a question or a child run of the run before.
    /// * **Reset, per task:** `turns`, `tool_calls` and `usage` (the [`Limits`](crate::Limits) are
    ///   per run, and this is a new run) and `artifacts` (the final output lists what this run
    ///   produced).
    /// * **Recorded:** `continued_from`, and in `omitted_turns` how many turns have been left
    ///   out, in this and earlier continuations.
    /// * **Carried with the summary:** [`pinned_calls`](Self::pinned_calls), and the
    ///   [`compactions`](Self::compactions) folded into one record
    ///   ([`carried`](crate::Compaction::carried)), so a compaction of the new run writes the same
    ///   code-made lines again. [`MAX_COMPACTIONS`](crate::MAX_COMPACTIONS) counts each run's own:
    ///   a long conversation is compacted for as long as it lasts.
    /// * **Bounded:** by [`MAX_CARRIED_BYTES`]: the tool outputs of the turns older than the newest
    ///   are shortened first, whole old turns are dropped after that, and the newest turn's
    ///   outputs are shortened last; the first user message is never dropped, and the marker that
    ///   says turns were left out is always the second text part of the first message.
    /// * **Alternating:** user messages that would end up next to each other (the marker and the
    ///   message after it, the new one after a history that ends with a user message, the ones
    ///   that were waiting) become one message with several text parts, so that the roles
    ///   alternate as chat templates that insist on it need.
    #[must_use]
    pub fn continued(&self, text: impl Into<String>, from: RunId) -> Self {
        self.continued_within(text, from, MAX_CARRIED_BYTES)
    }

    /// The run has loaded the groups `loaded` ([`ToolOutput::loaded`](crate::ToolOutput::loaded)):
    /// each loader it did not have is added, in the order given. A loader the state already has is
    /// **merged** by name: the tools it brings that are not there yet are appended, and its note is
    /// replaced when the new one is not empty. A list that adds nothing changes nothing, so a
    /// replayed step applies the same list to the state without a second entry. The turn the tools
    /// array grew at is not recorded here: the request after the load decides it
    /// ([`note_growth`](Self::note_growth)), because the tier may withhold every loaded tool.
    pub(crate) fn load_groups(&mut self, loaded: Vec<Loaded>) {
        for mut one in loaded {
            one.note = loaded_note(&one.note);
            match self
                .loaded
                .iter_mut()
                .find(|present| present.loader == one.loader)
            {
                Some(present) => {
                    for tool in one.tools {
                        if !present.tools.contains(&tool) {
                            present.tools.push(tool);
                        }
                    }
                    if !one.note.is_empty() {
                        present.note = one.note;
                        present.note_is_server = one.note_is_server;
                    }
                }
                None => self.loaded.push(one),
            }
        }
    }

    /// Record that the request being made grew by a loaded group's tools: the turn is the one the
    /// prefix tests know as the recorded head break. Decided from the **final** request (after a
    /// source withheld what the tier does not show) against the loaded tools the request before
    /// carried, so a load whose tools were all hidden records no break, a task-loaded group records
    /// none, and only the first request that carries a load's tools records one.
    pub(crate) fn note_growth(&mut self, grew: bool) {
        if grew && !self.tools_appended.contains(&self.turns) {
            self.tools_appended.push(self.turns);
        }
    }

    /// Remember the loaded tools the request carried, for the next turn's growth test.
    pub(crate) fn note_carried(&mut self, carried: Vec<String>) {
        self.carried_tools = carried;
    }

    /// Journal the groups the **task** loaded on this run's first turn: their tools were never
    /// withheld, so they record no growth, but a compaction's recap names them (ADR 0066, decision
    /// 6). A loader the state already has is left as it is.
    pub(crate) fn note_task_loaded(&mut self, loaded: Vec<Loaded>) {
        for mut one in loaded {
            one.note = loaded_note(&one.note);
            if !self
                .loaded
                .iter()
                .any(|present| present.loader == one.loader)
            {
                self.loaded.push(one);
            }
        }
    }

    /// Fill the tools of a seeded [`Loaded`](Self::loaded) whose loader the agent still offers:
    /// a journal written before `loaded` existed named servers, not tools, and the loaders of this
    /// turn know what each holds.
    pub(crate) fn fill_seeded(&mut self, loaders: &[Loader], task_loaded: &[Loaded]) {
        for one in &mut self.loaded {
            if !one.tools.is_empty() {
                continue;
            }
            if let Some(loader) = loaders.iter().find(|loader| loader.name == one.loader) {
                one.tools = loader.holds.clone();
                if !loader.note.is_empty() {
                    one.note = loader.note.clone();
                    one.note_is_server = loader.note_is_server;
                }
            } else if let Some(task) = task_loaded.iter().find(|task| task.loader == one.loader) {
                // The seeded group is also one the task loads: `loaders` excludes it, and the
                // task-loaded entry carries what it holds and its note.
                one.tools = task.tools.clone();
                one.note = task.note.clone();
                one.note_is_server = task.note_is_server;
            }
        }
    }

    /// The request about to be made carried the loaded tools `offered`, **before a source withheld
    /// any** (the access tier is per message; a tool it hides this turn may be shown the next):
    /// every loaded tool that is not in it is journaled as **removed**, so a replay decides the
    /// same and a compaction does not list a tool the group no longer holds (ADR 0066, decision 6).
    /// A name already in [`removed_tools`](Self::removed_tools) stays once.
    pub(crate) fn note_removed(&mut self, offered: &[String]) {
        for one in &self.loaded {
            for tool in &one.tools {
                if !offered.contains(tool) && !self.removed_tools.contains(tool) {
                    self.removed_tools.push(tool.clone());
                }
            }
        }
    }

    /// Seed [`loaded`](Self::loaded) from a journal written before it existed: each server
    /// `use_server` loaded is one entry named after the group that server is, in the order it
    /// loaded them. Called whenever the loaded set is empty, so a run resumed at any turn seeds;
    /// a state that already has a loaded set is left alone, so a replay is the same.
    pub(crate) fn seed_loaded(&mut self) -> bool {
        if !self.loaded.is_empty() || self.loaded_servers.is_empty() {
            return false;
        }
        self.loaded = self
            .loaded_servers
            .iter()
            .map(|server| Loaded {
                loader: format!("{}{server}", crate::GROUP_LOADER_PREFIX),
                tools: Vec::new(),
                note: String::new(),
                note_is_server: true,
            })
            .collect();
        true
    }

    /// The tools the history records as added after the run's first call, in order, each once
    /// ([`Message::ToolsAdded`]): what the Responses wire declares in the input and the other
    /// wires append to the array.
    pub fn added_tools(&self) -> Vec<ToolSpec> {
        let mut out: Vec<ToolSpec> = Vec::new();
        for message in self.messages.iter() {
            if let Message::ToolsAdded { tools } = message {
                for tool in tools {
                    if !out.iter().any(|one| one.name == tool.name) {
                        out.push(tool.clone());
                    }
                }
            }
        }
        out
    }

    /// Fold what the history records as added into [`fixed_tools`](Self::fixed_tools): a
    /// compaction rewrites the prefix anyway, so the array may change there, and what the model
    /// was given one tool at a time is then declared once, after the tools it had. The records
    /// themselves are dropped by [`drop_added_records`](Self::drop_added_records) once the history
    /// is rewritten (the cut is an index into it).
    pub(crate) fn fold_added_tools(&mut self) {
        for tool in self.added_tools() {
            if !self.fixed_tools.iter().any(|one| one.name == tool.name) {
                self.fixed_tools.push(tool);
            }
        }
    }

    /// Drop the [`Message::ToolsAdded`] and [`Message::WordsAdded`] records the history still holds, after
    /// [`fold_added_tools`](Self::fold_added_tools) took what they said.
    pub(crate) fn drop_added_records(&mut self) {
        Arc::make_mut(&mut self.messages).retain(|message| {
            !matches!(
                message,
                Message::ToolsAdded { .. } | Message::WordsAdded { .. }
            )
        });
    }

    /// Fold the words in force into [`fixed_system`](Self::fixed_system): a compaction rewrites
    /// the prefix anyway, so the text may change there, and what the model was given a part at a
    /// time (and what it was told no longer applies) is then in the system prompt once. The
    /// [`Message::WordsAdded`] records are dropped with [`drop_added_records`](Self::drop_added_records).
    pub(crate) fn fold_added_words(&mut self) {
        if let Some(fixed) = self.fixed_system.as_mut() {
            fixed.fold();
        }
    }

    /// The model has been given the reports of `rounds`: remember them, each once, the oldest
    /// given up past [`MAX_REPORTED_ROUNDS`].
    pub(crate) fn note_reported(&mut self, rounds: &[RunId]) {
        for round in rounds {
            if !self.reported_rounds.contains(round) {
                self.reported_rounds.push(*round);
            }
        }
        let over = self
            .reported_rounds
            .len()
            .saturating_sub(MAX_REPORTED_ROUNDS);
        self.reported_rounds.drain(..over);
    }

    /// Keep what a call asked the run to keep, if it fits the room the run has: the call was told
    /// its room ([`ToolCtx::kept_left`](crate::ToolCtx::kept_left)), so a result over it was never
    /// offered. An error result's is never offered either.
    pub(crate) fn keep_output(&mut self, kept: Option<Box<crate::kept::KeptOutput>>) {
        if let Some(kept) = kept
            && self.kept_bytes() + kept.text.len() <= crate::kept::MAX_RUN_KEPT_BYTES
        {
            let crate::kept::KeptOutput { id, text } = *kept;
            Arc::make_mut(&mut self.kept_outputs).insert(id, text);
        }
    }

    /// The bytes the run keeps in its own state: its kept outputs and its images (what
    /// [`MAX_RUN_KEPT_BYTES`](crate::MAX_RUN_KEPT_BYTES) bounds).
    pub fn kept_bytes(&self) -> usize {
        self.kept_outputs.values().map(String::len).sum::<usize>()
            + self
                .images
                .values()
                .map(|image| image.data.len() / 4 * 3)
                .sum::<usize>()
    }

    /// The images the history holds: the image parts of its messages, the ones still waiting
    /// behind an owed tool result, and the images of its tool results. What the model is sent each
    /// request, and what [`MODEL_IMAGE_MAX_COUNT`](crate::ImageGate) bounds.
    pub fn image_count(&self) -> usize {
        self.messages
            .iter()
            .chain(&self.deferred)
            .map(|m| m.images().len())
            .sum()
    }

    /// Keep the bytes of the images a call asked the run to keep, if they fit the room the run has:
    /// the call was told its room, so an image over it was never offered.
    pub(crate) fn keep_images(&mut self, kept: Vec<KeptImage>) {
        for image in kept {
            if self.kept_bytes() + image.data.len() / 4 * 3 <= crate::kept::MAX_RUN_KEPT_BYTES {
                Arc::make_mut(&mut self.images).insert(
                    image.sha256,
                    StateImage {
                        media_type: image.media_type,
                        data: image.data,
                    },
                );
            }
        }
    }

    /// What a tool step kept in the run's state: counted as journaled (the step's result holds the
    /// bytes, offered or not), then kept as [`keep_images`](Self::keep_images) says.
    pub(crate) fn keep_tool_images(&mut self, kept: Vec<KeptImage>) {
        self.journaled_image_bytes = self
            .journaled_image_bytes
            .saturating_add(kept.iter().map(|i| i.data.len() / 4 * 3).sum::<usize>());
        self.keep_images(kept);
    }

    /// The provider took a request that carried the images `sent`: they are not to blame for a later
    /// refusal. Only images the history still names are remembered.
    pub(crate) fn note_images_sent(&mut self, sent: Vec<String>) {
        if sent.is_empty() {
            return;
        }
        self.sent_images.extend(sent);
        let named: std::collections::BTreeSet<String> = self
            .messages
            .iter()
            .chain(&self.deferred)
            .flat_map(Message::images)
            .map(|image| image.sha256.clone())
            .collect();
        self.sent_images.retain(|sha| named.contains(sha));
    }

    /// Replace the images of a request that no successful request carried (`carried` names the ones
    /// this request did) with the line `say` gives for each, and say whether there was one. The
    /// bytes the run kept for them go.
    pub(crate) fn replace_unsent_images(
        &mut self,
        carried: &[String],
        say: &dyn Fn(&adam_model::ImageRef) -> String,
    ) -> bool {
        let named: std::collections::BTreeSet<&str> = self
            .messages
            .iter()
            .chain(&self.deferred)
            .flat_map(Message::images)
            .map(|image| image.sha256.as_str())
            .collect();
        let fresh: std::collections::BTreeSet<String> = carried
            .iter()
            .filter(|sha| !self.sent_images.contains(*sha) && named.contains(sha.as_str()))
            .cloned()
            .collect();
        if fresh.is_empty() {
            return false;
        }
        let swap = |image: &adam_model::ImageRef| fresh.contains(&image.sha256).then(|| say(image));
        crate::images::rewrite_images(Arc::make_mut(&mut self.messages).as_mut_slice(), &swap);
        crate::images::rewrite_images(&mut self.deferred, &swap);
        self.drop_unnamed_images();
        true
    }

    /// Forget the state-kept images that no message names any more.
    pub(crate) fn drop_unnamed_images(&mut self) {
        if self.images.is_empty() {
            return;
        }
        let named: std::collections::BTreeSet<&str> = self
            .messages
            .iter()
            .chain(&self.deferred)
            .flat_map(Message::images)
            .map(|image| image.sha256.as_str())
            .collect();
        if self.images.keys().any(|sha| !named.contains(sha.as_str())) {
            let keep: BTreeMap<String, StateImage> = self
                .images
                .iter()
                .filter(|(sha, _)| named.contains(sha.as_str()))
                .map(|(sha, image)| (sha.clone(), image.clone()))
                .collect();
            self.images = Arc::new(keep);
        }
    }

    fn continued_within(&self, text: impl Into<String>, from: RunId, cap: usize) -> Self {
        let mut prior = self.messages.as_slice().to_vec();
        answer_owed_calls(&mut prior);
        // The deferred messages and the new one are the tail: counted, never cut, and not turns of
        // the prior, so the newest turn that is protected is the prior's own.
        let mut tail = self.deferred.clone();
        tail.push(Message::user_text(text));
        let summary = self.summary.as_deref().filter(|_| self.omitted_turns > 0);
        let (messages, omitted_turns) = carry(prior, self.omitted_turns, tail, cap, summary);
        Self {
            messages: messages.into(),
            omitted_turns,
            summary: summary.filter(|_| omitted_turns > 0).map(str::to_owned),
            continued_from: Some(from),
            context: self.context.clone(),
            plan: self.plan.clone(),
            session: self.session.clone(),
            // The session's spend comes with its header: a run that continues a round of a session
            // goes on from the tokens its earlier rounds and it already spent.
            spent: self.spent,
            // The groups the run loaded are still loaded: its first request must offer the tools
            // the run before ended with, or the array would lose them. The turns the array grew at
            // are not carried: this run has no request before its first. The loaders and the
            // journaled removals are carried with them, so a compaction of this run writes the
            // same recap.
            loaded: self.loaded.clone(),
            loaders: self.loaders.clone(),
            removed_tools: self.removed_tools.clone(),
            // The array the run sent stays the array of the run that continues it, so the cache
            // of the conversation holds across the two (what was added is in the history).
            fixed_tools: self.fixed_tools.clone(),
            // The same for the system prompt, and the words in force with it.
            fixed_system: self.fixed_system.clone(),
            // A journal written before `loaded` existed names the servers in `loaded_servers`; the
            // continuation carries the field so its first turn can seed from it.
            loaded_servers: self.loaded_servers.clone(),
            // What code wrote into the marker (pinned results, pointers, skills, the sessions line)
            // comes along as one record, so that a compaction of this run writes it again. The
            // record does not count against this run's `MAX_COMPACTIONS`.
            compactions: crate::compaction::carried(&self.compactions)
                .into_iter()
                .collect(),
            // What a compaction removed of the links the tools gave goes with its marker.
            seen_links: self.seen_links.clone(),
            pinned_calls: self.pinned_calls.clone(),
            reported_rounds: self.reported_rounds.clone(),
            chain_started: self.chain_started,
            images: Arc::clone(&self.images),
            sent_images: self.sent_images.clone(),
            // What the conversation's last call was made to: a message that picks another model
            // in the continuing run is a switch against it (ADR 0097).
            last_call: self.last_call.clone(),
            model_hold: self.model_hold.clone(),
            ..Self::default()
        }
        .with_unnamed_images_dropped()
        .seeded()
    }

    /// The continuation of a journal written before `loaded` existed: the carried `loaded_servers`
    /// seed the loaded set, so its first request offers the tools the run before ended with. A
    /// normal continuation already carries `loaded` and is left alone.
    fn seeded(mut self) -> Self {
        self.seed_loaded();
        self
    }

    fn with_unnamed_images_dropped(mut self) -> Self {
        self.drop_unnamed_images();
        self
    }
}

fn is_zero_bytes(n: &usize) -> bool {
    *n == 0
}

fn is_empty_map(map: &Arc<BTreeMap<String, String>>) -> bool {
    map.is_empty()
}

fn is_empty_images(map: &Arc<BTreeMap<String, StateImage>>) -> bool {
    map.is_empty()
}

#[cfg(test)]
mod tests;
