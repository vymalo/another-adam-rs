//! Methods of [`LlmAgent`]: model turn.

use super::*;

impl LlmAgent {
    /// [`LlmAgent::model_turn`] on the heap. A debug build gives an `await` of an `async fn` a stack
    /// slot of the callee's whole future in the caller's frame, and the callers nest: a plain
    /// round's chain reached 1.5 MiB of the 2 MiB of a worker thread before it called the model.
    /// Building the future here keeps it out of the caller's frame, which holds a pointer.
    pub(super) fn model_turn_boxed<'s, 'c>(
        &'s self,
        ctx: &'c mut Ctx,
        state: &'c mut Conversation,
        context: Option<&'c Arc<Map<String, Value>>>,
    ) -> BoxFuture<'c, TurnResult<'s>>
    where
        's: 'c,
    {
        Box::pin(self.model_turn(ctx, state, context))
    }

    /// [`LlmAgent::run_pending`] on the heap, for the reason of [`LlmAgent::model_turn_boxed`].
    pub(super) fn run_pending_boxed<'s, 'c>(
        &'s self,
        ctx: &'c mut Ctx,
        state: &'c mut Conversation,
        notices: &'c [(RunId, ChildStatus)],
        context: Option<&'c Arc<Map<String, Value>>>,
        early: &'c mut Option<Early<'s>>,
    ) -> BoxFuture<'c, Result<Flow, AgentError>>
    where
        's: 'c,
    {
        Box::pin(self.run_pending(ctx, state, notices, context, early))
    }

    /// [`LlmAgent::step_unsigned`] on the heap, for the reason of [`LlmAgent::model_turn_boxed`].
    pub(super) fn step_unsigned_boxed<'a>(
        &'a self,
        ctx: &'a mut Ctx,
        state: Conversation,
    ) -> BoxFuture<'a, Result<Transition<Conversation>, AgentError>> {
        Box::pin(self.step_unsigned(ctx, state))
    }

    /// One journaled model call, then the assistant message into the state.
    #[tracing::instrument(skip_all, fields(run = %ctx.run_id(), turn = state.turns))]
    pub(super) async fn model_turn(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        context: Option<&Arc<Map<String, Value>>>,
    ) -> Result<(Flow, Option<Early<'_>>, Option<adam_plugin::HookAction>), AgentError> {
        if ctx.is_cancelled() {
            return Ok((Flow::Fail(CANCELLED.into()), None, None));
        }
        // The run was reopened after its closing answer. With no message since (the answer is still
        // the last one), it ends with exactly that output again and calls no model. A message that
        // arrived is read by one more closing turn: its answer replaces the old one.
        if let Some(hit) = &mut state.limit
            && hit.answered
        {
            if let Some(answer) = &hit.answer
                && matches!(state.messages.last(), Some(Message::Assistant { .. }))
            {
                return Ok((Flow::Done(answer.clone()), None, None));
            }
            hit.answered = false;
            hit.answer = None;
        }
        if state.limit.is_none() && state.turns >= self.limits_of(state).max_turns {
            state.limit = Some(LimitHit {
                limit: LimitKind::MaxTurns,
                answered: false,
                answer: None,
            });
        }
        // The session's tokens, the earlier rounds' and this one's, reached its budget (ADR 0054,
        // decision 6): this model call is the closing turn and the round ends with it.
        //
        if state.limit.is_none()
            && self
                .token_budget_of(state)
                .is_some_and(|budget| state.spent >= budget)
        {
            state.limit = Some(LimitHit {
                limit: LimitKind::TokenBudget,
                answered: false,
                answer: None,
            });
        }
        // A switch of model, gateway or wire is told, and by default asked about, before the call
        // (ADR 0097): the run parks here, and no model is called until it is decided.
        if let Some(flow) = self.switch_gate(ctx, state).await? {
            return Ok((flow, None, None));
        }
        let call_binding = self.binding_of(state);
        let closing = state.limit.is_some();
        let live = self.live_model(state);
        let live_alias = live.alias.to_owned();
        // A session's reasoning level is refused where the alias and its profile are known
        // (ADR 0054 slice 12a): a level the alias does not declare never reaches the wire. The
        // newest message's own level (ADR 0063) wins over the session's, so it is not the
        // session's to refuse; and an unparseable word is a config that skipped `admit`, which
        // `live_model` leaves as the model's rather than silently changing.
        if context_effort(context).is_none()
            && let Some(effort) = self
                .session_config(state)
                .and_then(|c| c.reasoning_effort.as_deref())
                .and_then(|word| word.parse::<ReasoningEffort>().ok())
        {
            let declared = self
                .model
                .profile(&live_alias)
                .and_then(|profile| profile.reasoning_efforts.as_deref())
                .unwrap_or(&[]);
            if !declared.contains(&effort) {
                return Err(AgentError::permanent(format!(
                    "the session asked for reasoning effort {effort}, which the alias \
                     {live_alias:?} does not declare: {}",
                    levels_sentence(declared)
                )));
            }
        }
        // A session's temperature is refused where the alias's range is known (ADR 0054 slice
        // 12b): the profile declares it, and a value outside it — or any value when the alias
        // declares none — never reaches the wire.
        let session_temperature = self.session_config(state).and_then(|c| c.temperature);
        if let Some(temperature) = session_temperature {
            match self
                .model
                .profile(&live_alias)
                .and_then(|profile| profile.temperature)
            {
                Some(range) if range.contains(temperature) => {}
                Some(range) => {
                    return Err(AgentError::permanent(format!(
                        "the session asked for temperature {temperature}, which is outside the \
                         range the alias {live_alias:?} declares: {} to {} inclusive",
                        range.min, range.max
                    )));
                }
                None => {
                    return Err(AgentError::permanent(format!(
                        "the session asked for temperature {temperature}, but the alias \
                         {live_alias:?} declares no temperature range"
                    )));
                }
            }
        }
        let mut request = ModelRequest::new(live_alias.clone());
        request.system = self.system_for(state.config());
        // What is sent about an image is decided here, from the reference and the deployment's
        // settings now, and recorded nowhere: the same settings give the same lines every turn.
        let image_limits = self.model.input_modalities(&live_alias).images;
        request.messages = for_sending(&state.messages, image_limits.as_ref());
        // The date is a turn of its own for the same reason as the language below: in `system` it
        // would change the stable prefix every day. The call is journaled with its answer, so a
        // replay does not ask the clock again; what was sent is in the recorded request.
        let date = self
            .current_date
            .then(|| ctx.now().strftime("%Y-%m-%d").to_string());
        if let Some(date) = &date {
            Arc::make_mut(&mut request.messages).push(Message::user_text(current_date_turn(date)));
        }
        // The language the person's interface names (ADR 0069) is a turn of its own, after the
        // history and never in `system`: the stable prefix of ADR 0044 is the same bytes on every
        // turn of a conversation, and a language belongs to the message that named it.
        if let Some(tag) = context.and_then(|c| interface_language(c)) {
            Arc::make_mut(&mut request.messages)
                .push(Message::user_text(interface_language_turn(tag)));
        }
        request.tools = self.specs.clone();
        request.prompt_cache_key = ctx.conversation_id().map(prompt_cache_key);
        request.run = Some(model_run(state, ctx).to_string());
        request.prompt_statement = state.prompt_statement.clone();
        if closing {
            // The tools stay, so the prefix of the request is the one the provider has cached and
            // the calls in the history still have their tools; only the choice changes.
            request.tool_choice = ToolChoice::None;
            Arc::make_mut(&mut request.messages).push(Message::user_text(CLOSING_TURN));
        }
        request.max_output_tokens = (live.max_output_tokens > 0).then_some(live.max_output_tokens);
        // The session's own temperature, already checked against the alias's range above; unset
        // leaves the request without one, so the model's own applies (ADR 0054 slice 12b).
        request.temperature = session_temperature;
        // What the newest message activated wins over the agent's resolved default (ADR 0063).
        // A level the model of THIS call does not declare never reaches it: the conversation's level
        // outlives a model fallback (a locked endpoint), a switch the person declined and a
        // sub-agent that names its own model, and only the engine's intake checked it, against the
        // model it was sent for. The call then runs at the model's own default.
        let asked = context_effort(context).filter(|effort| {
            self.model.profile(&live_alias).is_none_or(|profile| {
                profile
                    .reasoning_efforts
                    .as_deref()
                    .is_some_and(|declared| declared.contains(effort))
            })
        });
        request.reasoning_effort = asked.or(live.reasoning_effort);
        // Kept for the report: a call names the level it asked for, and the request is moved into
        // the model call before the call is reported (ADR 0063 decision 7).
        let call_effort = request.reasoning_effort;

        let model = self.model.clone();
        let sources = self.sources.clone();
        let narrowing = Arc::new(narrowing_of(
            state,
            context.map(|c| &**c),
            &self.own_names(),
        ));
        let turn = state.turns;
        // The step start seeded a journal written before `loaded` existed; a fresh run (or a
        // continuation) has no seed, and its task-loaded groups are journaled here.
        let need_task_loaded = state.loaded.is_empty();
        let source_ctx = (!sources.is_empty()).then(|| {
            SourceCtx::new(
                ctx.run_id(),
                state.root_run.unwrap_or_else(|| ctx.run_id()),
                ctx.conversation_id().map(str::to_owned),
                context.cloned().unwrap_or_default(),
            )
            .with_task(state.task())
            .with_workspace_run(
                workspace_run_of(state)
                    .unwrap_or_else(|| state.root_run.unwrap_or_else(|| ctx.run_id())),
            )
            .with_loaded(Arc::from(state.loaded.clone()))
            .with_removed_tools(Arc::from(state.removed_tools.clone()))
        });
        // The array the run fixed at its first call and what its history says was added since:
        // read here, from the state, so the closure below decides the same on a replay.
        let fixed_tools = state.fixed_tools.clone();
        let fixed_system = state.fixed_system.clone();
        let added_before = state.added_tools();
        let extend = additions_extend_array(self.model.wire(), self.model.profile(&live_alias));
        let need_loaders = loaders_needed(state.turns, &state.loaders);
        let seen = state.messages.len();
        let run = ctx.run_id();
        let emitter = ctx.emitter();
        let stream_text = self.stream_text;
        let ordered = self.max_parallel > 1;
        let cancel = ctx.cancel_token();
        // The bytes of the images of the history are read here, inside the step, for this call only:
        // they are never in the journal and never in the history. A model that cannot see is given
        // none, whatever the history holds.
        let named: Vec<adam_model::ImageRef> = request
            .messages
            .iter()
            .flat_map(Message::images)
            .cloned()
            .collect();
        let carried: Vec<String> = named.iter().map(|i| i.sha256.clone()).collect();
        let sent = carried.clone();
        let images_store = self.extensions.get::<ImageStore>().map(|s| (*s).clone());
        let images_scope = image_scope(
            ctx.conversation_id(),
            &state.root_run.unwrap_or_else(|| ctx.run_id()).to_string(),
        );
        let images_state = Arc::clone(&state.images);
        let images_cache = Arc::clone(&self.images_cache);
        // A report is told to the model before its first call of a run, and before every call
        // while a session of the conversation may still end.
        if turn == 0 && state.chain_started.is_none() {
            state.chain_started = Some(ctx.now());
        }
        // What a call of this turn is made from, taken once: the report's tool context and the calls
        // that may start while the model writes read the same snapshot.
        let ctx_facts = CtxFacts::of(ctx);
        let report_plan = (self.session_reports && !closing && (turn == 0 || state.sessions_open))
            .then(|| self.report_plan(&ctx_facts, state, context))
            .flatten();
        // The calls of this turn may start while the model is still writing (ADR 0049, amended):
        // what they need is taken from the state and the `Ctx` now, because neither is at hand
        // inside `Ctx::step`. The batch is handed back through the slot however the step ends.
        let early_facts = EarlyFacts {
            ctx: ctx_facts,
            // The step's one shared copy, not a clone of the map: a started call reads the same
            // context as the calls that run at the turn.
            context: context.cloned(),
            root: (
                state.root_run,
                state.root_step.clone(),
                state.plan.clone(),
                model_run_of(state),
                workspace_run_of(state),
                state.prompt_statement.clone(),
            ),
            kept: Arc::clone(&state.kept_outputs),
            kept_left: MAX_RUN_KEPT_BYTES.saturating_sub(state.kept_bytes()),
            files_used: files_kept(&state.artifacts),
            images: self.image_gate(state),
            output_cut: state.output_cut,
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
            turn: crate::early::Turn {
                limit: self.parallel_of(state),
                closing,
                cancelled: false,
                tool_calls: state.tool_calls,
                max_tool_calls: self.limits_of(state).max_tool_calls,
            },
            repeats: state.repeats.clone(),
        };
        // The batch holds boxed futures that are `Send` and not `Sync`: an awaited tokio mutex, not a cell (ADR 0101).
        let early_slot: Arc<tokio::sync::Mutex<Option<Early<'_>>>> =
            Arc::new(tokio::sync::Mutex::new(None));
        let slot = Arc::clone(&early_slot);
        let agent = self;
        // The request is recorded for export (ADR 0087 decision 7) through the store's blobs; the
        // blobs the state already names are not sent again.
        let blob_writer = ctx.blob_writer();
        let known_request = state.request.clone();
        // A call served as a job parks the run instead of streaming (ADR 0098, slice D3).
        let (job_plan, urgency_note, served_urgency, call_urgency, peak_hours) =
            match self.job_plan(ctx, state, &live_alias) {
                Ok(plan) => plan,
                Err(error) => {
                    return Ok((
                        Flow::Fail(format!("model call failed: {error}")),
                        None,
                        None,
                    ));
                }
            };
        // A deferred call served by waiting for off-peak hours (slice D8): inside the peak hours the
        // run does not call. It parks with the start of the next off-peak time as its wake time,
        // which is the run's due time (ADR 0060). `now` is the journaled clock, so a replay
        // computes the same instant; the conversation is as it was before the call, so the same
        // call is made when the run wakes (and parks again if it woke inside the peak).
        if let Some(hours) = peak_hours {
            let now = ctx.now_journaled().await?;
            if let Some(wake_at) = hours.next_off_peak(now) {
                tracing::info!(
                    run = %ctx.run_id(),
                    peak_hours = %hours,
                    %wake_at,
                    "the model call is deferred to off-peak hours: the run waits for them"
                );
                ctx.emit(RunEvent::Step(
                    StepEvent::new(
                        format!("off-peak:{turn}"),
                        StepKind::Tool,
                        "Waiting for off-peak hours",
                        StepState::Waiting,
                    )
                    .with_icon(StepIcon::Think)
                    .with_detail(format!(
                        "The model's peak hours are {hours}; the run calls it when they end"
                    )),
                ))
                .await;
                return Ok((Flow::Sleep(wake_at), None, None));
            }
        }
        let recorded: Result<Recorded, ModelFailure> = ctx
            .step(&format!("model:{turn}"), move || async move {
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
                // The sources are read here, inside the step, so that a replay of a turn whose model
                // call is recorded does not read them again: only the answer is journaled, not the
                // tools it was given.
                let Sourced {
                    notes,
                    own_order,
                    offered,
                    mut carried,
                    restricted,
                    words,
                } = apply_sources(
                    &sources,
                    source_ctx.as_ref(),
                    &narrowing,
                    &mut request,
                    ordered,
                )
                .await;
                // The array of the run is its first call's and is never edited: what the sources
                // offer now only adds (as a record in the history, or a suffix of the array, as
                // the wire keeps its cache), and what the tier or a mode restricts narrows the
                // choice and the call, not the array. The model is not told.
                let settled = settle_tools(
                    &request.tools,
                    &restricted,
                    &fixed_tools,
                    &added_before,
                    extend,
                    &request.tool_choice,
                );
                request.tools = settled.array;
                request.tool_choice = settled.choice;
                if !settled.added.is_empty() {
                    Arc::make_mut(&mut request.messages).push(Message::ToolsAdded {
                        tools: settled.added.clone(),
                    });
                }
                let (fixed_now, added_now, grew) = (settled.fixed, settled.added, settled.grew);
                // The system prompt of the run is its first call's, byte for byte (slice W3b): what
                // the sources say later (a group's words, a mode, the agents a person mentioned)
                // is a record in the history, after the tools' and before the answer.
                let own_text = request.system.take();
                let said = settle_words(own_text.as_deref(), &words, fixed_system.as_ref());
                request.system = said.system;
                if let Some(change) = &said.change {
                    Arc::make_mut(&mut request.messages).push(Message::WordsAdded {
                        text: change.text.clone(),
                    });
                }
                let (fixed_system_now, words_now) = (said.fixed, said.change);
                if let Some(source_ctx) = source_ctx.as_ref() {
                    carried = source_ctx
                        .loaded()
                        .iter()
                        .flat_map(|one| one.tools.iter())
                        .filter(|tool| settled.in_play.contains(tool))
                        .cloned()
                        .collect();
                }
                let loaders = match source_ctx.as_ref() {
                    Some(ctx) if need_loaders => {
                        Some(crate::source::loaders_offered(&sources, ctx).await)
                    }
                    _ => None,
                };
                let task_loaded = match source_ctx.as_ref() {
                    Some(ctx) if need_task_loaded => {
                        crate::source::loaded_by_task(&sources, ctx).await
                    }
                    _ => Vec::new(),
                };
                // A task-loaded group is journaled only after this call, so the first request's
                // carried set would not name its tools: add them, or the next turn would record a
                // growth the first request already made.
                if turn == 0 {
                    for one in &task_loaded {
                        for tool in &one.tools {
                            if !carried.contains(tool) && settled.in_play.contains(tool) {
                                carried.push(tool.clone());
                            }
                        }
                    }
                }
                // The growth is the array's: a wire that appends records the turn it did, one that
                // declares additions in the input never grows the array.
                // The reports are appended last: after the history, which is what the request
                // before this one started with.
                let (reports, sessions_open) = match report_plan {
                    Some(plan) => plan.tell(&mut request).await,
                    None => (Vec::new(), None),
                };
                // The `model.request` hooks (ADR 0050, slice H3) run here, inside the step, on the
                // final request: a replay of a recorded turn asks none. They may rewrite only the
                // temperature and top-p, the bound on output tokens, the metadata, the headers and an extra body.
                let mut step_action: Option<adam_plugin::HookAction> = None;
                if !agent.hooks.is_empty() {
                    let mut temperature = request.temperature;
                    let mut top_p = request.top_p;
                    let mut headers = request.headers.clone();
                    let mut extra_body = request.extra_body.clone();
                    let mut max_output_tokens = request.max_output_tokens;
                    let mut metadata = request.metadata.clone();
                    let verdict = agent.hooks.model_request(&mut HookedModelRequest {
                        kind: ModelCallKind::Turn,
                        temperature: &mut temperature,
                        top_p: &mut top_p,
                        headers: &mut headers,
                        extra_body: &mut extra_body,
                        max_output_tokens: &mut max_output_tokens,
                        metadata: &mut metadata,
                    });
                    match verdict {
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
                            // An action is a decision: the call goes on, the action is recorded in
                            // the step, and the loop performs it as its own step after this one.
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
                // The request is final: its system prompt and tools are stored as blobs while the
                // model answers, and their ids journaled with the answer. Fail-open: this is
                // training metadata, not the run's truth, so a store that keeps no blobs or a put
                // that fails records nothing and never fails the call. No image is recorded: the
                // images are in the messages, never in the system prompt or the tools.
                let pending = crate::request::Pending::of(&blob_writer, turn, &request, date);
                // A call served by a tier says so to the client; any other call is as it was built.
                if job_plan.is_none() {
                    request.urgency = served_urgency;
                }
                // What the call's tool list weighs, for the usage report: a host cannot see the
                // tools a lean agent sends, and the provider's count of the prompt does not split them.
                let tools_size = request.tools_size();
                let recording = async {
                    match pending {
                        Some(pending) => pending.store(&blob_writer, known_request.as_ref()).await,
                        None => None,
                    }
                };
                if !stream_text || job_plan.is_some() {
                    // The request races the run's cancellation: a cancel drops it, and with it the
                    // connection, instead of letting the provider finish an answer nobody will read.
                    let span = model_span(&request.model, false);
                    // ANR-1462: the call's tokens and latency, under the alias it was made to. The
                    // timer is inside the joined future, so it measures the call and not the
                    // request recording that runs beside it.
                    let alias = request.model.clone();
                    let (recorded_request, (answer, elapsed)) = tokio::join!(recording, async {
                        let started = std::time::Instant::now();
                        let answer = match &job_plan {
                            Some(plan) => plan.call(&model, request, seen, &cancel).instrument(span.clone()).await,
                            None => tokio::select! {
                                biased;
                                () = cancel.cancelled() => Err(ModelFailure::cancelled()),
                                answer = model.complete(request).instrument(span.clone()) => answer.map(|a| (a, seen)).map_err(ModelFailure::from),
                            },
                        };
                        (answer, started.elapsed())
                    });
                    let (mut answer, answered_seen) = match answer {
                        Ok((answer, answered_seen)) => (answer, answered_seen),
                        Err(failure) => return Err(failure),
                    };
                    answer.usage.urgency = noted(answer.usage.urgency, urgency_note);
                    answer.usage = std::mem::take(&mut answer.usage).with_tools_size(tools_size);
                    span.record("input_tokens", answer.usage.input_tokens);
                    span.record("output_tokens", answer.usage.output_tokens);
                    crate::metrics::record_model_call(
                        &opentelemetry::global::meter(crate::metrics::SCOPE),
                        &alias,
                        answer.usage.input_tokens,
                        answer.usage.output_tokens,
                        elapsed,
                    );
                    return Ok(Recorded {
                        response: unthought(&emitter, run, turn, false, answer).await,
                        stream: None,
                        notes,
                        seen: Some(answered_seen),
                        call: Some(call_id(run, turn)),
                        own_order,
                        reports,
                        sessions_open,
                        offered,
                        carried,
                        loaders,
                        task_loaded,
                        grew,
                        fixed: fixed_now,
                        added: added_now,
                        fixed_system: fixed_system_now,
                        words: words_now,
                        action: step_action,
                        request: recorded_request,
                    });
                }
                // The words go out while they are written, under an id made here, inside the step, and
                // recorded with the answer: a replay calls no model and sends no pieces, but it knows
                // which stream the words were, so it says them whole under the same id.
                // The notes are this turn's (a source's listing, read above): a source's call
                // reports and is labelled as the turn says, not as the turn before it did.
                let mut early = Early::new(agent, early_facts, notes.clone(), own_order.clone());
                // ANR-1462: the streamed turn is the default one, so it is measured like the
                // unstreamed turn — the timer inside the joined future, so the request recording
                // that runs beside it is not in the latency. A failed or cancelled stream returns
                // before the recording, since its answer (and its usage) was dropped. The interval
                // ends when the last piece is emitted, so it carries the emitter's writes too: the
                // words are not otherwise separable from the call that produced them.
                let alias = request.model.clone();
                let (recorded_request, (streamed, elapsed)) = tokio::join!(
                    recording,
                    async {
                        let started = std::time::Instant::now();
                        let streamed = text_stream::stream_response(
                            &model,
                            request,
                            &emitter,
                            &cancel,
                            Some(&mut early),
                            move || stream_id(run, turn),
                            move || reasoning_stream_id(run, turn),
                        )
                        .await;
                        (streamed, started.elapsed())
                    }
                );
                // The batch goes back to the turn, whatever the stream did with it: the calls that
                // started are the turn's to settle (their steps are written only after it).
                *slot.lock().await = Some(early);
                let mut streamed = streamed.map_err(ModelFailure::from)?;
                streamed.response.usage.urgency =
                    noted(streamed.response.usage.urgency, urgency_note);
                streamed.response.usage = std::mem::take(&mut streamed.response.usage)
                    .with_tools_size(tools_size);
                crate::metrics::record_model_call(
                    &opentelemetry::global::meter(crate::metrics::SCOPE),
                    &alias,
                    streamed.response.usage.input_tokens,
                    streamed.response.usage.output_tokens,
                    elapsed,
                );
                Ok(Recorded {
                    response: unthought(&emitter, run, turn, true, streamed.response).await,
                    stream: streamed.stream,
                    notes,
                    seen: Some(seen),
                    call: Some(call_id(run, turn)),
                    own_order,
                    reports,
                    sessions_open,
                    offered,
                    carried,
                    loaders,
                    task_loaded,
                    grew,
                    fixed: fixed_now,
                    added: added_now,
                    fixed_system: fixed_system_now,
                    words: words_now,
                    action: step_action,
                    request: recorded_request,
                })
            })
            .await?;
        let early = early_slot.lock().await.take();
        self.model_turn_after(
            ctx,
            state,
            Answered {
                recorded,
                early,
                run,
                turn,
                live_alias,
                call_effort,
                call_urgency,
                call_binding,
                closing,
                carried,
                sent,
            },
        )
        .await
    }

    /// What follows the model's answer in [`LlmAgent::model_turn`]: the usage report, the parks and
    /// switches a refusal asks for, the message into the state and the calls it asked for. It is
    /// its own function so that the frame of `model_turn`, which the model call is made under,
    /// holds the stack slots of what comes before the call only (see [`LlmAgent::model_turn_boxed`]).
    pub(super) async fn model_turn_after<'s>(
        &'s self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        answered: Answered<'s>,
    ) -> Result<(Flow, Option<Early<'s>>, Option<adam_plugin::HookAction>), AgentError> {
        let Answered {
            recorded,
            early,
            run,
            turn,
            live_alias,
            call_effort,
            call_urgency,
            call_binding,
            closing,
            carried,
            sent,
        } = answered;
        // The call completed (the provider answered): it is reported, every time this step is
        // passed, under the id its record holds, so a replay says the same report again. A
        // cancelled turn's call is reported too: it was made, though the turn is not kept.
        let usage = match &recorded {
            Ok(r) => {
                let usage = r.response.usage.clone().accounted();
                let call = r.call.clone().unwrap_or_else(|| old_call_id(run, turn));
                // The provider's id of the response, when its wire stored one (never invented).
                let response_id = match &r.response.message {
                    Message::Assistant {
                        provider: Some(turn),
                        ..
                    } => turn.response.as_ref().map(|link| link.id.clone()),
                    _ => None,
                };
                self.report_usage(
                    ctx,
                    state,
                    call,
                    &live_alias,
                    usage.clone(),
                    (call_effort, call_urgency, response_id),
                )
                .await;
                usage
            }
            Err(_) => adam_model::Usage::default(),
        };
        // A cancel ends the turn here: nothing the model said is acted on, said or kept. The run is
        // already `Failed` in the store (that is what told the token), so this result is dropped
        // by the worker's commit.
        if ctx.is_cancelled() {
            return Ok((Flow::Fail(CANCELLED.into()), early, None));
        }
        // The call is a job the provider has not finished (ADR 0098, slice D3): the run parks until
        // its next poll, and the conversation stays as it was before the call.
        if let Err(f) = &recorded
            && let Some(job) = &f.job
        {
            if let Some(mut early) = early {
                early.settle().await;
            }
            let flow = self.parked_on_job(ctx, state, job).await?;
            return Ok((flow, None, None));
        }
        // A 402 is the person's usage limit reached for the model the call named: a run with another
        // model tries it once, and parks only when none is left (ADR 0064, amended 2026-11-25). The
        // calls that started end; their results go, as for a park.
        if let Err(f) = &recorded
            && let Some(flow) = self.switched_on_limit(ctx, state, f).await?
        {
            if let Some(mut early) = early {
                early.settle().await;
            }
            return Ok((flow, None, None));
        }
        // A refusal that parks the run (ADR 0067): the conversation stays as it was before the call,
        // which is made again when the run wakes. The calls that started end; their results go.
        if let Err(f) = &recorded
            && let Some(flow) = self.parked_on_model(ctx, state, f).await?
        {
            if let Some(mut early) = early {
                early.settle().await;
            }
            return Ok((flow, None, None));
        }
        // Anything else the endpoint answered ends a wait on it; a retry keeps it, since the state of
        // a failed transition is not kept.
        if !matches!(&recorded, Err(f) if f.retryable) {
            state.model_wait = None;
            // An answer (or a failure that is final) ends the job.
            state.model_job = None;
        }
        let answered_stale: bool;
        let mut seen_at: usize;
        let own_order: Vec<String>;
        let mut turn_action: Option<adam_plugin::HookAction> = None;
        let (response, stream) = match recorded {
            Ok(Recorded {
                response,
                stream,
                notes,
                seen,
                call: _,
                own_order: own,
                reports,
                sessions_open,
                offered,
                carried,
                loaders,
                task_loaded,
                grew,
                fixed,
                added,
                fixed_system: fixed_system_now,
                words,
                action,
                request,
            }) => {
                // The last call's request, as recorded (or not) by this call, and its blobs named
                // in this transition's commit so their bytes are kept while the run references
                // them. A replay names the same ids from the journal.
                if let Some(request) = &request {
                    ctx.reference_blobs(request.blob_ids());
                }
                state.note_request(request);
                // What the request carried **before the tier withheld any** is the truth of the
                // loaded set: every loaded tool it did not carry is journaled as removed, and a
                // growth is recorded only when the final request actually grew.
                if let Some(loaders) = loaders {
                    state.fill_seeded(&loaders, &task_loaded);
                    state.loaders = loaders;
                }
                state.note_task_loaded(task_loaded);
                state.note_removed(&offered);
                // The array the run sends from now on was decided by its first call.
                if let Some(fixed) = fixed {
                    state.fixed_tools = fixed;
                }
                // So was the system prompt: the words that came later are in the history.
                if let Some(fixed_system) = fixed_system_now {
                    state.fixed_system = Some(fixed_system);
                }
                state.note_growth(grew);
                state.note_carried(carried);
                seen_at = seen.unwrap_or(state.messages.len());
                own_order = own;
                if let Some(open) = sessions_open {
                    state.sessions_open = open;
                }
                // The provider took every image this request carried.
                state.note_images_sent(sent);
                // The calls this turn asks for are the ones its listing described.
                state.source_notes = notes;
                // An answer recorded before a message that this transition read did not read it.
                answered_stale = seen.is_some_and(|seen| seen < state.messages.len());
                // What the request was given after the run's first call goes into the history in
                // front of the answer, where the request carried it (the reports follow it, as
                // they followed it there). An answer that did not read a message that arrived is
                // not the last word: the next call finds the addition again.
                if !answered_stale && !added.is_empty() {
                    Arc::make_mut(&mut state.messages).push(Message::ToolsAdded { tools: added });
                    seen_at += 1;
                }
                // The words the request was given after the run's first call follow the tools'.
                if !answered_stale
                    && let Some(change) = words
                    && let Some(fixed) = state.fixed_system.as_mut()
                {
                    fixed.words = change.now;
                    Arc::make_mut(&mut state.messages)
                        .push(Message::WordsAdded { text: change.text });
                    seen_at += 1;
                }
                // What the model was told goes into the history in front of its answer. An answer
                // that did not read a message that arrived is not the last word, and nor is its
                // listing: the reports are left for the next call, which finds them again.
                // The steps taken do not depend on it (a replay that finds the answer stale must take
                // the ones the first try took): the rounds are counted either way, and only the
                // history waits.
                seen_at += self.told(ctx, state, &reports, !answered_stale).await?;
                turn_action = action;
                (response, stream)
            }
            // A recorded error is replayed forever on crash-replay, but a
            // transient retry starts at a fresh seq, so it calls again.
            Err(f) if f.retryable => {
                // The started calls end within their limits; their results are not used, and the
                // retry asks the model again.
                if let Some(mut early) = early {
                    early.settle().await;
                }
                let error = tool_transient(
                    format!("model call failed: {}", f.message),
                    f.retry_class(),
                    None,
                );
                return Err(match f.retry_after_ms {
                    // The provider said how long to wait: the runtime waits
                    // at least that long (see `AgentError::with_retry_after`).
                    Some(ms) => error.with_retry_after(Duration::from_millis(ms)),
                    None => error,
                });
            }
            // The provider rejected the prompt as too long: the history is compacted once, in the
            // next transition, and the turn is tried again.
            Err(f) if f.context_length => {
                return Ok((
                    self.rejected_as_too_long(state, &f.message),
                    early,
                    turn_action.clone(),
                ));
            }
            // The provider refused the request itself: if images no earlier request carried are in
            // it, they may be why.
            Err(f) if f.refused => {
                let flow = Self::refused_with_images(state, &carried, &f.message);
                if matches!(flow, Flow::Next) {
                    // Images left the history in place: count it afresh next turn.
                    self.forget_chars(run);
                }
                return Ok((flow, early, turn_action.clone()));
            }
            Err(f) => {
                let flow = match &f.locked {
                    Some(locked) => self.switched_on_lock(ctx, state, locked, &f.message).await,
                    None => Flow::Fail(format!("model call failed: {}", f.message)),
                };
                return Ok((flow, early, turn_action.clone()));
            }
        };

        let ModelResponse {
            mut message,
            finish,
            usage: _,
            reasoning: _,
        } = response;
        // The call's tokens count whatever its answer was: the provider took them.
        Self::count_tokens(state, usage.clone());
        state.last_call = Some(LastCall {
            binding: call_binding,
            input_tokens: usage.input_tokens,
            cached_input_tokens: usage.cached_input_tokens,
        });
        state
            .usage_totals
            .add(self.model.provider(), &live_alias, usage.clone());
        // What the provider counted of the prompt this call sent: the next estimate starts from it.
        state.last_prompt = (usage.input_tokens > 0).then_some(PromptSize {
            input_tokens: usage.input_tokens,
            messages: seen_at,
        });
        if !matches!(message, Message::Assistant { .. }) {
            return Ok((
                Flow::Fail("model call failed: the response is not an assistant message".into()),
                early,
                turn_action.clone(),
            ));
        }
        state.turns += 1;
        state.output_cut = finish == FinishReason::Length;

        let text = message.text();
        // The closing turn may call nothing: a call the model sends anyway is dropped, so the history
        // holds no call without a result.
        if closing && let Message::Assistant { tool_calls, .. } = &mut message {
            tool_calls.clear();
        }
        let mut calls: Vec<ToolCall> = message.tool_calls().to_vec();
        // An answer that was recorded before a message this transition has read (the commit of the
        // transition that recorded it was lost, and the message arrived before this one began) did
        // not read it: it is dropped and the model answers again, with the message in front of it.
        if calls.is_empty() && answered_stale {
            tracing::debug!(
                run = %ctx.run_id(),
                turn,
                "the recorded answer predates a message the run has read: the model answers again"
            );
            return Ok((Flow::Next, early, turn_action.clone()));
        }
        // A message that reached the run while the model wrote its answer has not been read by it:
        // the answer is not the last word, and the run takes another turn instead of ending
        // (`steer/v1`: an accepted message is never lost). What arrives after this check is caught
        // by the commit (`Ctx::reopen_on_arrival`).
        let unread = calls.is_empty() && ctx.arrived().await? > 0;
        // The turn ends here, but a session this run started still works: its report must reach
        // the model before the run ends, so the turn goes on with a read that waits for it, as if
        // the model had asked for one (the words it said stay, and are said as words before a call).
        if calls.is_empty()
            && !unread
            && state.limit.is_none()
            && state.tool_calls < self.limits_of(state).max_tool_calls
            && let Some(session) = self.session_to_wait_for(ctx, state, turn).await?
        {
            let wait = ToolCall::new(
                format!("wait_{turn}"),
                SUBAGENT_READ,
                json!({ "session": session, "wait": true }),
            );
            if let Message::Assistant { tool_calls, .. } = &mut message {
                tool_calls.push(wait.clone());
            }
            calls.push(wait);
        }
        // Only a turn that is continued as a cut keeps the count: any other ends or moves the run on.
        let cut = finish == FinishReason::Length
            && text.trim().is_empty()
            && calls.is_empty()
            && !unread
            && state.limit.is_none()
            && state.announced.is_none();
        if !cut {
            state.thinking_cuts = 0;
        }
        if !text.trim().is_empty() {
            let mut payload = json!({ "text": text, "turn": turn });
            // The words before a tool call are said whole, under the stream they were sent as, because
            // nothing else will say them: the turn goes on to its tools. The answer that ends the run
            // is said by the run itself, whose output names its stream (below).
            // So are the closing words of a turn whose answer a tool announced: the answer is the
            // announced text, and what the model says after it is working text, stated here. And
            // so are the words of an answer that does not end the run because a message is unread.
            if (!calls.is_empty() || state.announced.is_some() || unread)
                && let Some(stream) = &stream
            {
                payload["stream"] = json!(stream);
            }
            ctx.emit(RunEvent::Custom {
                kind: AGENT_TEXT_KIND.into(),
                payload,
            })
            .await;
        }
        Arc::make_mut(&mut state.messages).push(message);

        if unread {
            tracing::debug!(
                run = %ctx.run_id(),
                turn,
                "a message arrived while the model answered: the run takes another turn"
            );
            return Ok((Flow::Next, early, turn_action.clone()));
        }
        if let Some(limit) = state.limit.as_ref().map(|hit| hit.limit) {
            let said = state.announced.clone().unwrap_or(text);
            if said.trim().is_empty() {
                tracing::warn!(run = %ctx.run_id(), limit = limit.as_str(), "a run failed at a limit");
                return Ok((
                    Flow::Fail(self.limit_message(state, limit)),
                    early,
                    turn_action.clone(),
                ));
            }
            // No turn is left for a correction: an answer that does not match fails the round.
            if let Some(flow) = self.report_gate(state, &said, false) {
                return Ok((flow, early, turn_action.clone()));
            }
            let output = limited_output(state, limit, said, finish == FinishReason::Length, stream);
            if let Some(hit) = &mut state.limit {
                hit.answered = true;
                hit.answer = Some(output.clone());
            }
            return Ok((Flow::Done(output), early, turn_action.clone()));
        }
        if calls.is_empty() {
            // What a tool announced as the answer is the run's answer (the last announcement wins);
            // without one, the words that end the turn are.
            if let Some(announced) = state.announced.clone() {
                if let Some(flow) = self.report_gate(state, &announced, true) {
                    return Ok((flow, early, turn_action.clone()));
                }
                if self.run_ending(ctx, state, &announced).await? {
                    return Ok((Flow::Next, early, turn_action.clone()));
                }
                return Ok((
                    Flow::Done(json!({
                        "text": announced,
                        "artifacts": state.artifacts,
                    })),
                    early,
                    turn_action.clone(),
                ));
            }
            // Reasoning that filled the output limit before any word is no answer: the model is
            // asked again, a few times, and then the run fails (never an empty answer, never a
            // question to the person).
            if cut {
                state.thinking_cuts += 1;
                if state.thinking_cuts > MAX_THINKING_CUTS {
                    return Ok((
                        Flow::Fail(format!(
                            "output limit reached while thinking: {} turns in a row ended at the \
                             output limit with no words and no tool call; raise max_output_tokens \
                             or lower the reasoning effort",
                            state.thinking_cuts
                        )),
                        early,
                        turn_action.clone(),
                    ));
                }
                // A cut turn with nothing the model will see (no reasoning echoed back, no raw
                // block, no carrier) would be sent as an empty assistant message, which some
                // servers refuse: it leaves the history.
                if state
                    .messages
                    .last()
                    .is_some_and(Self::cut_turn_has_nothing_to_send)
                {
                    Arc::make_mut(&mut state.messages).pop();
                }
                // The next turn is the closing turn, which has its own instruction.
                if state.turns < self.limits_of(state).max_turns {
                    Arc::make_mut(&mut state.messages).push(Message::user_text(THINKING_CUT_TURN));
                }
                return Ok((Flow::Next, early, turn_action.clone()));
            }
            if let Some(flow) = self.report_gate(state, &text, true) {
                return Ok((flow, early, turn_action.clone()));
            }
            if self.run_ending(ctx, state, &text).await? {
                return Ok((Flow::Next, early, turn_action.clone()));
            }
            let mut output = json!({
                "text": text,
                "artifacts": state.artifacts,
            });
            if finish == FinishReason::Length {
                output["truncated"] = json!(true);
            }
            // The answer was streamed: its stream is its id, so whoever read the pieces knows this text
            // for what it is.
            if let Some(stream) = stream {
                output["stream"] = json!(stream);
            }
            return Ok((Flow::Done(output), early, turn_action.clone()));
        }

        let requested = u32::try_from(calls.len()).unwrap_or(u32::MAX);
        let max_tool_calls = self.limits_of(state).max_tool_calls;
        if state.tool_calls.saturating_add(requested) > max_tool_calls {
            // None of the turn's calls runs, and each is answered, so the history has no call without
            // a result; the next model call is the closing turn.
            let said = format!(
                "not run: {} tool calls were already made and this turn asked for {} more \
                 (max_tool_calls = {})",
                state.tool_calls, requested, max_tool_calls
            );
            Arc::make_mut(&mut state.messages).extend(
                calls
                    .into_iter()
                    .map(|call| Message::tool_error(call.id, said.clone())),
            );
            state.limit = Some(LimitHit {
                limit: LimitKind::MaxToolCalls,
                answered: false,
                answer: None,
            });
            return Ok((Flow::Next, early, turn_action.clone()));
        }
        state.tool_calls += requested;
        let (calls, ordered_calls) = ordered_by_the_model(calls, &own_order);
        state.pending_calls = calls;
        state.ordered_calls = ordered_calls;
        Ok((Flow::Next, early, turn_action.clone()))
    }
}
