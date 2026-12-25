//! The step functions of the durable loop.

use super::*;

impl LlmAgent {
    /// `transition` with every assistant and tool message of its state signed
    /// (`signing::sign_messages`); unchanged when the agent has no [`turn_keys`](LlmAgentBuilder::turn_keys).
    pub(super) async fn sign_transition(
        &self,
        ctx: &Ctx,
        mut transition: Transition<Conversation>,
    ) -> Result<Transition<Conversation>, AgentError> {
        let Some(keys) = &self.turn_keys else {
            return Ok(transition);
        };
        let (Transition::Continue(state)
        | Transition::Park { state, .. }
        | Transition::Wait { state, .. }
        | Transition::Done { state, .. }
        | Transition::Fail { state, .. }) = &mut transition;
        crate::signing::sign_messages(
            keys,
            ctx.run_id(),
            ctx.conversation_id(),
            Arc::make_mut(&mut state.messages).as_mut_slice(),
        )
        .await
        .map_err(|e| AgentError::from_classified("signing the turns of a step failed", e))?;
        Ok(transition)
    }

    /// The transition of one step, before its turns are signed ([`LlmAgent::sign_transition`]).
    pub(super) async fn step_unsigned(
        &self,
        ctx: &mut Ctx,
        mut state: Conversation,
    ) -> Result<Transition<Conversation>, AgentError> {
        // A round that only edits its session calls no model and has no report: the header it
        // starts with already carries the edit, so there is nothing left to do (ADR 0054,
        // decision 11). It is decided **before** a message that arrived can reopen the run: it
        // would read nothing, and asking for the reopen again on every commit would not end.
        //
        if state.session.as_ref().is_some_and(|h| h.editing) {
            let output = json!({ "text": "", "artifacts": [], "edited": true });
            self.forget_chars(ctx.run_id());
            return Ok(Transition::Done { state, output });
        }
        // A message that arrives while this step finishes the run is read, not dropped: see
        // `Ctx::reopen_on_arrival`.
        ctx.reopen_on_arrival();
        // A round that only closes its session calls no model: it ends with the last answer again.
        if state.session.as_ref().is_some_and(|h| h.closing) {
            let text = state
                .messages
                .iter()
                .rev()
                .find(|m| matches!(m, Message::Assistant { .. }))
                .map(Message::text)
                .unwrap_or_default();
            let output = json!({ "text": text, "artifacts": [], "closed": true });
            self.forget_chars(ctx.run_id());
            return Ok(Transition::Done { state, output });
        }
        // A person's message is decided before anything sends it to a model (ADR 0050, slice H1b):
        // here for the message the run starts with, and below for the ones that arrived, in steps
        // of their own. The steps are taken only when a hook set is installed, so a run whose
        // journal was written without hooks replays unchanged.
        if !self.hooks.is_empty() && !state.start_decided {
            if let Some(text) = last_user_text(&state) {
                let files = crate::images::message_files(&state.pending_images);
                let decision =
                    decide_message(&self.hooks, ctx, START_MESSAGE_STEP, &text, files).await?;
                if let Some(refusal) = decision.refusal() {
                    let error = refused_message(refusal);
                    self.forget_chars(ctx.run_id());
                    return Err(error);
                }
                if let Some(rewritten) = decision.text {
                    rewrite_last_user(&mut state, &rewritten);
                }
            }
            state.start_decided = true;
        }
        // The inbox is taken once, here, before the summary: a resume that wakes a run parked on its
        // summary is read (and its id recorded) before `compact_if_due` asks the summary again, so
        // `absorb_while_parked` cannot consume it unrecorded and a replayed forward cannot wake the
        // run a second time.
        let inbox = ctx.take_inbox();
        // A resume (ADR 0067) says nothing to the run itself: it wakes a run parked on the model,
        // which then makes its call again, and a run that waits on a child parked on the model
        // forwards one to it (decision 5). It adds nothing to the conversation and answers no
        // question, so it never reaches the inbox below.
        //
        // The id is derived from the waking message and the child, so a step that runs again (a
        // lost commit) writes the same one: a resume whose id this run has read is a **copy**, and
        // a copy is no wake. The ones kept are noted in the commit of this step, which consumes
        // them; the copy of a later delivery is then recognised.
        let (resumes, inbox): (Vec<_>, Vec<_>) =
            inbox.into_iter().partition(|i| i.kind == MODEL_RESUME_KIND);
        let mut kept = Vec::with_capacity(resumes.len());
        let mut copies = 0_usize;
        for resume in resumes {
            if state.has_read(&resume.id) {
                copies += 1;
            } else {
                state.note_read(&resume.id);
                kept.push(resume);
            }
        }
        let resumes = kept;
        // Woken by nothing but copies of resumes this run has read: the step that sent them ran
        // again after a lost commit. The run waits on the model as it did, with no call — a copy is
        // not a wake, and it does not ask a summary again either. A timer that has come due is not
        // "nothing" (the runtime woke it for the timer), and anything else in the inbox (a message,
        // a notice, a close) is read below.
        let nothing_else = inbox
            .iter()
            .all(|i| i.kind == CHILD_PARKED_KIND || i.kind == CHILD_REPORTED_KIND);
        if copies > 0
            && resumes.is_empty()
            && nothing_else
            && let Some(wait) = &state.model_wait
            && !wait.wake_at.is_some_and(|at| at <= ctx.now())
        {
            let wake_at = wait.wake_at;
            return Ok(Transition::Park { state, wake_at });
        }
        // The history is shortened here, in the state, from the state as it was committed: before
        // this step appends a message that arrived since (an inbox message, a deferred one, the
        // answer to a question), so a replay after a crash shortens the same way whatever arrived
        // in between, and each request starts with the one before it. What arrives counts toward the
        // budget one turn later. `state.turns` is the turn of the next request.
        // A pointer to a kept output stays through a cut only for the id this very call kept
        // (`kept::output_id`: the same one `keep_long` and the coder's tools write).
        let root = state.root_run.unwrap_or_else(|| ctx.run_id());
        let run = ctx.run_id();
        let output_id_of = |call_id: &str| {
            let key = if run == root {
                call_id.to_owned()
            } else {
                format!("{run}/{call_id}")
            };
            Some(crate::kept::output_id(&root.to_string(), &key))
        };
        // A journal written before `loaded` existed is seeded and made whole **before** a
        // compaction can read the recap, so the first marker names the group; any turn whose loaded
        // set is empty seeds, not only the first, so a run resumed at turn 4 restores its tools.
        // The first request of the resumed run carries them: it is not a growth.
        if state.loaded.is_empty() && !state.loaded_servers.is_empty() {
            state.seed_loaded();
            let source_ctx = SourceCtx::new(
                ctx.run_id(),
                state.root_run.unwrap_or_else(|| ctx.run_id()),
                ctx.conversation_id().map(str::to_owned),
                Arc::new(state.context.clone()),
            )
            .with_task(state.task())
            .with_workspace_run(
                workspace_run_of(&state)
                    .unwrap_or_else(|| state.root_run.unwrap_or_else(|| ctx.run_id())),
            );
            let loaders = crate::source::loaders_offered(&self.sources, &source_ctx).await;
            let task_loaded = crate::source::loaded_by_task(&self.sources, &source_ctx).await;
            state.fill_seeded(&loaders, &task_loaded);
            // The task may load a group the old journal never named (a different `when` server):
            // journal it here too, or the recap would omit it.
            state.note_task_loaded(task_loaded);
            let carried: Vec<String> = state
                .loaded
                .iter()
                .flat_map(|one| one.tools.iter().cloned())
                .collect();
            state.note_carried(carried);
        }
        // A history that has reached the budget is summarised first, at a journaled step of its own;
        // the model is asked in the next transition, from the new history.
        match self.compact_if_due(ctx, &mut state, &output_id_of).await? {
            Compacted::Made => {
                // What arrived while the summary was asked is read now, after it: the step took
                // the inbox before the summary, so its words are kept for the next transition.
                self.absorb_while_parked(ctx, &mut state, inbox).await?;
                return Ok(Transition::Continue(state));
            }
            Compacted::Parked(flow) => {
                // What arrived is read now, its words kept for after the summary: a parked run with
                // messages left in its inbox would be stepped again by every look of the runtime
                // (a child's or a run with a deadline), making the summary call each time.
                if !matches!(flow, Flow::Fail(_)) {
                    self.absorb_while_parked(ctx, &mut state, inbox).await?;
                }
                return Ok(match flow {
                    // A switch to the fallback: the summary is asked of it in the next transition.
                    Flow::Next => Transition::Continue(state),
                    Flow::Sleep(wake_at) => Transition::Park {
                        state,
                        wake_at: Some(wake_at),
                    },
                    Flow::Fail(error) => {
                        self.forget_chars(ctx.run_id());
                        Transition::Fail { state, error }
                    }
                    _ => Self::wait_for_person(state),
                });
            }
            Compacted::No => {}
        }
        let mut counted = {
            self.run_chars.with(|totals| {
                totals.begin(
                    run,
                    state.turns,
                    state.shortenings.len(),
                    state.compactions.len(),
                )
            })
        };
        if let Some(shortened) = record_shortenings_from(
            Arc::make_mut(&mut state.messages).as_mut_slice(),
            self.limits.max_history_tokens,
            &output_id_of,
            &mut counted,
        ) {
            // A shortened row's bytes changed, and every later row's `prv` with it: their turn
            // signatures no longer hold, and the commit signs them again (ADR 0068).
            crate::signing::unsign_from(
                Arc::make_mut(&mut state.messages).as_mut_slice(),
                shortened.first,
            );
            state.shortenings.push(state.turns);
            // Counted in the run's usage, which the task carries (ADR 0090): a deployment sees
            // what moved the cached prompt prefix.
            let chars_removed = u64::try_from(shortened.chars_removed).unwrap_or(u64::MAX);
            state.shortening_usage.shortened(chars_removed);
            tracing::info!(
                run = %run,
                turn = state.turns,
                chars_removed,
                "old tool results were shortened to fit the history budget; the cached prompt \
                 prefix moves at the first one"
            );
            state.last_prompt = None;
            // The images of a result that was shortened left the history with it.
            state.drop_unnamed_images();
        }
        {
            self.run_chars.with(|totals| {
                totals.end(
                    run,
                    counted,
                    state.shortenings.len(),
                    state.compactions.len(),
                );
            })
        }
        let (finished, inbox): (Vec<_>, Vec<_>) = inbox
            .into_iter()
            // A session round's report (ADR 0045) is a wake-up, not a person's words: it is
            // dropped, never shown to the model, and the report is read from the store.
            .filter(|i| i.kind != CHILD_REPORTED_KIND)
            // A child's park (ADR 0067 decision 5) is a wake-up too: what the child waits on is
            // read from its record, below.
            .filter(|i| i.kind != CHILD_PARKED_KIND)
            .partition(|i| i.kind == RUN_FINISHED_KIND);
        // A request to close the session this round belongs to: the round goes on and finishes its
        // work, and the session takes no more messages after it.
        let (closes, inbox): (Vec<_>, Vec<_>) = inbox
            .into_iter()
            .partition(|i| i.kind == SESSION_CLOSE_KIND);
        if !closes.is_empty()
            && let Some(header) = &mut state.session
        {
            header.closed = true;
        }
        // An edit of the session this round belongs to (ADR 0054, decision 11): it is read here,
        // at this step, and its effect is journaled with this step's state. The options the ADR
        // marks *next model call* are the ones this round adopts; the others wait in the header for
        // the next round. A round that ended before reading one leaves it in its inbox, where a
        // reader of the session finds it.
        //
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
                    Self::apply_edit(&mut state, &request);
                }
                None => {
                    tracing::warn!(inbound = %edit.id, "ignoring an unreadable session edit");
                }
            }
        }
        let notices: Vec<(RunId, ChildStatus)> = finished
            .iter()
            .filter_map(|i| {
                let notice = ChildStatus::from_notice(i);
                if notice.is_none() {
                    tracing::warn!(inbound = %i.id, "ignoring an unreadable run.finished message");
                }
                notice
            })
            .collect();
        let asked = match &state.pending_wait {
            // A switch's question has no tool step to end.
            Some(PendingWait::Question(q)) if q.tool != MODEL_SWITCH_TOOL => {
                Some((q.tool.clone(), q.call_id.clone()))
            }
            _ => None,
        };
        // Nobody answered the call the run holds within its limit: it is refused before what arrived
        // is read, so late words reach the model as a message and never as the answer.
        let expired = Self::expire_approval(&mut state, &inbox, ctx.now());
        // A message that arrived is decided before its images are admitted (ADR 0050, slice H1b):
        // a refused one is left out, its files are not kept, and the task goes on. Each decision is
        // a journaled step of its own; a replay reads it and asks no hook again.
        let inbox = decide_inbox(&self.hooks, ctx, &mut state, inbox).await?;
        // The person answers a subagent's question here, on the run that waits on it.
        let inbox = self.hand_answer_down(ctx, &mut state, inbox).await?;
        // The images that came with a message are admitted and kept in journaled steps of their
        // own, before the message is read: it is read from the references those steps recorded.
        let admitted = self.admit_images(ctx, &mut state, &inbox).await?;
        let mut absorbed = self.absorb_inbox(&mut state, inbox, &admitted);
        absorbed.approvals.extend(expired);
        for (call_id, refusal) in &absorbed.refusals {
            ctx.emit(RunEvent::Custom {
                kind: "answer_refused".into(),
                payload: json!({
                    "call_id": call_id,
                    "question": refusal.subject.as_deref().unwrap_or("*"),
                    "rule": refusal.rule,
                }),
            })
            .await;
        }
        if absorbed.waiting {
            // Woken without an answer (nothing usable arrived), or the answer was refused and the
            // tool asked again: keep waiting.
            return Ok(Self::wait_for_person(state));
        }
        // A copy of a message the run has read, delivered again while this step runs, is not a
        // reason for another turn.
        ctx.read_already(&state.read_ids);
        // The person answered a switch of model, gateway or wire (ADR 0097): the decision is a
        // journaled step of its own, so a replay reads it and says nothing twice. A refusal the run
        // cannot honour (the old binding is not served here any more) ends the run.
        for decided in &absorbed.switches {
            let emitter = ctx.emitter();
            let told = decided.clone();
            let _: Result<SwitchRecord, String> = ctx
                .step(&format!("{}:decided", decided.id), move || async move {
                    let (state_of, detail) = match told.decision {
                        SwitchDecision::Confirmed => (
                            StepState::Completed,
                            format!("Switched to `{}`", told.to.model),
                        ),
                        _ => (
                            StepState::Failed,
                            match &told.keep {
                                Some(keep) => format!("Not switched: staying on `{keep}`"),
                                None => format!(
                                    "Not switched: `{}` is not served here any more",
                                    told.from.model
                                ),
                            },
                        ),
                    };
                    emitter
                        .emit(RunEvent::Step(
                            StepEvent::new(
                                told.id.clone(),
                                StepKind::Tool,
                                "Switching model",
                                state_of,
                            )
                            .with_icon(StepIcon::Think)
                            .with_detail(detail),
                        ))
                        .await;
                    Ok(told)
                })
                .await?;
            if decided.decision == SwitchDecision::Declined && decided.keep.is_none() {
                self.forget_chars(ctx.run_id());
                return Ok(Transition::Fail {
                    state,
                    error: format!(
                        "the person declined the switch to `{}`, and the previous model `{}` is not served here any more",
                        decided.to.model, decided.from.model
                    ),
                });
            }
        }
        // The person answered an approval (ADR 0050, slice H8): observers are told, keyed by the
        // message that answered, so a replay of this transition tells them again with the same key.
        for answer in &absorbed.approvals {
            self.observe_approval(
                ctx,
                state.root_run,
                adam_plugin::EventKind::ApprovalAnswered,
                &answer.inbound,
                (&answer.tool, &answer.call_id),
                |event, _| event.plain("approved", answer.approved),
            );
        }
        // The person answered: the step of the call that asked, which has been `waiting` since, ends.
        // An approved call's step ends when it has run; a refused one ends failed, with the refusal.
        if let Some((tool, call_id)) = asked
            && state.pending_wait.is_none()
        {
            match absorbed.approvals.iter().find(|a| a.call_id == call_id) {
                Some(answer) if answer.approved => {}
                Some(_) => {
                    ctx.emit(self.step_end_with_result(&state, &tool, &call_id, StepState::Failed))
                        .await;
                }
                None => {
                    ctx.emit(self.step_end_with_result(
                        &state,
                        &tool,
                        &call_id,
                        StepState::Completed,
                    ))
                    .await;
                }
            }
        }
        // A credential in the context does not outlive its expiry in the store.
        let expired = state.drop_expired_context(ctx.now());
        if expired > 0 {
            tracing::debug!(expired, "expired entries left the run's context");
        }
        // One shared copy of the run's context for this step: when there is a context, every tool
        // call and every source sees the same map, and no call clones it. Built after this step's messages merged their
        // context and the expired entries left, so it is the map the tools of this step read, and
        // only when there is something in it: a step with no context (a wake that only looks at a
        // wait) does not copy one.
        let context: Option<Arc<Map<String, Value>>> =
            (!state.context.is_empty()).then(|| Arc::new(state.context.clone()));

        // A wait on a child ends with the child's message or, when woken without one (the timer,
        // a message, a resume, or the child's park), with what the store says. A message that
        // matches no wait (a duplicate of one already used, or one for a call the run is not on)
        // is dropped here: the wait it was for has been settled, or will be, from the store.
        if let Some(PendingWait::Run(wait)) = state.pending_wait.clone() {
            // One read of the child, or the notice of its end the inbox already holds.
            let look = match notices.iter().find(|(run, _)| *run == wait.run) {
                Some((_, status)) => Some(ChildLook::finished(status.clone())),
                None => ctx.child_look(wait.run).await?,
            };
            let finished = match &look {
                None => Some(ChildStatus::vanished()),
                Some(look) if look.status.is_finished() => Some(look.status.clone()),
                Some(_) => None,
            };
            match finished {
                Some(child) => {
                    let outcome = Self::answer_run(&mut state, &wait, &child);
                    self.note_answered_round(&mut state, wait.run);
                    self.observe_child(
                        ctx,
                        state.root_run,
                        adam_plugin::EventKind::ChildEnded,
                        (&wait.tool, &wait.call_id),
                        (wait.run, Some(outcome)),
                    );
                    Self::count_child(ctx, &mut state, wait.run).await?;
                    ctx.emit(self.step_end_with_result(&state, &wait.tool, &wait.call_id, outcome))
                        .await;
                }
                None => {
                    // The child works or waits. What it waits on is read from the same head and
                    // kept with the pending child (ADR 0067 decision 5).
                    let copy = look
                        .as_ref()
                        .and_then(|look| Self::model_wait_of(look.head.as_ref()));
                    // A message or a resume to this run goes down to a child parked on the model
                    // as one resume, under an id a replay writes again. The words of a message
                    // stay here: they are deferred above, behind the call the child answers.
                    let waking = absorbed
                        .read
                        .as_deref()
                        .or_else(|| resumes.first().map(|i| i.id.as_str()));
                    let forwarded = match (&copy, waking) {
                        (Some(_), Some(waking)) => {
                            ctx.resume_child(wait.run, forwarded_resume_id(waking, wait.run))
                                .await?;
                            true
                        }
                        _ => false,
                    };
                    // A child parked until it is woken cannot finish on its own, so this run
                    // waits with no timer, as it waits on a question: its task says why. A child
                    // on a timer keeps the 60 s look, which is what a lost notice falls back on.
                    let until_woken = !forwarded
                        && copy
                            .as_ref()
                            .is_some_and(|wait| wait.park == ModelPark::UntilWoken);
                    if let Some(PendingWait::Run(stored)) = &mut state.pending_wait {
                        stored.model_wait = if forwarded { None } else { copy };
                    }
                    let wake_at = (!until_woken).then(|| self.next_poll(ctx));
                    return Ok(Transition::Park { state, wake_at });
                }
            }
        }

        // A wait on a remote task ends when the tool says the task is over. Woken by the timer
        // (or by a user message, which queues behind the result), the run looks once and either
        // answers the call or parks again.
        if let Some(PendingWait::Remote(wait)) = state.pending_wait.clone() {
            match self
                .poll_remote(ctx, &mut state, &wait, context.as_ref())
                .await?
            {
                Some(outcome) => {
                    ctx.emit(self.step_end_with_result(&state, &wait.tool, &wait.call_id, outcome))
                        .await;
                }
                None => {
                    let wake_at = Some(self.next_poll(ctx));
                    return Ok(Transition::Park { state, wake_at });
                }
            }
        }

        // A wait on a session ends when its round has: the round's report woke the run, or the timer
        // did, and either way the tool says whether the report is there (the same look as a remote
        // task's, with the session as the task).
        if let Some(PendingWait::Session(wait)) = state.pending_wait.clone() {
            let looking = PendingRemote {
                call_id: wait.call_id.clone(),
                tool: wait.tool.clone(),
                task: wait.session.to_string(),
                deadline: None,
            };
            match self
                .poll_remote(ctx, &mut state, &looking, context.as_ref())
                .await?
            {
                Some(outcome) => {
                    ctx.emit(self.step_end_with_result(
                        &state,
                        &looking.tool,
                        &looking.call_id,
                        outcome,
                    ))
                    .await;
                }
                None => {
                    // A start that waits waits on round 1, a child this call started: its park on
                    // the model is carried up as a child run's is (ADR 0067 decision 5), so the
                    // one-shot call of a subagent (ADR 0089 slice C4) waits as it did when it was
                    // a tool of its own. A read that waits may be on a round of another run: it
                    // keeps its look.
                    let waking = absorbed
                        .read
                        .as_deref()
                        .or_else(|| resumes.first().map(|i| i.id.as_str()));
                    let until_woken = if wait.tool == crate::SUBAGENT_START {
                        self.carry_round_park(ctx, &mut state, wait.session, waking)
                            .await?
                    } else {
                        false
                    };
                    let wake_at = (!until_woken).then(|| self.next_poll(ctx));
                    return Ok(Transition::Park { state, wake_at });
                }
            }
        }

        // Owed tool results (the run was parked on a question) come first;
        // otherwise this step is a fresh model turn.
        let mut flow = Flow::Next;
        let mut early: Option<Early<'_>> = None;
        let mut turn_action: Option<adam_plugin::HookAction> = None;
        if state.pending_calls.is_empty() {
            Arc::make_mut(&mut state.messages).append(&mut state.deferred);
            let (next, batch, action) = self
                .model_turn_boxed(ctx, &mut state, context.as_ref())
                .await?;
            flow = next;
            early = batch;
            turn_action = action;
            // A call that starts, sends to or closes a session has an effect no failed try can undo:
            // the turn and its calls are committed first, so a retry never asks the model again
            // (new call ids, so a second session) and the call runs under the id the history holds.
            if matches!(flow, Flow::Next) && state.pending_calls.iter().any(|c| has_effect(&c.name))
            {
                // The calls that started while the model wrote are not this transition's to keep.
                if let Some(mut batch) = early.take() {
                    batch.settle().await;
                }
                if let Some(action) = turn_action.take() {
                    let turn = state.turns;
                    self.apply_requested_action(ctx, &mut state, action, turn)
                        .await?;
                }
                return Ok(Transition::Continue(state));
            }
        }
        if matches!(flow, Flow::Next) {
            flow = self
                .run_pending_boxed(ctx, &mut state, &notices, context.as_ref(), &mut early)
                .await?;
        }
        self.step_closed(ctx, state, flow, early, turn_action).await
    }

    /// What ends a step after its turn and its calls: the action a hook asked for, the calls that
    /// went unused, the answer a tool handed over, and the transition the turn's flow decides. It is
    /// its own function so that the frame of [`LlmAgent::step_unsigned`], which the model is called
    /// under, holds no stack slot of what comes after (see [`LlmAgent::model_turn_boxed`]).
    pub(super) async fn step_closed<'s>(
        &'s self,
        ctx: &mut Ctx,
        mut state: Conversation,
        flow: Flow,
        early: Option<Early<'s>>,
        mut turn_action: Option<adam_plugin::HookAction>,
    ) -> Result<Transition<Conversation>, AgentError> {
        // A deciding hook asked for an action during the model's turn or a tool call (ADR 0050,
        // decision 11, slice H1d): the loop performs it as its own journaled step after this one.
        // `Compact` becomes the next transition's `compact:<n>:<turn>` (within ADR 0044's bound),
        // a declared action becomes `action:<turn>:<i>` with the plugin's `perform`. Recorded
        // in the step, never asked again on a replay.
        if let Some(action) = turn_action.take() {
            let turn = state.turns;
            self.apply_requested_action(ctx, &mut state, action, turn)
                .await?;
        }
        // Whatever the turn did not use (a limit answered its calls, a barrier came first, a stream
        // error, a cancel): the calls that started end within their limits, and their results are
        // dropped. On a cancel the run's token has fired, so the wait is TOOL_STOP_GRACE at most.
        if let Some(mut left) = early {
            left.settle().await;
        }
        // The order the model asked for is the turn's: once its calls are answered it says nothing.
        if state.pending_calls.is_empty() {
            state.ordered_calls.clear();
        }
        Ok(match flow {
            Flow::Next => {
                if state.pending_calls.is_empty() {
                    // A tool handed over the answer and ended the turn with it
                    // (`ToolOutput::final_answer`): the calls it was asked with are answered, so
                    // the run is done, with no model call to say a closing line after it. A
                    // message that reached the run meanwhile is read first, by the model.
                    if let Some(text) = state.announced.clone()
                        && state.announced_final
                        && state.deferred.is_empty()
                        && ctx.arrived().await? == 0
                    {
                        // The answer a tool handed over is the round's report: it is held to the
                        // session's `report_schema` like the words of a turn are.
                        match self.report_gate(&mut state, &text, true) {
                            Some(Flow::Fail(error)) => {
                                self.forget_chars(ctx.run_id());
                                return Ok(Transition::Fail { state, error });
                            }
                            Some(_) => return Ok(Transition::Continue(state)),
                            None => {}
                        }
                        if self.run_ending(ctx, &mut state, &text).await? {
                            return Ok(Transition::Continue(state));
                        }
                        let mut output = json!({ "text": text, "artifacts": state.artifacts });
                        self.name_sources(&state, &mut output);
                        self.end_sessions(ctx, &mut state, &mut output).await?;
                        self.forget_chars(ctx.run_id());
                        return Ok(Transition::Done { state, output });
                    }
                    state.announced_final = false;
                    Arc::make_mut(&mut state.messages).append(&mut state.deferred);
                }
                Transition::Continue(state)
            }
            Flow::Park => Self::wait_for_person(state),
            Flow::Wait => Transition::Park {
                wake_at: Some(self.next_poll(ctx)),
                state,
            },
            Flow::Sleep(wake_at) => Transition::Park {
                wake_at: Some(wake_at),
                state,
            },
            Flow::Done(mut output) => {
                self.name_sources(&state, &mut output);
                self.end_sessions(ctx, &mut state, &mut output).await?;
                self.forget_chars(ctx.run_id());
                Transition::Done { state, output }
            }
            Flow::Fail(error) => {
                self.forget_chars(ctx.run_id());
                Transition::Fail { state, error }
            }
        })
    }

    /// Name in `output` the sources of its answer ([`adam_runtime::OUTPUT_SOURCES`]): the links it cites
    /// that a tool gave the run. Nothing is written when there are none. A page's title and its words
    /// go through the agent's redactor, and are left out when its steps show no output
    /// ([`StepIo::off`](crate::StepIo::off)): they are pieces of a tool's result.
    fn name_sources(&self, state: &Conversation, output: &mut Value) {
        let Some(answer) = output.get("text").and_then(Value::as_str) else {
            return;
        };
        let mut sources = crate::cited::sources_of(answer, &state.messages, &state.seen_links);
        if sources.is_empty() {
            return;
        }
        for source in &mut sources {
            for words in [&mut source.title, &mut source.snippet] {
                *words = words
                    .take()
                    .filter(|_| self.step_io.shows())
                    .map(|text| self.step_io.scrub(&text));
            }
        }
        output[adam_runtime::OUTPUT_SOURCES] = json!(sources);
    }
}
