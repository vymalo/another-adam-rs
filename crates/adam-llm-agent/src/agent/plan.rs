//! Plans for a model job and for a round report.

use super::*;

/// What [`LlmAgent::model_turn`] returns: the flow, the calls that started while the model wrote, and
/// the action a hook asked for.
pub(super) type TurnResult<'s> =
    Result<(Flow, Option<Early<'s>>, Option<adam_plugin::HookAction>), AgentError>;

/// What [`LlmAgent::model_turn`] holds when the model has answered, for [`LlmAgent::model_turn_after`].
pub(super) struct Answered<'s> {
    pub(super) recorded: Result<Recorded, ModelFailure>,
    pub(super) early: Option<Early<'s>>,
    pub(super) run: RunId,
    pub(super) turn: u32,
    pub(super) live_alias: String,
    pub(super) call_effort: Option<ReasoningEffort>,
    pub(super) call_urgency: Option<CallUrgency>,
    pub(super) call_binding: CallBinding,
    pub(super) closing: bool,
    pub(super) carried: Vec<String>,
    pub(super) sent: Vec<String>,
}

/// What [`LlmAgent::job_plan`] decides: the job to park on (none for a stream), the downgrade note
/// the call's usage carries, the urgency the request carries to the client (a tier's, slice D7),
/// what the `usage/v1` report says of the call's urgency, and the peak hours the call waits out
/// before it is made, if it is served off-peak (slice D8).
pub(super) type Planned = (
    Option<JobPlan>,
    Option<UrgencyNote>,
    Urgency,
    Option<CallUrgency>,
    Option<PeakHours>,
);

/// How the model call of one turn is made as a provider job ([`crate::model_job`]).
pub(super) struct JobPlan {
    /// The key a submit carries: `<run>/model:<turn>`.
    pub(super) key: JobKey,
    /// How the provider serves the call.
    pub(super) mechanism: Mechanism,
    /// Whether the client can look a job up by its key, so that a submit that may have gone through
    /// is looked for before it is made again.
    pub(super) lookup: bool,
    /// The job the run already waits on: poll it, never submit again.
    pub(super) existing: Option<ModelJob>,
    /// The transition's retry attempt, to say that a submit may repeat one.
    pub(super) attempt: u32,
    /// What the deployment allows of an urgency: an expired job is submitted again under it, one
    /// level more immediate.
    pub(super) policy: UrgencyPolicy,
    /// The job the run waits on has waited longer than the cap on a job's wait
    /// ([`UrgencyPolicy::job_max_wait`], else the mechanism's window), measured from the journaled
    /// first park, which a restart keeps. A job that is not finished by now is cancelled and the
    /// call escalates; one that is finished is still taken.
    pub(super) overdue: bool,
}

impl JobPlan {
    /// One step of the call: poll the job the run waits on, or submit it. Never waits, and is not
    /// raced with the run's cancellation: a submit dropped after the provider accepted it would
    /// lose the id, and both calls are one request.
    pub(super) async fn call(
        &self,
        model: &DynModel,
        mut request: ModelRequest,
        seen: usize,
        cancel: &CancelToken,
    ) -> Result<(ModelResponse, usize), ModelFailure> {
        let Some(jobs) = model.jobs() else {
            return Err(ModelFailure::from(ModelError::unsupported(
                "the model client offers no jobs",
            )));
        };
        if let Some(job) = &self.existing {
            return match jobs
                .poll(&job.id, &job.scope)
                .await
                .map_err(ModelFailure::from)?
            {
                JobPoll::Pending { .. } if self.overdue => {
                    // Past the cap: nobody should pay for an answer the run has stopped waiting
                    // for. Best effort, as a cancelled run's: a failure is logged and the call
                    // goes on, one level more immediate.
                    if let Err(error) = jobs.cancel(&job.id, &job.scope).await {
                        tracing::warn!(
                            target: "adam_llm_agent::model_job",
                            id = %job.id,
                            %error,
                            "cancelling the provider job that waited too long failed"
                        );
                    }
                    self.escalate(
                        model,
                        request,
                        seen,
                        job,
                        cancel,
                        "the provider's job waited longer than the cap and was cancelled",
                    )
                    .await
                }
                JobPoll::Pending { poll_after } => Err(ModelFailure::pending_on(RecordedJob {
                    key: job.key.clone(),
                    id: job.id.clone(),
                    scope: job.scope.clone(),
                    mechanism: job.mechanism,
                    seen: job.seen,
                    poll_after_ms: poll_after
                        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
                })),
                // The answer read the history the job was submitted with.
                JobPoll::Done(response) => Ok((*response, job.seen)),
                JobPoll::Cancelled => Err(ModelFailure::job_ended(format!(
                    "the provider's job {} was cancelled; it will not answer",
                    job.id
                ))),
                JobPoll::Expired => {
                    self.escalate(
                        model,
                        request,
                        seen,
                        job,
                        cancel,
                        "the provider's job expired",
                    )
                    .await
                }
            };
        }
        request.urgency = self.mechanism.urgency();
        let scope = JobScope::of(&request);
        let found = if self.lookup {
            jobs.find(&self.key, &scope)
                .await
                .map_err(ModelFailure::from)?
        } else {
            None
        };
        let id = match found {
            Some(id) => {
                tracing::info!(key = %self.key, %id, "a job under this key exists: it is polled, not submitted again");
                id
            }
            None => {
                if self.attempt > 0 && !self.lookup {
                    // The step ran before and did not record its answer: the provider may have the
                    // job already. A provider that honours the key makes no second one; for one that
                    // does not, this is the duplicate ADR 0098 decision 5 accepts: it costs, and
                    // never breaks the run.
                    tracing::warn!(
                        target: "adam_llm_agent::model_job",
                        key = %self.key,
                        attempt = self.attempt,
                        "a job is submitted again and the provider cannot look it up by its key: it may be a duplicate"
                    );
                }
                jobs.submit(&self.key, request)
                    .await
                    .map_err(ModelFailure::from)?
            }
        };
        Err(ModelFailure::pending_on(RecordedJob {
            key: self.key.clone(),
            id,
            scope,
            mechanism: self.mechanism,
            seen,
            poll_after_ms: None,
        }))
    }

    /// The job the run waited on expired (its window passed before the provider ran it): not a
    /// failure of the request. The call is made again **one level more immediate** than the job's
    /// mechanism ([`adam_model::Urgency::more_immediate`]), as [`adam_model::resolve`] serves that
    /// level under the deployment's policy (with the nearest-level fallback, so it never refuses
    /// the level the ladder lands on): a job mechanism is submitted under a new key and the run
    /// parks on it again, the stream is awaited here. With no level left, the call fails as a
    /// transient error. The step is recorded, so the resubmission is journaled like any submit, and
    /// the log line says that it happened.
    pub(super) async fn escalate(
        &self,
        model: &DynModel,
        mut request: ModelRequest,
        seen: usize,
        job: &ModelJob,
        cancel: &CancelToken,
        why: &'static str,
    ) -> Result<(ModelResponse, usize), ModelFailure> {
        let from = job.mechanism.urgency();
        let spent = || {
            ModelFailure::from(ModelError::transient(format!(
                "the provider's {} job {} ended ({why}) and no more immediate level serves the call",
                job.mechanism, job.id
            )))
        };
        let Some(level) = from.more_immediate() else {
            return Err(spent());
        };
        let Some(jobs) = model.jobs() else {
            return Err(spent());
        };
        let policy = UrgencyPolicy {
            ceiling: level,
            fallback: adam_model::Fallback::Nearest,
            retention: self.policy.retention,
            job_max_wait: self.policy.job_max_wait,
            deferred_order: self.policy.deferred_order,
        };
        let resolution = adam_model::resolve(level, &model.serves(&request.model), &policy)
            .map_err(|_| spent())?;
        tracing::warn!(
            target: "adam_llm_agent::model_job",
            id = %job.id,
            from = %from,
            to = %resolution.served,
            mechanism = %resolution.mechanism(),
            reason = why,
            "the provider's job ended without an answer: the call is made again one level more immediate"
        );
        request.urgency = resolution.served;
        if matches!(
            resolution.mechanism(),
            Mechanism::Stream | Mechanism::OffPeak
        ) {
            return tokio::select! {
                biased;
                () = cancel.cancelled() => Err(ModelFailure::cancelled()),
                answer = model.complete(request) => answer.map(|r| (r, seen)).map_err(ModelFailure::from),
            };
        }
        let key = JobKey::new(format!("{}/up:{}", job.key, resolution.served));
        let scope = JobScope::of(&request);
        let id = match if resolution.support.lookup_by_key {
            jobs.find(&key, &scope).await.map_err(ModelFailure::from)?
        } else {
            None
        } {
            Some(id) => id,
            None => jobs
                .submit(&key, request)
                .await
                .map_err(ModelFailure::from)?,
        };
        Err(ModelFailure::pending_on(RecordedJob {
            key,
            id,
            scope,
            mechanism: resolution.mechanism(),
            seen,
            poll_after_ms: None,
        }))
    }
}

/// The note a call's usage report carries: the client's own (a tier that had no capacity and made
/// the call again without it) wins over the resolution's, which only says what was chosen before
/// the call; when both speak, the client's note keeps what the call first asked for.
pub(super) fn noted(
    client: Option<UrgencyNote>,
    resolved: Option<UrgencyNote>,
) -> Option<UrgencyNote> {
    match (client, resolved) {
        (Some(mut client), Some(resolved)) => {
            client.asked = resolved.asked;
            Some(client)
        }
        (client, resolved) => client.or(resolved),
    }
}

/// A model call as the journal records it: the response, and the stream its words were sent as, if
/// they were (see [`LlmAgentBuilder::stream_text`]).
///
/// The response's own members are written at the top level, as a journal written before streaming
/// existed holds them (a bare [`ModelResponse`]), which therefore decodes as one with no stream.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Recorded {
    #[serde(flatten)]
    pub(super) response: ModelResponse,
    /// Absent when the words were not streamed, and in journals written before they could be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) stream: Option<String>,
    /// What the tool sources said about the tools they offered for this call ([`ToolNote`]); absent
    /// when they said nothing and in journals written before the notes existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) notes: Vec<ToolNote>,
    /// How many messages the history held when the call was made. A turn that is replayed in a later
    /// transition (the commit of the first was lost) sees a longer history if a message arrived in
    /// between, and then knows its answer did not read it. Absent in journals written before, which
    /// read as "the answer is current".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) seen: Option<usize>,
    /// The call's id for its usage report ([`call_id`]), made inside the step: a replay reports the
    /// call under the same id, a call made again (its first try never recorded) under another.
    /// Absent in journals written before reports existed, which report under [`old_call_id`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) call: Option<String>,
    /// The tools whose own schema has an `after_previous`: their calls keep the argument as it is
    /// ([`order`]). Absent when none, and in journals written before it existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) own_order: Vec<String>,
    /// The reports of sessions the request was given before the call ([`RoundReport`], ADR 0045
    /// slice 3), in the order they were appended to it. Absent when there were none, and in
    /// journals written before they existed, which read as none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) reports: Vec<RoundReport>,
    /// What the listing made for the reports saw: whether a session of the conversation is not
    /// closed. `None` when the call made no listing (or it failed), and in journals written before
    /// it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) sessions_open: Option<bool>,
    /// The loaded tools the request actually carried **before a source withheld any**, in the order
    /// the run loaded them: the turn transition journals every loaded tool the sources no longer
    /// hold as removed ([`Conversation::removed_tools`](crate::Conversation::removed_tools)), so a
    /// replay decides the same. Absent when nothing was loaded, and in journals written before it
    /// existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) offered: Vec<String>,
    /// The loaded tools the **final** request carried: compared with the previous request's set to
    /// decide whether this turn's request grew (a load, not a tier hide). Absent when nothing was
    /// loaded, and in journals written before it existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) carried: Vec<String>,
    /// The loaders the sources still offered on the turn the request was made: recomputed on every
    /// run's first turn and recorded in [`Conversation::loaders`](crate::Conversation::loaders), so
    /// a dev reload's new catalogue replaces a stale one. `None` on the other turns (nothing to
    /// record), and in journals written before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) loaders: Option<Vec<Loader>>,
    /// The groups the **task** loaded, journaled on the run's first turn so a compaction's recap
    /// names them. Absent when there were none, after the first turn, and in journals written
    /// before it existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) task_loaded: Vec<Loaded>,
    /// The final request grew by a loaded group's tools (the tier did not hide all of them): the
    /// turn transition records it in [`Conversation::tools_appended`](crate::Conversation::tools_appended).
    /// Absent when it did not, and in journals written before it existed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) grew: bool,
    /// The tools array this call fixed for the run, when it was the run's first (or the first
    /// since a journal that held none): the transition writes it to
    /// [`Conversation::fixed_tools`](crate::Conversation::fixed_tools). Absent on every later
    /// call, and in journals written before it existed.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "adam_model::stored_tools::optional"
    )]
    pub(super) fixed: Option<Vec<ToolSpec>>,
    /// The tools this call added to what the run had: the transition records them in the history
    /// in front of the answer ([`Message::ToolsAdded`]), as the request carried them. Absent when
    /// none, and in journals written before it existed.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        with = "adam_model::stored_tools"
    )]
    pub(super) added: Vec<ToolSpec>,
    /// The system prompt this call fixed for the run, when it was the run's first (or the first
    /// since a journal that held none): the transition writes it to
    /// [`Conversation::fixed_system`](crate::Conversation::fixed_system). Absent on every later
    /// call, and in journals written before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) fixed_system: Option<FixedSystem>,
    /// The change of the words in force this call made: the transition records it in the history in
    /// front of the answer ([`Message::WordsAdded`]) and in the fixed prompt's `words`. Absent
    /// when the sources said what they had said, and in journals written before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) words: Option<WordsChange>,
    /// The action a deciding hook asked for (ADR 0050, decision 11, slice H1d), recorded in the
    /// step itself: a replay that finds the step recorded asks no hook again, and the loop
    /// performs the action as its own journaled step after this one. Absent when no hook asked
    /// for one, and from a record written before H1d.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) action: Option<adam_plugin::HookAction>,
    /// The final request's system prompt and tools, stored as blobs while the model answered
    /// ([`RecordedRequest`], ADR 0087 decision 7): the turn transition keeps it in
    /// [`Conversation::request`](crate::Conversation::request) and names its blobs in the commit,
    /// so a replay does the same without storing or reading anything. Absent when the store keeps
    /// no blobs or a put failed (recording is fail-open), and in journals written before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) request: Option<RecordedRequest>,
}

/// The report of one round, read for a model call that did not ask for it: the result of a
/// `subagent_read` the loop made itself. Journaled in the record of the call, so a replay tells
/// the model the same words.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct RoundReport {
    /// The session.
    pub(super) session: RunId,
    /// The round the report is of: the id of the call that carries it is made from it.
    pub(super) round: RunId,
    /// What the read of the session answered.
    pub(super) output: ToolOutput,
}

/// What a request is given for `reports`: one assistant message that calls `subagent_read` once
/// for each, then the results, in the same order. Pure: the request and the history are given the
/// same bytes. `paged` is the tool's ([`Tool::paged`]).
pub(super) fn report_messages(reports: &[RoundReport], paged: bool) -> Vec<Message> {
    if reports.is_empty() {
        return Vec::new();
    }
    let calls: Vec<ToolCall> = reports
        .iter()
        .map(|r| {
            ToolCall::new(
                report_call_id(r.round),
                SUBAGENT_READ,
                json!({ "session": r.session.to_string() }),
            )
        })
        .collect();
    let mut messages = vec![Message::Assistant {
        extra_content: None,
        content: Vec::new(),
        tool_calls: calls.clone(),
        reasoning: None,
        provider: None,
    }];
    messages.extend(reports.iter().zip(&calls).map(|(r, call)| Message::Tool {
        extra_content: None,
        call_id: call.id.clone(),
        content: backstop(&r.output.content, SUBAGENT_READ, paged).into_owned(),
        is_error: false,
        images: Vec::new(),
    }));
    messages
}

/// What a model call needs to tell the model the reports of sessions that ended: read inside the
/// step of the call, from the store.
pub(super) struct ReportPlan {
    /// The `subagent_read` tool: its `poll_remote` is the read of a report that has ended.
    pub(super) tool: DynTool,
    pub(super) tool_ctx: ToolCtx,
    pub(super) paged: bool,
    pub(super) starter: ChildStarter,
    pub(super) me: RunId,
    pub(super) agents: Arc<[String]>,
    /// The rounds already reported ([`Conversation::reported_rounds`]).
    pub(super) reported: Vec<RunId>,
    /// The ids of the report calls the history holds.
    pub(super) in_history: HashSet<String>,
    /// When the chain of tasks began ([`Conversation::chain_started`]).
    pub(super) since: Option<Timestamp>,
}

impl ReportPlan {
    /// List the sessions, read the report of each round that is due ([`is_due`]) and append them
    /// to `request` as the calls and results of reads. A listing or a read that fails is skipped,
    /// with a warning: the next call lists again. Returns the reports, and whether a session is
    /// still open (`None` when the listing failed).
    pub(super) async fn tell(self, request: &mut ModelRequest) -> (Vec<RoundReport>, Option<bool>) {
        let names: Vec<&str> = self.agents.iter().map(String::as_str).collect();
        let list = match self.starter.sessions(&names, 0, MAX_SESSION_PAGE).await {
            Ok(list) => list,
            Err(e) => {
                tracing::warn!(error = %report(&e), "listing the sessions to report failed; the next call lists again");
                return (Vec::new(), None);
            }
        };
        let mut open = list
            .sessions
            .iter()
            .any(|s| s.state != SessionState::Closed);
        let facts = DueFacts {
            me: self.me,
            reported: &self.reported,
            in_history: &self.in_history,
            since: self.since,
        };
        let mut reports = Vec::new();
        for session in list.sessions.iter().filter(|s| is_due(s, &facts)) {
            match self
                .tool
                .poll_remote(&self.tool_ctx, &session.id.to_string())
                .await
            {
                Ok(RemotePoll::Ready(output)) if !output.is_error => {
                    if let Some(round) = output.reported.first().copied() {
                        reports.push(RoundReport {
                            session: session.id,
                            round,
                            output,
                        });
                        continue;
                    }
                }
                Ok(RemotePoll::Ready(_)) => {
                    tracing::warn!(session = %session.id, "the read of a report answered an error; the next call looks again");
                }
                // The round the report is of has not ended as far as the read can tell (a closing
                // round still works): it is due, and looked at again.
                Ok(RemotePoll::Working) => {}
                Err(e) => {
                    tracing::warn!(session = %session.id, error = %e, "reading a report failed; the next call looks again");
                }
            }
            // A due report that was not appended keeps the listing on.
            open = true;
        }
        Arc::make_mut(&mut request.messages).extend(report_messages(&reports, self.paged));
        (reports, Some(open))
    }
}

/// The id of the stream of the words of turn `turn` of `run`: unique within the task, because the
/// run and the turn are, and because a retry of the turn (the failed try's journal is abandoned and
/// the step runs again) is another stream, which the suffix tells from the one that was abandoned.
pub(super) fn stream_id(run: RunId, turn: u32) -> String {
    let mut suffix = uuid::Uuid::new_v4().simple().to_string();
    suffix.truncate(8);
    format!("{run}-m{turn}-{suffix}")
}

/// The id of model call `turn` of `run` in its usage report: unique within the task (the run id is
/// in it, a child run's too), at most 57 bytes. Made inside the journaled step and recorded with the
/// answer, like [`stream_id`]: a replay finds it there, and a call that runs again because its first
/// try was never recorded (the process died before the journal write) is a new call with a new id.
pub(super) fn call_id(run: RunId, turn: u32) -> String {
    let mut suffix = uuid::Uuid::new_v4().simple().to_string();
    suffix.truncate(8);
    format!("{run}-c{turn}-{suffix}")
}

/// The id of a call recorded by a build that made none: the run and the turn, which a replay of the
/// same journal entry always gives again.
pub(super) fn old_call_id(run: RunId, turn: u32) -> String {
    format!("{run}-c{turn}")
}

/// The id of the stream the reasoning of a model turn is sent as: apart from [`stream_id`]'s, which
/// is the id of the message the words become.
pub(super) fn reasoning_stream_id(run: RunId, turn: u32) -> String {
    let mut suffix = uuid::Uuid::new_v4().simple().to_string();
    suffix.truncate(8);
    format!("{run}-r{turn}-{suffix}")
}

/// What a turn does with the reasoning its model wrote: counts it (a DEBUG line with how many
/// characters, never the text), says it as a stream of its own when it was not already sent while it
/// was written (`streamed`), and **drops it from the response**, so it is in no journal, no output
/// and no step. The reasoning a client echoes back lives in the message, which is not touched.
pub(super) async fn unthought(
    emitter: &Emitter,
    run: RunId,
    turn: u32,
    streamed: bool,
    mut response: ModelResponse,
) -> ModelResponse {
    if let Some(reasoning) = response.reasoning.take() {
        tracing::debug!(
            run = %run,
            turn,
            reasoning_chars = reasoning.chars().count(),
            streamed,
            "the model reasoned before it answered"
        );
        if !streamed {
            text_stream::say_reasoning(emitter, &reasoning, move || reasoning_stream_id(run, turn))
                .await;
        }
    }
    response
}
