//! Methods of [`LlmAgent`]: inbox.

use super::*;
use crate::approval::TypedDecision;

/// The person's message the model reads: the words, the admitted images and the files.
fn user_message_of(text: &str, payload: &Value, items: &[Item]) -> Message {
    let mut message = if items.is_empty() {
        Message::user_text(text)
    } else {
        Message::User {
            content: parts_of(text, items),
        }
    };
    crate::files::attach_files(&mut message, crate::files::parse_inbound_files(payload));
    message
}

impl LlmAgent {
    /// Refuse the call the run holds for the person when its time is up and `inbox` brings no answer
    /// that was sent in time: the model reads that nobody answered. An answer delivered before the
    /// limit counts whenever it is read, so a worker that was down loses none.
    pub(super) fn expire_approval(
        state: &mut Conversation,
        inbox: &[Inbound],
        now: Timestamp,
    ) -> Option<ApprovalAnswer> {
        let held = state.approval.as_ref().filter(|held| !held.approved)?;
        let until = held.expires_at.filter(|until| *until <= now)?;
        let in_time = inbox.iter().any(|inbound| {
            inbound.received_at <= until
                && !state.has_read(&inbound.id)
                && if crate::approval::is_typed(&inbound.payload) {
                    crate::approval::answer_for_held(state, &inbound.payload).is_some()
                } else {
                    // Words of a client that answers by the call's id decide nothing.
                    !(held.shown.is_some() && crate::approval::answers_by_id(&inbound.payload))
                        && parse_user_text(&inbound.payload).is_ok()
                }
        });
        if in_time {
            return None;
        }
        let held = state.approval.take()?;
        state.pending_wait = None;
        if state
            .pending_calls
            .first()
            .is_some_and(|c| c.id == held.call_id)
        {
            state.pending_calls.remove(0);
        }
        Arc::make_mut(&mut state.messages)
            .push(Message::tool_error(held.call_id.clone(), NOT_ANSWERED));
        Some(ApprovalAnswer {
            inbound: format!("expired:{}", held.call_id),
            call_id: held.call_id,
            tool: held.tool,
            approved: false,
        })
    }

    /// The park of a run that waits for the person: up to the limit of the approval it holds, else
    /// for as long as it takes.
    pub(super) fn wait_for_person(state: Conversation) -> Transition<Conversation> {
        let until = state
            .approval
            .as_ref()
            .filter(|held| !held.approved)
            .and_then(|held| held.expires_at);
        match until {
            Some(until) => Transition::Wait { state, until },
            None => Transition::Park {
                state,
                wake_at: None,
            },
        }
    }

    /// Move inbound messages into the state; the first one answers a pending question.
    /// [`Absorbed::waiting`] is `true` when the run must keep waiting for that answer.
    ///
    /// A wait on a child run is not touched here: user messages queue behind
    /// the owed tool result like any other.
    ///
    /// The answer is read by the tool that asked ([`Tool::read_answer`]) before the model sees it. A
    /// refused one is not used: the run stays parked on the question the tool made in its place, and
    /// the refusal is returned for the caller to journal. A tool may also end the question: the call
    /// then gets an error result.
    pub(super) fn absorb_inbox(
        &self,
        state: &mut Conversation,
        inbox: Vec<Inbound>,
        admitted: &HashMap<String, Vec<Item>>,
    ) -> Absorbed {
        self.absorb_inbox_into(state, inbox, admitted, false)
    }

    /// [`absorb_inbox`](Self::absorb_inbox), with every message's words kept in
    /// [`Conversation::deferred`] when `defer`, whatever calls are owed: a run parked on its summary
    /// call reads them after the summary, which is asked for again from the history as it was.
    pub(super) fn absorb_inbox_into(
        &self,
        state: &mut Conversation,
        inbox: Vec<Inbound>,
        admitted: &HashMap<String, Vec<Item>>,
        defer: bool,
    ) -> Absorbed {
        let mut texts = Vec::new();
        let mut read = None;
        for inbound in inbox {
            // A message the run has read is not read again: the orchestration layer sends the same
            // one a second time after a lost lease (`steer/v1`: the `messageId` is the key).
            if state.has_read(&inbound.id) {
                tracing::debug!(inbound = %inbound.id, "ignoring a message the run has already read");
                continue;
            }
            // A typed answer decides the call it names, and nothing else: one for a call the run does
            // not hold is dropped whole, and is never read as words.
            if crate::approval::is_typed(&inbound.payload)
                && crate::approval::answer_for_held(state, &inbound.payload).is_none()
            {
                state.note_read(&inbound.id);
                tracing::warn!(inbound = %inbound.id, "ignoring an answer to an approval the run does not wait for");
                continue;
            }
            match parse_user_text(&inbound.payload) {
                Ok(text) => {
                    state.note_read(&inbound.id);
                    if read.is_none() {
                        read = Some(inbound.id.clone());
                    }
                    // What the message says about its sender is read along with what it says.
                    if let Some(context) = parse_context(&inbound.payload) {
                        state.merge_context(context);
                    }
                    // New values replace the run's; a message that brings none keeps them.
                    if let Some(prompt) = parse_prompt_statement(&inbound.payload) {
                        state.prompt_statement = Some(prompt);
                    }
                    let items = admitted.get(&inbound.id).cloned().unwrap_or_default();
                    texts.push((text, inbound.payload, items, inbound.id));
                }
                Err(reason) => {
                    tracing::warn!(inbound = %inbound.id, kind = %inbound.kind, %reason, "ignoring unreadable inbound message");
                }
            }
        }
        let mut texts = texts.into_iter();
        // A message that reaches the run starts a new turn: what a tool announced as the answer of
        // the one before is not the answer of this one.
        if !texts.as_slice().is_empty() {
            state.thinking_cuts = 0;
            state.report_corrections = 0;
            state.announced = None;
            state.announced_final = false;
        }
        let mut refusals = Vec::new();
        let mut approvals = Vec::new();
        let mut switches = Vec::new();
        // The first message that the tool accepts answers the question; one it refuses leaves the
        // run parked on the question the tool asked in its place, and the next is read against that.
        while let Some(PendingWait::Question(q)) = &state.pending_wait {
            let Some((answer, payload, items, inbound)) = texts.next() else {
                return Absorbed {
                    waiting: true,
                    refusals,
                    read,
                    approvals,
                    switches,
                };
            };
            let (call_id, tool, ui) = (q.call_id.clone(), q.tool.clone(), q.ui.clone());
            let typed = crate::approval::is_typed(&payload);
            let answered = crate::approval::answer_for_held(state, &payload)
                .filter(|answer| answer.call_id == call_id);
            if typed && answered.is_none() {
                continue;
            }
            // The question is a switch of model, gateway or wire (ADR 0097): a clear yes lets the
            // call go to the new binding; any other answer keeps the old one when the deployment
            // still serves it. No tool is asked, and no call is owed.
            if let Some(pending) = state.pending_switch.take_if(|p| p.record.id == call_id) {
                let mut record = pending.record;
                state.pending_wait = None;
                if approves(&answer) {
                    record.decision = SwitchDecision::Confirmed;
                } else {
                    record.decision = SwitchDecision::Declined;
                    if let Some(keep) = &record.keep {
                        state.model_hold = Some(crate::switch::ModelHold {
                            declined: record.to.model.clone(),
                            keep: keep.clone(),
                        });
                    }
                }
                state.switches.push(record.clone());
                switches.push(record);
                continue;
            }
            let given = |state: &mut Conversation, result: Message| {
                state.pending_wait = None;
                if state.pending_calls.first().is_some_and(|c| c.id == call_id) {
                    state.pending_calls.remove(0);
                }
                Arc::make_mut(&mut state.messages).push(result);
            };
            // The question is a hook's approval (ADR 0050, slice H8): a clear yes leaves the call
            // owed, approved, and the loop runs it next; any other answer refuses it with the
            // person's words. The tool is not asked to read the answer: it asked nothing.
            if let Some(approval) = state
                .approval
                .as_mut()
                .filter(|approval| approval.call_id == call_id && !approval.approved)
            {
                // A client that answers by the call's id sent these words before it saw the ask: they
                // decide nothing, and the model reads them after the call.
                if answered.is_none()
                    && approval.shown.is_some()
                    && crate::approval::answers_by_id(&payload)
                {
                    state
                        .deferred
                        .push(user_message_of(&answer, &payload, &items));
                    continue;
                }
                let (approved, answer) = match answered.map(|answer| answer.decision) {
                    Some(TypedDecision::Allow) => (true, String::new()),
                    Some(TypedDecision::Refuse { reason }) => (false, reason.unwrap_or_default()),
                    // An agent that asked this one is not the person: its words never allow.
                    None => (
                        approves(&answer) && !crate::approval::asked_by_an_agent(&state.context),
                        answer,
                    ),
                };
                if approved {
                    approval.approved = true;
                    state.pending_wait = None;
                } else {
                    state.approval = None;
                    given(
                        state,
                        Message::tool_error(call_id.clone(), not_approved(&answer)),
                    );
                }
                approvals.push(ApprovalAnswer {
                    call_id: call_id.clone(),
                    tool,
                    approved,
                    inbound,
                });
                continue;
            }
            match self.read_answer(state, &tool, &call_id, ui.as_ref(), &payload) {
                AnswerCheck::Refuse(refusal) => {
                    // The new question is other words than the model's, so it has no stream.
                    state.pending_wait = Some(PendingWait::Question(PendingQuestion {
                        call_id: call_id.clone(),
                        tool,
                        question: refusal.question.clone(),
                        ui: refusal.ui.clone(),
                        stream: None,
                    }));
                    refusals.push((call_id, refusal));
                }
                AnswerCheck::End(refusal) => {
                    given(
                        state,
                        Message::tool_error(call_id.clone(), refusal.question.clone()),
                    );
                    refusals.push((call_id, refusal));
                }
                // What the person attached to the answer is the tool result's images.
                AnswerCheck::Read(said) => {
                    let (said, images) = answer_with(said, &items);
                    given(
                        state,
                        Message::tool_result_with_images(call_id.clone(), said, images),
                    );
                }
                AnswerCheck::Accept => {
                    let (answer, images) = answer_with(answer, &items);
                    given(
                        state,
                        Message::tool_result_with_images(call_id.clone(), answer, images),
                    );
                }
            }
        }
        for (text, payload, items, _) in texts {
            // A second answer to a call already decided.
            if crate::approval::is_typed(&payload) {
                continue;
            }
            let message = user_message_of(&text, &payload, &items);
            if state.pending_calls.is_empty() && !defer {
                Arc::make_mut(&mut state.messages).push(message);
            } else {
                state.deferred.push(message);
            }
        }
        Absorbed {
            waiting: false,
            refusals,
            read,
            approvals,
            switches,
        }
    }

    /// The inbox of a run that asks or parks on its summary call (ADR 0067), handed in by the step
    /// that took it before the summary (a resume is read and recorded there first): the wake-ups
    /// and notices dropped, a request to close its session noted, and each message's words kept in
    /// [`Conversation::deferred`], read once the summary is made.
    pub(super) async fn absorb_while_parked(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        inbox: Vec<Inbound>,
    ) -> Result<(), AgentError> {
        let inbox: Vec<Inbound> = inbox
            .into_iter()
            .filter(|i| {
                !matches!(
                    i.kind.as_str(),
                    CHILD_PARKED_KIND | CHILD_REPORTED_KIND | RUN_FINISHED_KIND
                )
            })
            .collect();
        let (closes, inbox): (Vec<_>, Vec<_>) = inbox
            .into_iter()
            .partition(|i| i.kind == SESSION_CLOSE_KIND);
        if !closes.is_empty()
            && let Some(header) = &mut state.session
        {
            header.closed = true;
        }
        // An edit of the session is read here too, and journaled with the state of the step that
        // takes it (ADR 0054, decision 11): a run parked on its summary call is a working round.
        let (edits, inbox): (Vec<_>, Vec<_>) =
            inbox.into_iter().partition(|i| i.kind == SESSION_EDIT_KIND);
        for edit in &edits {
            // A message the run has read is not read again: a sender that did not hear the first
            // delivery sends the same edit again, under the same id.
            if state.has_read(&edit.id) {
                continue;
            }
            match SessionEditRequest::from_payload(&edit.payload) {
                Some(request) => {
                    state.note_read(&edit.id);
                    Self::apply_edit(state, &request);
                }
                None => {
                    tracing::warn!(inbound = %edit.id, "ignoring an unreadable session edit");
                }
            }
        }
        if inbox.is_empty() {
            return Ok(());
        }
        let admitted = self.admit_images(ctx, state, &inbox).await?;
        self.absorb_inbox_into(state, inbox, &admitted, true);
        Ok(())
    }

    /// What the run admits as images from now on: the gate for this model, and what the history
    /// holds, so that a call admits the images the run has room for and no more.
    pub(super) fn image_gate(&self, state: &Conversation) -> ImageGate {
        let limits = self
            .model
            .input_modalities(self.live_model(state).alias)
            .images;
        let keeps_in_state = self.extensions.get::<ImageStore>().is_none();
        let room = keeps_in_state.then(|| MAX_RUN_KEPT_BYTES.saturating_sub(state.kept_bytes()));
        let journal_left = keeps_in_state
            .then(|| MAX_RUN_JOURNALED_IMAGE_BYTES.saturating_sub(state.journaled_image_bytes));
        ImageGate::new(limits, state.image_count(), room).with_journal_left(journal_left)
    }

    /// Admit and keep the images of the start message (`state.pending_images`) and of each message of
    /// `inbox`, each in a journaled step of its own that records what became of every image: the
    /// references of the ones kept and the line that stands in the place of the others. A replay
    /// reads the same records. The images of the start message are attached to it; the others are
    /// returned by the id of their message, for [`absorb_inbox`](Self::absorb_inbox).
    pub(super) async fn admit_images(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        inbox: &[Inbound],
    ) -> Result<HashMap<String, Vec<Item>>, AgentError> {
        let mut admitted = HashMap::new();
        let mut seen: HashSet<&str> = HashSet::new();
        let waiting = inbox
            .iter()
            .any(|i| !state.has_read(&i.id) && !parse_inbound_images(&i.payload).is_empty());
        if state.pending_images.is_empty() && !waiting {
            return Ok(admitted);
        }
        // The images of a message are journaled as references: the journal's bound is not theirs.
        let mut gate = self.image_gate(state).without_journal_bound();
        if !state.pending_images.is_empty() {
            let pending = std::mem::take(&mut state.pending_images);
            let items = self
                .admit_step(ctx, state, "image:start", &pending, &mut gate)
                .await?;
            if let Some(Message::User { content }) = Arc::make_mut(&mut state.messages)
                .iter_mut()
                .rev()
                .find(|m| matches!(m, Message::User { .. }))
            {
                // The words of the message come first and an empty text part is not kept: a message
                // that is only an image has no words.
                content.retain(
                    |p| !matches!(p, adam_model::ContentPart::Text { text } if text.is_empty()),
                );
                content.extend(parts_of("", &items));
                // The message the run started with changed in place: the count of the history this
                // worker keeps no longer describes it, so the next turn counts in full.
                self.forget_chars(ctx.run_id());
            }
        }
        for inbound in inbox {
            if state.has_read(&inbound.id) || !seen.insert(inbound.id.as_str()) {
                continue;
            }
            let images = parse_inbound_images(&inbound.payload);
            if images.is_empty() {
                continue;
            }
            let name = image_step(&inbound.id);
            let items = self
                .admit_step(ctx, state, &name, &images, &mut gate)
                .await?;
            admitted.insert(inbound.id.clone(), items);
        }
        Ok(admitted)
    }

    /// One journaled step that admits `images`: what it records is the decision for each image, never
    /// a byte. The bytes of an admitted image are kept by the store the agent has, inside the step,
    /// or, with none, in the run's own state, from the message that still holds them.
    pub(super) async fn admit_step(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        name: &str,
        images: &[InboundImage],
        gate: &mut ImageGate,
    ) -> Result<Vec<Item>, AgentError> {
        let store = self.extensions.get::<ImageStore>().map(|s| (*s).clone());
        let root = state.root_run.unwrap_or_else(|| ctx.run_id()).to_string();
        let scope = image_scope(ctx.conversation_id(), &root);
        if let Some(store) = &store
            && let Err(error) = store.0.note_run(&scope, &root).await
        {
            tracing::warn!(%error, "the run could not be noted for the images it keeps");
        }
        let (mut inside, offered, keeper, scope_in) =
            (gate.clone(), images.to_vec(), store.clone(), scope);
        let recorded: Result<Vec<Item>, String> = ctx
            .step(name, move || async move {
                Ok(admit_inbound(&offered, &mut inside, keeper.as_ref(), &scope_in).await)
            })
            .await?;
        let items = recorded.unwrap_or_default();
        for item in &items {
            if let Item::Image(image) = item {
                gate.took(image);
            }
        }
        if store.is_none() {
            state.keep_images(state_bytes(images, &items));
        }
        Ok(items)
    }

    /// What the tool that asked says about `payload`, the message that answers its question: the
    /// call is the one the run holds in `pending_calls`. A tool or a call that is no longer there
    /// accepts, so the answer reaches the model as before.
    pub(super) fn read_answer(
        &self,
        state: &Conversation,
        tool: &str,
        call_id: &str,
        ui: Option<&Value>,
        payload: &Value,
    ) -> AnswerCheck {
        let call = state.pending_calls.iter().find(|c| c.id == call_id);
        match (self.tool(tool), call) {
            (Some(tool), Some(call)) => tool.read_answer(call_id, &call.arguments, ui, payload),
            _ => AnswerCheck::Accept,
        }
    }

    /// When a run that waits for a child looks at it next.
    pub(super) fn next_poll(&self, ctx: &Ctx) -> Timestamp {
        ctx.now() + adam_core::time::span_of(self.wait_poll)
    }

    /// `ms` milliseconds from now, by the journaled clock.
    pub(super) async fn deadline_after(
        &self,
        ctx: &mut Ctx,
        ms: u64,
    ) -> Result<Timestamp, AgentError> {
        let now = ctx.now_journaled().await?;
        let every = i64::try_from(ms)
            .map(jiff::SignedDuration::from_millis)
            .unwrap_or(jiff::SignedDuration::MAX);
        Ok(now + every)
    }
}
