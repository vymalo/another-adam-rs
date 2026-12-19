//! The engine's own types: what a host says, and what it is told about a run.

use std::fmt;

use a2a::{Task, TaskState};
use adam_core::RunId;
use uuid::Uuid;

use crate::EngineError;

/// A file the agent handed over in a run (a file artifact), without its bytes: what
/// [`Engine::files`](crate::Engine::files) lists. Read the bytes with
/// [`Engine::file`](crate::Engine::file) and its `sha256`, which is also what an event that
/// withholds the file says ([`WithheldFile`](crate::WithheldFile)).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunFile {
    /// The artifact's name.
    pub name: String,
    /// Its media type, if the agent gave one.
    pub mime_type: Option<String>,
    /// The name the file is saved under.
    pub filename: String,
    /// How many bytes it has.
    pub len: u64,
    /// The SHA-256 of its bytes, as 64 lower-case hexadecimal digits.
    pub sha256: String,
}

/// A conversation: the runs that one person's thread is made of, each continuing the one before.
/// Opaque; the engine makes it on the first [`send`](crate::Engine::send) of a thread, and the host
/// keeps it to send the next message.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConversationId(String);

impl ConversationId {
    /// A conversation id the host kept, as [`as_str`](Self::as_str) gave it.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id as text, to keep.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ConversationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A part of what the person says beside its text: a block of data, or a file named by id.
///
/// The engine builds from it the same A2A message a server receives, so one inbound conversion
/// holds for both: a `Data` part is a `[data <media type>: <JSON>]` line, never the person's words
/// ([`adam_a2a_runtime::default_inbound`]); a `File` part is one data part of
/// [`FILE_REF_TYPE`](adam_a2a_runtime::FILE_REF_TYPE) that names the file, which the engine never
/// reads. `Debug` shows the kind and sizes, never the data, an id or a name.
#[derive(Clone, PartialEq, Eq)]
pub enum SayPart {
    /// A block of JSON, of the media type `media_type`.
    Data {
        /// The media type of the data, such as `application/json`.
        media_type: String,
        /// The data.
        value: serde_json::Value,
    },
    /// A file the person uploaded, named by the id the uploader gave it.
    File {
        /// The file's id.
        file_id: String,
        /// The file's media type.
        media_type: String,
        /// The file's name, when it has one.
        name: Option<String>,
        /// The file's size in bytes.
        size: u64,
    },
}

impl fmt::Debug for SayPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Data { media_type, value } => f
                .debug_struct("Data")
                .field("media_type", media_type)
                .field("bytes", &value.to_string().len())
                .finish_non_exhaustive(),
            Self::File {
                media_type, size, ..
            } => f
                .debug_struct("File")
                .field("media_type", media_type)
                .field("size", size)
                .finish_non_exhaustive(),
        }
    }
}

/// What the person says: a message to send, steer with or answer with.
///
/// `id` makes a send idempotent: the same `Say` sent again to the same conversation (a retry after
/// a crash) reaches the run its first attempt started, and the agent reads it once.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Say {
    /// The message's id, unique per message.
    pub id: String,
    /// The text. It may be empty when the message has [parts](Self::parts).
    pub text: String,
    /// The data and the files that go with the text ([`with_parts`](Self::with_parts)). A message
    /// of parts only is valid.
    pub parts: Vec<SayPart>,
    /// The model alias this message asks its run to be answered by, when it is not the agent's own
    /// ([`with_model`](Self::with_model)). `None`: the agent's own model, or the one an earlier
    /// message of the run named.
    pub model: Option<String>,
    /// The person's envelope and its binding this message carries
    /// ([`with_prompt_statement`](Self::with_prompt_statement)); `None`: a steer leaves the run the
    /// ones it has, a new run has none. Its `Debug` holds no value.
    pub prompt_statement: Option<adam_model::PromptStatement>,
    /// The access tier this message asks its run to work under
    /// ([`with_tier`](Self::with_tier), `access-tier/v1`, ADR 0036); `None`: the agent's own tier,
    /// or the one an earlier message of the run named.
    pub tier: Option<adam_a2a::AccessTier>,
    /// The reasoning level this message asks its run's model calls for
    /// ([`with_reasoning_effort`](Self::with_reasoning_effort), ADR 0063); `None`: the level an
    /// earlier message of the run asked for, or the model's own when this message names a model.
    pub reasoning_effort: Option<adam_model::ReasoningEffort>,
    /// The mode of the agent's folder this message asks its run to work in
    /// ([`with_mode`](Self::with_mode), `agent-mode/v1`, ADR 0039); `None`: the folder's default, or
    /// the one an earlier message of the run named.
    pub mode: Option<String>,
}

impl Say {
    /// `text`, with a new id.
    pub fn new(text: impl Into<String>) -> Self {
        Self::with_id(Uuid::new_v4().to_string(), text)
    }

    /// `text` with the id the host gives it (the id of the message in the host's own store).
    pub fn with_id(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            parts: Vec::new(),
            model: None,
            prompt_statement: None,
            tier: None,
            reasoning_effort: None,
            mode: None,
        }
    }

    /// Carry `parts` (data and file ids) with the message. A message of parts only is valid: its
    /// text may be empty. The engine never reads a file: it passes the id on, and the agent's model
    /// client names it to the model gateway. A message holds the parts the engine's inbound
    /// conversion admits; a data part is cut at 4 KiB in the text the model reads.
    #[must_use]
    pub fn with_parts(mut self, parts: Vec<SayPart>) -> Self {
        self.parts = parts;
        self
    }

    /// Ask for the run to go on with the model `alias`, with its profile's output cap and reasoning
    /// level (ADR 0064, amended 2026-11-23). The alias must be the root agent's own or a model it
    /// can be bound to (a profile in [`EngineBuilder::models`](crate::EngineBuilder::models) that
    /// resolves for it): the engine refuses any other with [`EngineError::Invalid`], and writes
    /// nothing. The choice holds for the run until a later message names another. A run that
    /// switched to its fallback because the endpoint locked its model stays on the fallback: a
    /// later message that names a model is refused with [`EngineError::Refused`] (never ignored),
    /// and the conversation's next run starts on the agent's own model again.
    #[must_use]
    pub fn with_model(mut self, alias: impl Into<String>) -> Self {
        self.model = Some(alias.into());
        self
    }

    /// Work this message's run under `tier` (`access-tier/v1`, ADR 0036): the agent withholds every
    /// tool above it for that message and caps every one it keeps, as it does when a served front
    /// sends a tier. The choice holds for the run until a later message names another; the
    /// conversation's next run starts on the agent's own tier again. A host that embeds adam sets it
    /// on the person's message; the engine never raises it on its own.
    #[must_use]
    pub fn with_tier(mut self, tier: adam_a2a::AccessTier) -> Self {
        self.tier = Some(tier);
        self
    }

    /// Work this message's run in the mode `name` of the agent's folder (`modes/<name>.md`,
    /// `agent-mode/v1`, ADR 0039 decision 3), as a served front does when a message names one: the
    /// agent withholds the tools the mode does not list and adds the mode's words to its
    /// instructions. A mode only narrows: the access tier ([`with_tier`](Self::with_tier)) still
    /// caps. The engine refuses a name the folder does not declare, or any name when the folder
    /// declares no modes, with [`EngineError::Invalid`] whose sentence begins `mode_not_offered`
    /// (the served sentence), and writes nothing. The choice holds for the run until a later message
    /// names another. A message to a child session cannot name one: the session's mode is its
    /// helper's.
    #[must_use]
    pub fn with_mode(mut self, name: impl Into<String>) -> Self {
        self.mode = Some(name.into());
        self
    }

    /// Ask for `effort` on every model call of this message's run (ADR 0063): one of the levels
    /// the profile of the run's model lists ([`EngineBuilder::models`](crate::EngineBuilder::models)).
    /// The run's model is the one this message names ([`with_model`](Self::with_model)), else the
    /// one the conversation's latest run is on, else the agent's own. The engine refuses any other
    /// level with [`EngineError::Invalid`], and writes nothing. The level holds for the run, and for
    /// the conversation's next runs, until a later message asks for another. A message that names a
    /// model and no level starts that model at its own default level: a level the earlier model
    /// took is not carried to a model that may not take it.
    #[must_use]
    pub fn with_reasoning_effort(mut self, effort: adam_model::ReasoningEffort) -> Self {
        self.reasoning_effort = Some(effort);
        self
    }

    /// Carry `prompt` with the message (`prompt-statement/v1`, ADR 0104): the person's envelope and
    /// its binding ([`PromptStatement::new`](adam_model::PromptStatement::new)). The run it starts
    /// or steers keeps it and every model call of that run carries it. A steer that carries none
    /// keeps it; one that carries another replaces it; the conversation's next run starts with
    /// none.
    #[must_use]
    pub fn with_prompt_statement(mut self, prompt: adam_model::PromptStatement) -> Self {
        self.prompt_statement = Some(prompt);
        self
    }

    pub(crate) fn check(&self) -> Result<(), EngineError> {
        if self.id.trim().is_empty() {
            return Err(EngineError::Invalid("a message needs an id".to_owned()));
        }
        if self.text.trim().is_empty() && self.parts.is_empty() {
            return Err(EngineError::Invalid("the message has no text".to_owned()));
        }
        for part in &self.parts {
            match part {
                SayPart::Data { media_type, .. } if media_type.trim().is_empty() => {
                    return Err(EngineError::Invalid(
                        "a data part names no media type".to_owned(),
                    ));
                }
                SayPart::File {
                    file_id,
                    media_type,
                    ..
                } if file_id.trim().is_empty() || media_type.trim().is_empty() => {
                    return Err(EngineError::Invalid(
                        "a file part needs an id and a media type".to_owned(),
                    ));
                }
                _ => {}
            }
        }
        if self
            .model
            .as_deref()
            .is_some_and(|alias| alias.trim().is_empty())
        {
            return Err(EngineError::Invalid(
                "the message names an empty model alias".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Where a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RunState {
    /// Started; no worker has taken it yet.
    Submitted,
    /// A worker steps it, or it waits on a timer or a child run.
    Working,
    /// It asked the person a question ([`RunInfo::question`]) and waits for
    /// [`answer`](crate::Engine::answer).
    Waiting,
    /// A hook asked the person to approve a tool call before it runs (ADR 0047 slice 5, ADR 0050
    /// slice H8): [`RunInfo::approval`] says which call, and the run waits for
    /// [`approve`](crate::Engine::approve). Not [`Waiting`](Self::Waiting): a free-text answer is
    /// read as a yes only when it is a clear one (`yes`, `ok`, ...), so a host shows a yes and a no
    /// rather than a text box.
    AwaitingApproval,
    /// It finished with its answer ([`RunInfo::output`]).
    Done,
    /// It failed ([`RunInfo::error`]).
    Failed,
    /// It was cancelled ([`RunInfo::error`] is the reason).
    Cancelled,
}

impl RunState {
    /// Whether the run has ended: nothing more happens to it.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }

    /// Whether the run waits for the person: a question ([`Waiting`](Self::Waiting)) or an approval
    /// ([`AwaitingApproval`](Self::AwaitingApproval)). A message sent to it is its answer.
    pub fn waits_for_the_person(self) -> bool {
        matches!(self, Self::Waiting | Self::AwaitingApproval)
    }

    fn of(state: &TaskState) -> Self {
        match state {
            TaskState::Unspecified | TaskState::Submitted => Self::Submitted,
            TaskState::Working => Self::Working,
            TaskState::InputRequired | TaskState::AuthRequired => Self::Waiting,
            TaskState::Completed => Self::Done,
            TaskState::Failed | TaskState::Rejected => Self::Failed,
            TaskState::Canceled => Self::Cancelled,
        }
    }
}

/// A run as the store has it now.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RunInfo {
    /// The run.
    pub run: RunId,
    /// Its conversation.
    pub conversation: ConversationId,
    /// Its state.
    pub state: RunState,
    /// The question, while it is [`Waiting`](RunState::Waiting); while it is
    /// [`AwaitingApproval`](RunState::AwaitingApproval), the question as a person would read it in
    /// text (the hook's words, then how to answer), through the redactor of
    /// [`EngineBuilder::step_io`](crate::EngineBuilder::step_io).
    pub question: Option<String>,
    /// The answer, once [`Done`](RunState::Done).
    pub output: Option<String>,
    /// Why it failed, or the reason it was cancelled.
    pub error: Option<String>,
    /// The call the person is asked to approve, while it is
    /// [`AwaitingApproval`](RunState::AwaitingApproval); `None` in every other state.
    pub approval: Option<ApprovalRequest>,
    /// The set the run asked while it is [`Waiting`](RunState::Waiting) on a `questions/v1` set
    /// (the `questions` tool, a consent): the typed set a host draws a step at a time and answers
    /// with [`answer_questions`](crate::Engine::answer_questions). [`question`](Self::question)
    /// holds the same set as the text a person can answer in words. `None` in every other state, for
    /// a plain question, and for a set that cannot be read.
    pub questions: Option<adam_questions::QuestionSet>,
}

/// A tool call a hook asked the person to approve ([`RunState::AwaitingApproval`]): what a host
/// shows beside a yes and a no, and the `call_id` its [`approve`](crate::Engine::approve) names.
///
/// Nothing in it is more than the call's step shows: `arguments` is what the step's input carries,
/// scrubbed by the redactor of [`EngineBuilder::step_io`](crate::EngineBuilder::step_io) and cut to
/// the contract's bounds (`None` when the steps carry no input), and `question` went through the same
/// redactor.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApprovalRequest {
    /// The call's id: what [`approve`](crate::Engine::approve) names, and the id of the call's step
    /// (`tool:<call id>`).
    pub call_id: String,
    /// The tool it calls.
    pub tool: String,
    /// What the hook asked, in its own words.
    pub question: String,
    /// The arguments the call runs with once approved (the ones the hooks left), as the call's step
    /// shows them; `None` when the steps carry no input.
    pub arguments: Option<serde_json::Map<String, serde_json::Value>>,
}

/// The person's answer to an approval ([`Engine::approve`](crate::Engine::approve)): a host has a
/// button for each. A closed enum: an approval is yes or no.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Run the call, once, with the arguments the request showed.
    Approve,
    /// Do not run it. The reason, when the person gave one, is what the model is told they
    /// answered; the run goes on without the call.
    Refuse(Option<String>),
}

impl Decision {
    /// A refusal with the person's reason.
    pub fn refuse_because(reason: impl Into<String>) -> Self {
        Self::Refuse(Some(reason.into()))
    }

    /// The text the run reads as the answer, as a person who typed it would have written it: `yes`
    /// for an approval; the reason for a refusal, or `no` with none. A reason that would itself read
    /// as a yes (`ok`) is sent as `no: ok`, so a refusal never runs the call.
    pub(crate) fn answer_text(&self) -> String {
        match self {
            Self::Approve => "yes".to_owned(),
            Self::Refuse(reason) => match reason.as_deref().map(str::trim) {
                None | Some("") => "no".to_owned(),
                Some(reason) if adam_llm_agent::approves(reason) => format!("no: {reason}"),
                Some(reason) => reason.to_owned(),
            },
        }
    }
}

impl RunInfo {
    pub(crate) fn of(task: &Task) -> Result<Self, EngineError> {
        let run = Uuid::parse_str(&task.id)
            .map(RunId)
            .map_err(|_| EngineError::internal("the runtime answered a run id that is no UUID"))?;
        let state = RunState::of(&task.status.state);
        let said = task
            .status
            .message
            .as_ref()
            .and_then(|m| m.text())
            .map(str::to_owned);
        let questions = match state {
            RunState::Waiting => task.status.message.as_ref().and_then(question_set),
            _ => None,
        };
        let (question, output, error) = match state {
            RunState::Waiting | RunState::AwaitingApproval => (said, None, None),
            RunState::Done => (None, said, None),
            RunState::Failed | RunState::Cancelled => (None, None, said),
            RunState::Submitted | RunState::Working => (None, None, None),
        };
        Ok(Self {
            run,
            conversation: ConversationId(task.context_id.clone()),
            state,
            question,
            output,
            error,
            approval: None,
            questions,
        })
    }

    /// The run as waiting for `approval`: a run the task says is [`Waiting`](RunState::Waiting),
    /// whose state says the question is a hook's approval.
    pub(crate) fn awaiting(mut self, approval: ApprovalRequest, question: Option<String>) -> Self {
        self.state = RunState::AwaitingApproval;
        self.question = question.or(self.question);
        self.approval = Some(approval);
        self
    }
}

/// The set `message` carries: its data part of the `questions/v1` media type, when the part reads as
/// a set. A part the contract's reader refuses is no set, and the run is read by its text.
fn question_set(message: &a2a::Message) -> Option<adam_questions::QuestionSet> {
    message.parts.iter().find_map(|part| match &part.content {
        a2a::PartContent::Data(data)
            if part.media_type.as_deref() == Some(adam_a2a::QUESTIONS_MEDIA_TYPE) =>
        {
            serde_json::from_value(data.clone()).ok()
        }
        _ => None,
    })
}

/// What [`send`](crate::Engine::send) did.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Turn {
    /// The conversation: the one given, or the new one a first message started.
    pub conversation: ConversationId,
    /// The run that has the message.
    pub run: RunId,
    /// What the message did.
    pub delivered: Delivered,
    /// The run as it was when the message was accepted.
    pub info: RunInfo,
}

/// What a [`send`](crate::Engine::send) did with its message. A closed enum: a new way of
/// delivering a message breaks a `match` on purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Delivered {
    /// It started the first run of a new conversation.
    Started,
    /// It started a new run that continues the conversation's latest, which had ended.
    Continued,
    /// It went to the conversation's open run, which was working when the engine looked just
    /// before (or a run started meanwhile): the run reads it at its next step.
    Steered,
    /// It went to the conversation's open run, which was waiting for an answer when the engine
    /// looked just before: it is that answer.
    Answered,
    /// The same `Say` (its id) had already started this run: nothing was written. A `Say` that
    /// went to an open run is delivered again instead, and the agent reads it once.
    Repeated,
}

/// Which runs [`list`](crate::Engine::list) answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ListQuery {
    /// Only the runs of this conversation.
    pub conversation: Option<ConversationId>,
    /// At most this many runs, 1 to [`MAX_PAGE_SIZE`]; `0` is [`DEFAULT_PAGE_SIZE`].
    pub page_size: usize,
    /// Continue after the page that gave this [`Page::next_page_token`].
    pub page_token: Option<String>,
}

/// The page size of a [`ListQuery`] that names none.
pub const DEFAULT_PAGE_SIZE: usize = adam_a2a::DEFAULT_PAGE_SIZE;

/// The largest page; a larger [`ListQuery::page_size`] is cut to it.
pub const MAX_PAGE_SIZE: usize = adam_a2a::MAX_PAGE_SIZE;

impl ListQuery {
    /// The first page of every run of the engine, [`DEFAULT_PAGE_SIZE`] at a time.
    pub fn new() -> Self {
        Self::default()
    }

    /// Only the runs of `conversation`.
    #[must_use]
    pub fn conversation(mut self, conversation: ConversationId) -> Self {
        self.conversation = Some(conversation);
        self
    }

    /// At most `size` runs a page.
    #[must_use]
    pub fn page_size(mut self, size: usize) -> Self {
        self.page_size = size;
        self
    }

    /// The page after the one that gave `token`.
    #[must_use]
    pub fn after(mut self, token: impl Into<String>) -> Self {
        self.page_token = Some(token.into());
        self
    }

    pub(crate) fn resolved_page_size(&self) -> usize {
        match self.page_size {
            0 => DEFAULT_PAGE_SIZE,
            n => n.min(MAX_PAGE_SIZE),
        }
    }
}

/// Which firings [`firings`](crate::Engine::firings) answers: the runs the agent's `schedules/`
/// fired (ADR 0060), which are no caller's and so not in [`list`](crate::Engine::list).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FiringQuery {
    /// Only the firings of the schedule of this name (the file's stem in `schedules/`).
    pub schedule: Option<String>,
    /// At most this many firings, 1 to [`MAX_PAGE_SIZE`]; `0` is [`DEFAULT_PAGE_SIZE`].
    pub page_size: usize,
    /// Continue after the page that gave this [`Page::next_page_token`].
    pub page_token: Option<String>,
}

impl FiringQuery {
    /// The first page of every firing of the agent, [`DEFAULT_PAGE_SIZE`] at a time.
    pub fn new() -> Self {
        Self::default()
    }

    /// Only the firings of the schedule `name`.
    #[must_use]
    pub fn schedule(mut self, name: impl Into<String>) -> Self {
        self.schedule = Some(name.into());
        self
    }

    /// At most `size` firings a page.
    #[must_use]
    pub fn page_size(mut self, size: usize) -> Self {
        self.page_size = size;
        self
    }

    /// The page after the one that gave `token`.
    #[must_use]
    pub fn after(mut self, token: impl Into<String>) -> Self {
        self.page_token = Some(token.into());
        self
    }

    pub(crate) fn resolved_page_size(&self) -> usize {
        match self.page_size {
            0 => DEFAULT_PAGE_SIZE,
            n => n.min(MAX_PAGE_SIZE),
        }
    }
}

/// A run one of the agent's schedules fired: the run as [`get`](crate::Engine::get) answers it,
/// and what fired it. Its [`RunInfo::conversation`] is the firing's own, not one to
/// [`send`](crate::Engine::send) to: a message to it is [`EngineError::NotFound`](crate::EngineError::NotFound).
/// Not `adam_schedule::Firing`, the scheduler's record of a due time it fired.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Firing {
    /// The run.
    pub info: RunInfo,
    /// The schedule and the due time it fired for.
    pub trigger: adam_schedule::Trigger,
}

/// What starts a child session ([`start_session`](crate::Engine::start_session)): which helper,
/// what the session is for, and whether it stays open after its first round.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StartSession {
    /// The helper, by the name [`helpers`](crate::Engine::helpers) lists.
    pub helper: String,
    /// One line, at most 80 characters: what the session is for, as the host shows it.
    pub description: String,
    /// Whether the session stays open, idle, after a round ends; otherwise it closes when its
    /// first round ends.
    pub keep_open: bool,
}

impl StartSession {
    /// A session of `helper` for `description`, closed when its first round ends.
    pub fn new(helper: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            helper: helper.into(),
            description: description.into(),
            keep_open: false,
        }
    }

    /// Keep the session open after each round, until it is closed.
    #[must_use]
    pub fn keep_open(mut self) -> Self {
        self.keep_open = true;
        self
    }
}

/// A helper a person may start a session with: a local subagent of the root.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SessionHelper {
    /// Its name, as [`StartSession::helper`] names it.
    pub name: String,
    /// What it does, from its file.
    pub description: String,
}

/// Where a child session is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SessionState {
    /// A round works.
    Working,
    /// Open, no round works: the next message starts one.
    Idle,
    /// Closed: it takes no more messages.
    Closed,
}

/// A child session of a conversation ([`sessions`](crate::Engine::sessions)).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SessionInfo {
    /// The session's id within its conversation.
    pub session: String,
    /// Its own conversation: where [`send`](crate::Engine::send) talks to it, and what
    /// [`close_session`](crate::Engine::close_session) and [`list`](crate::Engine::list) take.
    pub conversation: ConversationId,
    /// The helper that works it.
    pub helper: String,
    /// What it is for.
    pub description: String,
    /// Whether it stays open between rounds.
    pub keep_open: bool,
    /// Where it is.
    pub state: SessionState,
    /// How many rounds it has had.
    pub round: u32,
    /// Its latest round.
    pub latest: Option<RunId>,
}

impl SessionInfo {
    /// A session as the parent task's `child-sessions/v1` object lists it.
    pub(crate) fn of(entry: &serde_json::Value) -> Result<Self, EngineError> {
        let bad = |what: &str| EngineError::internal(format!("a session listed without {what}"));
        let text = |key: &str| {
            entry
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| bad(key))
        };
        let state = match entry.get("state").and_then(serde_json::Value::as_str) {
            Some("working") => SessionState::Working,
            Some("idle") => SessionState::Idle,
            Some("closed") => SessionState::Closed,
            _ => return Err(bad("a state")),
        };
        let round = entry.get("round");
        Ok(Self {
            session: text("session")?,
            conversation: ConversationId(text("contextId")?),
            helper: text("agent")?,
            description: text("description")?,
            keep_open: entry
                .get("keepOpen")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
            state,
            round: round
                .and_then(|r| r.get("number"))
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
            latest: round
                .and_then(|r| r.get("taskId"))
                .and_then(serde_json::Value::as_str)
                .and_then(|id| Uuid::parse_str(id).ok())
                .map(RunId),
        })
    }
}

/// One page of a listing, the most recently updated first.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Page<T> {
    /// The items of the page.
    pub items: Vec<T>,
    /// The token of the next page ([`ListQuery::after`]); `None` on the last one. It is bound to
    /// the query's filters: another filter refuses it.
    pub next_page_token: Option<String>,
    /// How many items match in all.
    pub total: usize,
}
