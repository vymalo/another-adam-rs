//! Starting a conversation and the message hooks.

use super::*;

/// `new` added to `refs`: after the others, except one with an id that one of them has, which
/// takes its place where it stands (the run holds one artifact for an id, see
/// [`Artifact::id`](adam_runtime::Artifact::id)). A reference to a file (it has `bytes`) is never
/// replaced and never replaces: the runtime keeps both, so the bytes count once each.
pub(super) fn add_artifact_refs(refs: &mut Vec<ArtifactRef>, new: Vec<ArtifactRef>) {
    for mut one in new {
        if one.bytes.is_some() {
            one.id = None;
        }
        match one.id.as_ref().and_then(|id| {
            refs.iter_mut()
                .find(|r| r.bytes.is_none() && r.id.as_ref() == Some(id))
        }) {
            Some(held) => *held = one,
            None => refs.push(one),
        }
    }
}

/// The bytes of the files the run has shared so far, by the references the state keeps.
pub(super) fn files_kept(artifacts: &[ArtifactRef]) -> u64 {
    artifacts.iter().filter_map(|a| a.bytes).sum()
}

/// A tool's output as the message that answers `call_id`, with the references to its artifacts, the
/// words it announced as the run's answer (only from a result that is not an error, the refusal of a
/// file included) and the state the end of the call's step carries. The artifacts are emitted here (and recorded with the
/// transition's commit).
///
/// **Files are bounded per run.** The files of a run are journaled with it, so the run keeps at most
/// [`MAX_RUN_FILE_BYTES`] of them: `files_used` is what it kept so far, and a file that would go over is
/// not emitted. The model is told so in the tool's result (marked as an error), which is also where it
/// learns what was shared: the result says nothing of a file's bytes, so they are never in the history.
pub(super) async fn output_message(
    ctx: &Ctx,
    call_id: &str,
    tool: &str,
    paged: bool,
    mut output: ToolOutput,
    files_used: u64,
) -> (
    Message,
    Vec<ArtifactRef>,
    Option<Announcement>,
    Option<Box<Plan>>,
    Vec<Loaded>,
    StepState,
    Option<Box<KeptOutput>>,
    Vec<KeptImage>,
) {
    let mut used = files_used;
    let mut refused: Vec<String> = Vec::new();
    output.artifacts.retain(|a| {
        let len = a.file_len() as u64;
        if len == 0 {
            return true;
        }
        if used + len > MAX_RUN_FILE_BYTES as u64 {
            refused.push(a.name.clone());
            return false;
        }
        used += len;
        true
    });
    if !refused.is_empty() {
        output.is_error = true;
        output
            .content
            .push_str(&crate::tool::files_not_shared(&refused, files_used));
    }
    let outcome = if output.is_error {
        StepState::Failed
    } else {
        StepState::Completed
    };
    let refs: Vec<ArtifactRef> = output
        .artifacts
        .iter()
        .map(|a| ArtifactRef {
            id: a.id.clone().filter(|_| a.file.is_none()),
            name: a.name.clone(),
            mime_type: a.mime_type.clone(),
            bytes: a.file.as_ref().map(|f| f.bytes.len() as u64),
        })
        .collect();
    for artifact in output.artifacts {
        ctx.emit(RunEvent::from(artifact)).await;
    }
    let ends_turn = output.ends_turn;
    let kept = output.kept.take().filter(|_| !output.is_error);
    let answer = output
        .answer
        .take()
        .filter(|_| !output.is_error)
        .map(|text| Announcement { text, ends_turn });
    let plan = output.plan.take().filter(|_| !output.is_error);
    let loaded = if output.is_error {
        Vec::new()
    } else {
        std::mem::take(&mut output.loaded)
    };
    // The images of a result that failed are not shown: the person's screen and the model read the
    // text, and an image nobody chose to send is not kept.
    let (images, kept_images) = if output.is_error {
        (Vec::new(), Vec::new())
    } else {
        (
            std::mem::take(&mut output.images),
            std::mem::take(&mut output.kept_images).into_vec(),
        )
    };
    let message = Message::Tool {
        extra_content: None,
        call_id: call_id.to_owned(),
        // After the journal: the journal holds the whole output, and the cut (which the history, the
        // model and the step event carry) is a pure function of it.
        content: backstop(&output.content, tool, paged).into_owned(),
        is_error: output.is_error,
        images,
    };
    (
        message,
        refs,
        answer,
        plan,
        loaded,
        outcome,
        kept,
        kept_images,
    )
}

/// The run a model call of this run names ([`ModelRequest::run`], ADR 0067): the run its parent's
/// calls name, else the root its session's header names (the task that sent the round), else the
/// root run this one works for, else this run. From in-process state only, never from a message's
/// context, which a person can set.
pub(super) fn model_run(state: &Conversation, ctx: &Ctx) -> RunId {
    model_run_of(state).unwrap_or_else(|| ctx.run_id())
}

/// [`model_run`] when the state says one: the run the run that started this one named
/// ([`Conversation::model_run`]), else the root its session's header names, else its root run.
pub(super) fn model_run_of(state: &Conversation) -> Option<RunId> {
    state
        .model_run
        .or_else(|| state.session.as_ref().and_then(|header| header.root))
        .or(state.root_run)
}

/// The run whose workspace this run's calls read, when its session's header names one (ADR 0045
/// slice 7): the task a person's session was opened in, so its rounds read that repository. `None`
/// when the run is no round of a session, or its session names none; the calls then read the
/// workspace of [`ToolCtx::root_run_id`](crate::ToolCtx::root_run_id), as they always did.
pub(super) fn workspace_run_of(state: &Conversation) -> Option<RunId> {
    state.session.as_ref().and_then(|header| header.workspace)
}

/// The skills the run's session lists ([`adam_runtime::SessionConfig::skills`]), for the skills
/// tools to refuse one outside it; `None` when the session names none, so the folder's whole
/// selection stands.
pub(super) fn skills_of(state: &Conversation) -> Option<Arc<[String]>> {
    state
        .config()
        .and_then(|config| config.skills.as_deref())
        .map(|names| Arc::from(names.to_vec()))
}

/// Put the file references of `payload` on the last user message of `conversation`: the message the
/// run starts with, or the one that continues another run.
pub(super) fn attach_to_last_user(conversation: &mut Conversation, payload: &Value) {
    let files = crate::files::parse_inbound_files(payload);
    if files.is_empty() {
        return;
    }
    if let Some(message) = Arc::make_mut(&mut conversation.messages)
        .iter_mut()
        .rev()
        .find(|message| matches!(message, Message::User { .. }))
    {
        crate::files::attach_files(message, files);
    }
}

/// The first user message of a run, as a fresh [`Conversation`]. Shared by
/// [`LlmAgent::init`] and [`LlmStarter::init`], so they cannot drift apart.
pub(crate) fn start_conversation(input: Inbound) -> Result<Conversation, AgentError> {
    let text = start_text(&input)?;
    let mut conversation = Conversation::new(text);
    attach_to_last_user(&mut conversation, &input.payload);
    conversation.pending_images = parse_inbound_images(&input.payload);
    conversation.root_run = parse_root_run(&input.payload);
    conversation.model_run = parse_model_run(&input.payload);
    conversation.root_step = parse_root_step(&input.payload);
    conversation.session = parse_session(&input.payload);
    // A round of a session starts from the tokens its earlier rounds spent, which the header it was
    // started with carries (ADR 0054, decision 6).
    conversation.spent = conversation.session.as_ref().map_or(0, |h| h.spent);
    conversation.prompt_statement = parse_prompt_statement(&input.payload);
    if let Some(context) = parse_context(&input.payload) {
        conversation.merge_context(context);
    }
    Ok(conversation)
}

/// The user message of a new run, continuing or not: one rule for what is accepted and how a
/// refusal reads.
pub(super) fn start_text(input: &Inbound) -> Result<String, AgentError> {
    parse_user_text(&input.payload)
        .map_err(|reason| AgentError::permanent(format!("unusable start message: {reason}")))
}
/// The name of the step that decides the message a run starts with (`message.received`, ADR 0050
/// slice H1b). It is taken only when a hook set is installed.
pub(super) const START_MESSAGE_STEP: &str = "message:start";

/// The step that decides one message delivered to a running run: `message:<inbound id>`.
pub(super) fn message_step(inbound: &Inbound) -> String {
    format!("message:{}", inbound.id)
}

/// Why a `message.received` hook could not decide: the step records it so a retryable failure
/// fails the transition, which the runtime tries again (ADR 0050, decision 8).
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct MessageStepError {
    pub(super) plugin: String,
    pub(super) reason: String,
}

/// Asks the `message.received` hooks about one message, inside the journaled step `name` (ADR 0050,
/// slice H1b). A recorded step is what a replay applies, so no hook is asked again. A plan that
/// cannot read the record is the runtime's `NonDeterminism`, as for any step.
pub(super) async fn decide_message(
    agent_hooks: &Arc<HookSet>,
    ctx: &mut Ctx,
    name: &str,
    text: &str,
    files: Vec<MessageFile>,
) -> Result<MessageDecision, AgentError> {
    let hooks = Arc::clone(agent_hooks);
    let original = text.to_owned();
    let decided = ctx
        .step(
            name,
            move || async move { ask_message(&hooks, original, files) },
        )
        .await?;
    match decided {
        Ok(decision) => Ok(decision),
        Err(error) => Err(AgentError::transient(format!(
            "the hook {} could not decide a message: {}",
            error.plugin, error.reason
        ))),
    }
}

/// What the hooks say about one message: allowed as it was, rewritten, or refused. A hook that
/// cannot say `Continue` never lets the message through.
pub(super) fn ask_message(
    hooks: &HookSet,
    mut text: String,
    files: Vec<MessageFile>,
) -> Result<MessageDecision, MessageStepError> {
    let original = text.clone();
    let decided = {
        let mut message = HookedMessage {
            text: &mut text,
            files: &files,
        };
        hooks.message_received(&mut message)
    };
    Ok(match decided {
        // No plugin decided: the message goes on, possibly rewritten.
        Ok(None) => MessageDecision {
            text: (text != original).then_some(text),
            hook: None,
            action: None,
        },
        Ok(Some(decided)) => {
            let plugin = decided.plugin;
            match decided.verdict {
                Decision::Continue => MessageDecision {
                    text: (text != original).then_some(text),
                    hook: None,
                    action: None,
                },
                // An action is a decision (slice H1d): the message goes on as allowed (possibly
                // rewritten), and the action is recorded here so the loop performs it as its own
                // journaled step after this one.
                Decision::Act(action) => MessageDecision {
                    text: (text != original).then_some(text),
                    hook: None,
                    action: Some(action),
                },
                Decision::Deny(reason) => MessageDecision {
                    text: None,
                    hook: Some(
                        HookDecision::new(
                            HookDecision::MESSAGE_RECEIVED,
                            HookDecision::DENY,
                            Some(&reason),
                        )
                        .by(plugin),
                    ),
                    action: None,
                },
                Decision::Stop(reason) => MessageDecision {
                    text: None,
                    hook: Some(
                        HookDecision::new(
                            HookDecision::MESSAGE_RECEIVED,
                            HookDecision::STOP,
                            Some(&reason),
                        )
                        .by(plugin),
                    ),
                    action: None,
                },
                // The point allows, rewrites or refuses: an ask is a verdict this point does not
                // have, so it is a failure of the hook and the message does not go through.
                Decision::Ask(reason) => refuse_at_message(
                    plugin,
                    &format!(
                        "the hook asked at message.received, which only allows or refuses: {reason}"
                    ),
                ),
            }
        }
        Err(error) if error.is_retryable() => {
            return Err(MessageStepError {
                plugin: error.plugin,
                reason: error.reason,
            });
        }
        Err(error) => refuse_at_message(&error.plugin, &error.reason),
    })
}

/// A message refused because the hook could not decide a verdict of this point.
pub(super) fn refuse_at_message(plugin: &str, reason: &str) -> MessageDecision {
    MessageDecision {
        text: None,
        hook: Some(
            HookDecision::new(
                HookDecision::MESSAGE_RECEIVED,
                HookDecision::FAILED,
                Some(reason),
            )
            .by(plugin),
        ),
        action: None,
    }
}

/// Decide the messages that arrived (`message.received`, ADR 0050 slice H1b) and return the ones the
/// run keeps: each in a journaled step of its own, so a replay asks no hook again. A refused message
/// is left out and its plugin and reason are said as progress; the task goes on. A message the run
/// already read, or one that is not a person's words, is returned as it is.
pub(super) async fn decide_inbox(
    hooks: &Arc<HookSet>,
    ctx: &mut Ctx,
    state: &mut Conversation,
    inbox: Vec<Inbound>,
) -> Result<Vec<Inbound>, AgentError> {
    if hooks.is_empty() {
        return Ok(inbox);
    }
    let mut kept = Vec::with_capacity(inbox.len());
    let mut seen: HashSet<String> = HashSet::new();
    for mut inbound in inbox {
        if state.has_read(&inbound.id) || !seen.insert(inbound.id.clone()) {
            kept.push(inbound);
            continue;
        }
        let Ok(text) = parse_user_text(&inbound.payload) else {
            // Not a person's message (an unreadable payload): the loop says so when it reads it.
            kept.push(inbound);
            continue;
        };
        let files = crate::images::message_files(&parse_inbound_images(&inbound.payload));
        let step = message_step(&inbound);
        let decision = decide_message(hooks, ctx, &step, &text, files).await?;
        if let Some(refusal) = decision.refusal() {
            state.note_read(&inbound.id);
            let reason = refusal.reason.as_deref().unwrap_or("no reason was given");
            let plugin = refusal.plugin.as_deref().unwrap_or("a plugin");
            ctx.emit(RunEvent::Progress {
                message: format!(
                    "the message was refused by {plugin}: {reason}; the task goes on without it"
                ),
            })
            .await;
            continue;
        }
        if let Some(rewritten) = decision.text {
            rewrite_payload(&mut inbound.payload, &rewritten);
        }
        kept.push(inbound);
    }
    Ok(kept)
}

/// Put a rewritten text in a message's payload, keeping everything else it carries (its images, its
/// context, a session header).
pub(super) fn rewrite_payload(payload: &mut Value, text: &str) {
    match payload {
        Value::String(_) => *payload = Value::String(text.to_owned()),
        Value::Object(object) => {
            object.insert("text".into(), Value::String(text.to_owned()));
        }
        other => *other = json!({ "text": text }),
    }
}

/// The failure a refused message that started the task leaves: `Rejected`, with the reason a person
/// reads (ADR 0050, decision 9).
pub(super) fn refused_message(decision: &HookDecision) -> AgentError {
    let reason = decision.reason.as_deref().unwrap_or("no reason was given");
    match decision.plugin.as_deref() {
        Some(plugin) => {
            AgentError::rejected(format!("the message was refused by {plugin}: {reason}"))
        }
        None => AgentError::rejected(format!("the message was refused: {reason}")),
    }
}

/// The text of the last user message of the state, when there is one.
pub(super) fn last_user_text(state: &Conversation) -> Option<String> {
    state
        .messages
        .iter()
        .rev()
        .find(|message| matches!(message, Message::User { .. }))
        .map(Message::text)
}

/// Replace the text of the last user message, keeping its images: what a rewritten start message
/// becomes in the history.
pub(super) fn rewrite_last_user(state: &mut Conversation, text: &str) {
    if let Some(message) = Arc::make_mut(&mut state.messages)
        .iter_mut()
        .rev()
        .find(|message| matches!(message, Message::User { .. }))
    {
        match message {
            Message::User { content } => {
                let images: Vec<adam_model::ContentPart> = content
                    .iter()
                    .filter(|part| !matches!(part, adam_model::ContentPart::Text { .. }))
                    .cloned()
                    .collect();
                let mut parts = parts_of(text, &[]);
                parts.extend(images);
                *content = parts;
            }
            other => *other = Message::user_text(text),
        }
    }
}

/// The conversation of a run that continues `prior_run` (whose last state is `prior`) with the
/// user message of `input`: [`Conversation::continued`]. Shared by [`LlmAgent::init_continuing`]
/// and [`LlmStarter::init_continuing`], so the front that starts the run and the worker that
/// would have cannot disagree on what a continuation is.
pub(super) fn continue_conversation(
    input: &Inbound,
    prior: &Conversation,
    prior_run: RunId,
) -> Result<Conversation, AgentError> {
    // A round that only closes its session has no message: it carries the conversation as it is.
    // It keeps only the last answer, which it ends with again, so that a report read after the
    // close is still the last one.
    if asks_to_close(&input.payload) {
        let last = prior
            .messages
            .iter()
            .rev()
            .find(|m| matches!(m, Message::Assistant { .. }))
            .cloned();
        let session = parse_session(&input.payload).or_else(|| prior.session.clone());
        let mut conversation = Conversation {
            messages: last.into_iter().collect::<Vec<_>>().into(),
            continued_from: Some(prior_run),
            context: prior.context.clone(),
            plan: prior.plan.clone(),
            // The closing round keeps the session's spend: it calls no model, so it only carries it.
            spent: session.as_ref().map_or(0, |h| h.spent),
            session,
            ..Conversation::default()
        };
        // The carried answer was signed under the run it came from; this run signs it again.
        crate::signing::unsign_from(Arc::make_mut(&mut conversation.messages).as_mut_slice(), 0);
        return Ok(conversation);
    }
    // A round that only edits its session has no message either: it carries the header, which
    // already says what the session runs with, and nothing else ([ADR 0054], decision 11).
    //
    // [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md
    if asks_to_edit(&input.payload) {
        let session = parse_session(&input.payload).or_else(|| prior.session.clone());
        return Ok(Conversation {
            continued_from: Some(prior_run),
            context: prior.context.clone(),
            plan: prior.plan.clone(),
            // The editing round calls no model, so it only carries the session's spend.
            spent: session.as_ref().map_or(0, |h| h.spent),
            session,
            ..Conversation::default()
        });
    }
    let text = start_text(input)?;
    let mut conversation = prior.continued(text, prior_run);
    attach_to_last_user(&mut conversation, &input.payload);
    // A carried row was signed under the run it came from, at its place in that run's chain. The
    // runtime verified it there before handing it over (`prior_state`); this run signs every row
    // again at its first commit, under its own id (ADR 0068 decision 5).
    crate::signing::unsign_from(Arc::make_mut(&mut conversation.messages).as_mut_slice(), 0);
    conversation.pending_images = parse_inbound_images(&input.payload);
    // A round of a session works for the run that started it, as the first one did, and says what
    // the session is.
    conversation.root_run = parse_root_run(&input.payload);
    conversation.model_run = parse_model_run(&input.payload);
    conversation.root_step = parse_root_step(&input.payload);
    // A later task brings its own; a round of a session, the run that sent it.
    conversation.prompt_statement = parse_prompt_statement(&input.payload);
    if let Some(header) = parse_session(&input.payload) {
        // The session's spend comes from the header the round was started with: the earlier
        // rounds' tokens, carried by it (ADR 0054, decision 6).
        conversation.spent = header.spent;
        conversation.session = Some(header);
    }
    // The context of the run before comes along; what this message says about its sender is
    // newer, and replaces it key by key.
    if let Some(context) = parse_context(&input.payload) {
        conversation.merge_context(context);
    }
    Ok(conversation)
}

/// The start-only half of an [`LlmAgent`]: it turns the first user message
/// into the [`Conversation`] a run starts with, and needs neither a model nor
/// tools.
///
/// Register it with `RuntimeBuilder::starter` on a process that only accepts
/// requests, under the name of the [`LlmAgent`] that steps the runs on a
/// worker. `init` accepts exactly what [`LlmAgent::init`] accepts (payload
/// `{"text": "..."}` or a bare JSON string) and rejects what it rejects. So does
/// `init_continuing`, which carries the prior run's conversation over exactly as
/// [`LlmAgent::init_continuing`] does ([`Conversation::continued`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmStarter {
    pub(super) name: String,
}

impl LlmStarter {
    /// A starter for the agent called `name`.
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }
}

impl AgentStarter for LlmStarter {
    type State = Conversation;

    fn name(&self) -> &str {
        &self.name
    }

    fn init(&self, input: Inbound) -> Result<Conversation, AgentError> {
        start_conversation(input)
    }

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
}
