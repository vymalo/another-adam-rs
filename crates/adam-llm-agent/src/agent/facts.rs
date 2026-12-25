//! The facts a round of tool calls is decided from, and the early-work record.

use super::*;

/// What a call needs to run its step, made before the call starts.
pub(super) struct Prepared {
    pub(super) tool_ctx: ToolCtx,
    /// The sources and what they see of the run, to check what a source holds back.
    pub(super) holding: Option<(Vec<DynToolSource>, SourceCtx)>,
    /// What the run's session narrows (ADR 0054 slice 3), checked **before** the sources' holds and
    /// whether or not the agent has sources.
    pub(super) narrowing: Arc<SessionNarrowing>,
    pub(super) unjournaled: Arc<Cell<SandboxUsage>>,
    /// A person can approve a call of this run ([`CallFacts::approvable`]).
    pub(super) approvable: bool,
}

/// What a tool call's context is made from: the `Ctx` it is taken from does not exist inside
/// [`Ctx::step`], where a call that starts while the model writes is prepared.
#[derive(Clone)]
pub(super) struct CtxFacts {
    pub(super) run: RunId,
    pub(super) conversation_id: Option<String>,
    pub(super) attempt: u32,
    pub(super) emitter: Emitter,
    pub(super) cancel: CancelToken,
    pub(super) child_starter: ChildStarter,
}

impl CtxFacts {
    /// The six things a call's context needs from the transition's `Ctx`.
    pub(super) fn of(ctx: &Ctx) -> Self {
        Self {
            run: ctx.run_id(),
            conversation_id: ctx.conversation_id().map(str::to_owned),
            attempt: ctx.attempt(),
            emitter: ctx.emitter(),
            cancel: ctx.cancel_token(),
            child_starter: ctx.child_starter(),
        }
    }
}

/// How a call of a segment ended.
pub(super) enum Finished {
    /// The call took no step (bad arguments, a tool nobody has): what the model is told.
    Said(String),
    /// The recorded outcome of the call's step.
    Ran {
        outcome: Box<Result<HookedOutput, ToolError>>,
        unjournaled: Arc<Cell<SandboxUsage>>,
        live: Live,
    },
}

/// One call of a segment, as the drive loop takes it.
pub(super) enum Slot {
    /// The call takes no step: the model is told why.
    Shortcut,
    /// The call runs in this transition's task.
    Fresh(Box<Prepared>, ReservedStep),
    /// The call started while the model wrote: its work is done (or still running), and its step
    /// records the outcome it gave.
    Started(Box<Finished>, ReservedStep),
}

/// What was said about the end of a call's step as it happened, so that applying the result says it
/// again only when it changes.
pub(super) struct Live {
    /// The state and the text of an end that applying the result may change; `None` for an end
    /// that it cannot.
    pub(super) said: Option<(StepState, String)>,
}

/// What the run state says to the call it is about to run.
#[derive(Clone)]
pub(super) struct CallFacts {
    /// Bytes of files the run has already handed over.
    pub(super) files_used: u64,
    /// The turn that asked for the call stopped at the output limit.
    pub(super) output_cut: bool,
    /// The outputs the run keeps in its own state, and how many bytes it may still keep there.
    pub(super) kept: Arc<BTreeMap<String, String>>,
    pub(super) kept_left: usize,
    /// What the run admits as images from now on: the gate for this model and what the history holds.
    pub(super) images: ImageGate,
    /// The words the run was started with (`Conversation::task`), for a source that decides from
    /// them: the same text at every turn and at every call.
    pub(super) task: Option<Arc<str>>,
    /// The skills the run's session lists (`Conversation`'s header), for a skills tool to refuse
    /// one outside it ([`ToolCtx::skills`]).
    pub(super) skills: Option<Arc<[String]>>,
    /// The header of the session the run is a round of, for a tool that reads the session's own
    /// switches ([`ToolCtx::session`], `session_send`).
    pub(super) session: Option<Arc<SessionHeader>>,
    /// What the run has loaded so far (`Conversation::loaded`): what a loader reads to refuse a
    /// second load, and what the source that withholds a group's tools reads.
    pub(super) loaded: Arc<[Loaded]>,
    /// The loaded tools a request did not carry (`Conversation::removed_tools`).
    pub(super) removed_tools: Arc<[String]>,
    /// The tools the run's session holds back ([`SessionNarrowing`]).
    pub(super) narrowing: Arc<SessionNarrowing>,
    /// How many custom events the transition's calls have emitted: one counter for all of them.
    pub(super) event_budget: Arc<AtomicUsize>,
    /// Whether a person can approve a call a hook asks about (ADR 0050, slice H8): the run may ask
    /// the person ([`Conversation::may_ask_person`]) and somebody answers it (not
    /// [`is_unattended`]). When not, an `Ask` is recorded as a `deny`.
    pub(super) approvable: bool,
}

/// The runs a call reads, owned: the root run, the step of it a child works under, the plan, the run
/// the call's model names ([`model_run_of`]) and the run whose workspace it reads
/// ([`workspace_run_of`]). What [`EarlyFacts`] takes while the model is still writing.
pub(super) type OwnedRootFacts = (
    Option<RunId>,
    Option<String>,
    Option<Plan>,
    Option<RunId>,
    Option<RunId>,
    Option<PromptStatement>,
);

/// [`OwnedRootFacts`], borrowed from it for one call.
pub(super) type RootFacts<'a> = (
    Option<RunId>,
    Option<&'a str>,
    Option<&'a Plan>,
    Option<RunId>,
    Option<RunId>,
    Option<&'a PromptStatement>,
);

/// What the calls of a turn that starts while the model writes need from the run, owned: taken
/// from the state and the `Ctx` before [`Ctx::step`], which is where they start.
pub(super) struct EarlyFacts {
    pub(super) ctx: CtxFacts,
    /// The step's one shared copy of the run's context: every call of the turn reads the same map.
    pub(super) context: Option<Arc<Map<String, Value>>>,
    /// The runs the calls read: the root, the step under it, the plan, the run the model calls
    /// name, and the run whose workspace they read ([`workspace_run_of`]).
    pub(super) root: OwnedRootFacts,
    pub(super) kept: Arc<BTreeMap<String, String>>,
    pub(super) kept_left: usize,
    pub(super) files_used: u64,
    pub(super) images: ImageGate,
    pub(super) output_cut: bool,
    pub(super) task: Option<Arc<str>>,
    /// The skills the run's session lists, as the turn starts ([`CallFacts::skills`]).
    pub(super) skills: Option<Arc<[String]>>,
    /// The header of the session the run is a round of, as the turn starts ([`CallFacts::session`]).
    pub(super) session: Option<Arc<SessionHeader>>,
    /// What the run has loaded as the turn starts, for the calls that read it.
    pub(super) loaded: Arc<[Loaded]>,
    /// The loaded tools a request did not carry, as the turn starts.
    pub(super) removed_tools: Arc<[String]>,
    /// The tools the run's session holds back, as the turn starts.
    pub(super) narrowing: Arc<SessionNarrowing>,
    /// The transition's counter of custom events ([`CallFacts::event_budget`]).
    pub(super) event_budget: Arc<AtomicUsize>,
    /// Whether a person can approve a call of the turn ([`CallFacts::approvable`]).
    pub(super) approvable: bool,
    pub(super) turn: crate::early::Turn,
    /// The committed `repeats` of the run, for the doom-loop decision of the first call.
    pub(super) repeats: Option<Repeats>,
}

/// The calls of a turn that started while the model was still writing (ADR 0049, amended
/// 2026-11-18): their work runs beside the stream, and the turn hands it to their journaled steps
/// once it is recorded.
///
/// A started call's `running` step event is said when it starts and its end when it finishes, both
/// while the stream goes on; its result is held here until the turn's step is written. Nothing is
/// journaled before the turn: a crash loses the results, and the replay asks the model again and
/// runs the calls again (at-least-once, ADR 0049 decision 8).
pub(crate) struct Early<'a> {
    pub(super) agent: &'a LlmAgent,
    pub(super) facts: EarlyFacts,
    /// What the sources said of the tools they offered for this turn.
    pub(super) notes: Vec<ToolNote>,
    /// The tools whose own schema has an `after_previous`: the loop does not read one for them.
    pub(super) own_order: Vec<String>,
    /// The calls that started, in the order they started, with their position in the turn.
    pub(super) started: Vec<(usize, ToolCall)>,
    /// What each started call shares, while it runs: `None` once it has finished.
    pub(super) accesses: Vec<Option<ToolAccess>>,
    /// What each call the gate refused shares: it runs at the turn (when it runs at all), after
    /// every early call, so a later call that conflicts with it cannot start early either.
    pub(super) waiting: Vec<ToolAccess>,
    /// Their work, by position in `started`.
    pub(super) running: FuturesUnordered<BoxFuture<'static, (usize, Finished)>>,
    /// The results that came back while the stream went on, by position in `started`.
    pub(super) done: Vec<Option<Finished>>,
    /// The context of the first started call: the budgets of a segment are one for all its calls.
    pub(super) head: Option<ToolCtx>,
    /// The gate of the turn.
    pub(super) gate: crate::early::Gate,
    /// How many calls of the turn the client announced.
    pub(super) seen: usize,
    /// A started call failed transiently: no call starts after it (ADR 0049 decision 9).
    pub(super) failed: bool,
}

impl<'a> Early<'a> {
    pub(super) fn new(
        agent: &'a LlmAgent,
        facts: EarlyFacts,
        notes: Vec<ToolNote>,
        own_order: Vec<String>,
    ) -> Self {
        let gate = crate::early::Gate::new(
            facts.turn,
            facts.repeats.as_ref().map(|repeats| repeats.key.clone()),
        );
        Self {
            agent,
            facts,
            notes,
            own_order,
            started: Vec::new(),
            accesses: Vec::new(),
            waiting: Vec::new(),
            running: FuturesUnordered::new(),
            done: Vec::new(),
            head: None,
            gate,
            seen: 0,
            failed: false,
        }
    }

    /// The root, root step and plan of the run, as [`prepare`](LlmAgent::prepare) takes them.
    pub(super) fn root(&self) -> RootFacts<'_> {
        (
            self.facts.root.0,
            self.facts.root.1.as_deref(),
            self.facts.root.2.as_ref(),
            self.facts.root.3,
            self.facts.root.4,
            self.facts.root.5.as_ref(),
        )
    }

    /// What reads the arguments of the call `id` of `tool` while the model writes them, when the call
    /// can run at all: a closing turn calls nothing, and a source's tool has no preview.
    pub(crate) fn preview(&self, id: &str, tool: &str) -> Option<crate::tool::Preview> {
        if self.facts.turn.closing || self.facts.ctx.cancel.is_cancelled() {
            return None;
        }
        let none = Map::new();
        let context = self.facts.context.as_deref().unwrap_or(&none);
        self.agent.tool(tool)?.preview(id, context)
    }

    /// Whether a started call is still running.
    pub(crate) fn is_running(&self) -> bool {
        !self.running.is_empty()
    }

    /// A call's arguments are whole: start it if the gate admits it, and say that it runs. A call
    /// the gate refuses waits for the turn, exactly as before.
    pub(crate) async fn announce(&mut self, mut call: ToolCall) {
        let index = self.seen;
        self.seen += 1;
        if self.facts.ctx.cancel.is_cancelled() {
            self.gate.cancel();
        }
        if self.failed {
            return;
        }
        // The loop takes `after_previous` out before anything else sees the call; the gate reads it
        // first (on the call as the model sent it) and decides.
        let own = self.own_order.contains(&call.name);
        let after_previous = if own {
            order::Order::Plain
        } else {
            order::take(&mut call.arguments)
        };
        let key = call_key(&call);
        let access = self.agent.access_of(&call);
        let shortcut = self.agent.shortcut(&call, self.facts.output_cut).is_some();
        let doom_loop = index == 0 && doom_loop_would_refuse(self.facts.repeats.as_ref(), &key);
        let conflicts = self
            .accesses
            .iter()
            .flatten()
            .chain(self.waiting.iter())
            .any(|running| running.conflicts(&access));
        let admitted = self.gate.admits(
            index,
            &crate::early::Candidate {
                after_previous,
                shortcut,
                access: &access,
                key: &key,
                doom_loop,
                running: self.running.len(),
                conflicts,
            },
        );
        if !admitted {
            // It runs at the turn, after every early call: a later call that conflicts with it
            // must wait for it too.
            self.waiting.push(access);
            return;
        }
        let silent = self
            .agent
            .source_note(&self.notes, &call.name)
            .is_some_and(|note| note.reports_step);
        say_with(
            &self.facts.ctx.emitter,
            silent,
            self.agent.start_event(&call, &self.notes),
        )
        .await;
        let facts = CallFacts {
            files_used: self.facts.files_used,
            output_cut: self.facts.output_cut,
            kept: Arc::clone(&self.facts.kept),
            kept_left: self.facts.kept_left,
            images: self.facts.images.clone(),
            task: self.facts.task.clone(),
            skills: self.facts.skills.clone(),
            session: self.facts.session.clone(),
            loaded: Arc::clone(&self.facts.loaded),
            removed_tools: Arc::clone(&self.facts.removed_tools),
            narrowing: Arc::clone(&self.facts.narrowing),
            event_budget: Arc::clone(&self.facts.event_budget),
            approvable: self.facts.approvable,
        };
        let mut prepared = self.agent.prepare(
            &self.facts.ctx,
            self.facts.context.as_ref(),
            self.root(),
            &self.notes,
            &call,
            facts,
        );
        match &self.head {
            Some(head) => prepared.tool_ctx = prepared.tool_ctx.sharing_budgets_of(head),
            None => self.head = Some(prepared.tool_ctx.clone()),
        }
        let i = self.started.len();
        let work = self.agent.early_work(
            i,
            call.clone(),
            self.notes.clone(),
            self.facts.ctx.emitter.clone(),
            prepared,
        );
        self.started.push((index, call));
        self.accesses.push(Some(access));
        self.done.push(None);
        self.running.push(work);
    }

    /// Poll the started calls, keeping the one that finished: the stream goes on while they run.
    pub(crate) async fn next(&mut self) {
        if let Some((i, finished)) = self.running.next().await {
            if let Finished::Ran { outcome, .. } = &finished {
                self.failed |= transient_failure(&self.started[i].1, outcome, None).is_some();
            }
            self.accesses[i] = None;
            self.done[i] = Some(finished);
        }
    }

    /// The results of the started calls, in the order of `calls`, and the context of the first of
    /// them (whose budgets the segment's other calls share); `None` when one of them is not the
    /// turn's call at that position, in which case the batch is dropped whole (it was computed from
    /// calls that no longer exist). Waits for the calls still running, within their own time limits.
    pub(super) async fn take(
        &mut self,
        calls: &[ToolCall],
    ) -> Option<(Option<ToolCtx>, Vec<Option<Finished>>)> {
        self.finish_all().await;
        let matched = self
            .started
            .iter()
            .all(|(index, call)| calls.get(*index) == Some(call));
        let mut results: Vec<Option<Finished>> = (0..calls.len()).map(|_| None).collect();
        if matched {
            for (i, (index, _)) in self.started.iter().enumerate() {
                results[*index] = self.done[i].take();
            }
        }
        let head = self.head.take();
        self.started.clear();
        self.accesses.clear();
        self.waiting.clear();
        self.done.clear();
        matched.then_some((head, results))
    }

    /// The result of the single call of the turn's first segment, when the segment is one call
    /// (`calls[0]`); `None` when the batch is not exactly it. Either way the batch is forgotten:
    /// a segment of several is taken by [`take`](Self::take).
    pub(super) async fn take_one(&mut self, call: &ToolCall) -> Option<Finished> {
        self.finish_all().await;
        let taken = match self.started.as_slice() {
            [(0, started)] if started == call => self.done[0].take(),
            _ => None,
        };
        self.started.clear();
        self.accesses.clear();
        self.waiting.clear();
        self.done.clear();
        self.head = None;
        taken
    }

    /// Wait for the calls still running, keeping their results. A cancel is the run's token, the
    /// parent of each call's: the loop waits [`TOOL_STOP_GRACE`] at most for them and then drops
    /// their futures (ADR 0049 decision 10).
    pub(super) async fn finish_all(&mut self) {
        let cancel = self.facts.ctx.cancel.clone();
        let mut cancelled = cancel.is_cancelled();
        let mut grace: Option<Pin<Box<tokio::time::Sleep>>> =
            cancelled.then(|| Box::pin(tokio::time::sleep(TOOL_STOP_GRACE)) as Pin<Box<_>>);
        loop {
            tokio::select! {
                biased;
                () = cancel.cancelled(), if !cancelled => {
                    cancelled = true;
                    grace = Some(Box::pin(tokio::time::sleep(TOOL_STOP_GRACE)));
                }
                () = async {
                    match grace.as_mut() {
                        Some(sleep) => sleep.await,
                        None => std::future::pending().await,
                    }
                } => {
                    // The calls that were running did not stop in time: their futures are dropped.
                    self.running = FuturesUnordered::new();
                    break;
                }
                next = self.running.next() => match next {
                    Some((i, finished)) => {
                        if let Finished::Ran { outcome, .. } = &finished {
                            self.failed |= transient_failure(&self.started[i].1, outcome, None).is_some();
                        }
                        self.accesses[i] = None;
                        self.done[i] = Some(finished);
                    }
                    None => break,
                },
            }
        }
    }

    /// Wait for the calls still running and forget everything: their results are not used.
    pub(super) async fn drain(&mut self) {
        self.finish_all().await;
        self.started.clear();
        self.accesses.clear();
        self.waiting.clear();
        self.done.clear();
        self.head = None;
    }

    /// The transition ends before the batch is used (a cancel, a stream error, a turn over its
    /// tool-call limit): wait for the calls still running and drop their results.
    pub(super) async fn settle(&mut self) {
        self.drain().await;
    }
}
