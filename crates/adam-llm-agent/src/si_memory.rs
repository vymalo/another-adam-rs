//! `si_recall` and `si_record`: the run's self-improvement memory as two ordinary tool steps
//! (ADR 0081 decision 6).
//!
//! Both are [`Tool`]s like any other, so the loop journals them: a replay serves the recorded
//! result and asks the store nothing, and a retried step writes one attempt (the attempt id is the
//! tool call's id, and [`SiMemory::record`] treats a repeat of one it holds as a no-op).
//!
//! They are offered only when the run has a memory: [`AgentDef::si_memory`] resolved `On` **and**
//! the deployment supplied a handle. A run with `si_memory: off` or `SI_MEMORY=off` gets neither
//! tool nor loader, so its tool list is what it was.
//!
//! [`AgentDef::si_memory`]: https://docs.rs/adam-assembly

use std::sync::Arc;

use adam_memory::{
    Access, AttemptDraft, AttemptId, DynMemoryScopes, DynScopeResolver, Lesson, MemoryError,
    MemoryResult, MemoryScope, Problem, Provenance, Reader, RunScope, RunSubject, Scope,
    ScopeResolver, SiMemory,
};
use adam_model::ToolSpec;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::conversation::VERIFIED_PERSON_CONTEXT_KEY;
use crate::tool::{Tool, ToolCtx, ToolError, ToolOutput};
use crate::toolset::ToolSet;

/// The tool that reads the run's memory.
pub const SI_RECALL: &str = "si_recall";

/// The tool that writes to it.
pub const SI_RECORD: &str = "si_record";

/// The lazy group the two tools load together under (ADR 0066): `load__group__memory`.
pub const SI_MEMORY_GROUP: &str = "memory";

/// What the two tools read: the store, and the [`ScopeResolver`] that says whose memory a run
/// works in (ADR 0107 slice M3).
///
/// Whose memory it is belongs to the message, not to the process: one process serves many people.
/// So the handle holds no scope. Each call builds the run's [`run_subject`] and asks the resolver.
#[derive(Clone)]
pub struct SiMemoryHandle {
    memory: Arc<dyn SiMemory>,
    scopes: DynScopeResolver,
    /// The deployment's L2, when it configured one (`MEMORY_URL`). `None` is L1 alone, which is a
    /// working deployment (ADR 0081 decision 11).
    l2: Option<DynMemoryScopes>,
    /// The attempts this process's runs recorded, for the outcome observer ([`Self::with_outcomes`]).
    tracker: Arc<crate::si_observer::Tracker>,
    /// Whether the deployment's check tool reports to an outcome observer.
    outcomes: bool,
}

/// What the host verified of the run `ctx` belongs to, for a [`ScopeResolver`].
///
/// The caller is the part of the conversation id before its first `:` (the A2A conversation id is
/// `<caller>:<context id>`), or `-`. The person comes only from [`VERIFIED_PERSON_CONTEXT_KEY`],
/// which the host writes over whatever a message says while it verifies people. With that check off
/// nobody writes it, so a deployment then uses a resolver that reads the caller alone
/// (`adam_memory::ConfiguredScope`).
#[must_use]
pub fn run_subject(ctx: &ToolCtx) -> RunSubject {
    let caller = ctx
        .conversation_id()
        .and_then(|id| id.split_once(':'))
        .map(|(caller, _)| caller)
        .filter(|caller| !caller.is_empty())
        .unwrap_or("-");
    let subject = RunSubject::new(caller);
    let facts = ctx.context(VERIFIED_PERSON_CONTEXT_KEY);
    let Some(person) = facts.and_then(|facts| facts.get("sub")?.as_str()) else {
        return subject;
    };
    let subject = subject.person(Reader::new(person));
    match facts.and_then(|facts| facts.get("project")) {
        None => match facts.and_then(|facts| facts.get("memory")) {
            // The orchestrator says nothing of it: the deployment's settings decide.
            None => subject,
            Some(memory) => subject.memory(access(memory)),
        },
        Some(project) => {
            let memory = project.get("memory").and_then(access);
            let id = project.get("id").and_then(Value::as_str);
            subject.project(id.unwrap_or_default(), memory)
        }
    }
}

/// What a word of the assertion lets a run do. One that can't be read is no memory.
fn access(word: &Value) -> Option<Access> {
    match word.as_str() {
        Some("write") => Some(Access::Write),
        Some("read") => Some(Access::Read),
        _ => None,
    }
}

/// One scope for every run: a process that serves one caller, or a test.
struct OneScope(RunScope);

#[async_trait]
impl ScopeResolver for OneScope {
    async fn resolve(&self, _subject: &RunSubject) -> MemoryResult<RunScope> {
        Ok(self.0.clone())
    }
}

impl std::fmt::Debug for SiMemoryHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SiMemoryHandle").finish_non_exhaustive()
    }
}

impl SiMemoryHandle {
    /// A handle over `memory`, where `scopes` says which scope each run reads and writes.
    #[must_use]
    pub fn new(memory: Arc<dyn SiMemory>, scopes: DynScopeResolver) -> Self {
        Self {
            memory,
            scopes,
            l2: None,
            tracker: Arc::default(),
            outcomes: false,
        }
    }

    /// The same handle with an **outcome observer** (ADR 0081 decision 7): the assembly adds
    /// [`SiOutcomeObserver`](crate::SiOutcomeObserver) to the root agent's plugins, and a check tool
    /// that calls [`emit_check_outcome`](crate::emit_check_outcome) stamps the attempts the run
    /// recorded before it. Without this nothing stamps, and `si_record` tracks nothing.
    #[must_use]
    pub fn with_outcomes(mut self) -> Self {
        self.outcomes = true;
        self
    }

    /// The outcome observer, when [`with_outcomes`](Self::with_outcomes) asked for one.
    #[must_use]
    pub fn outcome_observer(&self) -> Option<Arc<dyn adam_plugin::Plugin>> {
        self.outcomes.then(|| {
            Arc::new(crate::si_observer::SiOutcomeObserver::new(
                Arc::clone(&self.memory),
                Arc::clone(&self.tracker),
            )) as Arc<dyn adam_plugin::Plugin>
        })
    }

    /// The same handle reading the deployment's L2 as well: the lessons of the run's own L2 scope
    /// come back from `si_recall` after the L1 problems (ADR 0081 decision 6).
    #[must_use]
    pub fn with_l2(mut self, memory: DynMemoryScopes) -> Self {
        self.l2 = Some(memory);
        self
    }

    /// A handle whose every call is the same caller: a process that serves one, or a test. Its L2
    /// scope is the holder's own, or the agent's name for a caller, which has none.
    #[must_use]
    pub fn one_caller(memory: Arc<dyn SiMemory>, scope: Scope, caller: impl Into<String>) -> Self {
        let l1 = scope.with_caller(caller);
        let audience = l1.audience();
        let l2 = l1
            .memory_scope()
            .unwrap_or_else(|| MemoryScope::new(audience.as_str()));
        Self::new(
            memory,
            Arc::new(OneScope(RunScope {
                l1,
                l2,
                audience,
                access: Access::Write,
                shared_as: None,
            })),
        )
    }

    /// Where the run of `subject` keeps its memory, or why it has none.
    async fn scope_for(&self, subject: &RunSubject) -> Result<RunScope, ToolError> {
        self.scopes.resolve(subject).await.map_err(refuse)
    }

    /// The two tools, ready for a [`ToolSet`] and a group named [`SI_MEMORY_GROUP`].
    #[must_use]
    pub fn tools(&self) -> ToolSet {
        ToolSet::new()
            .tool(SiRecall {
                handle: self.clone(),
            })
            .tool(SiRecord {
                handle: self.clone(),
            })
    }
}

/// `si_recall`: the scope's problems, freshest first, with what was tried and what was seen.
pub struct SiRecall {
    handle: SiMemoryHandle,
}

#[async_trait]
impl Tool for SiRecall {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: SI_RECALL.to_owned(),
            description: "Read what this agent has already learnt here: the problems it met, the \
                          remedies it tried, what it predicted and what it saw. Call it before \
                          solving something that looks familiar; it asks no one and costs one \
                          step. `si_record` writes what you learn."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false,
            }),
        }
    }

    async fn call(&self, ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.handle.scope_for(&run_subject(ctx)).await?;
        let problems = match self.handle.memory.recall(&run.l1).await {
            Ok(problems) => problems,
            Err(error) => return Err(refuse(error)),
        };
        let mut text = render(&problems);
        if let Some(l2) = &self.handle.l2 {
            match l2.open(&run.l2).recall(&run.audience).await {
                Ok(lessons) => {
                    text.push_str("\n\n");
                    text.push_str(&render_lessons(&lessons));
                }
                // An unreachable L2 never fails the run (decision 12): the L1 half still answers,
                // and the model is told the lessons could not be read.
                Err(error) => {
                    text.push_str("\n\nthe shared lessons could not be read: ");
                    text.push_str(&error.to_string());
                }
            }
        }
        Ok(ToolOutput::text(text))
    }
}

/// `si_record`: open a problem by its root cause, or add the attempt you are making to one.
pub struct SiRecord {
    handle: SiMemoryHandle,
}

#[async_trait]
impl Tool for SiRecord {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: SI_RECORD.to_owned(),
            description: "Record a problem and the attempt you are making at it, so the next run \
                          starts from what this one learnt. `root_cause` is the short reason it \
                          happened and is the problem's identity: the same root cause extends the \
                          problem instead of opening another. Write `predicted` before you see the \
                          outcome. A text that still holds a secret is refused and nothing is \
                          stored; the run goes on."
                .to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "root_cause": {
                        "type": "string",
                        "description": "The short root cause: why it happened, not what broke.",
                    },
                    "remedy": {
                        "type": "string",
                        "description": "What you are doing about it.",
                    },
                    "rationale": {
                        "type": "string",
                        "description": "Why you expect that to work.",
                    },
                    "predicted": {
                        "type": "string",
                        "description": "What you expect to see if it does; written before the outcome.",
                    },
                },
                "required": ["root_cause"],
                "additionalProperties": false,
            }),
        }
    }

    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let root_cause = match text_arg(&args, "root_cause") {
            Ok(text) => text,
            Err(why) => return Ok(ToolOutput::error(why)),
        };
        let subject = run_subject(ctx);
        let run = self.handle.scope_for(&subject).await?;
        if run.access == Access::Read {
            return Err(refuse(MemoryError::ReadOnly));
        }
        let scope = run.l1;
        let attempt = AttemptId::for_call(ctx.run_id(), ctx.call_id());
        // The chat a person can open, also for a helper's run: its rounds are the same proof.
        let conversation = ctx
            .conversation_id()
            .map(adam_runtime::root_conversation_id);
        let mut provenance = Provenance::new(
            ctx.run_id(),
            conversation.as_deref().unwrap_or(Provenance::UNNAMED),
        );
        // Several people and agents share a project's memory, so an attempt says whose run made it.
        if let (Some(person), Some(agent)) = (&subject.person, &run.shared_as) {
            provenance = provenance.person(person.as_str()).agent(agent);
        }
        let draft = AttemptDraft::new(root_cause, attempt.clone(), provenance);
        let draft = match optional_text(&args, "remedy") {
            Ok(Some(remedy)) => draft.remedy(remedy),
            Ok(None) => draft,
            Err(why) => return Ok(ToolOutput::error(why)),
        };
        let draft = match optional_text(&args, "rationale") {
            Ok(Some(rationale)) => draft.rationale(rationale),
            Ok(None) => draft,
            Err(why) => return Ok(ToolOutput::error(why)),
        };
        let draft = match optional_text(&args, "predicted") {
            Ok(Some(predicted)) => draft.predicted(predicted),
            Ok(None) => draft,
            Err(why) => return Ok(ToolOutput::error(why)),
        };
        match self.handle.memory.record(&scope, draft).await {
            Ok(problem) => {
                if self.handle.outcomes {
                    self.handle.tracker.recorded(
                        &ctx.run_id().to_string(),
                        ctx.call_id(),
                        attempt,
                        scope,
                    );
                }
                Ok(ToolOutput::text(format!(
                    "recorded: {} now holds {} attempt(s)",
                    problem.root_cause,
                    problem.attempts.len()
                )))
            }
            Err(error) => Err(refuse(error)),
        }
    }
}

/// A [`MemoryError`] as the loop sees it: a refusal the model reads and corrects, or a backend
/// failure worth retrying (ADR 0081 decision 12: an unreachable memory never stops a run, but the
/// step may be retried).
fn refuse(error: MemoryError) -> ToolError {
    if matches!(
        error,
        MemoryError::NoPerson | MemoryError::NoMemoryHere | MemoryError::ReadOnly
    ) {
        // A model told only that the call failed still promises the person to remember.
        return ToolError::Permanent(format!(
            "{error}. Nothing was kept, and trying again changes nothing. If the person asked you to remember it, tell them that you can't here."
        ));
    }
    match adam_error::Classify::class(&error) {
        adam_error::ErrorClass::Invalid | adam_error::ErrorClass::Rejected => {
            ToolError::Permanent(error.to_string())
        }
        _ => ToolError::from_classified(&error),
    }
}

/// The problems as text: bounded by the store's own limits, so a page is never unbounded.
fn render(problems: &[Problem]) -> String {
    if problems.is_empty() {
        return "no problem recorded in this scope yet".to_owned();
    }
    let mut out = format!(
        "{} problem(s) in this scope, freshest first:",
        problems.len()
    );
    for problem in problems {
        out.push_str("\n\n- ");
        out.push_str(&problem.root_cause);
        for attempt in &problem.attempts {
            out.push_str("\n  - ");
            out.push_str(if attempt.remedy.is_empty() {
                "(no remedy written)"
            } else {
                &attempt.remedy
            });
            if !attempt.predicted.is_empty() {
                out.push_str(" | predicted: ");
                out.push_str(&attempt.predicted);
            }
            match &attempt.observed {
                Some(observation) => {
                    out.push_str(" | observed: ");
                    out.push_str(&observation.detail);
                }
                None => out.push_str(" | not observed yet"),
            }
        }
    }
    out
}

/// The L2 lessons as text, after the L1 problems: what another run already learnt and a reviewer
/// approved (ADR 0081 decisions 9 and 10).
fn render_lessons(lessons: &[Lesson]) -> String {
    if lessons.is_empty() {
        return "no approved lesson for this audience yet".to_owned();
    }
    let mut out = format!("{} approved lesson(s), freshest first:", lessons.len());
    for lesson in lessons {
        out.push_str("\n\n- ");
        out.push_str(&lesson.root_cause);
        out.push_str("\n  remedy: ");
        out.push_str(&lesson.remedy);
        if !lesson.rationale.is_empty() {
            out.push_str("\n  why: ");
            out.push_str(&lesson.rationale);
        }
    }
    out
}

/// A required non-empty text argument.
fn text_arg(args: &Value, name: &str) -> Result<String, String> {
    match args.get(name) {
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.clone()),
        Some(Value::String(_)) => Err(format!("`{name}` is empty")),
        Some(_) => Err(format!("`{name}` must be a string")),
        None => Err(format!("`{name}` is required")),
    }
}

/// An optional non-empty text argument.
fn optional_text(args: &Value, name: &str) -> Result<Option<String>, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if text.trim().is_empty() => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("`{name}` must be a string")),
    }
}

#[cfg(test)]
mod tests {
    use adam_memory::{
        Audience, ConfiguredScope, InProcessMemory, InProcessSiMemory, LessonDraft,
        LessonProvenance, LessonSettings, Memory, MemoryScopes, PersonScope, REDACTION_MARKER,
        Scrubber, Settings,
    };
    use serde_json::json;

    use super::*;

    /// A memory whose scrubber redacts anything that looks like a key, the way a deployment's
    /// does: a text that still holds the marker after it is refused.
    fn memory() -> Arc<InProcessSiMemory> {
        Arc::new(InProcessSiMemory::new(Settings::new(Scrubber::new(
            |text: &str| {
                if text.contains("sk-live") {
                    format!("{text} {REDACTION_MARKER}")
                } else {
                    text.to_owned()
                }
            },
        ))))
    }

    fn handle(memory: Arc<InProcessSiMemory>) -> SiMemoryHandle {
        SiMemoryHandle::one_caller(memory, Scope::agent("dep", "-", "adam-coder"), "caller")
    }

    fn ctx(call: &str) -> ToolCtx {
        ToolCtx::detached(SI_RECORD, call, Arc::new(adam_runtime::NoopSink))
    }

    async fn record(
        handle: &SiMemoryHandle,
        call: &str,
        args: Value,
    ) -> Result<ToolOutput, ToolError> {
        record_in(handle, &ctx(call), args).await
    }

    /// `si_record` as one call of the run `ctx` belongs to: two calls with the same `ctx` are a retry.
    async fn record_in(
        handle: &SiMemoryHandle,
        ctx: &ToolCtx,
        args: Value,
    ) -> Result<ToolOutput, ToolError> {
        SiRecord {
            handle: handle.clone(),
        }
        .call(ctx, args)
        .await
    }

    /// `si_record` opens a problem, and `si_recall` reads it back with what was predicted.
    #[tokio::test]
    async fn a_recorded_attempt_is_recalled() {
        let handle = handle(memory());
        record(
            &handle,
            "call-1",
            json!({
                "root_cause": "the lockfile was stale",
                "remedy": "regenerate the lockfile",
                "predicted": "the build resolves its dependencies",
            }),
        )
        .await
        .expect("a valid record");

        let read = SiRecall {
            handle: handle.clone(),
        }
        .call(&ctx("call-2"), json!({}))
        .await
        .expect("a readable memory");
        let text = read.content;
        assert!(text.contains("the lockfile was stale"), "{text}");
        assert!(text.contains("regenerate the lockfile"), "{text}");
        assert!(
            text.contains("the build resolves its dependencies"),
            "{text}"
        );
        assert!(text.contains("not observed yet"), "{text}");
    }

    /// A text that still holds a secret is refused, nothing is stored, and the run goes on: the
    /// error is a permanent one the model reads, not a failure of the run.
    #[tokio::test]
    async fn a_secret_in_a_field_is_refused_and_nothing_is_stored() {
        let handle = handle(memory());
        let error = record(
            &handle,
            "call-1",
            json!({ "root_cause": "the token sk-live-123 was in the log" }),
        )
        .await
        .expect_err("a secret is refused");
        assert!(
            matches!(error, ToolError::Permanent(_)),
            "a refusal is permanent, not transient: {error:?}"
        );

        let read = SiRecall {
            handle: handle.clone(),
        }
        .call(&ctx("call-2"), json!({}))
        .await
        .expect("a readable memory");
        assert!(
            read.content.contains("no problem recorded"),
            "{}",
            read.content
        );
    }

    /// The attempt id is the call's: recording the same call twice writes one attempt, which is
    /// what makes a retried tool step land once (ADR 0081 decision 6).
    #[tokio::test]
    async fn the_same_call_records_one_attempt() {
        let handle = handle(memory());
        let args = json!({ "root_cause": "the lockfile was stale", "remedy": "regenerate it" });
        let call = ctx("call-1");
        record_in(&handle, &call, args.clone())
            .await
            .expect("first");
        record_in(&handle, &call, args).await.expect("retry");
        let read = SiRecall {
            handle: handle.clone(),
        }
        .call(&ctx("call-2"), json!({}))
        .await
        .expect("a readable memory");
        assert!(
            read.content.contains("1 problem(s)"),
            "a retried call opens no second problem: {}",
            read.content
        );
        assert_eq!(
            read.content.matches("regenerate it").count(),
            1,
            "a retried call writes one attempt: {}",
            read.content
        );
    }

    /// Providers reuse call ids across runs (`call_0`), so the id alone is not the key: the
    /// run is part of it (ADR 0081 decision 6, `<run>/tool:<call id>`).
    #[tokio::test]
    async fn another_runs_attempt_with_the_same_call_id_is_not_dropped() {
        let handle = handle(memory());
        let first = ctx("call-1");
        let second = ctx("call-1");
        assert_ne!(first.run_id(), second.run_id());
        let args =
            |remedy: &str| json!({ "root_cause": "the lockfile was stale", "remedy": remedy });
        record_in(&handle, &first, args("regenerate it"))
            .await
            .expect("first run");
        record_in(&handle, &second, args("pin the version"))
            .await
            .expect("second run");
        let read = SiRecall {
            handle: handle.clone(),
        }
        .call(&ctx("call-2"), json!({}))
        .await
        .expect("a readable memory");
        assert!(
            read.content.contains("regenerate it") && read.content.contains("pin the version"),
            "both runs' attempts are kept: {}",
            read.content
        );
    }

    /// `si_recall` appends the audience's approved lessons from the L2 store the handle carries,
    /// after the L1 problems (ADR 0081 decisions 4 and 11): one tool answers for both tiers.
    #[tokio::test]
    async fn recall_appends_the_audiences_lessons_from_l2() {
        let l2 = Arc::new(InProcessMemory::new(
            LessonSettings::new(Scrubber::new(|text: &str| text.to_owned())),
            MemoryScope::new("release-1"),
        ));
        l2.record(
            LessonDraft::new(
                Audience::new("adam-coder"),
                "the lockfile was stale",
                LessonProvenance::new(["scope-a"], "the reviewer"),
            )
            .remedy("regenerate the lockfile"),
        )
        .await
        .expect("a valid lesson");
        let scopes = ConfiguredScope::new("dep", "adam-coder", MemoryScope::new("release-1"));
        let handle = SiMemoryHandle::new(memory(), Arc::new(scopes)).with_l2(l2);
        let read = SiRecall { handle }
            .call(&ctx("call-1"), json!({}))
            .await
            .expect("a readable memory");
        assert!(
            read.content.contains("1 approved lesson(s)"),
            "{}",
            read.content
        );
        assert!(
            read.content.contains("regenerate the lockfile"),
            "{}",
            read.content
        );
    }

    /// A call of `person`'s run, as the host puts the person it verified into the run's context.
    /// Every run here comes from one calling server.
    fn run_of(call: &str, person: Option<&str>) -> ToolCtx {
        let context = person.map(|sub| {
            (
                VERIFIED_PERSON_CONTEXT_KEY.to_owned(),
                json!({ "sub": sub }),
            )
        });
        ctx(call).with_context(context.into_iter().collect())
    }

    /// M3's acceptance: two people of one agent, behind one server, never see each other's
    /// problems nor lessons.
    #[tokio::test]
    async fn two_people_of_one_agent_never_see_each_others_memory() {
        let l2 = Arc::new(InProcessMemory::new(
            LessonSettings::new(Scrubber::new(|text: &str| text.to_owned())),
            MemoryScope::new("release-1"),
        ));
        let scopes = PersonScope::new("adam-coder");
        let handle = SiMemoryHandle::new(memory(), Arc::new(scopes.clone())).with_l2(l2.clone());
        for person in ["ada", "ben"] {
            let run = run_of("call-1", Some(person));
            let root = format!("a problem of {person}");
            record_in(&handle, &run, json!({ "root_cause": root }))
                .await
                .expect("a valid record");
            let own = scopes.resolve(&run_subject(&run)).await.expect("a person");
            let provenance = LessonProvenance::new(["l1"], "the reviewer");
            l2.open(&own.l2)
                .record(LessonDraft::new(
                    own.audience,
                    format!("a lesson of {person}"),
                    provenance,
                ))
                .await
                .expect("a valid lesson");
        }
        for (person, other) in [("ada", "ben"), ("ben", "ada")] {
            let tool = SiRecall {
                handle: handle.clone(),
            };
            let read = tool
                .call(&run_of("call-2", Some(person)), json!({}))
                .await
                .expect("a readable memory")
                .content;
            for kind in ["problem", "lesson"] {
                assert!(read.contains(&format!("a {kind} of {person}")), "{read}");
                assert!(!read.contains(&format!("a {kind} of {other}")), "{read}");
            }
        }
    }

    /// The person's switch for learning: a chat where it is off recalls and adds nothing, one that keeps nothing
    /// has no memory, and a word nobody knows is taken for that.
    #[tokio::test]
    async fn a_run_does_with_the_persons_memory_what_their_assertion_says() {
        let handle = SiMemoryHandle::new(memory(), Arc::new(PersonScope::new("writer")));
        let run = |call: &str, memory: &str| {
            let facts = json!({ "sub": "ada", "memory": memory });
            ctx(call).with_context(
                [(VERIFIED_PERSON_CONTEXT_KEY.to_owned(), facts)]
                    .into_iter()
                    .collect(),
            )
        };
        let recall = async |run: ToolCtx| {
            let tool = SiRecall {
                handle: handle.clone(),
            };
            tool.call(&run, json!({})).await.map(|read| read.content)
        };
        record_in(
            &handle,
            &run("call-1", "write"),
            json!({ "root_cause": "learned" }),
        )
        .await
        .expect("it may");
        for (memory, reads) in [("read", true), ("none", false), ("all", false)] {
            let read = recall(run("call-2", memory)).await;
            assert_eq!(read.is_ok_and(|read| read.contains("learned")), reads);
            let args = json!({ "root_cause": "not kept" });
            let written = record_in(&handle, &run("call-3", memory), args).await;
            assert!(matches!(written, Err(ToolError::Permanent(_))), "{memory}");
        }
        let held = recall(run("call-4", "write")).await.expect("readable");
        assert!(!held.contains("not kept"), "{held}");
    }

    /// A call of a run of `person` in the project `p-1`, whose claim says `memory` of it.
    fn run_in_project(call: &str, person: &str, memory: Option<&str>) -> ToolCtx {
        let mut project = json!({ "id": "p-1", "role": "member" });
        if let Some(memory) = memory {
            project["memory"] = json!(memory);
        }
        let facts = json!({ "sub": person, "project": project });
        ctx(call).with_context(
            [(VERIFIED_PERSON_CONTEXT_KEY.to_owned(), facts)]
                .into_iter()
                .collect(),
        )
    }

    /// A project's chats share one memory and never touch a person's own; a chat that may only read
    /// adds nothing, and one with no memory gets none, the person's own included.
    #[tokio::test]
    async fn a_projects_chats_have_the_projects_memory_and_no_other() {
        let l1 = memory();
        let scopes = Arc::new(PersonScope::new("adam-coder"));
        let handle = SiMemoryHandle::new(l1.clone(), scopes.clone());
        let recall = async |run: ToolCtx| {
            let tool = SiRecall {
                handle: handle.clone(),
            };
            tool.call(&run, json!({})).await.map(|read| read.content)
        };
        let record = |run: ToolCtx, root: &str| {
            let (handle, args) = (handle.clone(), json!({ "root_cause": root }));
            async move { record_in(&handle, &run, args).await }
        };
        let write = |person| run_in_project("call-1", person, Some("write"));
        record(run_of("call-1", Some("ada")), "a secret of ada")
            .await
            .expect("her own");
        record(write("ada"), "a lesson of the project")
            .await
            .expect("the project's");

        // Only this one says whose and which agent's it is.
        let subject = run_subject(&write("ada"));
        let shared = scopes.resolve(&subject).await.expect("the project");
        let held = l1.recall(&shared.l1).await.expect("readable");
        assert_eq!(held.len(), 1);
        let from = &held[0].attempts[0].provenance;
        assert_eq!(from.person.as_deref(), Some("ada"));
        assert_eq!(from.agent.as_deref(), Some("adam-coder"));

        for memory in ["write", "read"] {
            let run = run_in_project("call-2", "ben", Some(memory));
            let read = recall(run).await.expect("a member reads");
            assert!(read.contains("a lesson of the project"), "{read}");
            assert!(!read.contains("a secret of ada"), "{read}");
        }
        let own = recall(run_of("call-2", Some("ada"))).await.expect("hers");
        assert!(own.contains("a secret of ada"), "{own}");
        assert!(!own.contains("a lesson of the project"), "{own}");

        // Only the person who started it reads this chat, so the project learns nothing from it.
        let private = record(run_in_project("call-3", "ada", Some("read")), "private").await;
        assert!(matches!(private, Err(ToolError::Permanent(_))));
        for memory in [None, Some("a word of tomorrow")] {
            let run = || run_in_project("call-4", "ada", memory);
            assert!(matches!(recall(run()).await, Err(ToolError::Permanent(_))));
            let written = record(run(), "nowhere").await;
            assert!(matches!(written, Err(ToolError::Permanent(_))));
        }
        let mut kept = 0;
        for scope in l1.scopes().await.expect("readable") {
            kept += l1.recall(&scope).await.expect("readable").len();
        }
        assert_eq!(kept, 2, "nothing else was kept");
    }

    /// Where memory is per person, a run with no verified person reads and writes nothing, and the
    /// model is told: a refusal, not a failure to try again.
    #[tokio::test]
    async fn a_run_with_no_verified_person_has_no_memory() {
        let l1 = memory();
        let handle = SiMemoryHandle::new(l1.clone(), Arc::new(PersonScope::new("adam-coder")));
        let nobody = run_of("call-1", None);
        let written = record_in(&handle, &nobody, json!({ "root_cause": "a problem" })).await;
        assert!(matches!(written, Err(ToolError::Permanent(_))));
        let read = SiRecall { handle }.call(&nobody, json!({})).await;
        assert!(matches!(read, Err(ToolError::Permanent(_))));
        assert!(l1.scopes().await.expect("readable").is_empty());
    }

    /// The two tools are a group: their names, and nothing else, so a run with `si_memory: off`
    /// has neither.
    #[test]
    fn the_group_holds_the_two_tools() {
        let tools = handle(memory()).tools();
        let names: Vec<String> = tools.names();
        assert_eq!(names, vec![SI_RECALL.to_owned(), SI_RECORD.to_owned()]);
        assert_eq!(SI_MEMORY_GROUP, "memory");
    }

    #[test]
    fn a_run_that_keeps_nothing_is_told_to_say_so() {
        for error in [
            MemoryError::NoPerson,
            MemoryError::NoMemoryHere,
            MemoryError::ReadOnly,
        ] {
            let ToolError::Permanent(text) = refuse(error) else {
                panic!("a refusal is permanent");
            };
            assert!(text.contains("tell them that you can't here"), "{text}");
        }
        let ToolError::Permanent(other) = refuse(MemoryError::ProblemNotFound("x".to_owned()))
        else {
            panic!("a refusal is permanent");
        };
        assert!(!other.contains("tell them"), "{other}");
    }
}
