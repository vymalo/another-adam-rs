//! Methods of [`LlmAgent`]: history budget and compaction.

use super::*;

impl LlmAgent {
    /// The budget of the history, in tokens (see [`compaction::budget`]).
    pub(super) fn history_budget(&self, state: &Conversation) -> Option<usize> {
        let live = self.live_model(state);
        compaction::budget(
            compaction::effective_window(
                self.model.context_window(live.alias),
                self.session_config(state).and_then(|c| c.context_window),
                live.max_output_tokens,
            ),
            live.max_output_tokens,
            self.limits.max_history_tokens,
        )
    }

    /// Characters a request holds besides the history: the instructions and the tools.
    pub(super) fn fixed_chars(&self) -> usize {
        self.fixed_chars
    }

    /// Forget the character count of a run that ends: nothing of its history is counted again.
    pub(super) fn forget_chars(&self, run: RunId) {
        self.run_chars.with(|state| state.forget(run));
    }

    /// The estimate of the next request, in tokens.
    pub(super) fn estimated_tokens(&self, state: &Conversation) -> usize {
        compaction::estimate(
            &state.messages,
            state.last_prompt.as_ref(),
            self.fixed_chars(),
        )
    }

    /// Where a compaction of `state` would cut, if it could: fewer than two turns to drop, or
    /// [`MAX_COMPACTIONS`] already made, is none (the history is shortened instead).
    pub(super) fn cut_for(
        &self,
        state: &Conversation,
        reason: CompactionReason,
    ) -> Option<compaction::Cut> {
        if state.compactions.iter().filter(|c| !c.carried).count() >= MAX_COMPACTIONS {
            return None;
        }
        let estimate = self.estimated_tokens(state);
        let limit = match (reason, self.history_budget(state)) {
            (CompactionReason::Budget, budget) => budget.unwrap_or(estimate),
            (CompactionReason::Overflow, budget) => budget.unwrap_or(estimate).min(estimate),
            // A hook asked for one (ADR 0050, decision 11, slice H1d): within ADR 0044's bound
            // (`MAX_COMPACTIONS`, above) the bound is its only cap — a requested compaction cuts
            // even when fewer than two turns would drop.
            (CompactionReason::Requested, budget) => budget.unwrap_or(estimate),
        };
        if matches!(reason, CompactionReason::Requested) {
            return compaction::cut_point_requested(&state.messages, limit);
        }
        compaction::cut_point(&state.messages, limit)
    }

    /// Whether the committed state is due for a compaction: the estimate has reached the budget, and
    /// nothing says otherwise (a compaction at this very turn, a summary that failed a few turns ago).
    pub(super) fn compaction_due(&self, state: &Conversation) -> bool {
        let Some(budget) = self.history_budget(state) else {
            return false;
        };
        state
            .compactions
            .last()
            .is_none_or(|c| c.carried || c.turn != state.turns)
            && state
                .compact_failed
                .is_none_or(|at| state.turns >= at.saturating_add(RETRY_AFTER_TURNS))
            && self.estimated_tokens(state) >= budget
            // A compaction that leaves the request over the budget even with no summary would be
            // made again at once: the history is shortened instead.
            && self
                .cut_for(state, CompactionReason::Budget)
                .is_some_and(|cut| self.projected_tokens(state, cut.index) < budget)
    }

    /// The least the request holds after a cut at `at`: the instructions, the tools, the task and
    /// the turns that stay. The marker, whatever it holds, comes on top.
    pub(super) fn projected_tokens(&self, state: &Conversation, at: usize) -> usize {
        compaction::projected(&state.messages, at, self.fixed_chars())
    }

    /// What a model call that the provider refused for itself does. The images admitted since the last
    /// call that succeeded are recorded as lines, once, and the turn is tried again; images an earlier
    /// request carried successfully are never touched. With no such image the refusal is the failure.
    pub(super) fn refused_with_images(
        state: &mut Conversation,
        carried: &[String],
        message: &str,
    ) -> Flow {
        if state.replace_unsent_images(carried, &|image: &adam_model::ImageRef| {
            adam_runtime::SystemLine::NotShown.line(&format!(
                "{}: the model's service refused the request that carried it",
                image.label()
            ))
        }) {
            return Flow::Next;
        }
        Flow::Fail(format!("model call failed: {message}"))
    }

    /// What a model call whose prompt the provider rejected as too long does: ask for one compaction
    /// and a second try, the first time at this turn, and fail the run the second.
    pub(super) fn rejected_as_too_long(&self, state: &mut Conversation, message: &str) -> Flow {
        if state.overflow_turn == Some(state.turns) {
            let first = state
                .compactions
                .iter()
                .rev()
                .find(|c| c.reason == CompactionReason::Overflow)
                .and_then(|c| c.rejected.clone())
                .unwrap_or_default();
            return Flow::Fail(format!(
                "model call failed: context length exceeded after compacting the history: \
                 {message} (the first rejection of this turn was: {first})"
            ));
        }
        if self.cut_for(state, CompactionReason::Overflow).is_none() {
            return Flow::Fail(format!("model call failed: {message}"));
        }
        state.overflow_turn = Some(state.turns);
        state.overflow_message = Some(message.chars().take(1000).collect());
        state.compact_next = Some(CompactionReason::Overflow);
        Flow::Next
    }

    /// Compact the history of the committed `state` when it is due (or when a rejected prompt asked
    /// for it), and say whether it did: the transition then ends there, and the model is asked in the
    /// next one. Only with no call and no wait open. A summary that cannot be made leaves the history
    /// to be shortened (`false`), except after a rejection, which drops the turns without one.
    pub(super) async fn compact_if_due(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        output_id_of: &(dyn Fn(&str) -> Option<String> + Sync),
    ) -> Result<Compacted, AgentError> {
        let asked = state.compact_next.take();
        let reason = match asked {
            Some(reason) => reason,
            None => {
                if !state.pending_calls.is_empty()
                    || state.pending_wait.is_some()
                    || state.limit.is_some()
                    || !self.compaction_due(state)
                {
                    return Ok(Compacted::No);
                }
                CompactionReason::Budget
            }
        };
        let Some(cut) = self.cut_for(state, reason) else {
            return Ok(Compacted::No);
        };
        let n = state.compactions.len();
        let before_tokens = self.estimated_tokens(state);
        // One id for each attempt: a summary that failed is tried again at a later turn.
        let id = format!("compact:{n}:{}", state.turns);
        let step = |state_of: StepState| {
            StepEvent::new(&id, StepKind::Tool, "Summarise the conversation", state_of)
                .with_icon(StepIcon::Think)
        };
        ctx.emit(RunEvent::Step(step(StepState::Running))).await;

        let live = self.live_model(state);
        let live_alias = live.alias.to_owned();
        let mut request = ModelRequest::new(live_alias.clone());
        request.system = self.system_for(state.config());
        // The summary request is the request before it and one more message, so a provider's cache
        // serves it: its images are the ones the last request sent. A history that a provider
        // rejected as too long is sent shorter, with each image said in a few words.
        let image_limits = self.model.input_modalities(&live_alias).images;
        request.messages = match reason {
            CompactionReason::Budget | CompactionReason::Requested => {
                for_sending(&state.messages, image_limits.as_ref())
            }
            CompactionReason::Overflow => {
                described(&shortened_for_overflow(&state.messages[..cut.index])).into()
            }
        };
        Arc::make_mut(&mut request.messages).push(Message::user_text(&*self.compaction_prompt));
        request.tools = self.specs.clone();
        request.tool_choice = ToolChoice::None;
        request.prompt_cache_key = ctx.conversation_id().map(prompt_cache_key);
        request.run = Some(model_run(state, ctx).to_string());
        request.prompt_statement = state.prompt_statement.clone();
        request.max_output_tokens = Some(compaction::summary_output_tokens(live.max_output_tokens));
        // A summary is not a reasoning choice: it asks for no level, whatever the run or the agent
        // set (ADR 0063, decision 6).
        request.reasoning_effort = None;
        let model = self.model.clone();
        let ordered = self.max_parallel > 1;
        let sources = self.sources.clone();
        let narrowing = Arc::new(narrowing_of(state, Some(&state.context), &self.own_names()));
        let source_ctx = (!sources.is_empty()).then(|| {
            SourceCtx::new(
                ctx.run_id(),
                state.root_run.unwrap_or_else(|| ctx.run_id()),
                ctx.conversation_id().map(str::to_owned),
                Arc::new(state.context.clone()),
            )
            .with_task(state.task())
            .with_workspace_run(
                workspace_run_of(state)
                    .unwrap_or_else(|| state.root_run.unwrap_or_else(|| ctx.run_id())),
            )
            .with_loaded(Arc::from(state.loaded.clone()))
            .with_removed_tools(Arc::from(state.removed_tools.clone()))
        });
        let fixed_tools = state.fixed_tools.clone();
        let fixed_system = state.fixed_system.clone();
        let added_before = state.added_tools();
        let extend = additions_extend_array(self.model.wire(), self.model.profile(&live_alias));
        let run = ctx.run_id();
        let cancel = ctx.cancel_token();
        let at = cut.index;
        let named: Vec<adam_model::ImageRef> = request
            .messages
            .iter()
            .flat_map(Message::images)
            .cloned()
            .collect();
        let images_store = self.extensions.get::<ImageStore>().map(|s| (*s).clone());
        let images_scope = image_scope(
            ctx.conversation_id(),
            &state.root_run.unwrap_or_else(|| ctx.run_id()).to_string(),
        );
        let images_state = Arc::clone(&state.images);
        let images_cache = Arc::clone(&self.images_cache);
        let hooks = &self.hooks;
        let recorded: Result<Summarised, ModelFailure> = ctx
            .step(&id, move || async move {
                if !named.is_empty() {
                    request.image_data = image_data(
                        named.iter().collect(),
                        images_store.as_ref(),
                        &images_scope,
                        &images_state,
                        &images_cache,
                    )
                    .await;
                }
                let Sourced { words, .. } = apply_sources(
                    &sources,
                    source_ctx.as_ref(),
                    &narrowing,
                    &mut request,
                    ordered,
                )
                .await;
                // The summary request is the request before it and one message more: the run's
                // own prompt, whose later words are in the history it carries (slice W3b). A run
                // that never fixed one (a journal from before it) is asked with what the sources
                // say now.
                match &fixed_system {
                    Some(fixed) if fixed.is_of(request.system.as_deref()) => {
                        request.system = fixed.sent();
                    }
                    _ => {
                        request.system =
                            FixedSystem::first(request.system.as_deref(), words).sent();
                    }
                }
                // The summary request is the request before it and one message more: the run's
                // own array, whatever the sources offer now (ADR 0097). A run that never fixed
                // one (a journal from before it) is asked with what the sources offer.
                if !fixed_tools.is_empty() {
                    request.tools = sent_array(&fixed_tools, &added_before, extend);
                }
                // The compaction hooks (ADR 0050, slice H9) run here, inside the journaled step:
                // a replay of a recorded summary asks none. A hook may add context to the request
                // or veto the summary, and the history is shortened instead; it never writes the
                // summary itself. An action is a decision: the summary goes on as asked, and the
                // action is recorded in the step (slice H1d) so the loop performs it as its own
                // step after this one.
                let mut step_action: Option<adam_plugin::HookAction> = None;
                if !hooks.is_empty() {
                    let mut context = String::new();
                    match hooks.compaction_before(&mut HookedCompaction {
                        context: &mut context,
                    }) {
                        Ok(Decision::Continue) => {}
                        Ok(Decision::Act(action)) => {
                            step_action = Some(action);
                        }
                        Ok(Decision::Deny(reason)) => {
                            return Ok(Summarised {
                                summary: None,
                                cut: at,
                                usage: adam_model::Usage::default(),
                                call: compaction_call_id(run, n),
                                vetoed: Some(reason),
                                action: step_action,
                            });
                        }
                        Ok(Decision::Stop(reason)) => {
                            return Err(ModelFailure::by_hook(
                                format!("stopped by a plugin: {reason}"),
                                false,
                            ));
                        }
                        Ok(Decision::Ask(_)) => {
                            return Err(ModelFailure::by_hook(
                                "a hook may only continue, deny or stop at compaction.before"
                                    .to_owned(),
                                false,
                            ));
                        }
                        Err(error) => {
                            return Err(ModelFailure::by_hook(
                                format!("the hook `{}` failed: {}", error.plugin, error.reason),
                                error.is_retryable(),
                            ));
                        }
                    }
                    if !context.is_empty() {
                        Arc::make_mut(&mut request.messages).push(Message::user_text(context));
                    }
                    // The summary is a model call too: `model.request` sees it, and knows which
                    // kind it is (ADR 0050, slice H9).
                    let mut temperature = request.temperature;
                    let mut top_p = request.top_p;
                    let mut headers = request.headers.clone();
                    let mut extra_body = request.extra_body.clone();
                    let mut max_output_tokens = request.max_output_tokens;
                    let mut metadata = request.metadata.clone();
                    match hooks.model_request(&mut HookedModelRequest {
                        kind: ModelCallKind::Compaction,
                        temperature: &mut temperature,
                        top_p: &mut top_p,
                        headers: &mut headers,
                        extra_body: &mut extra_body,
                        max_output_tokens: &mut max_output_tokens,
                        metadata: &mut metadata,
                    }) {
                        Ok(Decision::Continue) => {
                            apply_hooked(
                                &mut request,
                                temperature,
                                top_p,
                                headers,
                                extra_body,
                                max_output_tokens,
                                metadata,
                            )?;
                        }
                        Ok(Decision::Act(action)) => {
                            step_action = Some(action);
                            apply_hooked(
                                &mut request,
                                temperature,
                                top_p,
                                headers,
                                extra_body,
                                max_output_tokens,
                                metadata,
                            )?;
                        }
                        Ok(Decision::Stop(reason)) => {
                            return Err(ModelFailure::by_hook(
                                format!("stopped by a plugin: {reason}"),
                                false,
                            ));
                        }
                        Ok(Decision::Deny(_) | Decision::Ask(_)) => {
                            return Err(ModelFailure::by_hook(
                                "a hook may only continue or stop at model.request".to_owned(),
                                false,
                            ));
                        }
                        Err(error) => {
                            return Err(ModelFailure::by_hook(
                                format!("the hook `{}` failed: {}", error.plugin, error.reason),
                                error.is_retryable(),
                            ));
                        }
                    }
                }
                let span = model_span(&request.model, true);
                let alias = request.model.clone();
                let started = std::time::Instant::now();
                let answer = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(ModelFailure::cancelled()),
                    answer = model.complete(request).instrument(span.clone()) => answer.map_err(ModelFailure::from)?,
                };
                span.record("input_tokens", answer.usage.input_tokens);
                span.record("output_tokens", answer.usage.output_tokens);
                crate::metrics::record_model_call(
                    &opentelemetry::global::meter(crate::metrics::SCOPE),
                    &alias,
                    answer.usage.input_tokens,
                    answer.usage.output_tokens,
                    started.elapsed(),
                );
                let text = answer.message.text();
                Ok(Summarised {
                    summary: (!text.trim().is_empty()).then_some(text),
                    cut: at,
                    usage: answer.usage.accounted(),
                    call: compaction_call_id(run, n),
                    vetoed: None,
                    action: step_action,
                })
            })
            .await?;
        // A 402 is the person's usage limit reached: the summary is asked of the fallback once, as
        // for a turn, and parks only when no model is left (ADR 0064, amended 2026-11-25).
        if let Err(f) = &recorded
            && let Some(flow) = self.switched_on_limit(ctx, state, f).await?
        {
            state.compact_next = asked;
            return Ok(Compacted::Parked(flow));
        }
        // A refusal that parks the run parks it here too (ADR 0067): the summary is asked for again
        // when the run wakes, from the history as it is.
        if let Err(f) = &recorded
            && let Some(flow) = self.parked_on_model(ctx, state, f).await?
        {
            state.compact_next = asked;
            if let Some(wait) = &state.model_wait {
                let reason = wait.reason.clone();
                ctx.emit(RunEvent::Step(step(StepState::Waiting).with_detail(reason)))
                    .await;
            }
            return Ok(Compacted::Parked(flow));
        }
        // A summary the endpoint refuses as locked switches the run as a turn does: the summary is
        // asked for again of the fallback in the next transition, from the history as it is.
        if let Err(f) = &recorded
            && let Some(locked) = &f.locked
        {
            let flow = self.switched_on_lock(ctx, state, locked, &f.message).await;
            if matches!(flow, Flow::Next) {
                state.compact_next = asked;
            }
            ctx.emit(RunEvent::Step(
                step(StepState::Failed).with_detail(format!("the model `{locked}` is not allowed")),
            ))
            .await;
            return Ok(Compacted::Parked(flow));
        }
        if !matches!(&recorded, Err(f) if f.retryable) {
            state.model_wait = None;
        }
        let (summary, cut_at, rejected) = match recorded {
            // A compaction hook vetoed the summary: the history is shortened instead (ADR 0050,
            // slice H9), as when no summary can be made, and the reason is what the step says.
            Ok(Summarised {
                vetoed: Some(reason),
                ..
            }) => {
                tracing::warn!(run = %run, "a compaction hook vetoed the summary: the history is shortened instead");
                state.compact_failed = Some(state.turns);
                ctx.emit(RunEvent::Step(step(StepState::Failed).with_detail(format!(
                    "no summary could be made (vetoed by a plugin: {reason}); the history is shortened instead"
                ))))
                .await;
                return Ok(Compacted::No);
            }
            Ok(done) => {
                // The call was made and counts, whatever its summary is worth. A summary is a
                // model call of the round: its tokens count toward the session's spend too.
                self.report_usage(
                    ctx,
                    state,
                    done.call.clone(),
                    &live_alias,
                    done.usage.clone(),
                    (None, None, None),
                )
                .await;
                Self::count_tokens(state, done.usage.clone());
                state
                    .usage_totals
                    .add(self.model.provider(), &live_alias, done.usage.clone());
                (done.summary, done.cut, state.overflow_message.take())
            }
            Err(f) if f.retryable => {
                let error = tool_transient(
                    format!("summary call failed: {}", f.message),
                    f.retry_class(),
                    None,
                );
                return Err(match f.retry_after_ms {
                    Some(ms) => error.with_retry_after(Duration::from_millis(ms)),
                    None => error,
                });
            }
            // The summary could not be made. A prompt that was rejected still has to shrink, so its
            // turns go without one when the summary request was itself too long; a history that only
            // neared its budget is shortened instead, and this is not tried again for a few turns.
            Err(f) if reason == CompactionReason::Overflow && f.context_length => {
                (None, cut.index, state.overflow_message.take())
            }
            // Any other failure would fail the next call too, with the history gone: the run fails
            // with the summary call's own class and message instead.
            Err(f) if reason == CompactionReason::Overflow => {
                let message = format!(
                    "model call failed: the summary after a prompt rejected as too long failed \
                     ({}): {}",
                    f.class.as_deref().unwrap_or("unclassified"),
                    f.message
                );
                ctx.emit(RunEvent::Step(
                    step(StepState::Failed).with_detail(message.clone()),
                ))
                .await;
                return Err(AgentError::permanent(message));
            }
            Err(f) => {
                tracing::warn!(run = %run, "the summary call failed: the history is shortened instead");
                state.compact_failed = Some(state.turns);
                ctx.emit(RunEvent::Step(step(StepState::Failed).with_detail(
                    format!(
                        "no summary could be made ({}); the history is shortened instead",
                        f.message
                    ),
                )))
                .await;
                return Ok(Compacted::No);
            }
        };
        // The recorded cut is the one to apply; it must still be a turn start of this history.
        let valid = cut_at >= 1
            && cut_at < state.messages.len()
            && matches!(state.messages[cut_at], Message::Assistant { .. });
        if !valid {
            state.compact_failed = Some(state.turns);
            return Ok(Compacted::No);
        }
        compaction::apply(
            state,
            cut_at,
            summary.as_deref(),
            reason,
            rejected,
            output_id_of,
        );
        // The images of the turns that were summarised away are not kept for anything any more.
        state.drop_unnamed_images();
        let dropped = state.compactions.last().map_or(0, |c| c.dropped_turns);
        ctx.emit(RunEvent::Step(step(StepState::Completed).with_detail(
            format!(
                "Summarised {dropped} earlier turns (the history was about {before_tokens} tokens)"
            ),
        )))
        .await;
        Ok(Compacted::Made)
    }
}
