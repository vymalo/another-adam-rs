//! Methods of [`LlmAgent`]: observe.

use super::*;

impl LlmAgent {
    /// Delivers the custom events `hooked` records for `call`, in order (ADR 0050, slice H5).
    ///
    /// Each has the key `<run>/tool:<call id>/<name>/<index>`, which is the same on a replay. Every
    /// event goes to the observers that subscribe to it; one declared for clients also goes out as a
    /// `RunEvent::Custom` (`kind` the name, `payload` the version, the key and the data), which the A2A
    /// layer serves as a data part. One declared `Hooks` stays here. A name this build no longer
    /// declares is delivered to nobody: who may see an event is decided by the build that delivers it.
    pub(super) async fn deliver_events(
        &self,
        ctx: &Ctx,
        root: Option<RunId>,
        call: &ToolCall,
        hooked: &HookedOutput,
        silent: bool,
    ) {
        use adam_plugin::Visibility;
        if hooked.events.is_empty() {
            return;
        }
        let scrub = |s: &str| self.step_io.scrub(s);
        let mut observed = Vec::new();
        for (index, event) in hooked.events.iter().enumerate() {
            let Some(spec) = self.events.spec(&event.name) else {
                tracing::warn!(
                    run = %ctx.run_id(),
                    event = %event.name,
                    "a recorded custom event is not declared by this build: not delivered"
                );
                continue;
            };
            let run = ctx.run_id().to_string();
            let key = format!("{run}/tool:{}/{}/{index}", call.id, event.name);
            if !self.hooks.is_empty() {
                let header = adam_plugin::EventHeader {
                    key: key.clone(),
                    root_run: root.map_or_else(|| run.clone(), |r| r.to_string()),
                    run,
                    agent: self.name.clone(),
                    at: jiff::Timestamp::now().to_string(),
                };
                observed.push(adam_plugin::HookEvent::custom(
                    &event.name,
                    event.version,
                    header,
                    &event.data,
                    &scrub,
                ));
            }
            if spec.visibility == Visibility::Clients {
                say(
                    ctx,
                    silent,
                    RunEvent::Custom {
                        kind: event.name.clone(),
                        payload: json!({
                            "version": event.version,
                            "key": key,
                            "data": event.data,
                        }),
                    },
                )
                .await;
            }
        }
        self.flush_events(observed);
    }

    /// The observers' flush for events of `call`'s step (ADR 0050, slice H2): the events are queued
    /// in the order they happened and offered to every plugin before the loop goes on, so they reach
    /// observers before the transition commits. An observer's failure is counted and dropped.
    pub(super) fn flush_events(&self, events: Vec<adam_plugin::HookEvent>) {
        if self.hooks.is_empty() {
            return;
        }
        let mut queue = adam_plugin::EventQueue::new();
        for event in events {
            queue.push(event);
        }
        let report = queue.flush(&self.hooks);
        if report.failed > 0 || report.dropped > 0 {
            tracing::warn!(
                failed = report.failed,
                dropped = report.dropped,
                "observers did not take every event"
            );
        }
    }

    pub(super) fn event_header(
        &self,
        ctx: &Ctx,
        root: Option<RunId>,
        step: &str,
        kind: adam_plugin::EventKind,
    ) -> adam_plugin::EventHeader {
        let run = ctx.run_id().to_string();
        adam_plugin::EventHeader {
            key: format!("{run}/{step}/{}/0", kind.name()),
            root_run: root.map_or_else(|| run.clone(), |r| r.to_string()),
            run,
            agent: self.name.clone(),
            at: jiff::Timestamp::now().to_string(),
        }
    }

    /// `tool.started`: a call's step is about to run. It is emitted before the step, so a replay
    /// emits it again with the same key.
    pub(super) fn observe_tool_started(&self, ctx: &Ctx, root: Option<RunId>, call: &ToolCall) {
        if self.hooks.is_empty() {
            return;
        }
        let scrub = |s: &str| self.step_io.scrub(s);
        let kind = adam_plugin::EventKind::ToolStarted;
        let header = self.event_header(ctx, root, &format!("tool:{}", call.id), kind);
        let event = adam_plugin::HookEvent::new(kind, header)
            .text("tool", &call.name, &scrub)
            .text("call_id", &call.id, &scrub)
            .json("arguments", &call.arguments, &scrub);
        self.flush_events(vec![event]);
    }

    /// `tool.completed`, `tool.failed` or `tool.denied`, from the step's record. A call that is
    /// tried again, or parks on a question or a wait, has no end yet and says nothing.
    pub(super) fn observe_tool_ended(
        &self,
        ctx: &Ctx,
        root: Option<RunId>,
        tool: &str,
        call_id: &str,
        outcome: &Result<HookedOutput, ToolError>,
    ) {
        use adam_plugin::EventKind;
        if self.hooks.is_empty() {
            return;
        }
        let scrub = |s: &str| self.step_io.scrub(s);
        let (kind, field, text): (EventKind, &str, String) = match outcome {
            Ok(hooked) => {
                if let Some(refusal) = hooked.hooks.iter().find(|d| d.verdict != "continue") {
                    (
                        EventKind::ToolDenied,
                        "reason",
                        refusal.reason.clone().unwrap_or_default(),
                    )
                } else if hooked.output.is_error {
                    (
                        EventKind::ToolFailed,
                        "output",
                        hooked.output.content.clone(),
                    )
                } else {
                    (
                        EventKind::ToolCompleted,
                        "output",
                        hooked.output.content.clone(),
                    )
                }
            }
            Err(ToolError::Permanent(reason)) => (EventKind::ToolFailed, "reason", reason.clone()),
            Err(_) => return,
        };
        // Whether a hook rewrote anything is part of the record, not of this event.
        let header = self.event_header(ctx, root, &format!("tool:{call_id}"), kind);
        let event = adam_plugin::HookEvent::new(kind, header)
            .text("tool", tool, &scrub)
            .text("call_id", call_id, &scrub)
            .text(field, &text, &scrub);
        let mut events = vec![event];
        if kind == EventKind::ToolCompleted
            && let Ok(hooked) = outcome
        {
            events.extend(self.session_event(
                ctx,
                root,
                tool,
                call_id,
                &hooked.output.content,
                &hooked.output.reported,
            ));
        }
        self.flush_events(events);
    }

    /// The session event of a session tool's answer (ADR 0050 decision 5, slice H7): what the tool
    /// told the model, read back, so an observer sees what the model saw. A refused call (an error
    /// answer) is a `tool.failed` and no session event.
    pub(super) fn session_event(
        &self,
        ctx: &Ctx,
        root: Option<RunId>,
        tool: &str,
        call_id: &str,
        content: &str,
        reported: &[RunId],
    ) -> Option<adam_plugin::HookEvent> {
        use adam_plugin::EventKind;
        let kind = match tool {
            // A start that waited (ADR 0089 slice C2) settles as a read does: with the report.
            SUBAGENT_START | SUBAGENT_READ if !reported.is_empty() => EventKind::SessionRoundEnded,
            SUBAGENT_START => EventKind::SessionStarted,
            SUBAGENT_SEND => EventKind::SessionRoundStarted,
            SUBAGENT_CLOSE => EventKind::SessionClosed,
            _ => return None,
        };
        let scrub = |s: &str| self.step_io.scrub(s);
        let header = self.event_header(ctx, root, &format!("tool:{call_id}"), kind);
        let mut event = adam_plugin::HookEvent::new(kind, header).text("call_id", call_id, &scrub);
        match kind {
            EventKind::SessionRoundEnded => {
                for run in reported {
                    event = event.text("round_run", &run.to_string(), &scrub);
                }
            }
            _ => {
                let body: Value = serde_json::from_str(content).ok()?;
                if let Some(session) = body.get("session").and_then(Value::as_str) {
                    event = event.text("session", session, &scrub);
                }
                if let Some(agent) = body.get("agent").and_then(Value::as_str) {
                    event = event.text("agent", agent, &scrub);
                }
                event = with_answer_mode(event, &body);
                if let Some(round) = body.get("round").and_then(Value::as_u64) {
                    event = event.plain("round", round);
                }
            }
        }
        Some(event)
    }

    /// `session.started` for a `subagent_start` that waits for its first report (ADR 0089 slice
    /// C2): it is said when the call parks, from the call's own arguments, since the answer that
    /// settles it is the report (`session.round.ended`), not the start.
    pub(super) fn observe_waited_start(
        &self,
        ctx: &Ctx,
        root: Option<RunId>,
        call: &ToolCall,
        session: RunId,
    ) {
        use adam_plugin::EventKind;
        if self.hooks.is_empty() {
            return;
        }
        let scrub = |s: &str| self.step_io.scrub(s);
        let kind = EventKind::SessionStarted;
        let header = self.event_header(ctx, root, &format!("tool:{}", call.id), kind);
        let mut event = adam_plugin::HookEvent::new(kind, header)
            .text("call_id", &call.id, &scrub)
            .text("session", &session.to_string(), &scrub);
        let agent = call.arguments.get("agent").and_then(Value::as_str);
        if let Some(agent) = agent {
            event = event.text("agent", agent, &scrub);
        }
        // The call parked, so it was admitted: the mode it names is the session's, and a call
        // that names none has its subagent's default (ADR 0089 slice C3).
        let mode = match crate::sessions::mode_arg(&call.arguments) {
            Ok(Some(asked)) => asked.mode,
            Ok(None) | Err(_) => self
                .session_default_modes
                .iter()
                .find(|(name, _)| Some(name.as_str()) == agent)
                .map(|(_, mode)| *mode)
                .unwrap_or_default(),
        };
        event = with_mode(event, mode).plain("wait", true);
        self.flush_events(vec![event]);
    }

    /// `child.started` or `child.ended`, for the one-shot child run a tool waits for.
    pub(super) fn observe_child(
        &self,
        ctx: &Ctx,
        root: Option<RunId>,
        kind: adam_plugin::EventKind,
        (tool, call_id): (&str, &str),
        (child, status): (RunId, Option<StepState>),
    ) {
        if self.hooks.is_empty() {
            return;
        }
        let scrub = |s: &str| self.step_io.scrub(s);
        let header = self.event_header(ctx, root, &format!("tool:{call_id}"), kind);
        let mut event = adam_plugin::HookEvent::new(kind, header)
            .text("tool", tool, &scrub)
            .text("call_id", call_id, &scrub)
            .text("child_run", &child.to_string(), &scrub);
        if let Some(status) = status {
            let word = if status == StepState::Completed {
                "done"
            } else {
                "failed"
            };
            event = event.text("status", word, &scrub);
        }
        self.flush_events(vec![event]);
    }

    /// `approval.asked` or `approval.answered` (ADR 0050, decision 5, slice H8) for the call
    /// `call_id` of `tool`, keyed under `step`: the asking call's step for the ask (so a replay of the
    /// transition that parked tells it again with the same key), and the id of the message that
    /// answered for the answer. `more` adds the event's own fields.
    pub(super) fn observe_approval(
        &self,
        ctx: &Ctx,
        root: Option<RunId>,
        kind: adam_plugin::EventKind,
        step: &str,
        (tool, call_id): (&str, &str),
        more: impl FnOnce(adam_plugin::HookEvent, &dyn Fn(&str) -> String) -> adam_plugin::HookEvent,
    ) {
        if self.hooks.is_empty() {
            return;
        }
        let scrub = |s: &str| self.step_io.scrub(s);
        let header = self.event_header(ctx, root, step, kind);
        let event = adam_plugin::HookEvent::new(kind, header)
            .text("tool", tool, &scrub)
            .text("call_id", call_id, &scrub);
        self.flush_events(vec![more(event, &scrub)]);
    }

    /// The note the listing that offered tool `name` made about it, if the tool is a source's (the
    /// agent's own tools win a name clash) and the listing said something.
    pub(super) fn source_note<'n>(
        &self,
        notes: &'n [ToolNote],
        name: &str,
    ) -> Option<&'n ToolNote> {
        if self.tool(name).is_some() {
            return None;
        }
        notes.iter().find(|n| n.tool == name)
    }

    /// The context a tool sees for the call `call_id`, made from this transition's `Ctx` and the
    /// run's inbound `context`.
    pub(super) fn tool_ctx(
        &self,
        ctx: &CtxFacts,
        context: Option<&Arc<Map<String, Value>>>,
        (root_run, root_step, plan, model_run, workspace_run, prompt_statement): RootFacts<'_>,
        notes: &[ToolNote],
        call_id: &str,
        tool: &str,
    ) -> ToolCtx {
        ToolCtx::new(
            ctx.conversation_id.clone(),
            ctx.attempt,
            call_id.to_owned(),
            tool.to_owned(),
            ctx.emitter.clone(),
            ctx.cancel.clone(),
            Arc::clone(&self.extensions),
            Some(ctx.child_starter.clone()),
            context.cloned().unwrap_or_default(),
            root_run,
            root_step.map(str::to_owned),
            self.style_of(tool, notes)
                .event(tool, call_id, StepState::Running),
        )
        .with_model_run(model_run.or(root_run).unwrap_or(ctx.run))
        .with_workspace_run(workspace_run.or(root_run).unwrap_or(ctx.run))
        .with_plan(plan.cloned())
        .with_prompt_statement(prompt_statement.cloned())
    }

    /// How a call of the tool `name` is drawn as a step: the tool's own [`Tool::step_style`]; for a
    /// source's tool, the default with the label its listing gave (`notes`, [`ToolNote::label`]); for
    /// a name nobody has, the default.
    pub(super) fn style_of(&self, name: &str, notes: &[ToolNote]) -> StepStyle {
        match self.tool(name) {
            Some(tool) => tool.step_style(),
            None => match self
                .source_note(notes, name)
                .and_then(|n| n.label.as_deref())
            {
                Some(label) => StepStyle::default().with_label(label),
                None => StepStyle::default(),
            },
        }
    }

    /// The report that the call `call_id` of the tool `tool` is in `state`.
    pub(super) fn step_event(
        &self,
        tool: &str,
        call_id: &str,
        state: StepState,
        notes: &[ToolNote],
    ) -> RunEvent {
        RunEvent::Step(self.style_of(tool, notes).event(tool, call_id, state))
    }

    /// The report that ends the step of the call `call_id` of the tool `tool` in `state`, with what
    /// the call answered: `result` is the text of the answer and whether it is an error. The
    /// agent's [`StepIo`] scrubs and cuts it (or leaves it out).
    pub(super) fn step_end(
        &self,
        tool: &str,
        call_id: &str,
        state: StepState,
        result: Option<(&str, bool)>,
        notes: &[ToolNote],
    ) -> RunEvent {
        let mut step = self.style_of(tool, notes).event(tool, call_id, state);
        if let Some((text, error)) = result
            && let Some(output) = self.step_io.output(text, error)
        {
            step = step.with_output(output);
        }
        RunEvent::Step(step)
    }

    /// The report that ends the step of the call `call_id` of the tool `tool` in `state`, with the
    /// result `state` has recorded for that call, when it has one (the answer of the person, a child
    /// run's outcome, a remote task's).
    pub(super) fn step_end_with_result(
        &self,
        conversation: &Conversation,
        tool: &str,
        call_id: &str,
        state: StepState,
    ) -> RunEvent {
        let result = conversation.messages.iter().rev().find_map(|m| match m {
            Message::Tool {
                call_id: id,
                content,
                is_error,
                ..
            } if id == call_id => Some((content.as_str(), *is_error)),
            _ => None,
        });
        self.step_end(tool, call_id, state, result, &conversation.source_notes)
    }

    /// Why a run that reached `limit` fails when its closing turn says nothing.
    pub(super) fn limit_message(&self, state: &Conversation, limit: LimitKind) -> String {
        match limit {
            LimitKind::MaxToolCalls => format!(
                "tool call limit exceeded: {} calls already made (max_tool_calls = {})",
                state.tool_calls,
                self.limits_of(state).max_tool_calls
            ),
            LimitKind::MaxTurns => format!(
                "turn limit exceeded: the model was called {} times (max_turns = {})",
                state.turns,
                self.limits_of(state).max_turns
            ),
            LimitKind::RepeatedCall => "the same tool call was repeated with the same result \
                 and the run was stopped (doom_loop)"
                .to_owned(),
            LimitKind::TokenBudget => match self.token_budget_of(state) {
                Some(budget) => format!(
                    "token budget reached: the session has spent {} of its {budget} tokens",
                    state.spent
                ),
                None => format!(
                    "token budget reached: the session has spent {} tokens",
                    state.spent
                ),
            },
        }
    }

    /// What the model is told when it calls a tool nobody has.
    pub(super) fn unknown_tool(&self, name: &str) -> String {
        let known: Vec<&str> = self.specs.iter().map(|s| s.name.as_str()).collect();
        format!(
            "unknown tool `{name}`; available tools: {}",
            if known.is_empty() {
                "none".to_owned()
            } else {
                known.join(", ")
            }
        )
    }

    /// Where the remote task a run waits for stands. `Ok(None)`: still going, park again.
    /// `Ok(Some(outcome))`: the call is answered (the result is in the state) and `outcome` is the
    /// state the end of the call's step carries.
    ///
    /// The look is one journaled step (`poll:<call id>`), so a replay of this transition sees what
    /// the first run saw. When the wait has a deadline the clock is read through the journal too
    /// (`ctx.now`): a replay must take the same branch, or the steps after it would not line up.
    pub(super) async fn poll_remote(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        wait: &PendingRemote,
        context: Option<&Arc<Map<String, Value>>>,
    ) -> Result<Option<StepState>, AgentError> {
        let owed = |state: &mut Conversation, message: Message| {
            Arc::make_mut(&mut state.messages).push(message);
            if state
                .pending_calls
                .first()
                .is_some_and(|c| c.id == wait.call_id)
            {
                state.pending_calls.remove(0);
            }
            state.pending_wait = None;
        };
        if let Some(deadline) = wait.deadline
            && ctx.now_journaled().await? >= deadline
        {
            owed(
                state,
                Message::tool_error(
                    wait.call_id.clone(),
                    "the remote task did not finish in the time allowed; it may still be \
                     running there, and its result is lost to this call",
                ),
            );
            return Ok(Some(StepState::Failed));
        }
        let Some(tool) = self.tool(&wait.tool).cloned() else {
            owed(
                state,
                Message::tool_error(
                    wait.call_id.clone(),
                    format!("the tool `{}` that started this task is gone", wait.tool),
                ),
            );
            return Ok(Some(StepState::Failed));
        };
        let tool_ctx = self
            .tool_ctx(
                &CtxFacts::of(ctx),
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
                &wait.call_id,
                &wait.tool,
            )
            .with_task(state.task().map(Arc::from))
            .with_session(state.session.clone().map(Arc::new))
            .with_loaded(Arc::from(state.loaded.clone()))
            .with_removed_tools(Arc::from(state.removed_tools.clone()))
            .with_files_left(
                (MAX_RUN_FILE_BYTES as u64).saturating_sub(files_kept(&state.artifacts)),
            )
            .with_kept(
                MAX_RUN_KEPT_BYTES.saturating_sub(state.kept_bytes()),
                Arc::clone(&state.kept_outputs),
            );
        let task = wait.task.clone();
        let polled: Result<RemotePoll, ToolError> = ctx
            .step(&format!("poll:{}", wait.call_id), move || async move {
                tool.poll_remote(&tool_ctx, &task).await
            })
            .await?;
        match polled {
            Ok(RemotePoll::Working) => Ok(None),
            Ok(RemotePoll::Ready(mut output)) => {
                let reported = if output.is_error {
                    Vec::new()
                } else {
                    std::mem::take(&mut output.reported)
                };
                if output.pinned && !output.is_error {
                    state.pinned_calls.push(wait.call_id.clone());
                }
                if !reported.is_empty() {
                    // A wait that settles here is the same read as one answered at once: the same
                    // event, under the same key.
                    let root = state.root_run;
                    let event = self.session_event(
                        ctx,
                        root,
                        &wait.tool,
                        &wait.call_id,
                        &output.content,
                        &reported,
                    );
                    self.flush_events(event.into_iter().collect());
                    state.note_reported(&reported);
                    Self::count_rounds(ctx, state, false).await?;
                }
                let used = files_kept(&state.artifacts);
                let (message, artifacts, answer, plan, loaded, outcome, kept, kept_images) =
                    output_message(
                        ctx,
                        &wait.call_id,
                        &wait.tool,
                        self.pages(&wait.tool),
                        output,
                        used,
                    )
                    .await;
                add_artifact_refs(&mut state.artifacts, artifacts);
                state.keep_output(kept);
                state.keep_tool_images(kept_images);
                if let Some(answer) = answer {
                    state.announce(answer);
                }
                if let Some(plan) = plan {
                    state.plan = Some(*plan);
                }
                if !loaded.is_empty() {
                    state.load_groups(loaded);
                }
                owed(state, message);
                Ok(Some(outcome))
            }
            Err(error @ (ToolError::Transient(_) | ToolError::Retryable { .. })) => {
                let (reason, class) = error
                    .retry_parts()
                    .unwrap_or(("", adam_error::ErrorClass::Transient));
                Err(self.tool_retry_error(
                    &wait.tool,
                    format!(
                        "tool `{}` failed while polling its remote task: {reason}",
                        wait.tool
                    ),
                    class,
                ))
            }
            Err(ToolError::Permanent(reason)) => {
                owed(
                    state,
                    Message::tool_error(
                        wait.call_id.clone(),
                        backstop(&reason, &wait.tool, false).into_owned(),
                    ),
                );
                Ok(Some(StepState::Failed))
            }
            Err(other) => {
                owed(
                    state,
                    Message::tool_error(
                        wait.call_id.clone(),
                        format!("polling the remote task went wrong: {other}"),
                    ),
                );
                Ok(Some(StepState::Failed))
            }
        }
    }
}
