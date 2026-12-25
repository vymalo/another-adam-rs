//! Methods of [`LlmAgent`]: parking.

use super::*;

impl LlmAgent {
    /// How this turn's call is made as a job, if it is (ADR 0098 slice D3): the job the run
    /// already waits on, or the mechanism [`adam_model::resolve`] picks for this agent's urgency
    /// when that is not the stream. `Err` is a call no mechanism serves (class `Unsupported`).
    pub(super) fn job_plan(
        &self,
        ctx: &Ctx,
        state: &mut Conversation,
        alias: &str,
    ) -> Result<Planned, ModelError> {
        let existing = state.model_job.clone().filter(|j| j.turn == state.turns);
        if existing.is_none() {
            state.model_job = None;
        }
        if let Some(job) = existing {
            if self.model.jobs().is_none() {
                return Err(ModelError::unsupported(format!(
                    "the run waits on the provider's job {}, and this client offers no jobs",
                    job.id
                )));
            }
            // The cap on the wait: the setting, else the mechanism's own window. The clock is the
            // run's own, and the start is the job's journaled first park, so a restart neither
            // resets nor shortens it.
            let window = self
                .model
                .serves(alias)
                .all()
                .iter()
                .find(|s| s.mechanism == job.mechanism)
                .and_then(|s| s.window);
            let overdue = self
                .urgency_policy
                .job_cap(window)
                .is_some_and(|cap| ctx.now() - job.parked_since >= adam_core::time::span_of(cap));
            // The job was submitted by an earlier transition: what it asked for is what this run
            // asks for now, and the note is the one `resolve` gives again when it picks the
            // mechanism the job was submitted by (it is pure). A job submitted again one level more
            // immediate after it expired has no note: its cause is not known here.
            let asked = self.urgency_of(ctx, state);
            let note = adam_model::resolve(asked, &self.model.serves(alias), &self.urgency_policy)
                .ok()
                .filter(|resolution| resolution.mechanism() == job.mechanism)
                .and_then(|resolution| resolution.note());
            let urgency = CallUrgency {
                asked,
                mechanism: job.mechanism,
                note,
            };
            return Ok((
                Some(JobPlan {
                    key: job.key.clone(),
                    mechanism: job.mechanism,
                    lookup: false,
                    existing: Some(job),
                    attempt: ctx.attempt(),
                    policy: self.urgency_policy,
                    overdue,
                }),
                None,
                Urgency::Interactive,
                Some(urgency),
                None,
            ));
        }
        let asked = self.urgency_of(ctx, state);
        if asked == Urgency::Interactive {
            return Ok((None, None, Urgency::Interactive, None, None));
        }
        let serves = self.model.serves(alias);
        let resolution = adam_model::resolve(asked, &serves, &self.urgency_policy)?;
        resolution.log();
        let note = resolution.note();
        let urgency = CallUrgency {
            asked,
            mechanism: resolution.mechanism(),
            note,
        };
        if resolution.mechanism() == Mechanism::Stream {
            return Ok((None, note, Urgency::Interactive, Some(urgency), None));
        }
        // A tier is one request through `complete` or `stream`, so no job and no park: the request
        // carries the urgency and the client does the rest (it retries no capacity within its
        // budget and falls back by itself, with its own note; ADR 0098 slice D7).
        if resolution.mechanism() == Mechanism::Tier {
            return Ok((None, note, resolution.served, Some(urgency), None));
        }
        // Off-peak (ADR 0098, slice D8): an ordinary call, made once the peak hours are over; the
        // caller parks the run until then when `now` is inside them. The call itself is made as an
        // interactive one: waiting is the mechanism, so no tier is asked of the client as well.
        if resolution.mechanism() == Mechanism::OffPeak {
            return Ok((
                None,
                note,
                Urgency::Interactive,
                Some(urgency),
                resolution.support.peak_hours,
            ));
        }
        if self.model.jobs().is_none() {
            return Err(ModelError::unsupported(format!(
                "the client serves {} but offers no jobs to park a run on",
                resolution.mechanism()
            )));
        }
        Ok((
            Some(JobPlan {
                key: JobKey::for_call(ctx.run_id(), state.turns),
                mechanism: resolution.mechanism(),
                lookup: resolution.support.lookup_by_key,
                existing: None,
                attempt: ctx.attempt(),
                policy: self.urgency_policy,
                overdue: false,
            }),
            note,
            Urgency::Interactive,
            Some(urgency),
            None,
        ))
    }

    /// The urgency this run's model calls ask for (ADR 0098 decision 2): what the code that built
    /// the agent says, else, for a run nobody waits on, what the folder says or
    /// [`UNATTENDED_URGENCY`], else [`Urgency::Interactive`]. **The floor**: a person's turn is
    /// never given the folder's urgency, so a folder cannot defer it. The deployment's ceiling is
    /// applied by [`adam_model::resolve`].
    pub(super) fn urgency_of(&self, ctx: &Ctx, state: &Conversation) -> Urgency {
        if let Some(urgency) = self.urgency {
            return urgency;
        }
        if is_unattended(ctx.conversation_id(), Some(&state.context)) {
            self.folder_urgency.unwrap_or(UNATTENDED_URGENCY)
        } else {
            Urgency::Interactive
        }
    }

    /// The call is a job the provider has not finished: keep it in the state and park until the
    /// next poll (the journaled clock plus the poll interval, or what the provider suggested when
    /// that is longer). The conversation is as it was before the call, so the same call, which now
    /// polls, is made when the run wakes.
    pub(super) async fn parked_on_job(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        job: &RecordedJob,
    ) -> Result<Flow, AgentError> {
        let now = ctx.now_journaled().await?;
        let previous = state.model_job.take().filter(|j| j.id == job.id);
        let wait = job
            .poll_after()
            .map_or(self.job_poll, |asked| asked.max(self.job_poll));
        let wake_at = now + adam_core::time::span_of(wait);
        tracing::info!(
            run = %ctx.run_id(),
            id = %job.id,
            mechanism = %job.mechanism,
            wait_secs = wait.as_secs(),
            "the model call is a provider job that has not finished: the run waits on a timer"
        );
        state.model_job = Some(ModelJob {
            turn: state.turns,
            key: job.key.clone(),
            id: job.id.clone(),
            scope: job.scope.clone(),
            mechanism: job.mechanism,
            seen: job.seen,
            polls: previous.as_ref().map_or(0, |p| p.polls.saturating_add(1)),
            parked_since: previous.map_or(now, |p| p.parked_since),
            wake_at: Some(wake_at),
        });
        ctx.emit(RunEvent::Step(
            StepEvent::new(
                format!("model-job:{}", state.turns),
                StepKind::Tool,
                "Waiting for the model",
                StepState::Waiting,
            )
            .with_icon(StepIcon::Think)
            .with_detail(format!(
                "The provider's {} job has not finished; the run looks again later",
                job.mechanism
            )),
        ))
        .await;
        Ok(Flow::Sleep(wake_at))
    }

    /// What a model call that failed with `failure` does when it parks the run (ADR 0067
    /// decisions 4, 6 and 8): `None` for a failure that does not park, which the caller handles as
    /// it always has.
    ///
    /// A refusal whose provider parks ([`ModelError::Refused`]) parks on a timer or until woken, as
    /// the provider said; an endpoint that could not be reached parks on a timer, when this agent
    /// parks on one ([`ModelParking::when_unreachable`]) and the step's retries are spent. The
    /// conversation is left as it was before the call, with [`Conversation::model_wait`] set, so the
    /// same call is made again when the run wakes. A park on a timer waits with a backoff, and parks
    /// on a timer in a row past [`ModelParking::limit`] fail the run; a run nobody can wake (a
    /// schedule's firing) fails on a park until woken. What is recorded is the reason, the status
    /// and the slug, never anything else of the answer.
    pub(super) async fn parked_on_model(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        failure: &ModelFailure,
    ) -> Result<Option<Flow>, AgentError> {
        if failure.busy {
            return self
                .parked_on_busy_model(ctx, state, failure)
                .await
                .map(Some);
        }
        let (status, slug, timer) = match &failure.park {
            Some(park) => (
                Some(park.status),
                park.slug.clone(),
                park.timer_ms.map(Duration::from_millis),
            ),
            None if failure.unreachable
                && self.model_parking.when_unreachable
                && ctx.retries_left() == 0 =>
            {
                (None, None, Some(Duration::ZERO))
            }
            None => return Ok(None),
        };
        let reason = reason_of(status, slug.as_deref());
        let detail = detail_of(reason, status, slug.as_deref());
        let previous = state.model_wait.take();
        let run = ctx.run_id();
        let unattended = is_unattended(ctx.conversation_id(), Some(&state.context));
        // A schedule's firing is bound at no gateway yet (ADR 0067 decision 6): its refusals of
        // status 401 or 403 cannot be cured by waiting, and fail it.
        if unattended && matches!(status, Some(401 | 403)) {
            tracing::info!(%run, %detail, "the model refused a firing's call as unauthenticated: it fails");
            return Ok(Some(Flow::Fail(format!(
                "model call failed: {detail}; a schedule started this run, and nothing binds a firing at the model gateway"
            ))));
        }
        let Some(at_least) = timer else {
            if unattended {
                tracing::info!(%run, %detail, "the model refused the call, and nobody can wake this run: it fails");
                return Ok(Some(Flow::Fail(format!(
                    "model call failed: {detail}; a schedule started this run, so nobody can wake it"
                ))));
            }
            let now = ctx.now_journaled().await?;
            let parked_since = match &previous {
                Some(w) if w.park == ModelPark::UntilWoken => w.parked_since,
                _ => now,
            };
            tracing::info!(%run, %detail, "the model refused the call: the run waits until it is woken");
            state.model_wait = Some(ModelWait {
                reason: reason.to_owned(),
                status,
                slug,
                park: ModelPark::UntilWoken,
                parked_since,
                parks: 0,
                wake_at: None,
                busy: None,
            });
            return Ok(Some(Flow::Park));
        };
        let now = ctx.now_journaled().await?;
        let (parked_since, parks) = match &previous {
            Some(w) if w.park == ModelPark::Timer => (w.parked_since, w.parks.saturating_add(1)),
            _ => (now, 1),
        };
        let parked_for = Duration::try_from(now - parked_since).unwrap_or(Duration::ZERO);
        if parked_for >= self.model_parking.limit {
            tracing::info!(%run, %detail, parks, "parked on the model past the limit: the run fails");
            return Ok(Some(Flow::Fail(format!(
                "model call failed: {detail}; the run waited on the model for {}, past its limit of \
                 {} (MODEL_PARK_LIMIT)",
                words_of(parked_for),
                words_of(self.model_parking.limit)
            ))));
        }
        let wait = backoff(parks, at_least);
        // Never past the limit: a run asked to wait longer than it may wakes at the limit, and fails
        // then if it is refused again.
        let wake_at = (now + adam_core::time::span_of(wait))
            .min(parked_since + adam_core::time::span_of(self.model_parking.limit));
        tracing::info!(%run, %detail, parks, wait_secs = wait.as_secs(), "the model refused the call: the run waits on a timer");
        state.model_wait = Some(ModelWait {
            reason: reason.to_owned(),
            status,
            slug,
            park: ModelPark::Timer,
            parked_since,
            parks,
            wake_at: Some(wake_at),
            busy: None,
        });
        Ok(Some(Flow::Sleep(wake_at)))
    }

    /// A model that answered busy (`429`, [`ModelError::ModelBusy`]): the run waits **exactly** what
    /// the gateway said and makes the same call again, and nothing else. It is a bounded job of its
    /// own, not the backoff of a park: at most [`ModelParking::busy_attempts`] waits, and the waits
    /// in all from the first busy answer within [`ModelParking::busy_cap`] on the journaled clock (a
    /// wait that would pass it is not started). With no wait said, or past a bound, the run fails
    /// with a message that says the model is busy and to try again. The wait is recorded as
    /// [`ModelWait::busy`], which a front reads as "busy, you're in the queue"; a cancel ends it as
    /// it ends any wait, and the call that is answered clears it.
    async fn parked_on_busy_model(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        failure: &ModelFailure,
    ) -> Result<Flow, AgentError> {
        let run = ctx.run_id();
        let previous = state.model_wait.take().filter(|w| w.busy.is_some());
        let Some(asked) = failure.retry_after_ms.map(Duration::from_millis) else {
            tracing::info!(%run, "the model answered busy and said no wait: the run fails");
            return Ok(Flow::Fail(
                "model call failed: the model is busy and did not say when to come back; try again in a moment"
                    .into(),
            ));
        };
        let now = ctx.now_journaled().await?;
        let before = previous
            .as_ref()
            .and_then(|w| w.busy.as_ref())
            .map_or(0, |b| b.attempt);
        let attempt = before.saturating_add(1);
        let max = self.model_parking.busy_attempts;
        if attempt > max {
            tracing::info!(%run, max, "the model is still busy after the run's attempts: the run fails");
            return Ok(Flow::Fail(format!(
                "model call failed: the model is busy: no room after waiting {max} times; try again in a moment"
            )));
        }
        let parked_since = previous.as_ref().map_or(now, |w| w.parked_since);
        let spent = Duration::try_from(now - parked_since).unwrap_or(Duration::ZERO);
        let cap = self.model_parking.busy_cap;
        if spent.saturating_add(asked) > cap {
            tracing::info!(%run, wait_secs = asked.as_secs(), "the next wait on the busy model would pass the cap: the run fails");
            return Ok(Flow::Fail(format!(
                "model call failed: the model is busy: it asked for another {} and the run waits at most {} in all; try again in a moment",
                words_of(asked),
                words_of(cap)
            )));
        }
        let wake_at = now + adam_core::time::span_of(asked);
        tracing::info!(%run, attempt, wait_secs = asked.as_secs(), "the model is busy: the run waits as the gateway said, then asks again");
        state.model_wait = Some(ModelWait {
            reason: BUSY_REASON.to_owned(),
            status: Some(429),
            slug: None,
            park: ModelPark::Timer,
            parked_since,
            parks: attempt,
            wake_at: Some(wake_at),
            busy: Some(BusyWait {
                attempt,
                max_attempts: max,
                retry_after_secs: asked.as_secs() + u64::from(asked.subsec_nanos() > 0),
            }),
        });
        Ok(Flow::Sleep(wake_at))
    }

    /// The child's outcome as the result of the call that waited for it. Returns the state the end of
    /// the call's step carries.
    pub(super) fn answer_run(
        state: &mut Conversation,
        wait: &PendingRun,
        child: &ChildStatus,
    ) -> StepState {
        let (message, status) = match (&child.status, &child.error) {
            (RunStatus::Done, _) => (
                Message::tool_result(wait.call_id.clone(), render_output(child.output.as_ref())),
                StepState::Completed,
            ),
            (_, error) => (
                Message::tool_error(
                    wait.call_id.clone(),
                    backstop(
                        &format!(
                            "the run failed: {}",
                            error.as_deref().unwrap_or("no reason given")
                        ),
                        "",
                        false,
                    )
                    .into_owned(),
                ),
                StepState::Failed,
            ),
        };
        Arc::make_mut(&mut state.messages).push(message);
        if state
            .pending_calls
            .first()
            .is_some_and(|c| c.id == wait.call_id)
        {
            state.pending_calls.remove(0);
        }
        state.pending_wait = None;
        status
    }

    /// A child the run waited on has answered its call ([`Self::answer_run`]): when this agent tells
    /// the model the reports of sessions, the child is counted as reported, so a child that is a
    /// session's round (a subagent's one-shot session, ADR 0089 slice C1) is told once, as the
    /// call's result, and never again as a report of its session. A plain child run is in no
    /// listing, so counting it changes nothing; an agent that tells no reports keeps no count.
    pub(super) fn note_answered_round(&self, state: &mut Conversation, child: RunId) {
        if !self.session_agents.is_empty() {
            state.note_reported(&[child]);
        }
    }

    /// The model wait the head of a child's state says it has (ADR 0067 decision 5): its own, or
    /// the copy it keeps of its own child's — a park is shown through each parent, one level at a
    /// time. `None` for a child that works or waits on something else, and for a wait this build
    /// cannot read.
    /// The model wait of `round`, the first round of a session this run started and waits on,
    /// copied into the run's wait on it (`/pending_wait/model_wait`, where a front reads it), as
    /// [`PendingWait::Run`] keeps a child's: a message or a resume that woke this run (`waking`) is
    /// forwarded to a round parked on the model as one resume. The question of a round that asks the
    /// person through this run is copied the same way
    /// ([`PendingSession::child_question`](crate::PendingSession)). Returns whether the round is
    /// parked until it is woken or answered, so that this run waits with no timer.
    pub(super) async fn carry_round_park(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        round: RunId,
        waking: Option<&str>,
    ) -> Result<bool, AgentError> {
        let look = ctx.child_look(round).await?;
        let copy = look
            .as_ref()
            .filter(|look| !look.status.is_finished())
            .and_then(|look| Self::model_wait_of(look.head.as_ref()));
        let question = look
            .as_ref()
            .filter(|look| look.status.status == RunStatus::Parked)
            .and_then(|look| Self::question_of(look.head.as_ref(), round));
        let forwarded = match (&copy, waking) {
            (Some(_), Some(waking)) => {
                ctx.resume_child(round, forwarded_resume_id(waking, round))
                    .await?;
                true
            }
            _ => false,
        };
        let until_woken = !forwarded
            && copy
                .as_ref()
                .is_some_and(|wait| wait.park == ModelPark::UntilWoken);
        if let Some(PendingWait::Session(stored)) = &mut state.pending_wait {
            stored.model_wait = if forwarded { None } else { copy };
            stored.child_question = question;
            return Ok(until_woken || stored.child_question.is_some());
        }
        Ok(until_woken)
    }

    /// The question `round` waits on, from the head of its state, when it asks the person through the
    /// run that reads this: its own, or the one it shows of a round it waits on itself.
    fn question_of(head: Option<&Value>, round: RunId) -> Option<ChildQuestion> {
        let head = head?;
        let context = head.get("context")?.as_object()?;
        if !crate::conversation::asks_through(context, round) {
            return None;
        }
        let wait = head.get("pending_wait")?;
        let asked = wait.get("child_question").unwrap_or(wait);
        serde_json::from_value(asked.clone()).ok()
    }

    /// Hand the person's answer down: when this run shows the question of a round it waits on, the
    /// first message of `inbox` answers that question, and is delivered to the round under an id a
    /// replay writes again. What is left is read by this run. The message's context stays here, as a
    /// child is given only its parent's limits; a round that ended meanwhile takes no message, and
    /// this run reads it as words.
    pub(super) async fn hand_answer_down(
        &self,
        ctx: &mut Ctx,
        state: &mut Conversation,
        mut inbox: Vec<Inbound>,
    ) -> Result<Vec<Inbound>, AgentError> {
        let round = match &state.pending_wait {
            Some(PendingWait::Session(wait)) if wait.child_question.is_some() => wait.session,
            _ => return Ok(inbox),
        };
        let Some(at) = inbox.iter().position(|i| {
            i.kind == crate::MESSAGE_KIND
                && !state.has_read(&i.id)
                && !crate::approval::is_typed(&i.payload)
                && parse_user_text(&i.payload).is_ok()
        }) else {
            return Ok(inbox);
        };
        let mut payload = inbox[at].payload.clone();
        if let Some(members) = payload.as_object_mut() {
            members.remove("context");
            members.remove(adam_runtime::SESSION_STATE_KEY);
        }
        let answer = Inbound::new(crate::MESSAGE_KIND, payload)
            .with_id(forwarded_answer_id(&inbox[at].id, round));
        if ctx.tell_child(round, answer).await? {
            let read = inbox.remove(at);
            state.note_read(&read.id);
            if let Some(context) = parse_context(&read.payload) {
                state.merge_context(context);
            }
            if let Some(prompt) = parse_prompt_statement(&read.payload) {
                state.prompt_statement = Some(prompt);
            }
        }
        if let Some(PendingWait::Session(wait)) = &mut state.pending_wait {
            wait.child_question = None;
        }
        Ok(inbox)
    }

    pub(super) fn model_wait_of(head: Option<&Value>) -> Option<ModelWait> {
        let head = head?;
        let wait = head
            .get("model_wait")
            .or_else(|| head.pointer("/pending_wait/model_wait"))?;
        serde_json::from_value(wait.clone()).ok()
    }

    /// Whether a cut turn has nothing the model would see: no reasoning text, no raw reasoning
    /// block and no opaque members. A message with a carrier is not empty on the wire, so it stays.
    pub(super) fn cut_turn_has_nothing_to_send(message: &Message) -> bool {
        match message {
            Message::Assistant {
                reasoning: None,
                provider,
                ..
            } => provider
                .as_ref()
                .is_none_or(|turn| turn.reasoning.is_none() && turn.members.is_empty()),
            _ => false,
        }
    }
}
