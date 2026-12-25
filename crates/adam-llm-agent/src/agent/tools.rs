//! Methods of [`LlmAgent`]: tools.

use super::*;

impl LlmAgent {
    /// Run the owed tool calls, in segments (ADR 0049): a call that runs alone, one the model asked to
    /// follow the ones before it or that repeats the call before it, is a segment of its own and runs
    /// as one journaled step `tool:<call id>`; the calls between two of those run at the same time,
    /// as far as their [`Tool::access`] allows and up to [`max_parallel`](LlmAgentBuilder::max_parallel),
    /// each as its own journaled step at a seq reserved in call order. Results are applied in call order
    /// either way.
    ///
    /// `notices` are the finished-child messages this transition received: a call that starts a
    /// child which already finished (its message got here first) is answered at once.
    pub(super) async fn run_pending(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        notices: &[(RunId, ChildStatus)],
        context: Option<&Arc<Map<String, Value>>>,
        early: &mut Option<Early<'_>>,
    ) -> Result<Flow, AgentError> {
        while let Some(call) = state.pending_calls.first().cloned() {
            // A cancel stops the turn between its calls too: the ones still owed do not start.
            if ctx.is_cancelled() {
                return Ok(Flow::Fail(CANCELLED.into()));
            }
            // A call a person approved (ADR 0050, slice H8) runs now, alone, with the arguments the
            // step that asked recorded: it is not scheduled again, and the doom loop judged it before
            // it asked.
            let approved = state
                .approval
                .as_ref()
                .filter(|approval| approval.approved && approval.call_id == call.id)
                .map(|approval| approval.arguments.clone());
            // The calls that run beside this one: none unless the schedule puts several together.
            let together = if approved.is_some() {
                1
            } else {
                self.together(state)
            };
            if together >= 2 {
                match self
                    .run_segment(ctx, state, together, context, early)
                    .await?
                {
                    Some(flow) => return Ok(flow),
                    None => continue,
                }
            }
            // `doom_loop`: the third call in a row with the same tool, the same arguments and the
            // same result as the two before it does not run. Decided from the committed state alone.
            let key = call_key(&call);
            if approved.is_none()
                && doom_loop_would_refuse(state.repeats.as_ref(), &key)
                && let Some(repeats) = &mut state.repeats
            {
                repeats.refused += 1;
                let ending = repeats.refused >= DOOM_LOOP_REFUSALS;
                // The name is the model's: it is logged only when it is shown to be a tool's (the
                // agent's own, one a source noted, or one whose call repeated here answered without
                // an error, which a name nobody has never does).
                let real = self.tool(&call.name).is_some()
                    || self.source_note(&state.source_notes, &call.name).is_some()
                    || repeats.failing == 0;
                tracing::warn!(
                    run = %ctx.run_id(),
                    tool = if real { call.name.as_str() } else { "unknown" },
                    count = repeats.refused,
                    "a repeated tool call was refused"
                );
                let said = repeated_call(&call.name);
                let silent = silent_call(self, state, &call.name);
                let style = self.style_of(&call.name, &state.source_notes);
                say(
                    ctx,
                    silent,
                    RunEvent::Step(style.event(&call.name, &call.id, StepState::Running)),
                )
                .await;
                say(
                    ctx,
                    silent,
                    self.step_end(
                        &call.name,
                        &call.id,
                        StepState::Failed,
                        Some((&said, true)),
                        &state.source_notes,
                    ),
                )
                .await;
                Arc::make_mut(&mut state.messages).push(Message::tool_error(call.id.clone(), said));
                state.pending_calls.remove(0);
                if ending {
                    // The calls the turn still owed are answered too, so that no call is left without
                    // a result; the next model call is the closing turn.
                    for rest in std::mem::take(&mut state.pending_calls) {
                        Arc::make_mut(&mut state.messages).push(Message::tool_error(
                            rest.id,
                            "not run: the run is ending because a call was repeated with the same result",
                        ));
                    }
                    state.limit = Some(LimitHit {
                        limit: LimitKind::RepeatedCall,
                        answered: false,
                        answer: None,
                    });
                    return Ok(Flow::Next);
                }
                continue;
            }
            self.note_round_started(state, &call);
            let used = files_kept(&state.artifacts);
            // A call that started while the model wrote: its work is done, and its step records it.
            let started = match early.as_mut() {
                Some(early) if approved.is_none() => early.take_one(&call).await,
                _ => None,
            };
            let may_ask = state.may_ask(ctx.run_id(), ctx.conversation_id());
            // An approved call's `tool.started` was told before it asked (its key is the same).
            if approved.is_none() {
                self.observe_tool_started(ctx, state.root_run, &call);
            }
            let approving = approved.is_some();
            let (result, reported) = self
                .run_tool(
                    ctx,
                    context,
                    (
                        state.root_run,
                        state.root_step.as_deref(),
                        state.plan.as_ref(),
                        model_run_of(state),
                        workspace_run_of(state),
                        state.prompt_statement.as_ref(),
                    ),
                    &state.source_notes,
                    &call,
                    CallFacts {
                        files_used: used,
                        output_cut: state.output_cut,
                        kept: Arc::clone(&state.kept_outputs),
                        kept_left: MAX_RUN_KEPT_BYTES.saturating_sub(state.kept_bytes()),
                        images: self.image_gate(state),
                        task: state.task().map(Arc::from),
                        skills: skills_of(state),
                        session: state.session.clone().map(Arc::new),
                        loaded: Arc::from(state.loaded.clone()),
                        removed_tools: Arc::from(state.removed_tools.clone()),
                        narrowing: Arc::new(narrowing_of(
                            state,
                            context.map(|c| &**c),
                            &self.own_names(),
                        )),
                        event_budget: Arc::clone(&state.event_budget.0),
                        approvable: tool_approvable(ctx, state),
                    },
                    started,
                    may_ask,
                    approved,
                )
                .await?;
            // The approved call has run: its approval is spent, in the state its step's result is
            // committed with.
            if approving {
                state.approval = None;
            }
            state.sandbox_usage.merge(&reported);
            let (message, artifacts, mut call_action) = match result {
                ToolResult::Answered {
                    message,
                    artifacts,
                    answer,
                    repeat_key,
                    plan,
                    loaded,
                    kept,
                    reported,
                    pinned,
                    kept_images,
                    action,
                } => {
                    if pinned {
                        state.pinned_calls.push(call.id.clone());
                    }
                    if let Some(answer) = answer {
                        state.announce(answer);
                    }
                    record_answer(state, key, &message, repeat_key);
                    if let Some(plan) = plan {
                        state.plan = Some(*plan);
                    }
                    if !loaded.is_empty() {
                        state.load_groups(loaded);
                    }
                    // What the call asked the run to keep, within what the run may keep: the call was
                    // told its room (`ToolCtx::kept_left`), so a result over it was never offered.
                    state.keep_output(kept);
                    state.keep_tool_images(kept_images);
                    if !reported.is_empty() {
                        state.note_reported(&reported);
                        Self::count_rounds(ctx, state, false).await?;
                    }
                    (message, artifacts, action)
                }
                ToolResult::NeedsInput { question, ui } => {
                    state.repeats = None;
                    ctx.emit(RunEvent::Custom {
                        kind: "input_required".into(),
                        payload: json!({ "question": question, "call_id": call.id }),
                    })
                    .await;
                    state.pending_wait = Some(PendingWait::Question(PendingQuestion {
                        call_id: call.id.clone(),
                        tool: call.name.clone(),
                        question,
                        ui,
                        stream: None,
                    }));
                    return Ok(Flow::Park);
                }
                // A hook asked a person to approve the call (ADR 0050, decision 12, slice H8): the
                // run parks on a question, the one every question takes, and the call stays owed.
                // The step that asked is recorded, so a replay parks on the same question and asks
                // no hook again.
                ToolResult::NeedsApproval {
                    question,
                    arguments,
                } => {
                    state.repeats = None;
                    let asked = approval_question(&call.name, &question);
                    // The hook's words may name the call's arguments: the event says them through the
                    // agent's redactor, as the call's step says its input (ADR 0047 slice 5).
                    ctx.emit(RunEvent::Custom {
                        kind: "input_required".into(),
                        payload: json!({
                            "question": self.step_io.scrub(&asked),
                            "call_id": call.id,
                            "approval": true,
                        }),
                    })
                    .await;
                    self.observe_approval(
                        ctx,
                        state.root_run,
                        adam_plugin::EventKind::ApprovalAsked,
                        &format!("tool:{}", call.id),
                        (&call.name, &call.id),
                        |event, scrub| event.text("question", &question, scrub),
                    );
                    state.pending_wait = Some(PendingWait::Question(PendingQuestion {
                        call_id: call.id.clone(),
                        tool: call.name.clone(),
                        question: asked,
                        ui: None,
                        stream: None,
                    }));
                    let shown = crate::ApprovalShown::of(
                        state,
                        &self.step_io,
                        (&call.id, &call.name),
                        &question,
                        &arguments,
                    );
                    let expires_at = match self.approval_limit {
                        Some(limit) => {
                            let ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
                            Some(self.deadline_after(ctx, ms).await?)
                        }
                        None => None,
                    };
                    state.approvals_asked.push(call.id.clone());
                    state.approval = Some(crate::conversation::Approval {
                        call_id: call.id.clone(),
                        tool: call.name.clone(),
                        question,
                        arguments,
                        approved: false,
                        shown,
                        expires_at,
                    });
                    return Ok(Flow::Park);
                }
                ToolResult::AwaitRun(run) => {
                    state.repeats = None;
                    let wait = PendingRun {
                        call_id: call.id.clone(),
                        tool: call.name.clone(),
                        run,
                        model_wait: None,
                    };
                    self.observe_child(
                        ctx,
                        state.root_run,
                        adam_plugin::EventKind::ChildStarted,
                        (&call.name, &call.id),
                        (run, None),
                    );
                    let Some((_, child)) = notices.iter().find(|(r, _)| *r == run) else {
                        ctx.emit(RunEvent::Custom {
                            kind: "awaiting_run".into(),
                            payload: json!({ "call_id": call.id, "run": run }),
                        })
                        .await;
                        say(
                            ctx,
                            silent_call(self, state, &call.name),
                            self.step_event(
                                &call.name,
                                &call.id,
                                StepState::Waiting,
                                &state.source_notes,
                            ),
                        )
                        .await;
                        state.pending_wait = Some(PendingWait::Run(wait));
                        return Ok(Flow::Wait);
                    };
                    let outcome = Self::answer_run(state, &wait, child);
                    self.note_answered_round(state, run);
                    self.observe_child(
                        ctx,
                        state.root_run,
                        adam_plugin::EventKind::ChildEnded,
                        (&call.name, &call.id),
                        (run, Some(outcome)),
                    );
                    Self::count_child(ctx, state, run).await?;
                    say(
                        ctx,
                        silent_call(self, state, &call.name),
                        self.step_end_with_result(state, &call.name, &call.id, outcome),
                    )
                    .await;
                    continue;
                }
                ToolResult::AwaitSession(session) => {
                    state.repeats = None;
                    ctx.emit(RunEvent::Custom {
                        kind: "awaiting_session".into(),
                        payload: json!({ "call_id": call.id, "session": session }),
                    })
                    .await;
                    say(
                        ctx,
                        silent_call(self, state, &call.name),
                        self.step_event(
                            &call.name,
                            &call.id,
                            StepState::Waiting,
                            &state.source_notes,
                        ),
                    )
                    .await;
                    state.pending_wait = Some(PendingWait::Session(PendingSession {
                        call_id: call.id.clone(),
                        tool: call.name.clone(),
                        session,
                        model_wait: None,
                        child_question: None,
                    }));
                    return Ok(Flow::Wait);
                }
                ToolResult::AwaitRemote { task, timeout_ms } => {
                    state.repeats = None;
                    // The deadline is fixed now, from the journaled clock, so that every replay
                    // of this transition parks with the same one.
                    let deadline = match timeout_ms {
                        Some(ms) => Some(self.deadline_after(ctx, ms).await?),
                        None => None,
                    };
                    ctx.emit(RunEvent::Custom {
                        kind: "awaiting_remote".into(),
                        payload: json!({ "call_id": call.id, "task": task }),
                    })
                    .await;
                    say(
                        ctx,
                        silent_call(self, state, &call.name),
                        self.step_event(
                            &call.name,
                            &call.id,
                            StepState::Waiting,
                            &state.source_notes,
                        ),
                    )
                    .await;
                    state.pending_wait = Some(PendingWait::Remote(PendingRemote {
                        call_id: call.id.clone(),
                        tool: call.name.clone(),
                        task,
                        deadline,
                    }));
                    return Ok(Flow::Wait);
                }
            };
            let effect = has_effect(&call.name);
            Arc::make_mut(&mut state.messages).push(message);
            add_artifact_refs(&mut state.artifacts, artifacts);
            state.pending_calls.remove(0);
            // A hook asked for an action (ADR 0050, decision 11, slice H1d): record it as a
            // request the loop fulfils as its own step. `Compact` becomes the next transition's
            // `compact:<n>:<turn>` (within ADR 0044's bound); a declared action becomes
            // `action:<turn>:<i>`. Recorded in the step, never asked again on a replay.
            if let Some(asked) = call_action.take() {
                self.apply_requested_action(ctx, state, asked, state.turns)
                    .await?;
            }
            // Its result is committed before the next call runs (see `step`).
            if effect && !state.pending_calls.is_empty() {
                return Ok(Flow::Next);
            }
        }
        Ok(Flow::Next)
    }

    /// What the call shares with the other calls of its turn: the tool's own declaration
    /// ([`Tool::access`]), a source's ([`ToolSource::access`]), and [`ToolAccess::Alone`] for what the
    /// loop forces: a tool that asks the person, the session tools, and (through the default) any
    /// tool that does not declare. A call that takes no step (bad arguments, a tool nobody has) shares
    /// nothing.
    pub(super) fn access_of(&self, call: &ToolCall) -> ToolAccess {
        access_of(&self.hooks, self.tool(&call.name), &self.sources, call)
    }

    /// Fulfill an action a deciding hook asked for (ADR 0050, decision 11, slice H1d). `Compact`
    /// becomes the next transition's `compact:<n>:<turn>` step (within ADR 0044's bound), with
    /// the reason `requested`. A declared action becomes the journaled step `action:<turn>:<i>`
    /// in which the declaring plugin's `perform` runs and its `Value` is recorded. The action is
    /// recorded in the step that asked, so a replay that finds it recorded asks no hook again
    /// and re-runs the action step from its record.
    ///
    /// An action nobody declared, or a `perform` that errors, is recorded and the run goes on:
    /// the class of the error decides whether the loop retries, as it does elsewhere. Never a
    /// silent drop.
    pub(super) async fn apply_requested_action(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        action: adam_plugin::HookAction,
        turn: u32,
    ) -> Result<(), AgentError> {
        match action {
            adam_plugin::HookAction::Compact => {
                // The next transition's `compact_if_due` picks `compact_next = Some(Requested)` and
                // runs the compaction step. ADR 0044's bound of `MAX_COMPACTIONS` is what the
                // existing path checks: past it, the history is shortened instead.
                state.compact_next = Some(CompactionReason::Requested);
                Ok(())
            }
            adam_plugin::HookAction::Declared { name, version: _ } => {
                let plugin = self.hooks.declarer_of(&name);
                match plugin {
                    None => {
                        // No plugin declares the action: the step records the miss and the run
                        // goes on. The class is `Invalid` (a broken declaration is a build-time
                        // mistake), but we do not fail the run for it: a hook that asked for an
                        // action nobody declared should not poison the whole run.
                        let id = format!("action:{turn}:0");
                        let reason = format!(
                            "no plugin declares the action `{name}`; the loop did not perform it"
                        );
                        tracing::warn!(%reason, "an undeclared action was asked for");
                        let outcome: Result<Option<adam_plugin::HookAction>, String> =
                            ctx.step(&id, || async { Ok::<_, String>(None) }).await?;
                        let _ = outcome;
                        Ok(())
                    }
                    Some(plugin) => {
                        let cx = adam_plugin::HookCtx {
                            run: ctx.run_id().to_string(),
                            root_run: state.root_run.unwrap_or_else(|| ctx.run_id()).to_string(),
                            agent: self.name.clone(),
                            point: "action",
                            key: format!("action:{turn}:0"),
                            attempt: 0,
                            deadline: Duration::from_secs(5),
                            cancelled: ctx.is_cancelled(),
                        };
                        let id = format!("action:{turn}:0");
                        let action = adam_plugin::HookAction::Declared {
                            name: name.clone(),
                            version: 1,
                        };
                        let plugin = plugin.clone();
                        let plugin_name = plugin.name().to_owned();
                        let outcome: Result<adam_plugin::ActionOutcome, String> = ctx
                            .step(&id, move || async move {
                                let result = plugin.perform(&cx, &action).await;
                                Ok(adam_plugin::ActionOutcome::from(result)
                                    .with_plugin(plugin_name.clone()))
                            })
                            .await?;
                        let outcome = match outcome {
                            Ok(o) => o,
                            Err(reason) => {
                                let plugin_name = name.clone();
                                return Err(AgentError::permanent(format!(
                                    "the action `{plugin_name}` failed: {reason}"
                                )));
                            }
                        };
                        if let Some(error) = outcome.into_error() {
                            // An error class decides retry (loop's policy), as the rest of the
                            // loop does. `Invalid` ends the run for good; `Transient` lets the
                            // runtime try again.
                            return Err(AgentError::permanent(format!(
                                "the action `{name}` failed in plugin `{}`: {}",
                                error.plugin, error.reason
                            )));
                        }
                        Ok(())
                    }
                }
            }
            // A new variant the loop does not know: an action a build that knew about it asked for,
            // and the loop cannot perform it. The step records the miss and the run goes on (a
            // host that adds a variant must also add an arm here).
            _ => {
                tracing::warn!(
                    "an action the loop does not know was asked for; the loop did not perform it"
                );
                Ok(())
            }
        }
    }

    /// Note a call that starts a round: the round is this run's to count, and it may now end and be
    /// reported to the model. The one place both the lone and the segment paths say it.
    fn note_round_started(&self, state: &mut Conversation, call: &ToolCall) {
        if !matches!(call.name.as_str(), SUBAGENT_START | SUBAGENT_SEND) {
            return;
        }
        if !state.rounds_started.contains(&call.id) {
            state.rounds_started.push(call.id.clone());
        }
        if self.session_reports {
            state.sessions_open = true;
        }
    }

    /// How many of the owed calls, from the first, run together as one segment: `1` when the first
    /// runs by itself (the common case: a tool that declares nothing runs alone).
    pub(super) fn together(&self, state: &Conversation) -> usize {
        let calls = &state.pending_calls;
        let parallel = self.parallel_of(state);
        if parallel <= 1 || calls.len() < 2 {
            return 1;
        }
        let mut before = state.repeats.as_ref().map(|r| r.key.clone());
        let entries: Vec<Entry> = calls
            .iter()
            .map(|call| {
                let key = call_key(call);
                // The doom-loop count of a call needs the result of the one before it.
                let barrier = before.as_deref() == Some(key.as_str())
                    || state.ordered_calls.contains(&call.id);
                before = Some(key);
                Entry {
                    access: self.access_of(call),
                    barrier,
                }
            })
            .collect();
        match schedule::segments(&entries, parallel).first() {
            Some(Segment::Together(range)) if range.start == 0 => range.end,
            _ => 1,
        }
    }

    /// Run the first `n` owed calls at the same time ([`schedule`]): reserve their journal steps in
    /// call order, drive them in this task, and apply the results in call order. `Some(flow)` ends the
    /// transition (a cancel); `None` means the segment is applied and the loop goes on.
    pub(super) async fn run_segment(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        n: usize,
        context: Option<&Arc<Map<String, Value>>>,
        early: &mut Option<Early<'_>>,
    ) -> Result<Option<Flow>, AgentError> {
        let calls: Vec<ToolCall> = state.pending_calls[..n].to_vec();
        let notes = state.source_notes.clone();
        // The calls that started while the model wrote: their work is done or still running. A
        // batch that is not this turn's calls is dropped whole, and every call runs here as today.
        let taken = match early.as_mut() {
            Some(early) => early.take(&calls).await,
            None => None,
        };
        let (mut first, mut started) = match taken {
            Some((head, results)) => (head, results),
            None => (None, (0..n).map(|_| None).collect()),
        };
        let accesses: Vec<ToolAccess> = calls.iter().map(|c| self.access_of(c)).collect();
        let shortcuts: Vec<Option<String>> = calls
            .iter()
            .map(|c| self.shortcut(c, state.output_cut))
            .collect();

        // One journal step for each call that runs a tool, at seqs in call order: the ones a
        // sequential loop would take.
        let takes_step: Vec<bool> = shortcuts.iter().map(Option::is_none).collect();
        let names: Vec<String> = calls
            .iter()
            .zip(&takes_step)
            .filter(|(_, takes)| **takes)
            .map(|(c, _)| format!("tool:{}", c.id))
            .collect();
        let mut steps = ctx.reserve_steps(&names).await?.into_iter();
        let base = steps.as_slice().first().map_or(0, ReservedStep::seq);
        let seqs = schedule::step_seqs(base, &takes_step);

        // What each call is given, built from the state as the segment begins: the budgets of the
        // segment (room for kept outputs, the image gate) are one, shared by its calls.
        let used = files_kept(&state.artifacts);
        let root = (
            state.root_run,
            state.root_step.as_deref(),
            state.plan.as_ref(),
            model_run_of(state),
            workspace_run_of(state),
            state.prompt_statement.as_ref(),
        );
        let facts_of_ctx = CtxFacts::of(ctx);
        let mut slots: Vec<Option<Slot>> = Vec::with_capacity(n);
        for (i, call) in calls.iter().enumerate() {
            if shortcuts[i].is_some() {
                slots.push(Some(Slot::Shortcut));
                continue;
            }
            let step = steps.next().ok_or_else(|| {
                AgentError::permanent("a call of a segment has no reserved step".to_owned())
            })?;
            debug_assert_eq!(step.name(), format!("tool:{}", call.id));
            debug_assert_eq!(
                Some(step.seq()),
                seqs[i],
                "the seq a sequential loop gives call {i}"
            );
            if let Some(finished) = started[i].take() {
                slots.push(Some(Slot::Started(Box::new(finished), step)));
                continue;
            }
            let facts = CallFacts {
                files_used: used,
                output_cut: state.output_cut,
                kept: Arc::clone(&state.kept_outputs),
                kept_left: MAX_RUN_KEPT_BYTES.saturating_sub(state.kept_bytes()),
                images: self.image_gate(state),
                task: state.task().map(Arc::from),
                skills: skills_of(state),
                session: state.session.clone().map(Arc::new),
                loaded: Arc::from(state.loaded.clone()),
                removed_tools: Arc::from(state.removed_tools.clone()),
                narrowing: Arc::new(narrowing_of(
                    state,
                    context.map(|c| &**c),
                    &self.own_names(),
                )),
                event_budget: Arc::clone(&state.event_budget.0),
                approvable: tool_approvable(ctx, state),
            };
            let mut one = self.prepare(&facts_of_ctx, context, root, &notes, call, facts);
            match &first {
                Some(head) => one.tool_ctx = one.tool_ctx.sharing_budgets_of(head),
                None => first = Some(one.tool_ctx.clone()),
            }
            slots.push(Some(Slot::Fresh(Box::new(one), step)));
        }

        let emitter = ctx.emitter();
        let cancel = ctx.cancel_token();
        let mut queue = Queue::new(&accesses, self.parallel_of(state));
        let mut running = FuturesUnordered::new();
        let mut finished: Ordered<Finished> = Ordered::new(n);
        let mut failure: Option<AgentError> = None;
        let mut cancelled = false;
        let mut grace: Option<Pin<Box<tokio::time::Sleep>>> = None;
        loop {
            if !cancelled && cancel.is_cancelled() {
                cancelled = true;
                queue.stop();
                grace = Some(Box::pin(tokio::time::sleep(TOOL_STOP_GRACE)));
            }
            for i in queue.ready() {
                let Some(slot) = slots[i].take() else {
                    continue;
                };
                let work = match slot {
                    Slot::Shortcut => self
                        .drive(
                            i,
                            &calls[i],
                            &notes,
                            &emitter,
                            shortcuts[i].clone(),
                            None,
                            None,
                        )
                        .boxed(),
                    Slot::Fresh(prepared, step) => self
                        .drive(
                            i,
                            &calls[i],
                            &notes,
                            &emitter,
                            None,
                            Some(*prepared),
                            Some(step),
                        )
                        .boxed(),
                    Slot::Started(finished, step) => {
                        self.record_early(i, &calls[i], finished, step)
                    }
                };
                running.push(work);
            }
            if running.is_empty() {
                break;
            }
            tokio::select! {
                biased;
                () = cancel.cancelled(), if !cancelled => {}
                () = async {
                    match grace.as_mut() {
                        Some(sleep) => sleep.await,
                        None => std::future::pending().await,
                    }
                } => {
                    // The calls that were running did not stop in time: their futures are dropped.
                    return Ok(Some(Flow::Fail(CANCELLED.into())));
                }
                Some((i, done)) = running.next() => {
                    queue.finish(i);
                    match done {
                        Ok(one) => finished.put(i, one),
                        Err(error) => {
                            // No call starts after a failure; the running ones are waited for.
                            // A permanent error outranks a transient one, whichever came first:
                            // retrying would only repeat it.
                            let outranks = matches!(&failure, Some(AgentError::Transient { .. }))
                                && !matches!(&error, AgentError::Transient { .. });
                            if failure.is_none() || outranks {
                                failure = Some(error);
                            }
                            queue.stop();
                        }
                    }
                }
            }
        }
        if cancelled {
            return Ok(Some(Flow::Fail(CANCELLED.into())));
        }
        if let Some(error) = failure {
            return Err(error);
        }
        let results = finished.into_ordered().ok_or_else(|| {
            AgentError::permanent("a call of a segment did not finish".to_owned())
        })?;

        // The results are applied in the order of the calls, whatever order they finished in.
        for (call, done) in calls.iter().zip(results) {
            let key = call_key(call);
            let (result, reported) = match done {
                Finished::Said(said) => (ToolResult::error(&call.id, said), SandboxUsage::new()),
                Finished::Ran {
                    outcome,
                    unjournaled,
                    live,
                } => {
                    // The calls of a segment ran together; their events are told in the order of the
                    // calls, whatever order they finished in (ADR 0050, decision 4).
                    self.observe_tool_started(ctx, state.root_run, call);
                    self.conclude(
                        ctx,
                        state.root_run,
                        &notes,
                        call,
                        *outcome,
                        &unjournaled,
                        files_kept(&state.artifacts),
                        Some(live),
                        is_unattended(ctx.conversation_id(), Some(&state.context)),
                        state.may_ask(ctx.run_id(), ctx.conversation_id()),
                        false,
                    )
                    .await?
                }
            };
            state.sandbox_usage.merge(&reported);
            // Only a start that does not wait runs in a segment; the rest of the session tools run
            // alone, in the path above.
            self.note_round_started(state, call);
            let ToolResult::Answered {
                message,
                artifacts,
                answer,
                repeat_key,
                plan,
                loaded,
                kept,
                reported,
                pinned,
                kept_images,
                action: _,
            } = result
            else {
                return Err(AgentError::permanent(
                    "a call of a segment of several was left unanswered".to_owned(),
                ));
            };
            if pinned {
                state.pinned_calls.push(call.id.clone());
            }
            if let Some(answer) = answer {
                state.announce(answer);
            }
            record_answer(state, key, &message, repeat_key);
            if let Some(plan) = plan {
                state.plan = Some(*plan);
            }
            if !loaded.is_empty() {
                state.load_groups(loaded);
            }
            state.keep_output(kept);
            state.keep_tool_images(kept_images);
            if !reported.is_empty() {
                state.note_reported(&reported);
                Self::count_rounds(ctx, state, false).await?;
            }
            Arc::make_mut(&mut state.messages).push(message);
            add_artifact_refs(&mut state.artifacts, artifacts);
            state.pending_calls.remove(0);
        }
        Ok(None)
    }

    /// A seat of the process's tool pool for `conversation` ([`Pool::ToolCalls`], ADR 0065).
    ///
    /// `None` when the deployment built no admission, when the pool can never admit the call, or
    /// when waiting once more would pass `TOOL_ADMISSION_WAIT`: the call then runs ungated. A run
    /// never fails because a slot was busy, so the ceiling is a bulkhead and not a barrier.
    pub(super) async fn seat_tool(&self, conversation: ConversationId) -> Option<Permit> {
        let admission = self.admission.as_ref()?;
        let deadline = std::time::Instant::now() + TOOL_ADMISSION_WAIT;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match admission
                .admit(Ask::new(Pool::ToolCalls, conversation.clone()).wait(left))
                .await
            {
                Ok(permit) => return Some(permit),
                Err(Refused::Busy { retry_after, .. }) => {
                    let pause = retry_after.unwrap_or(Duration::from_millis(50));
                    if std::time::Instant::now() + pause >= deadline {
                        break;
                    }
                    tokio::time::sleep(pause).await;
                }
                Err(refused) => {
                    tracing::warn!(
                        pool = Pool::ToolCalls.as_str(),
                        %refused,
                        "the tool pool cannot admit this call: it runs nevertheless"
                    );
                    return None;
                }
            }
        }
        let limit = admission
            .snapshot()
            .pool(Pool::ToolCalls)
            .map_or(adam_budget::Limit::Unlimited, adam_budget::PoolUsage::limit);
        tracing::warn!(
            pool = Pool::ToolCalls.as_str(),
            %limit,
            waited_millis = u64::try_from(TOOL_ADMISSION_WAIT.as_millis()).unwrap_or(u64::MAX),
            "the tool pool stayed full: the call runs nevertheless, over its share"
        );
        None
    }

    /// One call of a segment, from its start to its finish: say that it runs, run its step, and say
    /// how it ended, **as it happens**; applying the result to the run is left to the caller, in call
    /// order. An `Err` is a failure of the transition (a transient tool error, the journal).
    #[allow(clippy::too_many_arguments)] // one call's pieces, handed over once
    pub(super) async fn drive(
        &self,
        i: usize,
        call: &ToolCall,
        notes: &[ToolNote],
        emitter: &Emitter,
        shortcut: Option<String>,
        prepared: Option<Prepared>,
        step: Option<ReservedStep>,
    ) -> (usize, Result<Finished, AgentError>) {
        (
            i,
            self.drive_one(call, notes, emitter, shortcut, prepared, step)
                .await,
        )
    }

    /// A call that started while the model wrote: its step records the outcome the call gave (its
    /// work is done, or still running), and a transient failure fails the transition, as a call the
    /// turn ran does.
    pub(super) fn record_early(
        &self,
        i: usize,
        call: &ToolCall,
        finished: Box<Finished>,
        step: ReservedStep,
    ) -> BoxFuture<'static, (usize, Result<Finished, AgentError>)> {
        let call = call.clone();
        let policy = self.tool_retry_policy(&call.name);
        async move {
            let Finished::Ran {
                outcome,
                unjournaled,
                live,
            } = *finished
            else {
                return (
                    i,
                    Err(AgentError::permanent(
                        "a call that started early has no outcome".to_owned(),
                    )),
                );
            };
            let journaled: Result<HookedOutput, ToolError> =
                match step.run(move || async move { *outcome }).await {
                    Ok(outcome) => outcome,
                    Err(error) => return (i, Err(error)),
                };
            let failure = transient_failure(&call, &journaled, policy);
            let finished = Finished::Ran {
                outcome: Box::new(journaled),
                unjournaled,
                live,
            };
            match failure {
                Some(error) => (i, Err(error)),
                None => (i, Ok(finished)),
            }
        }
        .boxed()
    }

    #[tracing::instrument(skip_all, fields(run = %emitter.run_id(), tool = %call.name, call_id = %call.id))]
    pub(super) async fn drive_one(
        &self,
        call: &ToolCall,
        notes: &[ToolNote],
        emitter: &Emitter,
        shortcut: Option<String>,
        prepared: Option<Prepared>,
        step: Option<ReservedStep>,
    ) -> Result<Finished, AgentError> {
        let silent = self
            .source_note(notes, &call.name)
            .is_some_and(|n| n.reports_step);
        say_with(emitter, silent, self.start_event(call, notes)).await;
        if let Some(said) = shortcut {
            say_with(
                emitter,
                silent,
                self.step_end(
                    &call.name,
                    &call.id,
                    StepState::Failed,
                    Some((&said, true)),
                    notes,
                ),
            )
            .await;
            return Ok(Finished::Said(said));
        }
        let (Some(prepared), Some(step)) = (prepared, step) else {
            return Err(AgentError::permanent(
                "a call of a segment has no step to run".to_owned(),
            ));
        };
        let conversation = prepared
            .tool_ctx
            .conversation_id()
            .map(ConversationId::from)
            .unwrap_or_else(|| ConversationId::new(emitter.run_id().to_string()));
        // Held until the call's work is done: the process's tool pool, one share per call.
        let _seat = self.seat_tool(conversation).await;
        let unjournaled = prepared.unjournaled.clone();
        let work = self.step_work(call, self.source_note(notes, &call.name), prepared, None);
        let outcome: Result<HookedOutput, ToolError> = step.run(move || work).await?;
        // How it ended, said now; `conclude` says it again only if applying the result changes it.
        let live = self.say_outcome(call, notes, emitter, &outcome).await;
        if let Some(error) = transient_failure(call, &outcome, self.tool_retry_policy(&call.name)) {
            return Err(error);
        }
        Ok(Finished::Ran {
            outcome: Box::new(outcome),
            unjournaled,
            live,
        })
    }

    /// What a call's outcome says about its step's end, said **now**, as it happens: the end event,
    /// and what applying the result may change (so that it is said again only then). A transient
    /// failure is said too, and the transition fails after it ([`transient_failure`]).
    pub(super) async fn say_outcome(
        &self,
        call: &ToolCall,
        notes: &[ToolNote],
        emitter: &Emitter,
        outcome: &Result<HookedOutput, ToolError>,
    ) -> Live {
        let silent = self
            .source_note(notes, &call.name)
            .is_some_and(|n| n.reports_step);
        match outcome {
            // A call that waits for a person's approval (slice H8) has no end to say yet: `conclude`
            // says it waits, or, beside other calls, that it was not run.
            Ok(hooked) if hooked.awaits_approval().is_some() => Live { said: None },
            // Rounds are reported only by a call that runs alone (the loop reads them in a step of
            // its own, which a segment cannot place between the calls).
            Ok(hooked) if reports_rounds(&hooked.output) => {
                say_with(
                    emitter,
                    silent,
                    self.step_end(
                        &call.name,
                        &call.id,
                        StepState::Failed,
                        Some((NOT_ALONGSIDE, true)),
                        notes,
                    ),
                )
                .await;
                Live { said: None }
            }
            Ok(hooked) => {
                let output = &hooked.output;
                let state = output.step_state();
                let text =
                    backstop(&output.content, &call.name, self.pages(&call.name)).into_owned();
                say_with(
                    emitter,
                    silent,
                    self.step_end(
                        &call.name,
                        &call.id,
                        state,
                        Some((&text, output.is_error)),
                        notes,
                    ),
                )
                .await;
                Live {
                    said: Some((state, text)),
                }
            }
            Err(ToolError::Permanent(reason)) => {
                say_with(
                    emitter,
                    silent,
                    self.step_end(
                        &call.name,
                        &call.id,
                        StepState::Failed,
                        Some((reason, true)),
                        notes,
                    ),
                )
                .await;
                Live { said: None }
            }
            Err(
                ToolError::Transient(reason)
                | ToolError::Retryable {
                    message: reason, ..
                },
            ) => {
                say_with(
                    emitter,
                    silent,
                    self.step_end(
                        &call.name,
                        &call.id,
                        StepState::Failed,
                        Some((reason, true)),
                        notes,
                    ),
                )
                .await;
                Live { said: None }
            }
            // A call that asks or waits cannot run beside others: the model is told to call it
            // alone (a tool that can do it must say `Alone`).
            Err(_) => {
                say_with(
                    emitter,
                    silent,
                    self.step_end(
                        &call.name,
                        &call.id,
                        StepState::Failed,
                        Some((NOT_ALONGSIDE, true)),
                        notes,
                    ),
                )
                .await;
                Live { said: None }
            }
        }
    }

    /// The work of a call that started while the model was still writing: run it, and say how it
    /// ended as it happens. The turn's step records the outcome ([`Self::run_segment`]).
    pub(super) fn early_work(
        &self,
        i: usize,
        call: ToolCall,
        notes: Vec<ToolNote>,
        emitter: Emitter,
        prepared: Prepared,
    ) -> BoxFuture<'static, (usize, Finished)> {
        let agent = self.clone();
        async move {
            let unjournaled = prepared.unjournaled.clone();
            let note = agent.source_note(&notes, &call.name).cloned();
            let work = agent.step_work(&call, note.as_ref(), prepared, None);
            let outcome = work.await;
            let live = agent.say_outcome(&call, &notes, &emitter, &outcome).await;
            (
                i,
                Finished::Ran {
                    outcome: Box::new(outcome),
                    unjournaled,
                    live,
                },
            )
        }
        .boxed()
    }

    /// What the model is told for a call that takes no journal step: its arguments were not JSON, or
    /// nobody has the tool and the agent has no source to ask. `None` for a call that runs a tool.
    pub(super) fn shortcut(&self, call: &ToolCall, output_cut: bool) -> Option<String> {
        if let Some(raw) = &call.invalid_arguments {
            if call.arguments.as_str() == Some(order::BAD_ORDER_MARKER) {
                return Some(order::bad_value(&call.name, raw));
            }
            return Some(invalid_arguments(&call.name, raw, output_cut));
        }
        // A name that is none of the agent's own: an agent with no source says so at once, one with
        // sources asks them, inside the step that records the answer.
        // Consequence: this records NOTHING, so an agent with no source whose journal holds a
        // `tool:<id>` step for a tool it no longer has (the tool was removed between two versions)
        // would fail replay (a recorded step with no step asked for it: non-determinism). An agent
        // with sources answers an unknown tool inside the journaled step, and replays. The coder
        // always installs sources, which is what makes ADR 0038's removal of a tool safe.
        (self.tool(&call.name).is_none() && self.sources.is_empty())
            .then(|| self.unknown_tool(&call.name))
    }

    /// The report that starts the step of `call`: what the call was given (and, with a title the tool
    /// has for itself, what to call it: `Tool::step_style`).
    pub(super) fn start_event(&self, call: &ToolCall, notes: &[ToolNote]) -> RunEvent {
        let mut start =
            self.style_of(&call.name, notes)
                .event(&call.name, &call.id, StepState::Running);
        if let Some((input, max)) = self.step_io.input(&call.arguments) {
            start = start.with_input_within(input, max);
        }
        RunEvent::Step(start)
    }

    /// What a call needs to run, made from the `Ctx` while it can still be read.
    pub(super) fn prepare(
        &self,
        ctx: &CtxFacts,
        context: Option<&Arc<Map<String, Value>>>,
        root: RootFacts<'_>,
        notes: &[ToolNote],
        call: &ToolCall,
        facts: CallFacts,
    ) -> Prepared {
        let CallFacts {
            files_used,
            kept,
            kept_left,
            images,
            task,
            skills,
            session,
            loaded,
            removed_tools,
            narrowing,
            event_budget,
            approvable,
            ..
        } = facts;
        let note = self.source_note(notes, &call.name);
        let root_run = root.0.unwrap_or(ctx.run).to_string();
        let tool_ctx = self
            .tool_ctx(ctx, context, root, notes, &call.id, &call.name)
            .with_note(note.cloned())
            .with_task(task.clone())
            .with_skills(skills)
            .with_session(session)
            .with_loaded(Arc::clone(&loaded))
            .with_removed_tools(Arc::clone(&removed_tools))
            .with_files_left((MAX_RUN_FILE_BYTES as u64).saturating_sub(files_used))
            .with_kept(kept_left, kept)
            .with_event_scope(self.events.scope(&call.name, event_budget))
            .with_images(
                images,
                image_scope(ctx.conversation_id.as_deref(), &root_run),
                root_run,
            );
        // What a source holds back is refused here too, inside the step that records the answer:
        // the model was shown the tools of a turn that may be over, or named one it was not shown.
        let holding = (!self.sources.is_empty()).then(|| {
            (
                self.sources.clone(),
                SourceCtx::new(
                    ctx.run,
                    root.0.unwrap_or(ctx.run),
                    ctx.conversation_id.clone(),
                    context.cloned().unwrap_or_default(),
                )
                .with_task(task.as_deref())
                .with_workspace_run(root.4.unwrap_or_else(|| root.0.unwrap_or(ctx.run)))
                .with_loaded(loaded)
                .with_removed_tools(removed_tools),
            )
        });
        Prepared {
            tool_ctx,
            holding,
            narrowing,
            // What the call reported as sandbox usage rides in its result, which the step journals; a
            // call that ends in an error has no result to carry it, and leaves it here.
            unjournaled: Arc::new(Cell::new(SandboxUsage::new())),
            approvable,
        }
    }

    /// The work of the journaled step `tool:<call id>`, which runs only if nothing is recorded: the
    /// call to the agent's own tool or to a source's, within its time limit, after the check of what a
    /// source holds back and around the hooks (ADR 0050, slice H1).
    ///
    /// The hooks run **here**, inside the step: a `before_tool` rewrite changes the arguments the tool
    /// runs with, a `tool.after` rewrite changes the text the model reads, and the decisions are
    /// returned beside the output ([`HookedOutput`]) so the one journal write records both. A replay
    /// that finds the step recorded runs none of this, so no hook is asked twice.
    ///
    /// `approved` is the work of the step `tool:<call id>:approved` (slice H8): the call a person
    /// approved runs with those arguments, the ones the step that asked recorded, and no
    /// `before_tool` hook is asked again (the hooks decided, the person approved). What a source
    /// holds back is still refused, and `after_tool` still reads what the call answered.
    pub(super) fn step_work(
        &self,
        call: &ToolCall,
        note: Option<&ToolNote>,
        prepared: Prepared,
        approved: Option<Value>,
    ) -> BoxFuture<'static, Result<HookedOutput, ToolError>> {
        let Prepared {
            tool_ctx,
            holding,
            narrowing,
            unjournaled,
            approvable,
        } = prepared;
        let call = call.clone();
        let name = call.name.clone();
        let hooks = Arc::clone(&self.hooks);
        let own = self.tool(&call.name).cloned();
        let sources = self.sources.clone();
        let unknown = self.unknown_tool(&call.name);
        let source_limit = note
            .and_then(|n| n.timeout_ms)
            .map_or(DEFAULT_TOOL_TIME_LIMIT, |ms| {
                Duration::from_millis(ms) + SOURCE_LIMIT_MARGIN
            });
        async move {
            // A session's own narrowing, first and with or without sources (ADR 0054 slice 3).
            if let Some(held) = narrowing.hold(&name) {
                return Ok(HookedOutput::plain(
                    ToolOutput::error(held.reason).sanitized(),
                ));
            }
            if let Some((sources, source_ctx)) = &holding
                && let Some(held) = withheld(&narrowing, sources, source_ctx, &[name.as_str()])
                    .await
                    .into_iter()
                    .next()
            {
                return Ok(HookedOutput::plain(
                    ToolOutput::error(held.reason).sanitized(),
                ));
            }
            let mut hooks_run: Vec<HookDecision> = Vec::new();
            let mut step_action: Option<adam_plugin::HookAction> = None;
            let args = match approved {
                // Approved: the arguments the asking step recorded, and no hook asked again.
                Some(args) => args,
                None => {
                    let mut args = call.arguments.clone();
                    // `tool.before`: the arguments a rewrite made, or a verdict that ends the call
                    // here (an ask among them: the run parks, and the call runs once approved).
                    let refusal = decide_before(
                        &hooks,
                        &call,
                        &mut args,
                        (own.as_ref(), &sources),
                        approvable,
                        &mut hooks_run,
                        &mut step_action,
                    )?;
                    if let Some(refusal) = refusal {
                        return Ok(refusal);
                    }
                    args
                }
            };
            let rewritten = args != call.arguments;
            // The arguments the tool ran with, for the two `within` closures: each would otherwise
            // take `args` from this scope, and the after hook reads them again below.
            let ran = args.clone();
            // A tool call's span (ANR-1346): the tool's name, from the set the agent offers, and
            // nothing of what the call read or wrote.
            let span = tool_span(&name);
            // ANR-1454: the call's latency, under the tool's registered name — the closed set the
            // agent declares. The meter is the process's, a no-op one when no endpoint is set.
            let started = std::time::Instant::now();
            // `answered` is false only when no tool and no source resolved the name: a model can ask
            // for a tool the agent does not offer, and that request is not a tool call to measure.
            let (answered, called) = match own {
                Some(tool) => {
                    let limit = tool
                        .time_limit_for(&args)
                        .unwrap_or(DEFAULT_TOOL_TIME_LIMIT);
                    let output = within(&tool_ctx, &name, limit, |ctx| async move {
                        tool.call(&ctx, ran).await
                    })
                    .instrument(span.clone())
                    .await;
                    (true, output)
                }
                None => {
                    let tool_name = name.clone();
                    // A source may not answer either: the flag is how the metric knows a tool
                    // actually ran, since `within` yields only the output.
                    let answered = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let ran_flag = std::sync::Arc::clone(&answered);
                    let output = within(&tool_ctx, &name, source_limit, |ctx| async move {
                        for source in &sources {
                            if let Some(answer) = source.call(&ctx, &tool_name, ran.clone()).await {
                                ran_flag.store(true, std::sync::atomic::Ordering::Relaxed);
                                return answer;
                            }
                        }
                        Ok(ToolOutput::error(unknown))
                    })
                    .instrument(span.clone())
                    .await;
                    (answered.load(std::sync::atomic::Ordering::Relaxed), output)
                }
            };
            if answered {
                crate::metrics::record_tool_duration(
                    &opentelemetry::global::meter(crate::metrics::SCOPE),
                    &name,
                    started.elapsed(),
                );
            }
            // The one place a call's output becomes its journaled step and its model message: a NUL
            // a tool printed is stored and shown as U+FFFD, before either (ADR 0051).
            let answered =
                with_reported_sandbox(&tool_ctx, &unjournaled, called).map(ToolOutput::sanitized);
            let output = decide_after(
                &hooks,
                &name,
                &args,
                answered,
                &mut hooks_run,
                &mut step_action,
            );
            // What the call emitted is recorded with its result, so delivery reads the record.
            let events = tool_ctx.emitted_events();
            output.map(|output| HookedOutput {
                output,
                hooks: hooks_run,
                args: rewritten.then_some(args),
                events,
                approval: None,
                action: step_action,
            })
        }
        .boxed()
    }

    #[tracing::instrument(skip_all, fields(run = %ctx.run_id(), tool = %call.name, call_id = %call.id))]
    #[allow(clippy::too_many_arguments)] // one call's pieces, handed over once
    pub(super) async fn run_tool(
        &self,
        ctx: &mut Ctx,
        context: Option<&Arc<Map<String, Value>>>,
        root: RootFacts<'_>,
        notes: &[ToolNote],
        call: &ToolCall,
        facts: CallFacts,
        started: Option<Finished>,
        may_ask: bool,
        approved: Option<Value>,
    ) -> Result<(ToolResult, SandboxUsage), AgentError> {
        let files_used = facts.files_used;
        // A call that started while the model wrote: its work is done, so the step records what it
        // gave, and its end was said as it happened.
        if let Some(finished) = started {
            let Finished::Ran {
                outcome,
                unjournaled,
                live,
            } = finished
            else {
                return Err(AgentError::permanent(
                    "a call that started early has no outcome".to_owned(),
                ));
            };
            let outcome: Result<HookedOutput, ToolError> = ctx
                .step(
                    &format!("tool:{}", call.id),
                    move || async move { *outcome },
                )
                .await?;
            return self
                .conclude(
                    ctx,
                    root.0,
                    notes,
                    call,
                    outcome,
                    &unjournaled,
                    files_used,
                    Some(live),
                    is_unattended(ctx.conversation_id(), context.map(|c| c.as_ref())),
                    may_ask,
                    true,
                )
                .await;
        }
        // The system behind the source reports each call itself: the agent reports no step of its own.
        let silent = self
            .source_note(notes, &call.name)
            .is_some_and(|n| n.reports_step);
        say(ctx, silent, self.start_event(call, notes)).await;

        // Arguments that were not JSON, or a tool nobody has: nothing runs, and the model is told
        // why. The answer comes from the recorded model turn alone, so a replay gives the same one.
        // A call a person approved took its first step already, so it has none.
        if approved.is_none()
            && let Some(said) = self.shortcut(call, facts.output_cut)
        {
            say(
                ctx,
                silent,
                self.step_end(
                    &call.name,
                    &call.id,
                    StepState::Failed,
                    Some((&said, true)),
                    notes,
                ),
            )
            .await;
            return Ok((ToolResult::error(&call.id, said), SandboxUsage::new()));
        }
        let prepared = self.prepare(&CtxFacts::of(ctx), context, root, notes, call, facts);
        let unjournaled = prepared.unjournaled.clone();
        // A call a person approved runs in a step of its own (ADR 0050, slice H8): the step that
        // asked is recorded, and this one is taken only after the yes, so a replay that finds it
        // recorded runs the call no second time.
        let step = match approved {
            Some(_) => approval_step(&call.id),
            None => format!("tool:{}", call.id),
        };
        let work = self.step_work(
            call,
            self.source_note(notes, &call.name),
            prepared,
            approved,
        );
        let outcome: Result<HookedOutput, ToolError> = ctx.step(&step, move || work).await?;
        let unattended = is_unattended(ctx.conversation_id(), context.map(|c| c.as_ref()));
        self.conclude(
            ctx,
            root.0,
            notes,
            call,
            outcome,
            &unjournaled,
            files_used,
            None,
            unattended,
            may_ask,
            true,
        )
        .await
    }

    /// What the call's recorded outcome means for the run: the message that answers it, its artifacts
    /// and what it asks the run to keep, or a wait. The step's end is said here, unless `live` says
    /// the call's end was already said as it happened and applying the result did not change it.
    /// `live` is `Some` for a call of a segment of several, which cannot ask or wait, and for a call
    /// that started while the model wrote. `alone` is `true` for a call the loop runs by itself (one
    /// that started early included): only such a call parks for a person's approval (slice H8).
    #[allow(clippy::too_many_arguments)] // the call's pieces, handed over once
    pub(super) async fn conclude(
        &self,
        ctx: &Ctx,
        root: Option<RunId>,
        notes: &[ToolNote],
        call: &ToolCall,
        outcome: Result<HookedOutput, ToolError>,
        unjournaled: &Cell<SandboxUsage>,
        files_used: u64,
        live: Option<Live>,
        unattended: bool,
        may_ask: bool,
        alone: bool,
    ) -> Result<(ToolResult, SandboxUsage), AgentError> {
        let silent = self
            .source_note(notes, &call.name)
            .is_some_and(|n| n.reports_step);
        let said_live = |state: StepState, text: Option<&str>| match &live {
            Some(Live {
                said: Some((live_state, live_text)),
            }) => *live_state == state && Some(live_text.as_str()) == text,
            Some(Live { said: None }) => true,
            None => false,
        };
        let end = |state: StepState| self.step_event(&call.name, &call.id, state, notes);
        // A call that waits for a person's approval has no end yet (slice H8): its end is the step
        // that runs it, or the refusal, after the answer.
        let awaits_approval = matches!(&outcome, Ok(hooked) if hooked.awaits_approval().is_some());
        if !awaits_approval {
            self.observe_tool_ended(ctx, root, &call.name, &call.id, &outcome);
        }
        if let Err(ToolError::AwaitSession { session }) = &outcome
            && call.name == SUBAGENT_START
        {
            self.observe_waited_start(ctx, root, call, *session);
        }
        // The custom events the step recorded (ADR 0050, decision 6), after `tool.completed` and in
        // the order the call emitted them: read from the record, so a replay says them again.
        if let Ok(hooked) = &outcome {
            self.deliver_events(ctx, root, call, hooked, silent).await;
        }
        // A hook that stopped the run (ADR 0050, decision 8): the call's result is its reason, and the
        // run fails after the step that recorded it.
        if let Ok(hooked) = &outcome
            && let Some(reason) = hooked.stopped()
        {
            let reason = reason.to_owned();
            if !said_live(StepState::Failed, Some(&reason)) {
                say(
                    ctx,
                    silent,
                    self.step_end(
                        &call.name,
                        &call.id,
                        StepState::Failed,
                        Some((&reason, true)),
                        notes,
                    ),
                )
                .await;
            }
            return Err(AgentError::permanent(format!(
                "stopped by a plugin: {reason}"
            )));
        }
        let reported = match &outcome {
            Ok(hooked) => hooked.output.sandbox.clone(),
            // Tried again: only the try that is kept counts.
            Err(ToolError::Transient(_) | ToolError::Retryable { .. }) => SandboxUsage::new(),
            Err(_) => unjournaled.get(),
        };
        let answered = match outcome {
            // A hook asked a person to approve the call (ADR 0050, decision 12, slice H8). A call
            // that ran beside others cannot wait: the model is told to call it alone. Alone, the run
            // parks on the question, and the call runs once the person says yes.
            Ok(hooked) if hooked.awaits_approval().is_some() => {
                if live.is_some() && !alone {
                    say(
                        ctx,
                        silent,
                        self.step_end(
                            &call.name,
                            &call.id,
                            StepState::Failed,
                            Some((APPROVAL_NOT_ALONGSIDE, true)),
                            notes,
                        ),
                    )
                    .await;
                    ToolResult::error(&call.id, APPROVAL_NOT_ALONGSIDE.to_owned())
                } else {
                    say(ctx, silent, end(StepState::Waiting)).await;
                    ToolResult::NeedsApproval {
                        question: hooked.approval.unwrap_or_default(),
                        arguments: hooked.args.unwrap_or_else(|| call.arguments.clone()),
                    }
                }
            }
            Ok(hooked) if live.is_some() && reports_rounds(&hooked.output) => {
                ToolResult::error(&call.id, NOT_ALONGSIDE.to_owned())
            }
            Ok(hooked) => {
                let mut output = hooked.output;
                let repeat_key = output.repeat_key.as_deref().cloned();
                let reported = if output.is_error {
                    Vec::new()
                } else {
                    std::mem::take(&mut output.reported)
                };
                let pinned = output.pinned && !output.is_error;
                let (message, artifacts, answer, plan, loaded, outcome, kept, kept_images) =
                    output_message(
                        ctx,
                        &call.id,
                        &call.name,
                        self.pages(&call.name),
                        output,
                        files_used,
                    )
                    .await;
                // What the step says is what the model is told (the refusal of a file included).
                let said = match &message {
                    Message::Tool {
                        content, is_error, ..
                    } => Some((content.as_str(), *is_error)),
                    _ => None,
                };
                if !said_live(outcome, said.map(|(text, _)| text)) {
                    say(
                        ctx,
                        silent,
                        self.step_end(&call.name, &call.id, outcome, said, notes),
                    )
                    .await;
                }
                ToolResult::Answered {
                    message,
                    artifacts,
                    answer,
                    repeat_key,
                    plan,
                    loaded,
                    kept,
                    reported,
                    pinned,
                    kept_images,
                    action: hooked.action,
                }
            }
            Err(ToolError::Permanent(reason)) => {
                if live.is_none() {
                    say(
                        ctx,
                        silent,
                        self.step_end(
                            &call.name,
                            &call.id,
                            StepState::Failed,
                            Some((&reason, true)),
                            notes,
                        ),
                    )
                    .await;
                }
                ToolResult::error(&call.id, backstop(&reason, &call.name, false).into_owned())
            }
            Err(error @ (ToolError::Transient(_) | ToolError::Retryable { .. })) => {
                let (reason, class) = error.retry_parts().map_or(
                    (String::new(), adam_error::ErrorClass::Transient),
                    |(r, c)| (r.to_owned(), c),
                );
                if live.is_none() {
                    say(
                        ctx,
                        silent,
                        self.step_end(
                            &call.name,
                            &call.id,
                            StepState::Failed,
                            Some((&reason, true)),
                            notes,
                        ),
                    )
                    .await;
                }
                return Err(self.tool_retry_error(
                    &call.name,
                    format!("tool `{}` failed: {reason}", call.name),
                    class,
                ));
            }
            // Beside other calls a question or a wait has nowhere to park: the model is told to call
            // the tool alone (its end was said as it happened).
            Err(
                ToolError::NeedsInput { .. }
                | ToolError::AwaitRun { .. }
                | ToolError::AwaitSession { .. }
                | ToolError::AwaitRemote { .. },
            ) if live.is_some() => ToolResult::error(&call.id, NOT_ALONGSIDE.to_owned()),
            // Nobody answers a firing of a schedule: the question is refused, and the model goes on.
            Err(ToolError::NeedsInput { question, .. }) if unattended => {
                let reason = format!("{UNATTENDED}. The question was: {question}");
                say(
                    ctx,
                    silent,
                    self.step_end(
                        &call.name,
                        &call.id,
                        StepState::Failed,
                        Some((&reason, true)),
                        notes,
                    ),
                )
                .await;
                ToolResult::error(&call.id, backstop(&reason, &call.name, false).into_owned())
            }
            // Only a round of an `open` session a client shows, or one its parent waits on, may ask
            // the person (ADR 0045 decision 9, ADR 0089): any other child that cannot would wait for an answer nobody can give.
            Err(ToolError::NeedsInput { question, .. }) if !may_ask => {
                let reason = format!("{NOT_ASKABLE}. The question was: {question}");
                say(
                    ctx,
                    silent,
                    self.step_end(
                        &call.name,
                        &call.id,
                        StepState::Failed,
                        Some((&reason, true)),
                        notes,
                    ),
                )
                .await;
                ToolResult::error(&call.id, backstop(&reason, &call.name, false).into_owned())
            }
            Err(ToolError::NeedsInput { question, ui }) => {
                say(ctx, silent, end(StepState::Waiting)).await;
                ToolResult::NeedsInput { question, ui }
            }
            // No end event yet: `run_pending` says "waiting", or the final state when the
            // child's message is already here.
            Err(ToolError::AwaitRun { run }) => ToolResult::AwaitRun(run),
            Err(ToolError::AwaitSession { session }) => ToolResult::AwaitSession(session),
            Err(ToolError::AwaitRemote { task, timeout_ms }) => {
                ToolResult::AwaitRemote { task, timeout_ms }
            }
        };
        Ok((answered, reported))
    }
}
