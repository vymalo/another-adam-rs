//! Methods of [`LlmAgent`]: settings.

use super::*;

impl LlmAgent {
    /// The model a model call of this run is made to now: after a switch, the fallback; else the
    /// one the run's context names when the agent was given a binding for it; else the agent's own.
    pub(super) fn live_model<'a>(&'a self, state: &'a Conversation) -> LiveModel<'a> {
        // The model the context names (a refused switch keeps the run on the model it was on, while the context still
        // names the one the person refused, ADR 0097).
        let named = context_model(&state.context);
        let named = match (named, &state.model_hold) {
            (Some(n), Some(hold)) if n == hold.declined => Some(hold.keep.as_str()),
            _ => named,
        };
        // A person's own model has no binding in the agent: the gateway holds the key and decides whether the name is the
        // caller's. It is called as named, with the agent's own limits. It wins over a switch to the fallback: the person
        // chose their own key, and a platform model would be charged to us (ADR 0137).
        let own = named.filter(|alias| adam_model::is_own_model_alias(alias));
        let bound = if own.is_some() {
            None
        } else if state.model_switch.is_some() {
            self.fallback.as_ref()
        } else {
            named.and_then(|alias| self.choices.iter().find(|b| b.alias == alias))
        };
        let mut live = match (bound, own) {
            (Some(b), _) => LiveModel {
                alias: &b.alias,
                max_output_tokens: b.max_output_tokens,
                reasoning_effort: b.reasoning_effort,
            },
            (None, Some(alias)) => LiveModel {
                alias,
                max_output_tokens: self.limits.max_output_tokens,
                reasoning_effort: self.reasoning_effort,
            },
            (None, None) => LiveModel {
                alias: &self.model_alias,
                max_output_tokens: self.limits.max_output_tokens,
                reasoning_effort: self.reasoning_effort,
            },
        };
        // A session's own cap narrows the model's, never widens it (ADR 0054): with the model's cap
        // left to the model (`0`) the session's is the cap, and it is never `0`.
        if let Some(cap) = self
            .session_config(state)
            .and_then(|c| c.max_output_tokens)
            .filter(|cap| *cap > 0)
        {
            live.max_output_tokens = match live.max_output_tokens {
                0 => cap,
                own => own.min(cap),
            };
        }
        // A session's reasoning level replaces the model's for the run (ADR 0054 slice 12a). The
        // word was checked when the config was admitted; whether the alias *declares* it is a
        // question only the profile can answer, and that refusal belongs where the request is
        // built. An unparseable word here would be a config that skipped `admit`, so it is left
        // as the model's rather than silently changed.
        if let Some(word) = self
            .session_config(state)
            .and_then(|c| c.reasoning_effort.clone())
            && let Ok(effort) = word.parse::<adam_model::ReasoningEffort>()
        {
            live.reasoning_effort = Some(effort);
        }
        live
    }

    /// What this run's session asked for (ADR 0054): the `config` of the header of the round, an
    /// empty one for a run that is no round of a session.
    pub(super) fn session_config<'a>(
        &self,
        state: &'a Conversation,
    ) -> Option<&'a adam_runtime::SessionConfig> {
        state.config()
    }

    /// Apply an edit of the session this round belongs to (ADR 0054, decision 11), at the step
    /// that read it: the header carries the config the session runs with from then on and the edit
    /// joins its history at this round, while the round itself adopts the options the ADR marks
    /// *next model call* and keeps its own of the others, which wait in the header for the next
    /// round. The whole effect is in the state the step commits, so a replay reads the same header
    /// and makes no second call.
    ///
    /// A run that is no round of a session ignores it: it has no header to change.
    pub(super) fn apply_edit(state: &mut Conversation, request: &SessionEditRequest) {
        let current = state.config().cloned().unwrap_or_default();
        let Some(header) = &mut state.session else {
            return;
        };
        header.apply_edit(request);
        let pending = request.config.clone().unwrap_or_default();
        let adopted = current.adopted_mid_round(&pending);
        // Written only when the round's config is not the header's: `None` means "the header's",
        // which is what a round that read no edit, and state written before this existed, reads.
        state.round_config = (adopted != pending).then_some(adopted);
    }

    /// The cap on the tokens of this run's session (ADR 0054, decision 6), `None` for a run that
    /// is no round of a session or a session that set none. Read at every model call, so a budget
    /// an edit raises applies from the next call.
    pub(super) fn token_budget_of(&self, state: &Conversation) -> Option<u64> {
        self.session_config(state)
            .and_then(|config| config.token_budget)
    }

    /// Count the tokens of a model call of this round: `usage` adds to the round's own
    /// ([`Conversation::usage`]) and, for a round of a session, to the session's so far
    /// ([`Conversation::spent`]), which the header carries so that a listing and a send read it
    /// from the committed record (ADR 0054, decision 6).
    pub(super) fn count_tokens(state: &mut Conversation, usage: adam_model::Usage) {
        state.usage = std::mem::take(&mut state.usage).saturating_add(usage.clone());
        // A run that is nobody's round has no session to spend for: it keeps `0`, so its state is
        // the bytes it always was.
        if let Some(header) = &mut state.session {
            state.spent = state.spent.saturating_add(usage.total_tokens());
            header.spent = state.spent;
        }
    }

    /// The check of a final answer against the `report_schema` of its session (ADR 0054, slice 9):
    /// `None` when the session has none or the answer matches it, so the answer ends the round as
    /// it would. A mismatch with a correction left (`retry`) puts the problems to the model as a
    /// turn and goes on ([`MAX_REPORT_CORRECTIONS`] times, each a model call counted in
    /// `max_turns`); otherwise the round fails with [`REPORT_MISMATCH`].
    pub(super) fn report_gate(
        &self,
        state: &mut Conversation,
        answer: &str,
        retry: bool,
    ) -> Option<Flow> {
        let schema = self.session_config(state)?.report_schema.clone()?;
        let problems = match check_report(&schema, answer) {
            ReportVerdict::Matches => return None,
            ReportVerdict::Unusable(why) => {
                return Some(Flow::Fail(format!(
                    "report_schema does not compile, so no report can match it: {why}"
                )));
            }
            ReportVerdict::Mismatch(problems) => problems,
        };
        if retry && state.report_corrections < MAX_REPORT_CORRECTIONS {
            let first = state.report_corrections == 0;
            state.report_corrections += 1;
            // The answer that did not match is not the answer any more: a tool's announcement
            // would otherwise be checked again, and end the round, in place of the corrected words.
            state.announced = None;
            state.announced_final = false;
            Arc::make_mut(&mut state.messages).push(Message::user_text(report_correction(
                &problems,
                first.then_some(&schema),
            )));
            return Some(Flow::Next);
        }
        Some(Flow::Fail(format!(
            "{REPORT_MISMATCH}: {}",
            problems.join("; ")
        )))
    }

    /// The agent's [`Limits`] narrowed by its session's `max_turns` and `max_tool_calls`: read at
    /// every step, so the next model call obeys them. A value of `0` is no narrowing (a header is
    /// never trusted to widen), and nothing here is ever raised.
    pub(super) fn limits_of(&self, state: &Conversation) -> Limits {
        let mut limits = self.limits;
        if let Some(config) = self.session_config(state) {
            if let Some(n) = config.max_turns.filter(|n| *n > 0) {
                limits.max_turns = limits.max_turns.min(n);
            }
            if let Some(n) = config.max_tool_calls.filter(|n| *n > 0) {
                limits.max_tool_calls = limits.max_tool_calls.min(n);
            }
        }
        limits
    }

    /// The most tool calls of a turn that run at the same time in this run: the agent's, narrowed
    /// by its session's `max_parallel_tool_calls` (never below 1, never above the agent's).
    pub(super) fn parallel_of(&self, state: &Conversation) -> usize {
        match self
            .session_config(state)
            .and_then(|c| c.max_parallel_tool_calls)
        {
            Some(n) => self.max_parallel.min((n as usize).max(1)),
            None => self.max_parallel,
        }
    }

    /// What the next model call of this run would be made to.
    pub(super) fn binding_of(&self, state: &Conversation) -> CallBinding {
        CallBinding {
            model: self.live_model(state).alias.to_owned(),
            wire: self.model.wire(),
            endpoint: self.model.endpoint().map(str::to_owned),
        }
    }

    /// Whether this agent can call the model `alias` (its own, a choice, or its fallback).
    pub(super) fn serves(&self, alias: &str) -> bool {
        alias == self.model_alias
            || self.choices.iter().any(|b| b.alias == alias)
            || self.fallback.as_ref().is_some_and(|b| b.alias == alias)
    }

    /// A switch of model, gateway or wire, found against the last call of the run, before the next
    /// one is made (ADR 0097, decision 5, amended 2026-11-29): the person is told what it costs, in
    /// a step, and, with `MODEL_SWITCH_CONFIRM=on`, the run parks on a question and calls the new
    /// binding only after a yes. `None` when there is no switch or it is decided, and the call goes
    /// on. The notice is a journaled step (`switch:<turn>:<n>`): a replay neither tells nor asks
    /// again, and no model call is made until the decision is in the state.
    pub(super) async fn switch_gate(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
    ) -> Result<Option<Flow>, AgentError> {
        let Some(last) = state.last_call.clone() else {
            return Ok(None);
        };
        let to = self.binding_of(state);
        let Some(kind) = classify(&last.binding, &to) else {
            return Ok(None);
        };
        // Decided already, for this very pair: a yes (or a notice) the call has not yet used.
        if state.switches.last().is_some_and(|r| {
            r.turn == state.turns
                && r.from == last.binding
                && r.to == to
                && matches!(
                    r.decision,
                    SwitchDecision::Warned | SwitchDecision::Confirmed
                )
        }) {
            return Ok(None);
        }
        let origin = match &state.model_switch {
            Some(m) if m.from == last.binding.model && m.to == to.model => SwitchOrigin::Fallback,
            _ => {
                if context_model(&state.context).is_some_and(|c| c == to.model) {
                    SwitchOrigin::Pick
                } else {
                    SwitchOrigin::Config
                }
            }
        };
        let ask = self.switch_confirm == adam_model::SwitchConfirm::On
            // Nobody chose a fallback, nor the agent's own model that a later run goes back to
            // (`Config` on the same gateway and wire): those are told, not asked.
            && origin != SwitchOrigin::Fallback
            && !(origin == SwitchOrigin::Config && kind == SwitchKind::Model)
            && approvable(ctx, state);
        let keep = (kind == SwitchKind::Model && self.serves(&last.binding.model))
            .then(|| last.binding.model.clone());
        let seen = SwitchRecord {
            id: format!("switch:{}:{}", state.turns, state.switches.len()),
            turn: state.turns,
            from: last.binding.clone(),
            to,
            kind,
            origin,
            prompt_tokens: last.input_tokens,
            cached_input_tokens: last.cached_input_tokens,
            keep,
            decision: if ask {
                SwitchDecision::Asked
            } else {
                SwitchDecision::Warned
            },
        };
        let id = seen.id.clone();
        let emitter = ctx.emitter();
        let told = seen.clone();
        let recorded: Result<SwitchRecord, String> = ctx
            .step(&id, move || async move {
                let asked = told.decision == SwitchDecision::Asked;
                let words = if asked {
                    crate::switch::question(&told)
                } else {
                    crate::switch::warning(&told)
                };
                let state_of = if asked {
                    StepState::Waiting
                } else {
                    StepState::Completed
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
                        .with_detail(words.clone()),
                    ))
                    .await;
                if asked {
                    emitter
                        .emit(RunEvent::Custom {
                            kind: "input_required".into(),
                            payload: json!({ "question": words, "call_id": told.id }),
                        })
                        .await;
                }
                Ok(told)
            })
            .await?;
        let record = recorded.unwrap_or(seen);
        tracing::info!(
            run = %ctx.run_id(),
            kind = record.kind.as_str(),
            from = %record.from.model,
            to = %record.to.model,
            asked = record.decision == SwitchDecision::Asked,
            "the run's next model call is on another binding"
        );
        if record.decision == SwitchDecision::Asked {
            state.pending_wait = Some(PendingWait::Question(PendingQuestion {
                call_id: record.id.clone(),
                tool: MODEL_SWITCH_TOOL.into(),
                question: crate::switch::question(&record),
                ui: None,
                stream: None,
            }));
            state.pending_switch = Some(PendingSwitch { record });
            return Ok(Some(Flow::Park));
        }
        state.switches.push(record);
        Ok(None)
    }

    /// Whether the run's next model call is to a person's own model.
    pub(super) fn on_own_model(&self, state: &Conversation) -> bool {
        adam_model::is_own_model_alias(self.live_model(state).alias)
    }

    /// A 402, the person's usage limit reached for the model the call named, takes the switch of a
    /// `model_locked` refusal once (ADR 0064, amended 2026-11-25): the run asks another model, and
    /// parks as over limit only when none is left. `None` when the failure is no 402, or when the
    /// switch is spent, so the caller parks it as it always has.
    pub(super) async fn switched_on_limit(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        failure: &ModelFailure,
    ) -> Result<Option<Flow>, AgentError> {
        if !failure.park.as_ref().is_some_and(|p| p.status == 402) {
            return Ok(None);
        }
        // A run on a person's own model is never handed to another one, and a refusal of it is not parked: it ends with
        // what the gateway said (ADR 0137).
        if self.on_own_model(state) {
            return Ok(Some(Flow::Fail(format!(
                "model call failed: {}",
                failure.message
            ))));
        }
        let from = self.live_model(state).alias.to_owned();
        match self
            .switched_on_lock(ctx, state, &from, &failure.message)
            .await
        {
            Flow::Next => {
                state.model_wait = None;
                Ok(Some(Flow::Next))
            }
            _ => Ok(None),
        }
    }

    /// What a model call the endpoint refused as locked does (ADR 0064, amended 2026-11-23): the
    /// first time, with a fallback, the run switches to it, says so as a step, and asks the turn
    /// again; a lock on the fallback, or with no fallback, fails the run, save for a 402, which
    /// parks it as over limit ([`switched_on_limit`](Self::switched_on_limit)).
    pub(super) async fn switched_on_lock(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        locked: &str,
        message: &str,
    ) -> Flow {
        // The one rule for every start of a switch on a failure (a turn's lock, a summary's lock, a 402): a run on a person's
        // own model never switches to a platform model, whatever the answer was (ADR 0137).
        if self.on_own_model(state) {
            return Flow::Fail(format!("model call failed: {message}"));
        }
        let Some(fallback) = &self.fallback else {
            return Flow::Fail(format!("model call failed: {message}"));
        };
        if let Some(switch) = &state.model_switch {
            return Flow::Fail(format!(
                "model call failed: {message}: `{locked}` is the fallback of `{}`, which the \
                 endpoint did not allow either, and a run switches once",
                switch.from
            ));
        }
        let from = self.live_model(state).alias.to_owned();
        let to = fallback.alias.clone();
        if from == to {
            return Flow::Fail(format!(
                "model call failed: {message}: `{locked}` is also the fallback of this agent, so \
                 there is no other model to continue on"
            ));
        }
        tracing::info!(run = %ctx.run_id(), %from, %to, "the endpoint does not allow the model: the run continues on its fallback");
        ctx.emit(RunEvent::Step(
            StepEvent::new(
                format!("model-switch:{}", state.turns),
                StepKind::Tool,
                "Switched model",
                StepState::Completed,
            )
            .with_icon(StepIcon::Think)
            .with_detail(format!(
                "The model `{from}` is not allowed; this run continues on `{to}`"
            )),
        ))
        .await;
        state.model_switch = Some(ModelSwitch {
            from,
            to,
            turn: state.turns,
        });
        Flow::Next
    }
}
