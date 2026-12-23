//! Methods of [`LlmAgent`]: reports.

use super::*;

impl LlmAgent {
    /// Report a completed model call of this run (`usage/v1`): as an event of the **root** run, the
    /// task's, with the root's step this run works under when it is a child, so the task's client
    /// counts a subagent's tokens apart. The model is the alias the request named, the provider and
    /// the context window what the model client says of it.
    pub(super) async fn report_usage(
        &self,
        ctx: &Ctx,
        state: &Conversation,
        call: String,
        alias: &str,
        usage: adam_model::Usage,
        (effort, urgency, response_id): (
            Option<ReasoningEffort>,
            Option<CallUrgency>,
            Option<String>,
        ),
    ) {
        let mut event = UsageEvent::new(call, alias, usage);
        if let Some(id) = response_id {
            event = event.with_response_id(id);
        }
        if let Some(urgency) = urgency {
            event = event.with_urgency(urgency);
        }
        if let Some(level) = effort {
            event = event.with_effort(level);
        }
        if let Some(provider) = self.model.provider() {
            event = event.with_provider(provider);
        }
        if let Some(window) = self.model.context_window(alias) {
            event = event.with_context_window(window);
        }
        if let Some(step) = &state.root_step {
            event = event.under(step);
        }
        let root = state.root_run.unwrap_or_else(|| ctx.run_id());
        ctx.emitter().emit_for(root, RunEvent::Usage(event)).await;
    }

    /// Count the model calls of the child run `child`, which has just answered, in this run's
    /// totals: the totals its state keeps (`usage_totals`, its own children's included), and the
    /// sandbox usage its state keeps (`sandbox_usage`, likewise), and what it still owes of its own
    /// helpers when it ended without counting them ([`ChildStarter::owed_usage`]). A child whose
    /// state says none (another kind of agent, or one purged) adds nothing.
    ///
    /// A live read, not a journaled step, as the read of the child's state is: a journal written
    /// before owed helpers were counted keeps its step list.
    ///
    /// [`ChildStarter::owed_usage`]: adam_runtime::ChildStarter::owed_usage
    pub(super) async fn count_child(
        ctx: &Ctx,
        state: &mut Conversation,
        child: RunId,
    ) -> Result<(), AgentError> {
        let Some(child_state) = ctx.child_state(child).await? else {
            return Ok(());
        };
        let (totals, sandbox) = Self::counted_of(&ctx.child_starter(), child, &child_state)
            .await
            .map_err(|why| {
                AgentError::transient(format!(
                    "reading a helper to count its tokens failed: {why}"
                ))
            })?;
        if let Some(totals) = totals {
            state.usage_totals.merge(&totals);
        }
        // The child's commands ran in the root run's sandbox: they are the task's.
        if let Some(sandbox) = sandbox {
            state.sandbox_usage.merge(&sandbox);
        }
        Ok(())
    }

    /// What the helper `run`, whose state is `state`, adds to its parent's totals: its own, and
    /// what it still owes of its own helpers. `Err` says why one of those could not be read, when
    /// trying again may read it.
    async fn counted_of(
        starter: &ChildStarter,
        run: RunId,
        state: &Value,
    ) -> Result<(Option<UsageTotals>, Option<SandboxUsage>), String> {
        let mut totals = state
            .get("usage_totals")
            .cloned()
            .and_then(|totals| serde_json::from_value::<UsageTotals>(totals).ok());
        let mut sandbox = state
            .get("sandbox_usage")
            .cloned()
            .and_then(|usage| serde_json::from_value::<SandboxUsage>(usage).ok());
        let owed = starter.owed_usage(run, state).await;
        if let Some(error) = owed.unread.filter(Classify::is_retryable) {
            return Err(report(&error));
        }
        if !owed.totals.is_empty() {
            totals
                .get_or_insert_with(UsageTotals::default)
                .merge(&owed.totals);
        }
        if owed.sandbox != SandboxUsage::default() {
            sandbox
                .get_or_insert_with(SandboxUsage::default)
                .merge(&owed.sandbox);
        }
        Ok((totals, sandbox))
    }

    /// What the model call needs to be told the reports of ended rounds, if this agent has session
    /// tools to read them with.
    pub(super) fn report_plan(
        &self,
        ctx: &CtxFacts,
        state: &Conversation,
        context: Option<&Arc<Map<String, Value>>>,
    ) -> Option<ReportPlan> {
        if self.session_agents.is_empty() {
            return None;
        }
        let tool = self.tool(SUBAGENT_READ)?.clone();
        let tool_ctx = self
            .tool_ctx(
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
                "report",
                SUBAGENT_READ,
            )
            .with_task(state.task().map(Arc::from))
            .with_session(state.session.clone().map(Arc::new))
            .with_loaded(Arc::from(state.loaded.clone()))
            .with_removed_tools(Arc::from(state.removed_tools.clone()));
        let in_history = state
            .messages
            .iter()
            .flat_map(|m| m.tool_calls())
            .filter(|c| c.name == SUBAGENT_READ && c.id.starts_with("report_"))
            .map(|c| c.id.clone())
            .collect();
        Some(ReportPlan {
            paged: tool.paged(),
            tool,
            tool_ctx,
            starter: ctx.child_starter.clone(),
            me: ctx.run,
            agents: Arc::clone(&self.session_agents),
            reported: state.reported_rounds.clone(),
            in_history,
            since: state.chain_started,
        })
    }

    /// Put the reports a model call was given into the history, in front of the answer: the call
    /// and result of each read, as a request carried them, said as steps. The model has been told
    /// them, so they are not told again, and the tokens of their rounds are counted as a read
    /// counts them. Returns how many messages it added.
    pub(super) async fn told(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        reports: &[RoundReport],
        append: bool,
    ) -> Result<usize, AgentError> {
        if reports.is_empty() {
            return Ok(0);
        }
        // The tokens of the rounds are counted whether or not the history takes the reports, so
        // that the steps of a replay are the steps of the first try.
        Self::count_rounds(ctx, state, false).await?;
        if !append {
            // Left for the next call, which finds them again: its listing stays on.
            state.sessions_open = true;
            return Ok(0);
        }
        let messages = report_messages(reports, self.pages(SUBAGENT_READ));
        let added = messages.len();
        for report in reports {
            let id = report_call_id(report.round);
            ctx.emit(self.step_event(SUBAGENT_READ, &id, StepState::Running, &[]))
                .await;
            let content = backstop(
                &report.output.content,
                SUBAGENT_READ,
                self.pages(SUBAGENT_READ),
            );
            ctx.emit(self.step_end(
                SUBAGENT_READ,
                &id,
                StepState::Completed,
                Some((&content, false)),
                &[],
            ))
            .await;
        }
        Arc::make_mut(&mut state.messages).extend(messages);
        let rounds: Vec<RunId> = reports.iter().map(|r| r.round).collect();
        state.note_reported(&rounds);
        Ok(added)
    }

    /// The session, if any, that this run started in this task and whose round still works, or
    /// whose round ended and was not reported (a round a person started included), read
    /// from the store in a journaled step so that a replay and a takeover decide the same: the
    /// model has answered, and the run may not end while this one works, nor before its report
    /// is read. `None` for an agent that has no session tools. A failure to list is a retry when the store says so, and no wait
    /// otherwise.
    pub(super) async fn session_to_wait_for(
        &self,
        ctx: &mut Ctx,
        state: &Conversation,
        turn: u32,
    ) -> Result<Option<RunId>, AgentError> {
        if self.session_agents.is_empty() || self.tool(SUBAGENT_READ).is_none() {
            return Ok(None);
        }
        // A round this run started is the result of a call to one of these two, so a history
        // without such a call has nothing to wait for and the store is not asked: a run that never
        // uses sessions journals what it always did. A listing that saw a session open
        // ([`Conversation::sessions_open`]) is a reason to ask too: a round may end that a person
        // started.
        if !has_started_session(state) && !state.sessions_open {
            return Ok(None);
        }
        let starter = ctx.child_starter();
        let me = ctx.run_id();
        let agents = self.session_agents.clone();
        let reports = self.session_reports;
        let reported = state.reported_rounds.clone();
        let since = state.chain_started;
        let in_history: HashSet<String> = state
            .messages
            .iter()
            .flat_map(|m| m.tool_calls())
            .filter(|c| c.name == SUBAGENT_READ && c.id.starts_with("report_"))
            .map(|c| c.id.clone())
            .collect();
        let found: Result<Option<RunId>, (bool, String)> = ctx
            .step(&format!("sessions:{turn}"), move || async move {
                let names: Vec<&str> = agents.iter().map(String::as_str).collect();
                let list = starter
                    .sessions(&names, 0, MAX_SESSION_PAGE)
                    .await
                    .map_err(|e| (e.is_retryable(), report(&e)))?;
                Ok(list
                    .sessions
                    .into_iter()
                    .find(|s| {
                        (does_work(s) && s.started_by == Some(me))
                            || (reports
                                && is_due(
                                    s,
                                    &DueFacts {
                                        me,
                                        reported: &reported,
                                        in_history: &in_history,
                                        since,
                                    },
                                ))
                    })
                    .map(|s| s.id))
            })
            .await?;
        match found {
            Ok(session) => Ok(session),
            Err((true, why)) => Err(AgentError::transient(format!(
                "listing the sessions failed: {why}"
            ))),
            Err((false, why)) => Err(AgentError::transient(format!(
                "listing the sessions failed: {why}"
            ))),
        }
    }

    /// The `run.ending` point (ADR 0050, decision 10): the run would end with `text`. The hooks are
    /// asked in the journaled step `end:<turn>`, so a replay asks none. Returns whether a hook kept
    /// the run going: the reason is then in the history as a message of the plugin's, and the loop
    /// asks the model again. No hook set takes no step.
    pub(super) async fn run_ending(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        text: &str,
    ) -> Result<bool, AgentError> {
        if self.hooks.is_empty() {
            return Ok(false);
        }
        let hooks = Arc::clone(&self.hooks);
        let owned = text.to_owned();
        let (continuations, cap) = (state.end_continuations, self.max_run_continuations);
        let decided: Result<EndDecision, String> = ctx
            .step(&format!("end:{}", state.turns), move || async move {
                ask_end(&hooks, &owned, continuations, cap)
            })
            .await?;
        let decision = decided.map_err(|why| {
            AgentError::transient(format!("a run.ending hook could not decide: {why}"))
        })?;
        if decision.verdict != "continue" {
            return Ok(false);
        }
        let plugin = decision.plugin.as_deref().unwrap_or("plugin");
        let reason = decision.reason.as_deref().unwrap_or("");
        state.end_continuations += 1;
        state.announced = None;
        state.announced_final = false;
        Arc::make_mut(&mut state.messages).push(Message::user_text(format!(
            "[A plugin ({plugin}) asked the run to go on instead of ending, not the person: {reason}]"
        )));
        Ok(true)
    }

    /// The run is about to end: a round it started or sent to that still works is cancelled (the
    /// turn-end wait could not wait for it: a limit, the last turn), so that a done run never leaves
    /// a round working with nobody to read it. A kept-open session goes idle, another closes; the
    /// answer says so. A listing that fails fails the try.
    pub(super) async fn end_sessions(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        output: &mut Value,
    ) -> Result<(), AgentError> {
        if self.session_agents.is_empty() || !has_started_session(state) {
            return Ok(());
        }
        let starter = ctx.child_starter();
        let me = ctx.run_id();
        let agents = self.session_agents.clone();
        let cancelled: Result<usize, String> = ctx
            .step(
                &format!("sessions_end:{}", state.turns),
                move || async move {
                    let names: Vec<&str> = agents.iter().map(String::as_str).collect();
                    let list = starter
                        .sessions(&names, 0, MAX_SESSION_PAGE)
                        .await
                        .map_err(|e| report(&e))?;
                    let mut n = 0;
                    for s in list
                        .sessions
                        .iter()
                        .filter(|s| does_work(s) && s.started_by == Some(me))
                    {
                        starter
                            .cancel_listed(s, "the run that started it ended")
                            .await
                            .map_err(|e| report(&e))?;
                        n += 1;
                    }
                    Ok(n)
                },
            )
            .await?;
        match cancelled {
            Ok(0) => {}
            Ok(n) => {
                let note = format!(
                    "(The run ended while {n} subagent round(s) it started were still working: they were cancelled.)"
                );
                if let Some(Value::String(text)) = output.get_mut("text") {
                    text.push_str("\n\n");
                    text.push_str(&note);
                }
            }
            Err(why) => {
                return Err(AgentError::transient(format!(
                    "ending the sessions failed: {why}"
                )));
            }
        }
        // Every round this run started is in its totals before it ends, read or not.
        Self::count_rounds(ctx, state, true).await
    }

    /// Count the tokens of the rounds this run started ([`Conversation::rounds_started`]) that have
    /// ended, each once. The read of a round is the journaled step `usage:<call id>`, named by the
    /// call and not by the round's run id, so a replay (of this run, or of a copy of its journal)
    /// counts what the first try counted. A round that works is left owed, unless `ending` (the run
    /// is over: a round the cancel could not stop is given up). A store error on the read is
    /// retried, never swallowed; a round that cannot be read for another reason is warned about and
    /// given up.
    pub(super) async fn count_rounds(
        ctx: &mut Ctx,
        state: &mut Conversation,
        ending: bool,
    ) -> Result<(), AgentError> {
        let me = ctx.run_id();
        for call in state.rounds_started.clone() {
            let round = child_run_id(me, &call);
            let starter = ctx.child_starter();
            let read: Result<RoundUsage, (bool, String)> = ctx
                .step(&format!("usage:{call}"), move || async move {
                    match starter.round_record(round).await {
                        Ok(None) => Ok(RoundUsage::Gone),
                        Ok(Some((status, _))) if !status.is_terminal() => Ok(RoundUsage::Working),
                        Ok(Some((_, child_state))) => {
                            match Self::counted_of(&starter, round, &child_state).await {
                                Ok((totals, sandbox)) => {
                                    Ok(RoundUsage::Counted { totals, sandbox })
                                }
                                Err(why) => Err((true, why)),
                            }
                        }
                        Err(e) => Err((e.is_retryable(), report(&e))),
                    }
                })
                .await?;
            match read {
                Ok(RoundUsage::Working) if !ending => continue,
                Ok(RoundUsage::Working | RoundUsage::Gone) => {}
                Ok(RoundUsage::Counted { totals, sandbox }) => {
                    if let Some(totals) = totals {
                        state.usage_totals.merge(&totals);
                    }
                    if let Some(sandbox) = sandbox {
                        state.sandbox_usage.merge(&sandbox);
                    }
                }
                Err((true, why)) => {
                    return Err(AgentError::transient(format!(
                        "reading a round to count its tokens failed: {why}"
                    )));
                }
                Err((false, why)) => {
                    tracing::warn!(%round, error = %why, "a round's tokens cannot be counted");
                }
            }
            state.rounds_started.retain(|c| *c != call);
        }
        Ok(())
    }
}
