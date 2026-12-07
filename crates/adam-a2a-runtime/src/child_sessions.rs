//! `child-sessions/v1`: the sessions of an agent's helpers (ADR 0045) as A2A contexts and tasks.
//!
//! A session is a chain of runs of a helper agent that share one conversation
//! ([`adam_runtime::session_conversation_id`]). To a client that **activated** the extension, the
//! session is a **child context** and each of its rounds a task of it; the parent task carries the
//! list of its sessions. The contract is `docs/api/child-sessions-v1.md` of
//! `vymalo/another-agentic-system`.
//!
//! # Context ids
//!
//! | | Parent context `C` | Child context `K` of session `S` |
//! |---|---|---|
//! | the client says | `C` | `session_conversation_id(C, S)`, `<C escaped>/s/<S>` |
//! | the store keeps | `encode_conversation(subject, C)` | `session_conversation_id(encode_conversation(subject, C), S)` |
//!
//! `K` is reserved: a message to a root context that has that shape is refused whether or not the
//! extension is active, and a session cannot hold a session (`C` itself must not have the shape).
//! The caller owns `K` when the subject in the stored parent part is its own.
//!
//! # Requests
//!
//! | Request | Answer |
//! |---|---|
//! | a message to `C` with `start` | round 1 of a new session; no turn of the parent |
//! | a message to `K`, no `taskId` | to a working session: delivered into its round; to an idle one: the next round; to a closed one, or one the person may not write to (an agent's session that is not `open`, ADR 0089): `UnsupportedOperation` |
//! | a message to `K` with `close` | an idle session closes by a round of its own, a working one when its round ends (`cancel` first when asked); a person may close any session they see, whatever its mode |
//! | `taskId` of a round | the follow-up rules of any task, in context `K`; a working round of a closed session, or of one the person may not write to, takes no steer |
//! | `GetTask`, `SubscribeToTask`, `CancelTask` of a round | the round as a task; cancel is `Runtime::cancel` |
//! | `ListTasks {contextId: K}` | the rounds of the session; an unknown or foreign `K` is an empty page |
//!
//! Without activation every request about `K` or a round is `InvalidParams` (`TaskNotFound` for a
//! round of another caller), before anything is written, and a task carries nothing of this page.
//!
//! # A person's round is its own parent
//!
//! A round a person starts has no run of an agent behind it, so its parent is the round itself
//! ([`SessionView::started_outside_a_run`](adam_runtime::SessionView::started_outside_a_run)): no
//! run's end cancels it and no run waits for it. `by` is `person` for exactly those rounds.
//!
//! Such a round has no task of its own to find a worktree by, so the session's header names the run
//! whose workspace its rounds read ([`SessionHeader::workspace`], ADR 0045 slice 7): the latest task
//! of the parent context, which the start resolves (`context_workspace` in this module).
//! Every later round keeps it, so a session's rounds read one repository.

use std::collections::HashMap;
use std::time::Duration;

use a2a::{Message, Task, TaskState};
use adam_a2a::{BackendError, CHILD_SESSIONS_EXTENSION, Caller, ChildSessionInfo, ExtensionConfig};
use adam_core::{ConversationScope, RunId, RunQuery, RunRecord, Timestamp};
use adam_runtime::{
    CONTEXT_WINDOW_HEADROOM_TOKENS, CONTEXT_WINDOW_PROMPT_TOKENS, Inbound,
    MAX_SESSION_MAX_OUTPUT_TOKENS, MAX_SESSION_PAGE, MAX_SESSION_TOKEN_BUDGET,
    MAX_SESSION_TOOL_ENTRIES, MIN_SESSION_MAX_OUTPUT_TOKENS, MIN_SESSION_TOKEN_BUDGET,
    RoundOutcome, RunView, RuntimeError, SESSION_CLOSE_KIND, SESSION_EDIT_KIND, SESSION_STATE_KEY,
    SessionBounds, SessionConfig, SessionEditRequest, SessionEditor, SessionHeader, SessionLimits,
    SessionMode, SessionPatch, SessionState, SessionSummary, SessionView, closing_round_payload,
    editing_round_payload, parse_session_conversation_id, session_conversation_id,
};
use async_trait::async_trait;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::backend::{RuntimeTaskBackend, map_err};
use crate::convert::{decode_conversation, encode_conversation};
use crate::ids::task_id_for;
use crate::task_state;
/// The most characters of a session's description (the contract's bound).
pub const MAX_DESCRIPTION_CHARS: usize = 80;

/// The most rounds a session may have before a message to it is refused. A close is always
/// allowed, even at the limit, so a person can always end a session.
pub const MAX_SESSION_ROUNDS: u32 = 20;

/// The most sessions the parent task's object lists once the open ones are in: closed sessions,
/// most recently updated first.
const CLOSED_LISTED: usize = 16;

/// The most pages one workspace scan reads before it stops: a **loop-safety** guard, not a bound on
/// a context. A store answers a short page at the end of a context, so this only trips on a store
/// that never does — a broken adapter — which would otherwise spin forever. It is logged when it
/// trips, and it is 256 pages of [`WORKSPACE_PAGE`], far past any context a person produces.
const WORKSPACE_MAX_PAGES: usize = 256;

/// How many runs one page of that scan reads.
const WORKSPACE_PAGE: usize = 64;

/// The context key under which a request says its client **shows child sessions**: `true` when it
/// activated [`CHILD_SESSIONS_EXTENSION`], and `null` (which clears an earlier value) when it did
/// not. The loop keeps it as `adam_llm_agent::CHILD_SESSIONS_CONTEXT_KEY`, and a session it starts
/// is then one the person sees: a round of that kept-open session may ask them (ADR 0045
/// decision 9). A request to a child context writes no key: the round it starts is shown already.
pub const CONTEXT_CHILD_SESSIONS: &str = "vymalo.childSessions";

/// The context key under which a round carries the tools its session's `config` narrows (ADR 0054
/// slice 3): `{"tools": [..], "denyTools": [..]}`. It is the loop's
/// `adam_llm_agent::SESSION_TOOLS_CONTEXT_KEY` (a test keeps the two equal), written from the
/// header's config by `put_header` on every round a person starts, **over** whatever the
/// message's own context said: a person's request never sets it.
pub const CONTEXT_SESSION_TOOLS: &str = "vymalo.session.tools";

/// Put into `inbound` whether this request activated `child-sessions/v1`
/// ([`CONTEXT_CHILD_SESSIONS`]): `true` or `null`, so that a message that did not activate the
/// extension takes an earlier yes away.
pub(crate) fn shown_into(activated: bool, inbound: &mut Inbound) {
    if let Value::String(text) = &inbound.payload {
        inbound.payload = json!({ "text": text });
    }
    let Some(payload) = inbound.payload.as_object_mut() else {
        return;
    };
    let Some(context) = payload
        .entry("context")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
    else {
        return;
    };
    context.insert(
        CONTEXT_CHILD_SESSIONS.to_owned(),
        if activated {
            Value::Bool(true)
        } else {
            Value::Null
        },
    );
}

/// How many times a request that finds its session changing under it looks again.
const ATTEMPTS: usize = 3;

/// One helper a person may start a session with.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChildSessionAgent {
    /// The name the card lists and a `start` names.
    pub name: String,
    /// The name the helper's runs are registered under on the runtime (`coder/reviewer`).
    pub agent: String,
    /// What the helper does, for the card.
    pub description: String,
    /// The time limit of each of its rounds.
    pub within: Option<Duration>,
    /// Whether a round of it works on a task of another agent, which a cancel of the round or an
    /// idle expiry does not stop by itself: the process that serves the front holds no endpoint, so
    /// a reader of such a session starts a closing round, which a worker steps and which cancels it.
    pub remote: bool,
    /// What a `start.config` for this helper is held to ([ADR 0054], decision 2), as the assembly
    /// computed it from the helper's folder and the deployment. `None` when the process that serves
    /// the front does not know them (a role that binds no agent): such a helper takes **no**
    /// `start.config`, which fails closed.
    ///
    /// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
    pub bounds: Option<SessionBounds>,
}

impl ChildSessionAgent {
    /// A helper listed as `name` whose runs are registered as `agent`, with no time limit.
    pub fn new(
        name: impl Into<String>,
        agent: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            agent: agent.into(),
            description: description.into(),
            within: None,
            remote: false,
            bounds: None,
        }
    }

    /// What a `start.config` for this helper is held to, by [`SessionBounds::admit`], the function
    /// the model's `subagent_start` uses too.
    #[must_use]
    pub fn with_bounds(mut self, bounds: SessionBounds) -> Self {
        self.bounds = Some(bounds);
        self
    }

    /// Mark the helper as one whose rounds work on a task of another agent.
    #[must_use]
    pub fn remote(mut self) -> Self {
        self.remote = true;
        self
    }

    /// The time limit of each of its rounds.
    #[must_use]
    pub fn within(mut self, within: Duration) -> Self {
        self.within = Some(within);
        self
    }
}

/// The helpers an agent serves `child-sessions/v1` for, and its limits.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChildSessions {
    agents: Vec<ChildSessionAgent>,
    max_open: u32,
    max_working: u32,
    max_rounds: u32,
    listing_page: usize,
}

impl ChildSessions {
    /// The helpers (each name once, none blank, each registered name once) and the most sessions
    /// open in one parent context (1 or more).
    ///
    /// # Errors
    ///
    /// The sentence that says what is wrong: no helper, a blank or repeated name, a repeated
    /// registered name, or `max_open` of 0.
    pub fn new(
        agents: impl IntoIterator<Item = ChildSessionAgent>,
        max_open: u32,
    ) -> Result<Self, String> {
        let agents: Vec<_> = agents.into_iter().collect();
        if agents.is_empty() {
            return Err("child-sessions/v1 needs at least one helper".into());
        }
        if max_open == 0 {
            return Err("child-sessions/v1 needs maxOpen of at least 1".into());
        }
        for (at, a) in agents.iter().enumerate() {
            if a.name.trim().is_empty() || a.agent.is_empty() {
                return Err("a helper needs a name and a registered agent".into());
            }
            if agents[..at]
                .iter()
                .any(|b| b.name == a.name || b.agent == a.agent)
            {
                return Err(format!("the helper `{}` is listed twice", a.name));
            }
        }
        Ok(Self {
            agents,
            max_open,
            // The tools' default until `with_limits`, so the two agree; never more than may be open.
            max_working: max_open.min(SessionLimits::default().max_working()),
            max_rounds: MAX_SESSION_ROUNDS,
            listing_page: MAX_SESSION_PAGE,
        })
    }

    /// How many sessions one read of the listing asks for (default 100, the most the runtime
    /// gives). Smaller only to test paging.
    #[doc(hidden)]
    #[must_use]
    pub fn with_listing_page(mut self, page: usize) -> Self {
        self.listing_page = page.clamp(1, MAX_SESSION_PAGE);
        self
    }

    /// The most rounds a session may have (default [`MAX_SESSION_ROUNDS`]), at least 2.
    #[must_use]
    pub fn with_max_rounds(mut self, max_rounds: u32) -> Self {
        self.max_rounds = max_rounds.max(2);
        self
    }

    /// The deployment's limits ([`SessionLimits`]): the card's `maxOpen`, the most rounds working
    /// at once and the most rounds a session may have. A person's start, or a message that would
    /// start a round, past `max_working` is refused with `UnsupportedOperation`. Without it the
    /// front uses the tools' defaults (16 open, 4 working, 20 rounds), with `max_working` at most
    /// `max_open`.
    ///
    /// Pass the root's *effective* limits (`Assembly::session_limits()` or
    /// `AgentDef::effective_session_limits()`), which the file may have lowered, so that the card
    /// and the tools agree, and not the deployment's `SessionSettings::limits`:
    /// `AgentDef::child_sessions` in `adam-assembly` does it.
    #[must_use]
    pub fn with_limits(mut self, limits: SessionLimits) -> Self {
        self.max_open = limits.max_open();
        self.max_working = limits.max_working();
        self.max_rounds = limits.max_rounds();
        self
    }

    /// The bounds of each helper, by the name the card lists (`Assembly::session_bounds`): what a
    /// `start.config` is held to. A name no helper has is ignored; a helper not named keeps what it
    /// had.
    #[must_use]
    pub fn with_bounds(
        mut self,
        bounds: impl IntoIterator<Item = (String, SessionBounds)>,
    ) -> Self {
        for (name, bounds) in bounds {
            if let Some(agent) = self.agents.iter_mut().find(|a| a.name == name) {
                agent.bounds = Some(bounds);
            }
        }
        self
    }

    /// The helpers, in the order the card lists them.
    pub fn agents(&self) -> &[ChildSessionAgent] {
        &self.agents
    }

    /// The card entry, `None` only when the contract's bounds are not met.
    pub fn card_extension(&self) -> Option<ExtensionConfig> {
        let listed: Vec<_> = self
            .agents
            .iter()
            .map(|a| {
                let info = ChildSessionInfo::new(a.name.clone(), a.description.clone());
                match config_of(a) {
                    Some(config) => info.with_config(config),
                    None => info,
                }
            })
            .collect();
        ExtensionConfig::child_sessions(&listed, self.max_open)
    }

    fn by_name(&self, name: &str) -> Option<&ChildSessionAgent> {
        self.agents.iter().find(|a| a.name == name)
    }

    fn by_registered(&self, agent: &str) -> Option<&ChildSessionAgent> {
        self.agents.iter().find(|a| a.agent == agent)
    }

    fn registered(&self) -> Vec<&str> {
        self.agents.iter().map(|a| a.agent.as_str()).collect()
    }

    pub(crate) fn names_exist_in(&self, registered: &[String]) -> Result<(), String> {
        for a in &self.agents {
            if !registered.contains(&a.agent) {
                return Err(a.agent.clone());
            }
        }
        Ok(())
    }
}

/// The options a helper's card entry lists, with the bound of each (the contract's
/// `agents[].config`, section 1): what a client may ask in a `start.config` or an `edit`, so that it
/// can draw a form. `None` when this build takes no option of that helper — its bounds are not known
/// here, so any `start.config` is refused — and the member is then left off the card.
///
/// Only the options this build's front **takes** are listed ([`CONFIG_OPTIONS`]), so a client that
/// sends only what the card lists is never refused. A remote helper takes only `timeLimit` and
/// `maxRounds` ([ADR 0054], decision 4), so its entry lists only those. `tools` and `denyTools` are
/// listed only when every name the helper can be offered is known: a partial set would offer less
/// than the helper takes, and a set longer than a request may name ([`MAX_SESSION_TOOL_ENTRIES`])
/// would refuse a client that sends all of it. `sessionSend` is not listed at all: a boolean is
/// neither of the two forms a member may take ([`CONFIG_BOOLS`]).
///
/// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
fn config_of(helper: &ChildSessionAgent) -> Option<Value> {
    let bounds = helper.bounds.as_ref()?;
    // The largest answer the helper admits, which is what a context window must leave room for: a
    // folder that names no cap leaves it to the model, so the ADR's own ceiling stands.
    let output = if bounds.max_output_tokens == 0 {
        MAX_SESSION_MAX_OUTPUT_TOKENS
    } else {
        bounds.max_output_tokens
    };
    let mut config = Map::new();
    if !helper.remote {
        config.insert(
            "maxTurns".to_owned(),
            range(1, Some(u64::from(bounds.max_turns))),
        );
        config.insert(
            "maxToolCalls".to_owned(),
            range(1, Some(u64::from(bounds.max_tool_calls))),
        );
        config.insert(
            "maxOutputTokens".to_owned(),
            range(
                u64::from(MIN_SESSION_MAX_OUTPUT_TOKENS),
                Some(u64::from(output)),
            ),
        );
        // The floor is the prompt, the largest answer and the headroom; the ceiling is the model's
        // window, which no role that serves the front knows, so it is absent.
        config.insert(
            "contextWindow".to_owned(),
            range(
                u64::from(CONTEXT_WINDOW_PROMPT_TOKENS)
                    + u64::from(output)
                    + u64::from(CONTEXT_WINDOW_HEADROOM_TOKENS),
                bounds.context_window.map(u64::from),
            ),
        );
        config.insert(
            "maxParallelToolCalls".to_owned(),
            range(1, Some(u64::from(bounds.max_parallel_tool_calls))),
        );
        config.insert(
            "tokenBudget".to_owned(),
            range(
                MIN_SESSION_TOKEN_BUDGET,
                Some(bounds.token_budget.unwrap_or(MAX_SESSION_TOKEN_BUDGET)),
            ),
        );
        if bounds.tools_complete && !bounds.tools.is_empty() {
            let names: Vec<&str> = bounds
                .tools
                .iter()
                .take(MAX_SESSION_TOOL_ENTRIES)
                .map(String::as_str)
                .collect();
            config.insert("tools".to_owned(), json!(names));
            config.insert("denyTools".to_owned(), json!(names));
        }
    }
    config.insert(
        "maxRounds".to_owned(),
        range(1, Some(u64::from(bounds.max_rounds))),
    );
    // A folder that names no limit (`0`) sets none, so the range has no upper bound.
    config.insert(
        "timeLimit".to_owned(),
        range(
            1,
            (bounds.time_limit > 0).then_some(u64::from(bounds.time_limit)),
        ),
    );
    Some(Value::Object(config))
}

/// A range of whole numbers, `{"min": .., "max": ..}`, `max` left out when there is no ceiling.
fn range(min: u64, max: Option<u64>) -> Value {
    match max {
        Some(max) => json!({ "min": min, "max": max }),
        None => json!({ "min": min }),
    }
}

// ---------------------------------------------------------------------------
// Context ids
// ---------------------------------------------------------------------------

/// What a context id the client sent is.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ContextKind {
    /// An ordinary context.
    Root,
    /// The child context of session `.1` of parent context `.0`.
    Child(String, RunId),
    /// A child context of a child context, which no session can have.
    TooDeep,
}

pub(crate) fn kind_of(context: &str) -> ContextKind {
    let Some((parent, session)) = parse_session_conversation_id(context) else {
        return ContextKind::Root;
    };
    if parse_session_conversation_id(&parent).is_some() {
        return ContextKind::TooDeep;
    }
    ContextKind::Child(parent, session)
}

/// The stored conversation id of the parent context `context` of `subject`.
fn parent_conversation(subject: &str, context: &str) -> String {
    encode_conversation(subject, context)
}

/// The child context and session a stored session conversation id names, when `subject` owns it:
/// `(parent context, session, child context)`.
fn owned_session_conversation(
    subject: &str,
    conversation: &str,
) -> Option<(String, RunId, String)> {
    let (parent, session) = parse_session_conversation_id(conversation)?;
    let (owner, context) = decode_conversation(&parent)?;
    if owner != subject || parse_session_conversation_id(&context).is_some() {
        return None;
    }
    let child = session_conversation_id(&context, session);
    Some((context, session, child))
}

// ---------------------------------------------------------------------------
// What a message asks
// ---------------------------------------------------------------------------

/// A `start`, read.
// No `Eq`: the config carries a `temperature`, an `f32`.
#[derive(Debug, PartialEq)]
pub(crate) struct Start {
    pub agent: String,
    pub description: String,
    /// `start.mode`, or what `start.keepOpen` meant: `one_shot` or `open`, never `sealed`.
    pub mode: SessionMode,
    /// What the person asked of the session, already admitted by the helper's bounds; `None` when
    /// they asked nothing, which is the folder's settings.
    pub config: Option<SessionConfig>,
}

/// What a message asks of the child-sessions extension.
// No `Eq`: `Start` carries a config whose `temperature` is an `f32`.
#[derive(Debug, PartialEq)]
pub(crate) enum Asked {
    Nothing,
    Start(Box<Start>),
    Close {
        cancel: bool,
        /// Delete the session instead of only closing it ([ADR 0054], decision 10): it implies
        /// `cancel`, and the session is then gone from every listing.
        ///
        /// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
        delete: bool,
    },
    /// An edit of the session's config ([ADR 0054], decision 11): the patch the message carries,
    /// held to the helper's bounds where the session is known. Boxed, as `Start` is: a patch is
    /// wide and every other variant is not.
    ///
    /// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
    Edit {
        patch: Box<SessionPatch>,
    },
}

fn members(message: &Message) -> Result<Option<&Value>, String> {
    let Some(entry) = message
        .metadata
        .as_ref()
        .and_then(|m| m.get(CHILD_SESSIONS_EXTENSION))
    else {
        return Ok(None);
    };
    if !entry.is_object() {
        return Err(format!(
            "the metadata under {CHILD_SESSIONS_EXTENSION} is not an object"
        ));
    }
    Ok(Some(entry))
}

/// What `message` asks. Unknown members are ignored; `start`, `close` and `edit` are objects of the
/// contract's members, and a message asks one of them at most.
pub(crate) fn asked(message: &Message, sessions: &ChildSessions) -> Result<Asked, String> {
    let Some(entry) = members(message)? else {
        return Ok(Asked::Nothing);
    };
    let (start, close, edit) = (entry.get("start"), entry.get("close"), entry.get("edit"));
    let asked = [start.is_some(), close.is_some(), edit.is_some()];
    if asked.iter().filter(|asked| **asked).count() > 1 {
        return Err("a message starts, closes or edits a session, not two of them".into());
    }
    match (start, close, edit) {
        (Some(start), _, _) => {
            parse_start(start, sessions).map(|start| Asked::Start(Box::new(start)))
        }
        (_, Some(close), _) => {
            parse_close(close).map(|(cancel, delete)| Asked::Close { cancel, delete })
        }
        (_, _, Some(edit)) => parse_edit(edit).map(|patch| Asked::Edit {
            patch: Box::new(patch),
        }),
        _ => Ok(Asked::Nothing),
    }
}

fn parse_start(start: &Value, sessions: &ChildSessions) -> Result<Start, String> {
    let object = start
        .as_object()
        .ok_or("`start` is not an object: {agent, description, mode}")?;
    let agent = object
        .get("agent")
        .and_then(Value::as_str)
        .ok_or("`start.agent` is missing: it is a string")?;
    if sessions.by_name(agent).is_none() {
        let names: Vec<&str> = sessions.agents.iter().map(|a| a.name.as_str()).collect();
        return Err(format!(
            "no helper `{}`; `start.agent` is one of: {}",
            agent.chars().take(80).collect::<String>().escape_debug(),
            names.join(", ")
        ));
    }
    let description = object
        .get("description")
        .and_then(Value::as_str)
        .ok_or("`start.description` is missing: it is a string")?;
    if description.trim().is_empty() {
        return Err("`start.description` is blank".into());
    }
    if description.chars().any(char::is_control) {
        return Err("`start.description` is one line without control characters".into());
    }
    let length = description.chars().count();
    if length > MAX_DESCRIPTION_CHARS {
        return Err(format!(
            "`start.description` is {length} characters; at most {MAX_DESCRIPTION_CHARS}"
        ));
    }
    let mode = start_mode(object)?;
    let config = match object.get("config") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let helper = sessions
                .by_name(agent)
                .ok_or("`start.agent` names no helper")?;
            parse_config(value, helper)?
        }
    };
    Ok(Start {
        agent: agent.to_owned(),
        description: description.trim().to_owned(),
        mode,
        config,
    })
}

/// The mode of a person's `start` ([ADR 0089] decision 2): `start.mode`, else what `start.keepOpen`
/// meant (read for one release: `true` is `open`, `false` is `one_shot`), else `one_shot`; both
/// given and disagreeing is refused naming both. `sealed` is refused: it leaves the session to the
/// agent that started it, and a person's session has no such agent.
///
/// [ADR 0089]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0089-every-child-is-a-session-and-the-one-shot-subagent-tool-goes.md
fn start_mode(start: &Map<String, Value>) -> Result<SessionMode, String> {
    let words = || SessionMode::ALL.map(SessionMode::as_str).join(", ");
    let asked = match start.get("mode") {
        None | Some(Value::Null) => None,
        Some(Value::String(word)) => Some(SessionMode::parse(word).ok_or_else(|| {
            format!(
                "`start.mode` is one of: {}; not `{}`",
                words(),
                word.chars().take(80).collect::<String>().escape_debug()
            )
        })?),
        Some(_) => return Err(format!("`start.mode` is one of: {}", words())),
    };
    let kept = match start.get("keepOpen") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(keep)) => Some(*keep),
        Some(_) => return Err("`start.keepOpen` is true or false".into()),
    };
    let mode = match (asked, kept) {
        (Some(mode), Some(keep)) if mode != SessionMode::of_keep_open(keep) => {
            return Err(format!(
                "`start.keepOpen` ({keep}) and `start.mode` ({mode}) disagree: `keepOpen` {keep} \
                 is mode {}; give `mode` alone",
                SessionMode::of_keep_open(keep)
            ));
        }
        (asked, kept) => asked
            .or(kept.map(SessionMode::of_keep_open))
            .unwrap_or_default(),
    };
    match mode {
        SessionMode::Sealed => Err(
            "`start.mode` sealed leaves a session to the agent that started it; a session a \
             person starts is one_shot or open"
                .into(),
        ),
        SessionMode::OneShot | SessionMode::Open => Ok(mode),
    }
}

/// The session object's members that say who may write to it ([ADR 0089] decision 2): `mode`,
/// and the `keepOpen` it means, which a client of before reads.
///
/// [ADR 0089]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0089-every-child-is-a-session-and-the-one-shot-subagent-tool-goes.md
pub(crate) fn put_mode(object: &mut Value, mode: SessionMode) {
    object["mode"] = json!(mode.as_str());
    object["keepOpen"] = json!(mode.keeps_open());
}

/// The refusal of a person's message to `view`'s session when the person may not write to it
/// ([`SessionHeader::takes_person_messages`], ADR 0089): an agent started it and it is not `open`.
/// `None` when they may, and for a session with no header, which is kept open.
fn refused_to_the_person(view: &SessionView) -> Option<BackendError> {
    let header = view.header.as_ref()?;
    (!header.takes_person_messages()).then(|| {
        BackendError::UnsupportedOperation(format!(
            "session {} is {}: only the agent that started it writes to it",
            view.id, header.mode
        ))
    })
}

/// The options of `start.config`, as the wire spells them, and as the model's tool and the
/// refusals of [`SessionBounds::admit`] spell them.
const CONFIG_OPTIONS: [(&str, &str); 13] = [
    ("maxTurns", "max_turns"),
    ("maxToolCalls", "max_tool_calls"),
    ("maxOutputTokens", "max_output_tokens"),
    ("contextWindow", "context_window"),
    ("maxParallelToolCalls", "max_parallel_tool_calls"),
    ("timeLimit", "time_limit"),
    ("maxRounds", "max_rounds"),
    ("tokenBudget", "token_budget"),
    ("tools", "tools"),
    ("denyTools", "deny_tools"),
    ("reasoningEffort", "reasoning_effort"),
    ("temperature", "temperature"),
    ("sessionSend", "session_send"),
];

/// The members of `start.config` that are a **boolean** rather than a number: `sessionSend`
/// (session messaging, card C11), the person's switch on one session's `session_send` tool.
///
/// A boolean is neither of the two forms a card's `agents[].config` may hold (a range of whole
/// numbers, a set of names), so a helper's card entry does not list it
/// ([`config_of`]): a client that knows the option sends `true` or `false`, and one that does not
/// leaves it out, which is `true`.
const CONFIG_BOOLS: [&str; 1] = ["sessionSend"];

/// The members of `start.config` that are lists of tool names rather than numbers.
const CONFIG_LISTS: [&str; 2] = ["tools", "denyTools"];

/// The members of `start.config` that are a word rather than a whole number: `reasoningEffort`,
/// one of the seven levels (ADR 0063), whose shape `SessionBounds::admit` checks.
const CONFIG_WORDS: [&str; 1] = ["reasoningEffort"];

/// The members of `start.config` that are a number **with a fraction**: `temperature` (ADR 0054
/// slice 12b). Whether the alias declares a range for it is refused at the next model call, not
/// here: the range is a fact of the deployment's profiles.
const CONFIG_FRACTIONS: [&str; 1] = ["temperature"];

/// The options a remote helper refuses: every one but `timeLimit` and `maxRounds` (ADR 0054
/// decision 4), the rule `subagent_start` applies to a remote subagent.
const REMOTE_REFUSED: [&str; 11] = [
    "maxTurns",
    "maxToolCalls",
    "maxOutputTokens",
    "contextWindow",
    "maxParallelToolCalls",
    "tokenBudget",
    "reasoningEffort",
    "temperature",
    "tools",
    "denyTools",
    "sessionSend",
];

/// `start.config`, read and admitted ([ADR 0054], decisions 1 and 2): **an unknown member is
/// refused** (an ignored narrowing fails open), and the values are held to the helper's bounds by
/// [`SessionBounds::admit`], the one function the model's tool uses, with its words naming
/// `start.config.<member>`. `None` when no option is asked for.
///
/// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
fn parse_config(
    value: &Value,
    helper: &ChildSessionAgent,
) -> Result<Option<SessionConfig>, String> {
    let object = value
        .as_object()
        .ok_or("`start.config` is not an object of options")?;
    let mut wire = serde_json::Map::new();
    for (key, value) in object {
        if !CONFIG_OPTIONS.iter().any(|(camel, _)| camel == key) {
            let options: Vec<&str> = CONFIG_OPTIONS.iter().map(|(camel, _)| *camel).collect();
            return Err(format!(
                "`start.config.{}` is not an option; the options are: {}",
                key.chars().take(80).collect::<String>().escape_debug(),
                options.join(", ")
            ));
        }
        if CONFIG_WORDS.contains(&key.as_str()) {
            if value.is_null() {
                continue;
            }
            let word = value.as_str().is_some_and(|word| !word.trim().is_empty());
            if !word {
                return Err(format!(
                    "`start.config.{key}` is a word: a reasoning level, not a number"
                ));
            }
            wire.insert(key.clone(), value.clone());
            continue;
        }
        if CONFIG_LISTS.contains(&key.as_str()) {
            if value.is_null() {
                continue;
            }
            let named = value.as_array().is_some_and(|entries| {
                entries
                    .iter()
                    .all(|entry| entry.as_str().is_some_and(|name| !name.trim().is_empty()))
            });
            if !named {
                return Err(format!(
                    "`start.config.{key}` is a list of tool names or patterns, none blank"
                ));
            }
            wire.insert(key.clone(), value.clone());
            continue;
        }
        if CONFIG_FRACTIONS.contains(&key.as_str()) {
            if value.is_null() {
                continue;
            }
            let finite = value.as_f64().is_some_and(f64::is_finite);
            if !finite {
                return Err(format!(
                    "`start.config.{key}` is a number with a fraction, like 0.7"
                ));
            }
            wire.insert(key.clone(), value.clone());
            continue;
        }
        if CONFIG_BOOLS.contains(&key.as_str()) {
            if value.is_null() {
                continue;
            }
            if !value.is_boolean() {
                return Err(format!(
                    "`start.config.{key}` is a boolean: `true` or `false`"
                ));
            }
            wire.insert(key.clone(), value.clone());
            continue;
        }
        match value {
            Value::Null => continue,
            // A whole number: 32 bits, but `tokenBudget`, which counts tokens and goes to 2^53 − 1.
            // A `0` goes on to `admit`, which says it by option.
            Value::Number(n)
                if n.as_u64().is_some_and(|n| {
                    if key == "tokenBudget" {
                        n <= adam_runtime::MAX_SESSION_TOKEN_BUDGET
                    } else {
                        u32::try_from(n).is_ok()
                    }
                }) => {}
            _ => {
                let most = if key == "tokenBudget" {
                    adam_runtime::MAX_SESSION_TOKEN_BUDGET
                } else {
                    u64::from(u32::MAX)
                };
                return Err(format!(
                    "`start.config.{key}` is a whole number, at most {most}"
                ));
            }
        }
        wire.insert(key.clone(), value.clone());
    }
    let asked =
        SessionConfig::from_value(Value::Object(wire)).map_err(|why| why.message().to_owned())?;
    if asked.is_empty() {
        return Ok(None);
    }
    if helper.remote
        && let Some(option) = REMOTE_REFUSED
            .iter()
            .find(|option| object.get(**option).is_some_and(|v| !v.is_null()))
    {
        return Err(format!(
            "`start.config.{option}` is not an option of a remote helper; it takes only \
             timeLimit and maxRounds"
        ));
    }
    let Some(bounds) = &helper.bounds else {
        return Err(
            "`start.config` is not available for this helper: its bounds are not known here".into(),
        );
    };
    let admitted = bounds.admit(asked).map_err(|why| {
        // Its words name `config.<snake_name>`; here the member is `start.config.<camelName>`.
        let mut words = why.message().to_owned();
        for (camel, snake) in CONFIG_OPTIONS {
            words = words.replace(&format!("config.{snake}"), &format!("start.config.{camel}"));
        }
        words
    })?;
    Ok(Some(admitted))
}

/// `config` as the A2A session object says it: camelCase, only the options that are set. `None`
/// when none is, so the key is left out.
pub(crate) fn config_value(config: &SessionConfig) -> Option<Value> {
    if config.is_empty() {
        return None;
    }
    serde_json::to_value(config).ok()
}

/// `edit`, read ([ADR 0054], decision 11): an object of one member, `config`, a **patch** whose
/// members are `null` (return that option to the helper's own) or a value. An unknown member is
/// refused, as in `start.config`; the bounds are checked where the session is known.
///
/// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
fn parse_edit(edit: &Value) -> Result<SessionPatch, String> {
    let object = edit
        .as_object()
        .ok_or("`edit` is not an object: {config}")?;
    if let Some(other) = object.keys().find(|key| key.as_str() != "config") {
        return Err(format!(
            "`edit.{}` is not a member; `edit` takes only `config`",
            other.chars().take(80).collect::<String>().escape_debug()
        ));
    }
    let config = object
        .get("config")
        .ok_or("`edit.config` is missing: it is an object of the options to change")?;
    let members = config
        .as_object()
        .ok_or("`edit.config` is not an object of options")?;
    for key in members.keys() {
        if !CONFIG_OPTIONS.iter().any(|(camel, _)| camel == key) {
            let options: Vec<&str> = CONFIG_OPTIONS.iter().map(|(camel, _)| *camel).collect();
            return Err(format!(
                "`edit.config.{}` is not an option; the options are: {}",
                key.chars().take(80).collect::<String>().escape_debug(),
                options.join(", ")
            ));
        }
    }
    let patch = SessionPatch::from_value(config.clone()).map_err(|why| why.message().to_owned())?;
    if patch.is_empty() {
        return Err(
            "`edit.config` names no option: name the ones to change, or set a member to null to \
             return it to the helper's own"
                .into(),
        );
    }
    Ok(patch)
}

/// `close`, read: `cancel` stops a working round first, `delete` deletes the session instead of only
/// closing it ([ADR 0054], decision 10) and implies `cancel`, as the model's `subagent_close` does.
/// Unknown members are ignored (the contract says so of `close`).
///
/// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
fn parse_close(close: &Value) -> Result<(bool, bool), String> {
    let object = close
        .as_object()
        .ok_or("`close` is not an object: {cancel, delete}")?;
    let flag = |member: &str| match object.get(member) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(set)) => Ok(*set),
        Some(_) => Err(format!("`close.{member}` is true or false")),
    };
    let cancel = flag("cancel")?;
    let delete = flag("delete")?;
    // `delete: true` implies `cancel: true` (ADR 0054 decision 10): a working round is stopped, and
    // the session's tombstone is written in the same commit, so the session is gone the moment its
    // round stops.
    Ok((cancel || delete, delete))
}

/// How a session reads on the wire: `working`, `idle` or `closed`.
///
/// A session is closed when it is, or when its latest round is the one that closes it; a session
/// that was asked to close while its round works is still `working` (and its rounds say `closing`).
pub(crate) fn wire_state(state: SessionState, latest_closes: bool) -> &'static str {
    match state {
        SessionState::Closed => "closed",
        _ if latest_closes => "closed",
        SessionState::Idle => "idle",
        SessionState::Working => "working",
    }
}

/// The sessions a parent object lists: those not closed on the wire (working, idle, or a round
/// still ending after a close), then the most recent [`CLOSED_LISTED`] closed ones. The input is
/// in the runtime's order, so closed ones are already newest first.
fn select_listed(listed: Vec<SessionSummary>) -> Vec<SessionSummary> {
    let (mut open, closed): (Vec<_>, Vec<_>) = listed
        .into_iter()
        .partition(|s| wire_state(s.state, s.closes()) != "closed");
    open.extend(closed.into_iter().take(CLOSED_LISTED));
    open
}

pub(crate) fn a2a_state_word(state: &TaskState) -> Value {
    serde_json::to_value(state).unwrap_or(Value::Null)
}

// ---------------------------------------------------------------------------
// The backend
// ---------------------------------------------------------------------------

/// A round of a session of the caller, located.
pub(crate) struct Round {
    pub run: RunId,
    pub view: RunView,
    /// The child context.
    pub context: String,
    pub parent_context: String,
    pub session: RunId,
    pub by_person: bool,
}

/// Where one page of a workspace scan comes from: the store, in the front, and a stub in the tests
/// (a page that never ends is the one case the loop-safety guard exists for).
#[async_trait]
trait ContextPages {
    /// The next page after `after`, in the store's `(updated_at, id)` descending order, of at most
    /// `limit` runs.
    async fn page(
        &self,
        after: Option<(Timestamp, RunId)>,
        limit: usize,
    ) -> Result<Vec<RunRecord>, BackendError>;
}

/// The runs of one agent in one conversation, page by page.
struct StorePages<'a> {
    store: &'a dyn adam_core::Store,
    agent: &'a str,
    parent: &'a str,
}

#[async_trait]
impl ContextPages for StorePages<'_> {
    async fn page(
        &self,
        after: Option<(Timestamp, RunId)>,
        limit: usize,
    ) -> Result<Vec<RunRecord>, BackendError> {
        let query = RunQuery {
            after,
            ..RunQuery::new(
                self.agent.to_owned(),
                ConversationScope::Exact(self.parent.to_owned()),
                limit,
            )
        };
        self.store
            .list_runs(&query)
            .await
            .map_err(|e| map_err(e.into()))
    }
}

/// The latest task of a context: the best `(created_at, id)` **root** over every page of it, or
/// `None` when the context holds no root run at all — which is the single meaning of `None` here.
///
/// A page is ordered by `updated_at`, and the selection is by `created_at`, so the scan cannot stop
/// at the first root it sees: it reads the context to its end and keeps the best. [`WORKSPACE_PAGE`]
/// is the page size; the scan stops when a page comes back short, which is the store's own statement
/// that the context ended. [`WORKSPACE_MAX_PAGES`] is the loop-safety guard for a store that never
/// makes that statement, and it is logged when it trips.
async fn best_root_of(pages: &impl ContextPages) -> Result<Option<RunId>, BackendError> {
    let mut best: Option<(Timestamp, RunId)> = None;
    let mut after: Option<(Timestamp, RunId)> = None;
    for read in 0..WORKSPACE_MAX_PAGES {
        let page = pages.page(after, WORKSPACE_PAGE).await?;
        let Some(last) = page.last() else {
            return Ok(best.map(|(_, id)| id));
        };
        for run in &page {
            if run.parent_id.is_none()
                && best.is_none_or(|(at, id)| (run.created_at, run.id) > (at, id))
            {
                best = Some((run.created_at, run.id));
            }
        }
        after = Some((last.updated_at, last.id));
        if page.len() < WORKSPACE_PAGE {
            return Ok(best.map(|(_, id)| id));
        }
        if read + 1 == WORKSPACE_MAX_PAGES {
            tracing::warn!(
                pages = WORKSPACE_MAX_PAGES,
                "a context's runs never came to an end: the workspace scan stopped"
            );
        }
    }
    Ok(best.map(|(_, id)| id))
}

impl RuntimeTaskBackend {
    fn sessions(&self) -> Result<&ChildSessions, BackendError> {
        self.child_sessions
            .as_ref()
            .ok_or_else(|| BackendError::InvalidParams("this agent has no child sessions".into()))
    }

    /// Whether `caller` activated the extension and this agent serves it.
    pub(crate) fn sessions_activated(&self, caller: &Caller) -> bool {
        self.child_sessions.is_some() && caller.has_extension(CHILD_SESSIONS_EXTENSION)
    }

    /// The round behind `task_id`, if it is one of a session of a helper of this agent and of the
    /// caller. Judged from the raw record first: a record that is not the caller's is never
    /// decoded.
    pub(crate) async fn round_of(
        &self,
        caller: &Caller,
        task_id: &str,
    ) -> Result<Option<Round>, BackendError> {
        let Some(sessions) = &self.child_sessions else {
            return Ok(None);
        };
        let Ok(uuid) = Uuid::parse_str(task_id) else {
            return Ok(None);
        };
        let run = RunId(uuid);
        let Some(rec) = self
            .runtime
            .store()
            .load_run(run)
            .await
            .map_err(|e| map_err(e.into()))?
        else {
            return Ok(None);
        };
        if sessions.by_registered(&rec.agent).is_none() {
            return Ok(None);
        }
        let Some((parent_context, session, context)) = rec
            .conversation_id
            .as_deref()
            .and_then(|c| owned_session_conversation(&caller.subject, c))
        else {
            return Ok(None);
        };
        let Some(view) = self.runtime.view(run).await.map_err(map_err)? else {
            return Ok(None);
        };
        Ok(Some(Round {
            run,
            view,
            context,
            parent_context,
            session,
            by_person: rec.parent_id == Some(run),
        }))
    }

    /// The run whose workspace a session started in the stored parent conversation `parent` reads
    /// (ADR 0045 slice 7): the latest task of that context — the task **most recently created** of
    /// this agent in it, which is the worktree the person is looking at. `None` means exactly one
    /// thing: the context holds no task of this agent (a start from a context nobody sent a task
    /// to), which is a session whose rounds answer in words.
    ///
    /// Created, not updated: [`Store::list_runs`](adam_core::Store::list_runs) orders a page by
    /// `(updated_at, id)` descending, and `updated_at` moves whenever a run progresses — so an
    /// older task that is still running, or that someone wrote to, must not win over the task the
    /// person is in. [`RunRecord::created_at`](adam_core::RunRecord) is what "latest" means here,
    /// with the id as the total-order tiebreak, as `updated_at` is for the store's own order.
    ///
    /// A run of the agent in the conversation is a task of it, but not every one is: a round of a
    /// session, a subagent's child run and another agent's run are registered under other agent
    /// names or in other conversations, and a child run registered under its root's name would
    /// still be skipped, since a child has no workspace of its own. Those children can outnumber the
    /// tasks and sit in front of them, so the scan reads the **whole** context, a page at a time
    /// ([`WORKSPACE_PAGE`]), and keeps the best `(created_at, id)` root of everything it read: it
    /// stops when a page comes back short, which is the store's own statement that the context ended.
    /// No count of runs makes this answer `None`. The only other stop is [`WORKSPACE_MAX_PAGES`], a
    /// loop-safety guard for a store that never ends a page, which is logged.
    async fn context_workspace(&self, parent: &str) -> Result<Option<RunId>, BackendError> {
        let pages = StorePages {
            store: self.runtime.store().as_ref(),
            agent: &self.agent,
            parent,
        };
        best_root_of(&pages).await
    }

    /// The session `session` of parent context `context`, if it is the caller's and a helper's.
    pub(crate) async fn session_of(
        &self,
        caller: &Caller,
        context: &str,
        session: RunId,
    ) -> Result<Option<SessionView>, BackendError> {
        let sessions = self.sessions()?;
        let view = self
            .runtime
            .session_view(&parent_conversation(&caller.subject, context), session)
            .await
            .map_err(map_err)?;
        let Some(view) = view.filter(|v| sessions.by_registered(&v.agent).is_some()) else {
            return Ok(None);
        };
        // Whoever reads such a session starts what ends the remote task it left running. A failure
        // is tried again by the next read: the session itself is as it was.
        let helper = sessions.by_registered(&view.agent);
        if needs_cleanup(&view, helper)
            && let Err(error) = self
                .start_cleanup(caller, context, &view, helper.and_then(|h| h.within))
                .await
        {
            tracing::warn!(session = %view.id, %error, "cancelling the remote task of a session failed");
        }
        Ok(Some(view))
    }

    /// Whether `session` of parent context `context` was **deleted** ([ADR 0054], decision 10): a
    /// view reports it as `None`, exactly as an unknown session, and the contract tells the two
    /// apart (`TaskNotFound` for a context that is known and gone, `InvalidParams` for an unknown
    /// one, section 7).
    ///
    /// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
    pub(crate) async fn session_deleted(
        &self,
        caller: &Caller,
        context: &str,
        session: RunId,
    ) -> Result<bool, RuntimeError> {
        self.runtime
            .session_deleted(&parent_conversation(&caller.subject, context), session)
            .await
    }

    /// The round `run` as a task of child context `context`, and what it says about its session.
    pub(crate) async fn round_task(
        &self,
        caller: &Caller,
        session: &SessionView,
        round: &Round,
    ) -> Task {
        let task = self.task_of(&round.view, &round.context).await;
        let mut task = self.said(caller, &round.view, task);
        task.metadata.get_or_insert_with(HashMap::new).insert(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            self.round_object(session, round),
        );
        task
    }

    fn round_object(&self, session: &SessionView, round: &Round) -> Value {
        let latest = session.header.as_ref();
        let number = header_of_state(&round.view.state)
            .map(|h| h.round)
            .filter(|n| *n > 0)
            .unwrap_or(session.round);
        self.said_round(
            session.id,
            &session.agent,
            latest,
            number,
            wire_state(session.state, latest.is_some_and(|h| h.closing && h.closed)),
            session.closed && session.state == SessionState::Working,
            false,
            round,
        )
    }

    /// The session object of the round a request just **deleted** ([ADR 0054], decision 10): no view
    /// reports the session any more, so the tombstone itself says it is `closed` and `deleted`.
    ///
    /// [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
    fn deleted_object(&self, tombstone: &SessionHeader, round: &Round) -> Value {
        self.said_round(
            tombstone.id,
            &tombstone.agent,
            Some(tombstone),
            tombstone.round,
            "closed",
            false,
            true,
            round,
        )
    }

    /// The session object a round's task carries (section 5 of the contract), from what a view says
    /// of the session, or from the tombstone alone for a session this request deleted.
    #[allow(clippy::too_many_arguments)]
    fn said_round(
        &self,
        session: RunId,
        agent: &str,
        latest: Option<&SessionHeader>,
        number: u32,
        state: &'static str,
        closing: bool,
        deleted: bool,
        round: &Round,
    ) -> Value {
        let mut object = json!({
            "session": session,
            "parentContextId": round.parent_context,
            "agent": self.session_agent_name(agent),
            "description": latest.map_or("", |h| h.description.as_str()),
            "round": number,
            "by": if round.by_person { "person" } else { "agent" },
            "state": state,
            "closing": closing,
        });
        // A round with no header says what a headerless session is: kept open, as `open`.
        put_mode(&mut object, latest.map_or(SessionMode::Open, |h| h.mode));
        if let Some(config) = latest
            .and_then(|h| h.config.as_ref())
            .and_then(config_value)
        {
            object["config"] = config;
        }
        // The edits the header keeps ([ADR 0054], decision 11): a round that applied one says so,
        // and the config above is the one it applied.
        //
        // [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
        if let Some(edits) = latest.map(|h| &h.edits).filter(|edits| !edits.is_empty()) {
            object["edits"] = json!(edits);
        }
        if deleted {
            object["deleted"] = json!(true);
        }
        object
    }

    /// `task`, a task of `context`, with what this extension says to `caller`: the sessions of a
    /// parent context, or the session a round belongs to. Nothing for a caller that did not
    /// activate it.
    pub(crate) async fn with_sessions(
        &self,
        caller: &Caller,
        mut task: Task,
    ) -> Result<Task, BackendError> {
        if !self.sessions_activated(caller) {
            return Ok(task);
        }
        let entry = match kind_of(&task.context_id) {
            ContextKind::Root => match self.sessions_object(caller, &task.context_id).await {
                Some(entry) => entry,
                None => return Ok(task),
            },
            ContextKind::Child(parent, session) => {
                let Some(round) = self.round_of(caller, &task.id).await? else {
                    return Ok(task);
                };
                let Some(view) = self.session_of(caller, &parent, session).await? else {
                    return Ok(task);
                };
                self.round_object(&view, &round)
            }
            ContextKind::TooDeep => return Ok(task),
        };
        task.metadata
            .get_or_insert_with(HashMap::new)
            .insert(CHILD_SESSIONS_EXTENSION.to_owned(), entry);
        Ok(task)
    }

    /// The sessions of the parent context `context`, open first, then the most recently closed.
    /// `None` when they could not be listed: a task then says nothing, never "no sessions".
    pub(crate) async fn sessions_object(&self, caller: &Caller, context: &str) -> Option<Value> {
        let listed = match self.listed_sessions(caller, context).await {
            Ok(listed) => listed,
            Err(e) => {
                tracing::warn!(error = %e, "the sessions of a context could not be listed");
                return None;
            }
        };
        let mut out = Vec::new();
        for s in &listed {
            out.push(self.summary_object(context, s).await);
        }
        Some(json!({ "sessions": out }))
    }

    /// The sessions a parent object lists: open first, then the most recently closed.
    pub(crate) async fn listed_sessions(
        &self,
        caller: &Caller,
        context: &str,
    ) -> Result<Vec<SessionSummary>, RuntimeError> {
        // The listing ranks working, then idle, then closed sessions (newest first within each),
        // so reading pages until 16 closed ones are in hand has every open session and the 16
        // most recently closed: only closed sessions are ever left unread.
        let enough = |all: &[SessionSummary]| {
            all.iter()
                .filter(|s| s.state == SessionState::Closed)
                .count()
                >= CLOSED_LISTED
        };
        let listed = self.list_pages(caller, context, enough).await?;
        Ok(select_listed(listed))
    }

    /// The name a client knows the helper `agent` by (its card name).
    pub(crate) fn session_agent_name(&self, agent: &str) -> String {
        self.child_sessions
            .as_ref()
            .and_then(|c| c.by_registered(agent))
            .map_or_else(|| agent.to_owned(), |a| a.name.clone())
    }

    /// What the session of `round` says now, as on a task of it. `None` when it cannot be read.
    pub(crate) async fn round_status(&self, caller: &Caller, round: &Round) -> Option<Value> {
        let view = self
            .session_of(caller, &round.parent_context, round.session)
            .await
            .ok()??;
        Some(self.round_object(&view, round))
    }

    /// The sessions of `context` page by page, until `enough` says what is read will do or none
    /// are left.
    async fn list_pages(
        &self,
        caller: &Caller,
        context: &str,
        enough: impl Fn(&[SessionSummary]) -> bool,
    ) -> Result<Vec<SessionSummary>, RuntimeError> {
        let Some(sessions) = &self.child_sessions else {
            return Ok(Vec::new());
        };
        let parent = parent_conversation(&caller.subject, context);
        let names = sessions.registered();
        let mut all: Vec<SessionSummary> = Vec::new();
        loop {
            let page = self
                .runtime
                .list_sessions(&parent, &names, all.len(), sessions.listing_page)
                .await?;
            let empty = page.sessions.is_empty();
            // A session on a remote helper that expired idle: reading it starts its cleanup.
            for expired in page.sessions.iter().filter(|s| {
                s.idle_expired
                    && !s.closing
                    && sessions.by_registered(&s.agent).is_some_and(|a| a.remote)
            }) {
                let _ = self.session_of(caller, context, expired.id).await;
            }
            all.extend(page.sessions);
            if empty || all.len() >= page.total || enough(&all) {
                return Ok(all);
            }
        }
    }

    async fn summary_object(&self, context: &str, s: &SessionSummary) -> Value {
        let sessions = self.child_sessions.as_ref();
        let name = sessions
            .and_then(|c| c.by_registered(&s.agent))
            .map_or(s.agent.as_str(), |a| a.name.as_str());
        let round_state = match self.runtime.view(s.latest_run).await {
            Ok(Some(view)) => a2a_state_word(&task_state(&view)),
            _ => Value::Null,
        };
        let mut object = json!({
            "session": s.id,
            "contextId": session_conversation_id(context, s.id),
            "agent": name,
            "description": s.description,
            "state": wire_state(s.state, s.closes()),
            "round": {"number": s.round, "taskId": s.latest_run, "state": round_state},
        });
        put_mode(&mut object, s.mode);
        if let Some(config) = s.config.as_ref().and_then(config_value) {
            object["config"] = config;
        }
        object
    }

    /// The task behind `task_id` for a request that reads or stops it: a root task of this agent,
    /// or a round of a session of the caller (`InvalidParams` when the request did not activate
    /// the extension). A task of another caller, or that does not exist, is `None`.
    pub(crate) async fn locate(
        &self,
        caller: &Caller,
        task_id: &str,
    ) -> Result<Option<(RunId, RunView, String)>, BackendError> {
        if let Some(found) = self.owned(caller, task_id).await? {
            return Ok(Some(found));
        }
        let Some(round) = self.round_of(caller, task_id).await? else {
            return Ok(None);
        };
        if !caller.has_extension(CHILD_SESSIONS_EXTENSION) {
            return Err(not_activated());
        }
        // A round of a deleted session is as gone as the session is: the context is known and gone,
        // which is `TaskNotFound`, not a task (section 7 of the contract).
        if self
            .session_deleted(caller, &round.parent_context, round.session)
            .await
            .map_err(map_err)?
        {
            return Ok(None);
        }
        Ok(Some((round.run, round.view, round.context)))
    }

    /// A message that is about a session: a `start` to a parent context, anything to a child
    /// context, or a message naming a round. `None` for every other message, which the root path
    /// answers.
    pub(crate) async fn submit_child(
        &self,
        caller: &Caller,
        message: &Message,
        task_id: Option<&str>,
        context_id: Option<&str>,
    ) -> Result<Option<Task>, BackendError> {
        let sessions = self.sessions()?;
        let activated = caller.has_extension(CHILD_SESSIONS_EXTENSION);
        let round = match task_id {
            Some(task) => self.round_of(caller, task).await?,
            None => None,
        };
        let kind = context_id.map(kind_of);
        let addressed =
            round.is_some() || matches!(kind, Some(ContextKind::Child(..) | ContextKind::TooDeep));
        if !addressed {
            return self
                .start_if_asked(caller, message, task_id, context_id)
                .await;
        }
        if !activated {
            return Err(not_activated());
        }
        // A round of a deleted session is gone with it (section 7 of the contract): the context is
        // known and gone, which is `TaskNotFound`, not an unknown task.
        if let Some(round) = &round
            && self
                .session_deleted(caller, &round.parent_context, round.session)
                .await
                .map_err(map_err)?
        {
            return Err(BackendError::TaskNotFound(
                task_id.unwrap_or_default().to_owned(),
            ));
        }
        let asked = asked(message, sessions).map_err(BackendError::InvalidParams)?;
        let task = match (task_id, round, kind) {
            (_, _, Some(ContextKind::TooDeep)) => {
                return Err(BackendError::InvalidParams(
                    "a session cannot hold a session".into(),
                ));
            }
            (Some(task), Some(round), _) => {
                if asked != Asked::Nothing {
                    return Err(BackendError::InvalidParams(
                        "a start, a close or an edit names no taskId".into(),
                    ));
                }
                let located = (round.run, round.view, round.context);
                // A round parked on the model is resumed as a root task is (ADR 0067).
                if crate::model_park::is_resume(message) {
                    let task = self.resume(caller, located, message, context_id).await?;
                    return Ok(Some(self.with_sessions(caller, task).await?));
                }
                // A round of a closed session takes no message, as the session itself takes none
                // (a message to `K`, below): a subagent's one-shot session is closed from its start
                // (ADR 0089 slice C1), so a person cannot steer it; nor can they steer a round of a
                // session they may not write to (an agent's session that is not `open`, slice C2).
                // The answer to a round's question and a round parked on the model still go
                // through: those only unblock it.
                if !located.1.waiting
                    && !crate::model_park::parked_on_model(&located.1)
                    && !task_state(&located.1).is_terminal()
                    && let Some(view) = self
                        .session_of(caller, &round.parent_context, round.session)
                        .await?
                {
                    if view.closed {
                        return Err(BackendError::UnsupportedOperation(format!(
                            "session {} is closed and takes no more messages",
                            round.session
                        )));
                    }
                    if let Some(refusal) = refused_to_the_person(&view) {
                        return Err(refusal);
                    }
                }
                let mut inbound = (self.inbound)(message).map_err(BackendError::InvalidParams)?;
                self.named_tier(caller, message, &mut inbound, false)?;
                self.named_mode(caller, message, &mut inbound)?;
                crate::prompt_statement::put(caller, message, &mut inbound)
                    .map_err(BackendError::InvalidParams)?;
                let context = context_id.map(str::to_owned);
                self.follow_up(caller, located, inbound, task, context)
                    .await?
            }
            (Some(task), None, _) => return Err(BackendError::TaskNotFound(task.to_owned())),
            (None, _, Some(ContextKind::Child(parent, session))) => {
                // A resume names the round it resumes, as at the top level (ADR 0067).
                if crate::model_park::is_resume(message) {
                    return Err(BackendError::InvalidParams(
                        crate::model_park::RESUME_NAMES_ITS_TASK.to_owned(),
                    ));
                }
                let inbound = match asked {
                    Asked::Start(_) => {
                        return Err(BackendError::InvalidParams(
                            "a start goes to the parent context".into(),
                        ));
                    }
                    Asked::Close { .. } | Asked::Edit { .. } => None,
                    Asked::Nothing => {
                        let mut inbound =
                            (self.inbound)(message).map_err(BackendError::InvalidParams)?;
                        self.named_tier(caller, message, &mut inbound, true)?;
                        self.named_mode(caller, message, &mut inbound)?;
                        crate::prompt_statement::put(caller, message, &mut inbound)
                            .map_err(BackendError::InvalidParams)?;
                        Some(inbound)
                    }
                };
                self.message_to_session(caller, message, inbound, &parent, session, &asked)
                    .await?
            }
            (None, _, _) => return Ok(None),
        };
        Ok(Some(self.with_sessions(caller, task).await?))
    }

    /// A `start` in a message to a root context, when the request activated the extension and the
    /// message carries one. `None` for any other message.
    async fn start_if_asked(
        &self,
        caller: &Caller,
        message: &Message,
        task_id: Option<&str>,
        context_id: Option<&str>,
    ) -> Result<Option<Task>, BackendError> {
        if !caller.has_extension(CHILD_SESSIONS_EXTENSION) {
            return Ok(None);
        }
        match asked(message, self.sessions()?).map_err(BackendError::InvalidParams)? {
            Asked::Nothing => Ok(None),
            Asked::Close { .. } => Err(BackendError::InvalidParams(
                "a close goes to the child context of a session".into(),
            )),
            Asked::Edit { .. } => Err(BackendError::InvalidParams(
                "an edit goes to the child context of a session".into(),
            )),
            Asked::Start(start) => {
                if task_id.is_some() {
                    return Err(BackendError::InvalidParams(
                        "a start names no taskId".into(),
                    ));
                }
                let mut inbound = (self.inbound)(message).map_err(BackendError::InvalidParams)?;
                self.named_tier(caller, message, &mut inbound, true)?;
                self.named_mode(caller, message, &mut inbound)?;
                crate::prompt_statement::put(caller, message, &mut inbound)
                    .map_err(BackendError::InvalidParams)?;
                let task = self
                    .start_session(
                        caller,
                        message,
                        inbound,
                        *start,
                        context_id.map(str::to_owned),
                    )
                    .await?;
                Ok(Some(self.with_sessions(caller, task).await?))
            }
        }
    }

    /// The access tier of a message to a child context. A request that activated `access-tier/v1`
    /// names one, as for any message; with `always` a message that names none still gets the
    /// agent's default, so a round a person starts never runs under a tier nobody chose.
    fn named_tier(
        &self,
        caller: &Caller,
        message: &Message,
        inbound: &mut Inbound,
        always: bool,
    ) -> Result<(), BackendError> {
        let Some(tiers) = &self.access_tiers else {
            return Ok(());
        };
        let tier = if caller.has_extension(adam_a2a::ACCESS_TIER_EXTENSION) {
            crate::tier::requested(message, tiers).map_err(BackendError::InvalidParams)?
        } else if always {
            tiers.default_tier()
        } else {
            return Ok(());
        };
        crate::tier::put(inbound, tier).map_err(BackendError::InvalidParams)
    }

    /// The mode of a message to a child context: a request that activated `agent-mode/v1` names
    /// one the agent declares, as for any message. A message that names none leaves the round in
    /// the agent's default mode, which is where it would run anyway.
    fn named_mode(
        &self,
        caller: &Caller,
        message: &Message,
        inbound: &mut Inbound,
    ) -> Result<(), BackendError> {
        if let Some(mode) = crate::mode::named(caller, message, self.agent_modes.as_ref())
            .map_err(BackendError::InvalidParams)?
        {
            crate::mode::put(inbound, &mode).map_err(BackendError::InvalidParams)?;
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Messages
    // -----------------------------------------------------------------------

    /// A message to the parent context `context` that starts a session.
    pub(crate) async fn start_session(
        &self,
        caller: &Caller,
        message: &Message,
        mut inbound: Inbound,
        start: Start,
        context: Option<String>,
    ) -> Result<Task, BackendError> {
        let sessions = self.sessions()?;
        let helper = sessions
            .by_name(&start.agent)
            .ok_or_else(|| BackendError::InvalidParams("no such helper".into()))?;
        let context = context.unwrap_or_else(a2a::new_context_id);
        let session = if message.message_id.is_empty() {
            RunId::new()
        } else {
            task_id_for(
                &helper.agent,
                &caller.subject,
                Some(&context),
                &message.message_id,
            )
        };
        let parent = parent_conversation(&caller.subject, &context);
        let conversation = session_conversation_id(&parent, session);
        // A repeat of the request finds the round it started.
        if let Some(existing) = self.session_of(caller, &context, session).await? {
            return self.answer_round(caller, &existing.latest_run).await;
        }
        // Every open session counts, not the first page's: the listing puts the open ones first,
        // so reading until a closed one shows (or `maxOpen` is reached) sees them all. Checked
        // before the start, so two concurrent starts may both pass and exceed `maxOpen` by the
        // number racing, as the model's start tool does.
        let max_open = sessions.max_open as usize;
        let is_open = |s: &SessionSummary| !s.closed || s.state == SessionState::Working;
        let max_working = sessions.max_working as usize;
        let enough = |all: &[SessionSummary]| {
            all.iter().filter(|s| is_open(s)).count() >= max_open
                || all.iter().any(|s| s.state == SessionState::Closed)
                || working_in(all) >= max_working
        };
        let listed = self
            .list_pages(caller, &context, enough)
            .await
            .map_err(listing_error)?;
        if listed.iter().filter(|s| is_open(s)).count() >= max_open {
            return Err(BackendError::UnsupportedOperation(format!(
                "this context already has {max_open} sessions open; close one first"
            )));
        }
        if working_in(&listed) >= max_working {
            return Err(BackendError::UnsupportedOperation(working_words(
                max_working,
            )));
        }
        // The workspace of the latest task of the context the person is talking to (ADR 0045
        // slice 7), read before the round is written: a failure to read it is a failure to start.
        let workspace = self.context_workspace(&parent).await?;
        let header = SessionHeader {
            id: session,
            agent: helper.agent.clone(),
            description: start.description,
            mode: start.mode,
            closed: false,
            closing: false,
            deleted: false,
            round: 1,
            // A person's session is its own parent: no run opened it, so each round's model calls
            // name the round's own task, which the orchestrator binds as any task it creates
            // (ADR 0067).
            root: None,
            // A person's session reads the workspace of the latest task of the context it was
            // opened in: the repository they are looking at (ADR 0045 slice 7). A context with no
            // task yet has none, and its rounds answer in words.
            workspace,
            // Only a request that activated the extension gets here, so the person sees the
            // session and can answer a round of it (ADR 0045 decision 9).
            visible: true,
            // What the person asked, admitted by the helper's bounds when the message was read:
            // a replay reads it from here and never recomputes it (ADR 0054 decision 3).
            config: start.config,
            spent: 0,
            editing: false,
            edits: Vec::new(),
        };
        put_header(&mut inbound, &header).map_err(BackendError::InvalidParams)?;
        self.runtime
            .start_child_continuing_within(
                session,
                session,
                &helper.agent,
                inbound,
                &conversation,
                None,
                helper.within,
            )
            .await
            .map_err(map_err)?;
        self.answer_round(caller, &session).await
    }

    /// A message to child context `K` of session `session` in parent context `context`, no `taskId`.
    pub(crate) async fn message_to_session(
        &self,
        caller: &Caller,
        message: &Message,
        inbound: Option<Inbound>,
        context: &str,
        session: RunId,
        asked: &Asked,
    ) -> Result<Task, BackendError> {
        let sessions = self.sessions()?;
        let child = session_conversation_id(context, session);
        // A message asks one of the three at most (`asked`), and this is the child-context path:
        // a `start` was refused before it got here.
        let close = match asked {
            Asked::Close { cancel, delete } => Some((*cancel, *delete)),
            _ => None,
        };
        let edit = match asked {
            Asked::Edit { patch } => Some(patch),
            _ => None,
        };
        let mut cancel = close.is_some_and(|(cancel, _)| cancel);
        for _ in 0..ATTEMPTS {
            let Some(view) = self.session_of(caller, context, session).await? else {
                // A session that was deleted is gone from every view, exactly as one that never
                // existed: the contract tells the two apart, `TaskNotFound` for a context that is
                // known and gone and `InvalidParams` for an unknown one (section 7).
                if self
                    .session_deleted(caller, context, session)
                    .await
                    .map_err(map_err)?
                {
                    return Err(BackendError::TaskNotFound(child));
                }
                return Err(BackendError::InvalidParams(format!(
                    "no session in context {child}"
                )));
            };
            let next = round_id(&view, caller, &child, &message.message_id, close.is_some());
            // The round this message started on an earlier try.
            if view.latest_run == next && view.round > 1 {
                return self.answer_round(caller, &view.latest_run).await;
            }
            // A round that only edits the session reads no message and no close: the next round
            // (or the closing one) is started instead, and while the editing round is still open
            // that start is busy and the loop looks again (ADR 0054, decision 11).
            let editing = view.header.as_ref().is_some_and(|h| h.editing);
            let working = view.state == SessionState::Working && !editing;
            let helper = sessions.by_registered(&view.agent);
            let within = helper.and_then(|h| h.within);
            if let Some((_, delete)) = close {
                if delete {
                    // `delete: true` deletes the session (ADR 0054 decision 10), as the model's
                    // `subagent_close` does: a working round is cancelled and the tombstone written
                    // **in the same commit**, so the session is gone from every listing the moment
                    // its round stops and no report of it is due; an idle or closed session gets a
                    // round that only closes it, whose header already says `deleted`. Either way the
                    // answer is its round, whose session object says `deleted`.
                    if working {
                        let tombstone = view.tombstone();
                        self.runtime
                            .delete_session_round(&view, "the session was deleted")
                            .await
                            .map_err(map_err)?;
                        return self
                            .answer_deleted_round(caller, &view.latest_run, &tombstone)
                            .await;
                    }
                    let mut header = next_header(&view, session);
                    header.closed = true;
                    header.closing = true;
                    header.deleted = true;
                    let input = Inbound::new("message", closing_round_payload(&header))
                        .with_id(message.message_id.clone());
                    match self.next_round(&view, next, input, within).await? {
                        Next::Started => {
                            return self.answer_deleted_round(caller, &next, &header).await;
                        }
                        Next::Busy => continue,
                    }
                }
                if view.closed && !working && !needs_cleanup(&view, helper) {
                    return self.answer_round(caller, &view.latest_run).await;
                }
                if working {
                    if cancel {
                        self.runtime
                            .cancel(view.latest_run, "the session was closed with cancel")
                            .await
                            .map_err(map_err)?;
                        cancel = false;
                        continue;
                    }
                    if view.closed {
                        return self.answer_round(caller, &view.latest_run).await;
                    }
                    let ask = Inbound::new(SESSION_CLOSE_KIND, json!({}))
                        .with_id(message.message_id.clone());
                    match self.runtime.deliver(view.latest_run, ask).await {
                        Ok(()) => return self.answer_round(caller, &view.latest_run).await,
                        Err(RuntimeError::Finished { .. } | RuntimeError::NotFound(_)) => continue,
                        Err(e) => return Err(map_err(e)),
                    }
                }
                let mut header = next_header(&view, session);
                header.closed = true;
                header.closing = true;
                let input = Inbound::new("message", closing_round_payload(&header))
                    .with_id(message.message_id.clone());
                match self.next_round(&view, next, input, within).await? {
                    Next::Started => return self.answer_round(caller, &next).await,
                    Next::Busy => continue,
                }
            }
            if view.closed {
                let why = if view.idle_expired {
                    " (it sat idle for longer than this deployment keeps a session open)"
                } else {
                    ""
                };
                return Err(BackendError::UnsupportedOperation(format!(
                    "session {session} is closed and takes no more messages{why}"
                )));
            }
            // A sealed session takes no person's message, and no edit from them either: an edit
            // starts a round or steers one, which is writing to it (ADR 0089 decision 2,
            // amended 2026-11-28).
            if let Some(refusal) = refused_to_the_person(&view) {
                return Err(refusal);
            }
            // An edit of the session ([ADR 0054], decision 11): the same merge and the same
            // admission as the model's `subagent_edit`, against the bounds of the helper now and
            // the person's own grant (which is the message's tier, already the ceiling of the
            // round). A working round reads it at its next step; an idle session gets a round that
            // calls no model. It is handled **before** the spent check below: raising the budget of
            // a session that spent it is one of the things an edit is for, as the model's tool says,
            // and a close is exempt there for the same reason.
            //
            // [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
            if let Some(patch) = edit {
                let helper = helper.ok_or_else(|| {
                    BackendError::UnsupportedOperation(format!(
                        "session {session} runs on a helper this agent no longer has, so its \
                         bounds are unknown: close it first"
                    ))
                })?;
                if helper.remote
                    && let Some(option) = patch
                        .members()
                        .into_iter()
                        .find(|member| REMOTE_REFUSED.contains(&member.as_str()))
                {
                    return Err(BackendError::InvalidParams(format!(
                        "`edit.config.{option}` is not an option of a remote helper; it takes \
                         only timeLimit and maxRounds"
                    )));
                }
                // The bounds this process knows: a role that binds no agent knows none, and such a
                // helper takes no config at all (a start's refusal, in an edit's words).
                let Some(bounds) = &helper.bounds else {
                    return Err(BackendError::InvalidParams(
                        "`edit.config` is not available for this helper: its bounds are not known \
                         here"
                            .into(),
                    ));
                };
                let base = view
                    .header
                    .as_ref()
                    .and_then(|h| h.config.as_ref())
                    .map(|asked| bounds.clamp(asked));
                let admitted = bounds.admit(patch.apply(base.as_ref())).map_err(|why| {
                    let mut words = why.message().to_owned();
                    for (camel, snake) in CONFIG_OPTIONS {
                        words = words
                            .replace(&format!("config.{snake}"), &format!("edit.config.{camel}"));
                    }
                    BackendError::InvalidParams(words)
                })?;
                let request = SessionEditRequest {
                    config: (!admitted.is_empty()).then_some(admitted),
                    by: SessionEditor::Person,
                    members: patch.members(),
                };
                if working {
                    let payload = serde_json::to_value(&request).map_err(|e| {
                        BackendError::internal(format!("the edit does not serialise: {e}"))
                    })?;
                    let inbound = Inbound::new(SESSION_EDIT_KIND, payload)
                        .with_id(message.message_id.clone());
                    match self.runtime.deliver(view.latest_run, inbound).await {
                        Ok(()) => return self.answer_round(caller, &view.latest_run).await,
                        Err(RuntimeError::Finished { .. } | RuntimeError::NotFound(_)) => continue,
                        Err(e) => return Err(map_err(e)),
                    }
                }
                let mut header = next_header(&view, session);
                header.editing = true;
                header.apply_edit(&request);
                let input = Inbound::new("message", editing_round_payload(&header))
                    .with_id(message.message_id.clone());
                match self.next_round(&view, next, input, within).await? {
                    Next::Started => return self.answer_round(caller, &next).await,
                    Next::Busy => continue,
                }
            }
            // A session that spent its token budget takes no more messages (ADR 0054, decision 6),
            // and the header the view already carries says so: no second store read.
            if let Some(header) = view.header.as_ref().filter(|h| h.is_spent()) {
                return Err(BackendError::UnsupportedOperation(format!(
                    "session {session} has spent its token budget ({} of {} tokens) and takes no \
                     more messages",
                    header.spent,
                    header.token_budget().unwrap_or_default()
                )));
            }
            let mut inbound = inbound
                .clone()
                .ok_or_else(|| BackendError::InvalidParams("the message has no text".into()))?;
            if working {
                match self.runtime.deliver(view.latest_run, inbound).await {
                    Ok(()) => return self.answer_round(caller, &view.latest_run).await,
                    Err(RuntimeError::Finished { .. } | RuntimeError::NotFound(_)) => continue,
                    Err(e) => return Err(map_err(e)),
                }
            }
            if view.countable_rounds() >= sessions.max_rounds {
                return Err(BackendError::UnsupportedOperation(format!(
                    "session {session} has had {} rounds, the most it may have",
                    sessions.max_rounds
                )));
            }
            // A message that starts a round makes another work, like a start does.
            let max_working = sessions.max_working as usize;
            let working_now = |all: &[SessionSummary]| {
                all.iter().any(|s| s.state != SessionState::Working)
                    || working_in(all) >= max_working
            };
            let listed = self
                .list_pages(caller, context, working_now)
                .await
                .map_err(listing_error)?;
            if working_in(&listed) >= max_working {
                return Err(BackendError::UnsupportedOperation(working_words(
                    max_working,
                )));
            }
            let mut header = next_header(&view, session);
            // A person's message only reaches here through a request that activated the
            // extension: the person sees the session, so a round of it may ask them (ADR 0045
            // decision 9).
            header.visible = true;
            put_header(&mut inbound, &header).map_err(BackendError::InvalidParams)?;
            match self.next_round(&view, next, inbound, within).await? {
                Next::Started => return self.answer_round(caller, &next).await,
                Next::Busy => {}
            }
        }
        Err(BackendError::unavailable(
            "the session kept changing while the message was sent",
        ))
    }

    /// After a cancel of round `run` of a person's session: the session is read, and
    /// [`start_cleanup`](Self::start_cleanup) runs for it when it needs it.
    pub(crate) async fn clean_up_after_cancel(
        &self,
        caller: &Caller,
        round: &Round,
    ) -> Result<(), BackendError> {
        self.session_of(caller, &round.parent_context, round.session)
            .await
            .map(drop)
    }

    /// Start the round that cancels the remote task a remote helper's session left running: a
    /// closing round continuing the latest one, which a worker steps (`carry_round` puts the task
    /// in `prior_open_task`, `cancel_prior` sends `CancelTask`). The process that serves the front
    /// holds no endpoint and no credential, so only a worker can send it. The session closes with
    /// it when it was closed already (not kept open, or expired idle) and otherwise stays open: the
    /// round only cancels. Its id derives from the latest run, so a repeat finds it.
    async fn start_cleanup(
        &self,
        caller: &Caller,
        context: &str,
        view: &SessionView,
        within: Option<Duration>,
    ) -> Result<(), BackendError> {
        let mut header = next_header(view, view.id);
        header.closed = view.closed;
        header.closing = true;
        let message_id = format!("cleanup-after-{}", view.latest_run);
        let child = session_conversation_id(context, view.id);
        let next = task_id_for(&view.agent, &caller.subject, Some(&child), &message_id);
        let input = Inbound::new("message", closing_round_payload(&header)).with_id(message_id);
        // Busy: another request already started a round after it; that one cleans up as well.
        self.next_round(view, next, input, within).await?;
        Ok(())
    }

    /// Start round `id` of `view`'s session, continuing its latest round. The round is its own
    /// parent: nothing but its own cancel ends it.
    async fn next_round(
        &self,
        view: &SessionView,
        id: RunId,
        input: Inbound,
        within: Option<Duration>,
    ) -> Result<Next, BackendError> {
        match self
            .runtime
            .start_child_continuing_within(
                id,
                id,
                &view.agent,
                input,
                &view.conversation_id,
                Some(view.latest_run),
                within,
            )
            .await
        {
            Ok(_) => Ok(Next::Started),
            Err(RuntimeError::ConversationBusy { .. }) => Ok(Next::Busy),
            Err(e) => Err(map_err(e)),
        }
    }

    /// The round `run` of a session of the caller as the answer to a request.
    pub(crate) async fn answer_round(
        &self,
        caller: &Caller,
        run: &RunId,
    ) -> Result<Task, BackendError> {
        let round = self
            .round_of(caller, &run.to_string())
            .await?
            .ok_or_else(|| BackendError::TaskNotFound(run.to_string()))?;
        let session = self
            .session_of(caller, &round.parent_context, round.session)
            .await?
            .ok_or_else(|| BackendError::TaskNotFound(run.to_string()))?;
        Ok(self.round_task(caller, &session, &round).await)
    }

    /// The round `run` of the session `tombstone` describes as the answer to a request that just
    /// deleted it: no view reports the session any more, so the object is built from the tombstone.
    async fn answer_deleted_round(
        &self,
        caller: &Caller,
        run: &RunId,
        tombstone: &SessionHeader,
    ) -> Result<Task, BackendError> {
        let round = self
            .round_of(caller, &run.to_string())
            .await?
            .ok_or_else(|| BackendError::TaskNotFound(run.to_string()))?;
        let mut task = self.said(
            caller,
            &round.view,
            self.task_of(&round.view, &round.context).await,
        );
        task.metadata.get_or_insert_with(HashMap::new).insert(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            self.deleted_object(tombstone, &round),
        );
        Ok(task)
    }

    /// A listed record as a round task: the session's words on it, no tier (a listing never says
    /// one).
    pub(crate) async fn listed_round(
        &self,
        session: &SessionView,
        context: &str,
        parent_context: &str,
        rec: &RunRecord,
        view: RunView,
    ) -> Task {
        let round = Round {
            run: rec.id,
            context: context.to_owned(),
            parent_context: parent_context.to_owned(),
            session: session.id,
            by_person: rec.parent_id == Some(rec.id),
            view,
        };
        let mut task = self.task_of(&round.view, context).await;
        task.metadata.get_or_insert_with(HashMap::new).insert(
            CHILD_SESSIONS_EXTENSION.to_owned(),
            self.round_object(session, &round),
        );
        task
    }
}

/// The rounds that work: a round that only closes a session does not count.
fn working_in(all: &[SessionSummary]) -> usize {
    all.iter().filter(|s| s.does_work()).count()
}

/// A listing that read too many rounds is a refusal to start another, in words; any other error
/// is the usual mapping.
fn listing_error(e: RuntimeError) -> BackendError {
    match e {
        RuntimeError::TooManyRounds { .. } => BackendError::UnsupportedOperation(
            "this context has too many rounds to take another session or round".into(),
        ),
        other => map_err(other),
    }
}

fn working_words(max_working: usize) -> String {
    format!("{max_working} rounds are already working in this context; wait for one to finish")
}

fn not_activated() -> BackendError {
    BackendError::InvalidParams(format!(
        "a child context or one of its rounds is reached with {CHILD_SESSIONS_EXTENSION} activated"
    ))
}

enum Next {
    Started,
    Busy,
}

/// Whether a remote task of `view`'s session may still be running with nobody to cancel it: the
/// helper works on another agent's task, and the latest round was cancelled or the session
/// expired idle, and no closing round has been started since. A closing round sent
/// `CancelTask` for what the round before left (`carry_round`).
fn needs_cleanup(view: &SessionView, helper: Option<&ChildSessionAgent>) -> bool {
    helper.is_some_and(|h| h.remote)
        && view.state != SessionState::Working
        && (view.outcome == Some(RoundOutcome::Cancelled) || view.idle_expired)
        && view.header.as_ref().is_some_and(|h| !h.closing)
}

/// The id of the round a message to `view`'s session would start: derived from the message, so a
/// repeat finds it; a message with no id starts a round that cannot be recognised.
fn round_id(
    view: &SessionView,
    caller: &Caller,
    child_context: &str,
    message_id: &str,
    _closing: bool,
) -> RunId {
    if message_id.is_empty() {
        return RunId::new();
    }
    task_id_for(
        &view.agent,
        &caller.subject,
        Some(child_context),
        message_id,
    )
}

/// The header of the next round of `view`'s session.
fn next_header(view: &SessionView, session: RunId) -> SessionHeader {
    let mut header = view.header.clone().unwrap_or_else(|| SessionHeader {
        id: session,
        agent: view.agent.clone(),
        description: String::new(),
        mode: SessionMode::OneShot,
        closed: false,
        closing: false,
        deleted: false,
        round: 0,
        root: None,
        workspace: None,
        visible: false,
        config: None,
        spent: 0,
        editing: false,
        edits: Vec::new(),
    });
    header.round = view.round + 1;
    // The round before may have been one that only cleaned up after a cancel, or one that only
    // edited the session: neither says anything about this one.
    header.closing = false;
    header.editing = false;
    header
}

fn header_of_state(state: &Value) -> Option<SessionHeader> {
    serde_json::from_value(state.get(SESSION_STATE_KEY)?.clone()).ok()
}

/// Put `header` into the payload of `inbound`, under the key the helper's agent reads it from.
fn put_header(inbound: &mut Inbound, header: &SessionHeader) -> Result<(), String> {
    if let Value::String(text) = &inbound.payload {
        inbound.payload = json!({ "text": text });
    }
    let payload: &mut Map<String, Value> = inbound
        .payload
        .as_object_mut()
        .ok_or("the message cannot carry a session header: its payload is not text")?;
    payload.insert(
        SESSION_STATE_KEY.to_owned(),
        serde_json::to_value(header).map_err(|e| e.to_string())?,
    );
    // The tools the config narrows, for the round's agent to hold back (ADR 0054 slice 3): from the
    // header, never from the message, so a round carries `{}` when the config sets none.
    let context = payload
        .entry("context")
        .or_insert_with(|| Value::Object(Map::new()));
    if !context.is_object() {
        *context = Value::Object(Map::new());
    }
    if let Some(context) = context.as_object_mut() {
        context.insert(
            CONTEXT_SESSION_TOOLS.to_owned(),
            header
                .config
                .as_ref()
                .map_or_else(|| json!({}), SessionConfig::tools_context),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use a2a::{Part, Role};
    use adam_core::RunStatus;
    use proptest::prelude::*;

    use super::*;

    fn sessions() -> ChildSessions {
        ChildSessions::new(
            [
                ChildSessionAgent {
                    name: "planner".into(),
                    agent: "root/planner".into(),
                    description: "Plans".into(),
                    within: None,
                    remote: false,
                    bounds: None,
                },
                ChildSessionAgent {
                    name: "researcher".into(),
                    agent: "root/researcher".into(),
                    description: "Looks things up".into(),
                    within: Some(Duration::from_secs(60)),
                    remote: false,
                    bounds: None,
                },
            ],
            16,
        )
        .unwrap()
    }

    fn message(entry: Option<Value>) -> Message {
        let mut m = Message::new(Role::User, vec![Part::text("hi")]);
        m.metadata = entry.map(|e| HashMap::from([(CHILD_SESSIONS_EXTENSION.to_owned(), e)]));
        m
    }

    #[test]
    fn the_roster_is_checked_and_makes_the_card_entry() {
        let one = |name: &str, agent: &str| ChildSessionAgent {
            name: name.into(),
            agent: agent.into(),
            description: String::new(),
            within: None,
            remote: false,
            bounds: None,
        };
        assert!(ChildSessions::new([], 4).is_err());
        assert!(ChildSessions::new([one("a", "x/a")], 0).is_err());
        assert!(ChildSessions::new([one(" ", "x/a")], 4).is_err());
        assert!(ChildSessions::new([one("a", "x/a"), one("a", "x/b")], 4).is_err());
        assert!(ChildSessions::new([one("a", "x/a"), one("b", "x/a")], 4).is_err());
        let card = sessions().card_extension().unwrap();
        assert_eq!(card.uri, CHILD_SESSIONS_EXTENSION);
        assert_eq!(card.params["maxOpen"], 16);
        assert_eq!(card.params["agents"][1]["name"], "researcher");
        assert_eq!(sessions().with_max_rounds(0).max_rounds, 2);
    }

    /// Bounds a test can read back from the card: the loop's defaults, with the two sets and the
    /// token cap filled in.
    fn bounds() -> SessionBounds {
        SessionBounds {
            max_turns: 50,
            max_tool_calls: 200,
            max_output_tokens: 4096,
            context_window: Some(200_000),
            max_parallel_tool_calls: 10,
            time_limit: 30,
            max_rounds: 20,
            token_budget: Some(1_000_000),
            tools: vec!["read_output".into(), "github__search".into()],
            tools_complete: true,
            // Slice 11's allow-list: this test's helper takes any alias, so the list is empty.
            models: Vec::new(),
            // This front does not take `skills` yet, so the card does not list them.
            skills: Vec::new(),
        }
    }

    /// The card's `agents[].config` lists **only what this build's front takes**: every option it
    /// lists is one a `start.config` admits, at the bound the card gives, so a client that sends
    /// only what the card lists is never refused. A build that stopped taking an option would keep
    /// listing it (the bounds are the helper's) and refuse the very value it offered.
    #[test]
    fn the_card_lists_only_the_options_the_front_takes() {
        let sessions = ChildSessions::new(
            [ChildSessionAgent::new("planner", "root/planner", "Plans.").with_bounds(bounds())],
            16,
        )
        .unwrap();
        let config = sessions.card_extension().unwrap().params["agents"][0]["config"].clone();
        let listed = config
            .as_object()
            .expect("the card lists the helper's options");
        assert!(!listed.is_empty(), "the helper takes options: {config}");
        for (option, bound) in listed {
            // What a client drawing its form from the card would send: the bound's own number, or
            // the first name of a set.
            let value = match bound {
                Value::Object(range) => range["min"].clone(),
                Value::Array(names) => json!([names[0]]),
                other => panic!("`{option}` is neither form: {other}"),
            };
            let start = json!({
                "agent": "planner",
                "description": "d",
                "config": {option.clone(): value.clone()},
            });
            let start = parse_start(&start, &sessions).unwrap_or_else(|why| {
                panic!("the card lists `{option}` with {value}, and the front refuses it: {why}")
            });
            assert!(start.config.is_some(), "`{option}` was dropped");
        }
        // And it never lists an option this front does not take (a later slice's members), which a
        // client would then be refused for.
        for later in ["instructions", "reportSchema", "models", "skills"] {
            assert!(
                !listed.contains_key(later),
                "`{later}` is not taken: {config}"
            );
        }
    }

    /// What a helper's entry says, by kind: a remote helper takes only `timeLimit` and `maxRounds`
    /// (ADR 0054 decision 4), a helper whose bounds this process does not know lists no `config` at
    /// all (any `start.config` is refused), and a set of names is listed only when every name the
    /// helper can be offered is known.
    #[test]
    fn a_helpers_config_lists_only_what_that_helper_takes() {
        let card = |helper: ChildSessionAgent| {
            ChildSessions::new([helper], 16)
                .unwrap()
                .card_extension()
                .unwrap()
                .params["agents"][0]
                .clone()
        };
        let remote = card(
            ChildSessionAgent::new("r", "root/r", "Remote.")
                .remote()
                .with_bounds(bounds()),
        );
        let mut options: Vec<&String> = remote["config"]
            .as_object()
            .expect("a remote helper takes two")
            .keys()
            .collect();
        options.sort();
        assert_eq!(options, ["maxRounds", "timeLimit"], "{remote}");

        let unknown = card(ChildSessionAgent::new("p", "root/p", "Plans."));
        assert!(unknown.get("config").is_none(), "{unknown}");

        let partial = card(ChildSessionAgent::new("p", "root/p", "Plans.").with_bounds(
            SessionBounds {
                tools_complete: false,
                ..bounds()
            },
        ));
        let config = &partial["config"];
        assert!(config["maxTurns"].is_object(), "{partial}");
        assert!(
            config.get("tools").is_none() && config.get("denyTools").is_none(),
            "a partial set of names is not listed: {partial}"
        );
    }

    /// A range of the card is what `SessionBounds::admit` holds the option to, and the two agree on
    /// the numbers: the card's `max` is the bound, `min` the floor, and a value one past it is
    /// refused.
    #[test]
    fn a_ranges_bound_is_the_admission_bound() {
        let sessions = ChildSessions::new(
            [ChildSessionAgent::new("planner", "root/planner", "Plans.").with_bounds(bounds())],
            16,
        )
        .unwrap();
        let config = sessions.card_extension().unwrap().params["agents"][0]["config"].clone();
        for (option, bound) in config.as_object().expect("options") {
            let Value::Object(range) = bound else {
                continue;
            };
            let (Some(min), Some(max)) = (range["min"].as_u64(), range["max"].as_u64()) else {
                continue;
            };
            let at = |value: u64| {
                parse_start(
                    &json!({
                        "agent": "planner",
                        "description": "d",
                        "config": {option.clone(): value},
                    }),
                    &sessions,
                )
            };
            assert!(
                at(min).is_ok(),
                "`{option}` at its min {min}: {:?}",
                at(min).err()
            );
            assert!(
                at(max).is_ok(),
                "`{option}` at its max {max}: {:?}",
                at(max).err()
            );
            assert!(
                at(max + 1).is_err(),
                "`{option}` one past its max {max} is refused"
            );
        }
    }

    /// A context that never makes the store's statement — a page always comes back full. Only a
    /// broken adapter does this; the guard exists so the scan cannot spin forever on it.
    struct NeverEnding {
        pages: std::sync::atomic::AtomicUsize,
    }

    #[async_trait]
    impl ContextPages for NeverEnding {
        async fn page(
            &self,
            _after: Option<(Timestamp, RunId)>,
            limit: usize,
        ) -> Result<Vec<RunRecord>, BackendError> {
            let nth = self.pages.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let nth = i64::try_from(nth).expect("a page number");
            let limit = i64::try_from(limit).expect("a page size");
            let oldest = 1_000_000 + nth * limit;
            Ok((0..limit)
                .map(|i| RunRecord {
                    id: RunId::new(),
                    agent: "root".into(),
                    conversation_id: Some("ctx".into()),
                    parent_id: None,
                    status: RunStatus::Done,
                    state: Value::Null,
                    wake_at: None,
                    version: 1,
                    created_at: Timestamp::from_millisecond(oldest + i).expect("a timestamp"),
                    updated_at: Timestamp::from_millisecond(oldest).expect("a timestamp"),
                })
                .collect())
        }
    }

    #[tokio::test]
    async fn the_workspace_scan_stops_on_a_page_that_never_ends() {
        let pages = NeverEnding {
            pages: std::sync::atomic::AtomicUsize::new(0),
        };
        let best = best_root_of(&pages).await.expect("a scan");
        assert_eq!(
            pages.pages.load(std::sync::atomic::Ordering::SeqCst),
            WORKSPACE_MAX_PAGES,
            "the guard is the only way out when no page is short"
        );
        assert!(
            best.is_some(),
            "the best root of the pages read is still the answer"
        );
    }

    #[test]
    fn a_closing_round_is_not_counted_as_working() {
        let mut closing = summary(SessionState::Working, true, true, 1);
        closing.closing = true;
        let working = summary(SessionState::Working, false, false, 1);
        let idle = summary(SessionState::Idle, false, false, 1);
        assert_eq!(working_in(&[closing, working, idle]), 1);
    }

    #[test]
    fn the_default_max_working_is_the_tools_default_capped_at_max_open() {
        let one = || vec![ChildSessionAgent::new("a", "x/a", "A.")];
        let working = |open| ChildSessions::new(one(), open).unwrap().max_working;
        assert_eq!(working(16), 4, "the tools' default, not max_open");
        assert_eq!(working(100), 4);
        assert_eq!(working(3), 3, "capped at max_open");
        assert_eq!(working(1), 1);
    }

    #[test]
    fn a_child_context_is_reserved_and_never_nests() {
        let parent = "ctx/with%odd:chars";
        let session = RunId::new();
        let child = session_conversation_id(parent, session);
        assert_eq!(kind_of(&child), ContextKind::Child(parent.into(), session));
        assert_eq!(kind_of(parent), ContextKind::Root);
        assert_eq!(kind_of("a/s/not-a-uuid"), ContextKind::Root);
        let deeper = session_conversation_id(&child, RunId::new());
        assert_eq!(kind_of(&deeper), ContextKind::TooDeep);
    }

    proptest! {
        #[test]
        fn the_owner_of_a_session_conversation_is_found_and_no_other(
            subject in ".{0,12}", other in ".{0,12}", context in "[^/]{0,20}", bytes in any::<[u8; 16]>()
        ) {
            let session = RunId(Uuid::from_bytes(bytes));
            let stored = session_conversation_id(&parent_conversation(&subject, &context), session);
            let owned = owned_session_conversation(&subject, &stored);
            prop_assert_eq!(
                owned,
                Some((context.clone(), session, session_conversation_id(&context, session)))
            );
            if other != subject {
                prop_assert_eq!(owned_session_conversation(&other, &stored), None);
            }
        }
    }

    #[test]
    fn a_start_is_read_strictly() {
        let s = sessions();
        let ok = asked(
            &message(Some(json!({"start": {"agent": "planner", "description": " Plan it ", "keepOpen": true, "x": 1}}))),
            &s,
        )
        .unwrap();
        assert_eq!(
            ok,
            Asked::Start(Box::new(Start {
                agent: "planner".into(),
                description: "Plan it".into(),
                mode: SessionMode::Open,
                config: None,
            }))
        );
        let default_close = asked(
            &message(Some(
                json!({"start": {"agent": "planner", "description": "d"}}),
            )),
            &s,
        )
        .unwrap();
        assert!(matches!(
            default_close,
            Asked::Start(start) if start.mode == SessionMode::OneShot
        ));
        let long = "x".repeat(81);
        for entry in [
            json!({"start": 3}),
            json!({"start": {}}),
            json!({"start": {"agent": "nobody", "description": "d"}}),
            json!({"start": {"agent": "planner"}}),
            json!({"start": {"agent": "planner", "description": "  "}}),
            json!({"start": {"agent": "planner", "description": "a\nb"}}),
            json!({"start": {"agent": "planner", "description": "a\u{7}b"}}),
            json!({"start": {"agent": "planner", "description": "a\tb"}}),
            json!({"start": {"agent": "planner", "description": long}}),
            json!({"start": {"agent": "planner", "description": "d", "keepOpen": "yes"}}),
            json!({"start": {"agent": "planner", "description": "d", "mode": "ajar"}}),
            json!({"start": {"agent": "planner", "description": "d", "mode": true}}),
            json!({"start": {"agent": "planner", "description": "d"}, "close": {}}),
            json!("start"),
        ] {
            assert!(asked(&message(Some(entry.clone())), &s).is_err(), "{entry}");
        }
        assert_eq!(asked(&message(None), &s), Ok(Asked::Nothing));
        assert_eq!(
            asked(&message(Some(json!({"other": 1}))), &s),
            Ok(Asked::Nothing)
        );
        let exact = "x".repeat(80);
        assert!(
            asked(
                &message(Some(
                    json!({"start": {"agent": "planner", "description": exact}})
                )),
                &s
            )
            .is_ok()
        );
    }

    /// The bounds a helper of `sessions()` is held to in the `config` tests: the loop's own.
    fn bounded() -> ChildSessions {
        sessions().with_bounds([
            ("planner".to_owned(), SessionBounds::default()),
            ("researcher".to_owned(), SessionBounds::default()),
        ])
    }

    fn start_with(config: Value) -> Result<Asked, String> {
        asked(
            &message(Some(json!({"start": {
                "agent": "planner", "description": "d", "config": config
            }}))),
            &bounded(),
        )
    }

    #[test]
    fn a_start_carries_its_config_in_camel_case_admitted_by_the_bounds() {
        let Ok(Asked::Start(start)) = start_with(json!({
            "maxTurns": 20, "maxToolCalls": 100, "maxOutputTokens": 2048,
            "contextWindow": 60000, "maxParallelToolCalls": 4, "timeLimit": 10, "maxRounds": 5,
            "tokenBudget": 50000
        })) else {
            panic!("a config within the bounds is admitted");
        };
        let config = start.config.expect("the config is read");
        assert_eq!(config.max_turns, Some(20));
        assert_eq!(config.max_tool_calls, Some(100));
        assert_eq!(config.max_output_tokens, Some(2048));
        assert_eq!(config.context_window, Some(60_000));
        assert_eq!(config.max_parallel_tool_calls, Some(4));
        assert_eq!(config.time_limit, Some(10));
        assert_eq!(config.max_rounds, Some(5));
        assert_eq!(config.token_budget, Some(50_000));
        // No config, a null one and an empty one all mean the folder's settings.
        for entry in [json!(null), json!({})] {
            let Ok(Asked::Start(start)) = start_with(entry) else {
                panic!("admitted");
            };
            assert_eq!(start.config, None);
        }
    }

    #[test]
    fn an_unknown_config_member_is_refused_naming_it() {
        let why = start_with(json!({"maxTurns": 3, "turbo": 1})).unwrap_err();
        assert!(why.contains("start.config.turbo"), "{why}");
        // The model's snake_case spelling is not the wire's.
        let why = start_with(json!({"max_turns": 3})).unwrap_err();
        assert!(why.contains("start.config.max_turns"), "{why}");
        assert!(why.contains("maxTurns"), "it lists the options: {why}");
        let why = start_with(json!(7)).unwrap_err();
        assert!(why.contains("start.config"), "{why}");
    }

    #[test]
    fn a_config_value_outside_its_bound_is_refused_naming_the_option() {
        for (member, value) in [
            ("maxTurns", json!(51)),
            ("maxToolCalls", json!(201)),
            ("maxOutputTokens", json!(4097)),
            ("maxParallelToolCalls", json!(11)),
            ("timeLimit", json!(31)),
            ("maxRounds", json!(21)),
            ("maxTurns", json!(0)),
            // `token_budget` is held to the ADR's own floor and ceiling (1,000 to 2^53 − 1).
            ("tokenBudget", json!(999)),
            ("tokenBudget", json!(9_007_199_254_740_992_u64)),
        ] {
            let why = start_with(json!({ member: value })).unwrap_err();
            assert!(why.contains(&format!("start.config.{member}")), "{why}");
            assert!(!why.contains("config.max_"), "no snake_case name: {why}");
        }
        // 2^53 − 1 itself is admitted: the refusal above is the ceiling, not the type.
        assert!(start_with(json!({"tokenBudget": 9_007_199_254_740_991_u64})).is_ok());
        for value in [json!(-1), json!("5"), json!(1.5), json!(5_000_000_000_u64)] {
            let why = start_with(json!({"maxTurns": value})).unwrap_err();
            assert!(why.contains("start.config.maxTurns"), "{why}");
        }
    }

    #[test]
    fn max_output_tokens_zero_is_refused() {
        let why = start_with(json!({"maxOutputTokens": 0})).unwrap_err();
        assert!(why.contains("start.config.maxOutputTokens"), "{why}");
        assert!(why.contains("is 0"), "{why}");
    }

    #[test]
    fn a_helper_with_no_bounds_takes_no_config_and_a_remote_one_only_two_options() {
        // Fail closed: nothing knows what an unbounded helper allows.
        let unbounded = sessions();
        let ask = |sessions: &ChildSessions, config: Value| {
            asked(
                &message(Some(json!({"start": {
                    "agent": "planner", "description": "d", "config": config
                }}))),
                sessions,
            )
        };
        assert!(ask(&unbounded, json!({"maxTurns": 3})).is_err());
        assert!(matches!(ask(&unbounded, json!({})), Ok(Asked::Start(_))));
        let remote = ChildSessions::new(
            [ChildSessionAgent::new("planner", "root/planner", "Plans").remote()],
            16,
        )
        .unwrap()
        .with_bounds([("planner".to_owned(), SessionBounds::default())]);
        let why = ask(&remote, json!({"maxTurns": 3})).unwrap_err();
        assert!(why.contains("start.config.maxTurns"), "{why}");
        assert!(why.contains("remote"), "{why}");
        let why = ask(&remote, json!({"tokenBudget": 5_000})).unwrap_err();
        assert!(why.contains("start.config.tokenBudget"), "{why}");
        let why = ask(&remote, json!({"reasoningEffort": "low"})).unwrap_err();
        assert!(why.contains("start.config.reasoningEffort"), "{why}");
        assert!(why.contains("remote"), "{why}");
        let why = ask(&remote, json!({"temperature": 0.5})).unwrap_err();
        assert!(why.contains("start.config.temperature"), "{why}");
        assert!(why.contains("remote"), "{why}");
        let Ok(Asked::Start(start)) = ask(&remote, json!({"timeLimit": 5, "maxRounds": 3})) else {
            panic!("a remote helper takes timeLimit and maxRounds");
        };
        assert_eq!(start.config.and_then(|c| c.time_limit), Some(5));
    }

    #[test]
    fn a_config_reads_back_in_camel_case_and_an_empty_one_not_at_all() {
        let config = SessionConfig::from_value(json!({"maxTurns": 3, "timeLimit": 2})).unwrap();
        assert_eq!(
            config_value(&config),
            Some(json!({"maxTurns": 3, "timeLimit": 2}))
        );
        assert_eq!(config_value(&SessionConfig::default()), None);
    }

    /// `reasoningEffort` is a word on the wire (every other option is a whole number), admitted by
    /// its **shape** here and refused on a remote helper like the other options.
    #[test]
    fn a_reasoning_effort_is_a_word_admitted_by_its_shape() {
        let Ok(Asked::Start(start)) = start_with(json!({"reasoningEffort": "high"})) else {
            panic!("a level is admitted by its shape");
        };
        let config = start.config.expect("the config is read");
        assert_eq!(config.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(
            config_value(&config),
            Some(json!({"reasoningEffort": "high"}))
        );
        // A number, a boolean and a blank string are not a level.
        for value in [json!(3), json!(true), json!(""), json!("  ")] {
            let why = start_with(json!({"reasoningEffort": value})).unwrap_err();
            assert!(why.contains("start.config.reasoningEffort"), "{why}");
            assert!(why.contains("word"), "{why}");
        }
        // A word outside the seven is refused by `admit`, in the wire's spelling.
        let why = start_with(json!({"reasoningEffort": "turbo"})).unwrap_err();
        assert!(why.contains("start.config.reasoningEffort"), "{why}");
        assert!(why.contains("not a reasoning level"), "{why}");
    }

    /// `temperature` is a number **with a fraction** on the wire (every other number is a whole
    /// one), admitted by its shape here; whether the alias declares a range is the model call's.
    #[test]
    fn a_temperature_is_a_number_with_a_fraction() {
        let Ok(Asked::Start(start)) = start_with(json!({"temperature": 0.7})) else {
            panic!("a fraction is admitted by its shape");
        };
        let config = start.config.expect("the config is read");
        assert_eq!(config.temperature, Some(0.7));
        let wire = config_value(&config).expect("a value");
        assert_eq!(
            SessionConfig::from_value(wire)
                .expect("reads back")
                .temperature,
            Some(0.7)
        );
        // A whole number is a number too.
        let Ok(Asked::Start(start)) = start_with(json!({"temperature": 1})) else {
            panic!("an integer is a number");
        };
        assert_eq!(start.config.and_then(|c| c.temperature), Some(1.0));
        // A string and a boolean are not.
        for value in [json!("0.7"), json!(true), json!("")] {
            let why = start_with(json!({"temperature": value})).unwrap_err();
            assert!(why.contains("start.config.temperature"), "{why}");
            assert!(why.contains("fraction"), "{why}");
        }
    }

    /// `sessionSend` is a **boolean** on the wire (session messaging, card C11): the person's
    /// switch on the session's `session_send` tool, refused on a remote helper like the other
    /// options a remote does not take.
    #[test]
    fn a_session_send_switch_is_a_boolean() {
        let Ok(Asked::Start(start)) = start_with(json!({"sessionSend": false})) else {
            panic!("a boolean is admitted by its shape");
        };
        let config = start.config.expect("the config is read");
        assert_eq!(config.session_send, Some(false));
        assert_eq!(config_value(&config), Some(json!({"sessionSend": false})));
        let Ok(Asked::Start(start)) = start_with(json!({"sessionSend": true})) else {
            panic!("a boolean is admitted by its shape");
        };
        assert_eq!(start.config.and_then(|c| c.session_send), Some(true));
        // A number, a string and a list are not.
        for value in [json!(0), json!(1), json!("false"), json!([])] {
            let why = start_with(json!({"sessionSend": value})).unwrap_err();
            assert!(why.contains("start.config.sessionSend"), "{why}");
            assert!(why.contains("boolean"), "{why}");
        }
    }

    #[test]
    fn a_start_takes_tools_and_deny_tools_as_lists_of_names() {
        let Ok(Asked::Start(start)) = start_with(json!({
            "tools": ["read_file", "linear__*"], "denyTools": ["write_file"]
        })) else {
            panic!("lists of names are admitted when the bounds know no tools");
        };
        let config = start.config.expect("the config is read");
        assert_eq!(
            config.tools,
            Some(vec!["read_file".to_owned(), "linear__*".to_owned()])
        );
        assert_eq!(config.deny_tools, Some(vec!["write_file".to_owned()]));
        assert_eq!(
            config_value(&config),
            Some(json!({"tools": ["read_file", "linear__*"], "denyTools": ["write_file"]}))
        );
        // The model's snake_case spelling is not the wire's.
        let why = start_with(json!({"deny_tools": ["x"]})).unwrap_err();
        assert!(why.contains("start.config.deny_tools"), "{why}");
        assert!(why.contains("denyTools"), "{why}");
        for (member, value) in [
            ("tools", json!("read_file")),
            ("tools", json!([1])),
            ("denyTools", json!([" "])),
            ("denyTools", json!({"a": 1})),
        ] {
            let why = start_with(json!({ member: value })).unwrap_err();
            assert!(why.contains(&format!("start.config.{member}")), "{why}");
        }
        let many: Vec<String> = (0..33).map(|n| format!("t{n}")).collect();
        let why = start_with(json!({"tools": many})).unwrap_err();
        assert!(
            why.contains("start.config.tools has 33 entries; at most 32"),
            "{why}"
        );
    }

    #[test]
    fn a_remote_helper_refuses_tools_and_deny_tools() {
        let remote = ChildSessions::new(
            [ChildSessionAgent::new("planner", "root/planner", "Plans").remote()],
            16,
        )
        .unwrap()
        .with_bounds([("planner".to_owned(), SessionBounds::default())]);
        for member in ["tools", "denyTools"] {
            let why = asked(
                &message(Some(json!({"start": {
                    "agent": "planner", "description": "d", "config": { member: ["a"] }
                }}))),
                &remote,
            )
            .unwrap_err();
            assert!(why.contains(&format!("start.config.{member}")), "{why}");
            assert!(why.contains("remote"), "{why}");
        }
    }

    #[test]
    fn a_round_carries_the_tools_its_header_narrows_over_what_the_message_said() {
        assert_eq!(
            CONTEXT_SESSION_TOOLS,
            adam_llm_agent::SESSION_TOOLS_CONTEXT_KEY
        );
        let header = |config| SessionHeader {
            id: RunId::new(),
            agent: "root/planner".into(),
            description: String::new(),
            mode: SessionMode::Open,
            closed: false,
            closing: false,
            deleted: false,
            round: 1,
            root: None,
            workspace: None,
            visible: true,
            config,
            spent: 0,
            editing: false,
            edits: Vec::new(),
        };
        let narrowed = SessionConfig::from_value(json!({"tools": ["a"], "denyTools": ["b"]}))
            .expect("a config");
        // The message's own context never sets it: the header's config does.
        let mut inbound = Inbound::new(
            "message",
            json!({"text": "hi", "context": {CONTEXT_SESSION_TOOLS: {"tools": ["*"]}, "x": 1}}),
        );
        put_header(&mut inbound, &header(Some(narrowed))).unwrap();
        assert_eq!(
            inbound.payload["context"],
            json!({CONTEXT_SESSION_TOOLS: {"tools": ["a"], "denyTools": ["b"]}, "x": 1})
        );
        // A config that sets neither, and no config, write an empty object: a round never
        // inherits another round's value.
        for config in [None, Some(SessionConfig::default())] {
            let mut inbound = Inbound::new("message", json!("hi"));
            put_header(&mut inbound, &header(config)).unwrap();
            assert_eq!(
                inbound.payload["context"],
                json!({CONTEXT_SESSION_TOOLS: {}})
            );
        }
    }

    #[test]
    fn a_close_is_read_strictly() {
        let s = sessions();
        let asked_of = |close: Value| asked(&message(Some(json!({ "close": close }))), &s);
        assert_eq!(
            asked_of(json!({})),
            Ok(Asked::Close {
                cancel: false,
                delete: false
            })
        );
        assert_eq!(
            asked_of(json!({"cancel": true})),
            Ok(Asked::Close {
                cancel: true,
                delete: false
            })
        );
        // `delete: true` implies `cancel: true` (ADR 0054 decision 10), as the model's tool does.
        assert_eq!(
            asked_of(json!({"delete": true})),
            Ok(Asked::Close {
                cancel: true,
                delete: true
            })
        );
        assert_eq!(
            asked_of(json!({"cancel": false, "delete": true})),
            Ok(Asked::Close {
                cancel: true,
                delete: true
            })
        );
        // Unknown members of `close` are ignored, as the contract says.
        assert_eq!(
            asked_of(json!({"cancel": false, "somethingNew": 1})),
            Ok(Asked::Close {
                cancel: false,
                delete: false
            })
        );
        for entry in [
            json!(true),
            json!({"cancel": "yes"}),
            json!({"delete": "yes"}),
            json!({"delete": 1}),
        ] {
            assert!(asked_of(entry.clone()).is_err(), "{entry}");
        }
    }

    /// ADR 0089 slice C2: a person's start names its mode, or the `keepOpen` of before, which maps
    /// onto it; the two disagreeing are refused naming both, and `sealed` is refused, since it
    /// leaves a session to an agent and a person's session has none.
    #[test]
    fn a_start_names_its_mode_and_keep_open_maps_onto_it() {
        let s = sessions();
        let mode_of = |start: Value| {
            let mut start = start;
            start["agent"] = json!("planner");
            start["description"] = json!("d");
            match asked(&message(Some(json!({ "start": start }))), &s) {
                Ok(Asked::Start(start)) => Ok(start.mode),
                Ok(other) => panic!("{other:?}"),
                Err(why) => Err(why),
            }
        };
        assert_eq!(mode_of(json!({})), Ok(SessionMode::OneShot));
        assert_eq!(mode_of(json!({"mode": "open"})), Ok(SessionMode::Open));
        assert_eq!(
            mode_of(json!({"mode": "one_shot"})),
            Ok(SessionMode::OneShot)
        );
        assert_eq!(mode_of(json!({"keepOpen": true})), Ok(SessionMode::Open));
        assert_eq!(
            mode_of(json!({"keepOpen": false})),
            Ok(SessionMode::OneShot)
        );
        assert_eq!(
            mode_of(json!({"keepOpen": true, "mode": "open"})),
            Ok(SessionMode::Open),
            "agreeing is fine"
        );
        let clash = mode_of(json!({"keepOpen": false, "mode": "open"})).unwrap_err();
        assert!(
            clash.contains("start.keepOpen") && clash.contains("start.mode"),
            "{clash}"
        );
        let sealed = mode_of(json!({"mode": "sealed"})).unwrap_err();
        assert!(sealed.contains("sealed"), "{sealed}");
    }

    /// The session object says the mode and the `keepOpen` it means, for a client of before.
    #[test]
    fn the_session_object_says_its_mode_and_what_keep_open_it_means() {
        for mode in SessionMode::ALL {
            let mut object = json!({});
            put_mode(&mut object, mode);
            assert_eq!(object["mode"], mode.as_str());
            assert_eq!(object["keepOpen"], mode != SessionMode::OneShot);
        }
    }

    fn summary(state: SessionState, closed: bool, closing: bool, age: i64) -> SessionSummary {
        SessionSummary {
            id: RunId::new(),
            agent: "root/planner".into(),
            conversation_id: String::new(),
            latest_run: RunId::new(),
            round: 1,
            state,
            outcome: None,
            updated_at: adam_core::store::now() - jiff::SignedDuration::from_secs(age),
            description: String::new(),
            mode: SessionMode::Open,
            closed,
            closing,
            idle_expired: false,
            started_by: None,
            report: adam_runtime::ReportRound {
                run: RunId::new(),
                ended: state != SessionState::Working,
                cancelled: false,
                started_by: None,
                updated_at: adam_core::store::now(),
            },
            config: None,
            spent: 0,
        }
    }

    #[test]
    fn a_working_session_with_a_close_pending_is_never_cut_with_the_closed_ones() {
        // Runtime order: working, then idle, then closed newest first.
        let pending = summary(SessionState::Working, true, false, 1);
        let mut listed = vec![
            pending.clone(),
            summary(SessionState::Idle, false, false, 2),
        ];
        listed.extend((0..20).map(|n| summary(SessionState::Closed, true, false, 10 + n)));
        let kept = select_listed(listed);
        assert_eq!(kept.len(), 2 + CLOSED_LISTED);
        assert!(kept.iter().any(|s| s.id == pending.id));
        assert_eq!(wire_state(kept[0].state, kept[0].closes()), "working");
        assert!(kept[2..].iter().all(|s| s.state == SessionState::Closed));
    }

    #[test]
    fn the_wire_state_of_a_session() {
        use SessionState::{Closed, Idle, Working};
        for (state, closes, wanted) in [
            (Working, false, "working"),
            (Working, true, "closed"),
            (Idle, false, "idle"),
            (Idle, true, "closed"),
            (Closed, false, "closed"),
            (Closed, true, "closed"),
        ] {
            assert_eq!(wire_state(state, closes), wanted, "{state:?} {closes}");
        }
    }

    #[test]
    fn the_child_sessions_context_key_is_the_loops() {
        assert_eq!(
            CONTEXT_CHILD_SESSIONS,
            adam_llm_agent::CHILD_SESSIONS_CONTEXT_KEY
        );
    }

    #[test]
    fn the_header_goes_into_the_payload_whatever_it_is() {
        let header = SessionHeader {
            id: RunId::new(),
            agent: "a".into(),
            description: "d".into(),
            mode: SessionMode::Open,
            closed: false,
            closing: false,
            deleted: false,
            round: 1,
            root: None,
            workspace: None,
            visible: false,
            config: None,
            spent: 0,
            editing: false,
            edits: Vec::new(),
        };
        let mut text = Inbound::new("message", json!("hi"));
        put_header(&mut text, &header).unwrap();
        assert_eq!(text.payload["text"], "hi");
        assert_eq!(header_of_state(&text.payload), Some(header.clone()));
        let mut bad = Inbound::new("message", json!(3));
        assert!(put_header(&mut bad, &header).is_err());
    }
}
