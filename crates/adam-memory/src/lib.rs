//! The memories of adam-rs: L1, the self-improvement memory near the agent (the problems it met,
//! the attempts it made and what it saw), and L2, [`Memory`], the lessons that held across L1
//! scopes.
//!
//! ADR 0081
//! decision 2 to 5: L1 is every memory next to the agent, and its only adapter is a folder of plain
//! files the deployment gives it. An entry is a **problem** (a short root cause) with its
//! **attempts**: the remedy, the rationale, a prediction written before the outcome, the
//! observation stamped after it, and provenance. A failed attempt is kept.
//!
//! L1 is keyed by [`Scope`]: its [`Holder`] (a verified person, one agent with that person, a
//! project, or the caller where no person is verified) and its [`Kind`] (`agent`, or one repository).
//! No entry crosses a holder. A [`ScopeResolver`] says which scope a run has, in both tiers, and
//! [`MemoryScopes`] and [`EvidenceScopes`] open it in L2. Every text is scrubbed by the injected [`Scrubber`] before it is
//! written; a text that still holds [`REDACTION_MARKER`] is refused, not stored. Every list is
//! bounded by [`Limits`], and an agent-scoped entry may not name a repository, a path, a URL, a
//! host or an e-mail address.
//!
//! The port is [`SiMemory`]; [`FolderSiMemory`] is L1's only adapter and [`InProcessSiMemory`] is
//! the in-process reference. The conformance suite is `adam-memory-testkit`'s
//! [`si_memory_conformance!`](../adam-memory-testkit/README.md).
//!
//! L2 is [`Memory`]: the lessons that held across L1 scopes, reached over the network and shared
//! across sessions (ADR 0081 decisions 1 and 2). An adapter is configured with one
//! [`MemoryScope`]; within it a lesson is keyed by its [`Audience`] and its root cause, and two
//! scopes on one database never see each other's lessons (decision 4). A lesson is `Active` when
//! served, and `Retired` when its evidence turned: kept, and no longer served (decision 10).
//! [`InProcessMemory`] is the in-process reference. The PostgreSQL adapter is
//! [`adam-store-postgres`](https://github.com/vymalo/another-adam-rs/tree/main/crates/adam-store-postgres)'s
//! `memory` feature (M2b, ANR-1292); the MongoDB one is `adam-store-mongodb`'s `memory` feature
//! (ANR-1293) and the Redis one is `adam-memory-redis` (ANR-1294). An adapter builds on the
//! same rules the reference enforces: [`prepare`] stamps and checks a lesson, and
//! [`sort_lessons_newest_first`] orders a recall. The suite is `adam-memory-testkit`'s
//! `memory_conformance!`.
//!
//! L2 also keeps [`Evidence`], a port of its own beside `Memory` (ADR 0093 decision 3): what each L1
//! scope observed of each problem, in counts, for the promotion rule to judge. It takes the same
//! [`MemoryScope`], upserts by promotion id and L1 scope label, and is never served to an agent.
//! [`InProcessEvidence`] is the in-process reference, and the suite is `adam-memory-testkit`'s
//! `evidence_conformance!`.
//!
//! A person sees both tiers through [`MemoryCatalog`]: one list and one forget for one [`Place`]
//! (the person, a project, or one agent with that person). [`StoreCatalog`] reads the real stores,
//! and [`InProcessCatalog`] is the fake a client is built against.
//!
//! ```
//! use adam_memory::{
//!     Audience, InProcessMemory, LessonDraft, LessonProvenance, LessonSettings, Memory,
//!     MemoryScope, Scrubber,
//! };
//!
//! # #[tokio::main]
//! # async fn main() {
//! let memory = InProcessMemory::new(
//!     LessonSettings::new(Scrubber::new(|text| text.to_owned())),
//!     MemoryScope::new("release-1"),
//! );
//! let audience = Audience::new("adam-coder");
//! let draft = LessonDraft::new(
//!     audience.clone(),
//!     "the lockfile was stale",
//!     LessonProvenance::new(["scope-a", "scope-b"], "the reviewer"),
//! )
//! .remedy("regenerate the lockfile");
//! memory.record(draft).await.expect("the write is valid");
//! assert_eq!(memory.recall(&audience).await.expect("a readable memory").len(), 1);
//! memory
//!     .retire(&audience, "the lockfile was stale")
//!     .await
//!     .expect("the lesson is there");
//! assert!(memory.recall(&audience).await.expect("a readable memory").is_empty());
//! # }
//! ```
//!
//! ```
//! use adam_core::RunId;
//! use adam_memory::{
//!     AttemptDraft, AttemptId, InProcessSiMemory, Observation, Outcome, Provenance, Scope,
//!     Scrubber, Settings, SiMemory,
//! };
//!
//! # #[tokio::main]
//! # async fn main() {
//! let memory = InProcessSiMemory::new(Settings::new(Scrubber::new(|text| text.to_owned())));
//! let scope = Scope::agent("deployment", "caller", "adam-coder");
//! let draft = AttemptDraft::new(
//!     "the lockfile was stale",
//!     AttemptId::new("run-1/tool:call-1"),
//!     Provenance::new(RunId::new(), "conversation-1"),
//! )
//! .remedy("regenerate the lockfile")
//! .predicted("the build resolves its dependencies");
//! memory.record(&scope, draft).await.expect("the write is valid");
//! // The observer knows the attempt it was told about, not the problem's root cause.
//! memory
//!     .observe(
//!         &scope,
//!         &AttemptId::new("run-1/tool:call-1"),
//!         Observation::new(Outcome::Success, "the build passed"),
//!     )
//!     .await
//!     .expect("the attempt is there");
//! let problems = memory.recall(&scope).await.expect("a readable folder");
//! assert_eq!(problems[0].attempts[0].observed.as_ref().expect("an observation").outcome, Outcome::Success);
//! # }
//! ```
//!
//! ```
//! use adam_core::Timestamp;
//! use adam_memory::{
//!     Audience, Evidence, EvidenceDraft, EvidenceSettings, InProcessEvidence, MemoryScope,
//!     Outcome, Scrubber,
//! };
//!
//! # #[tokio::main]
//! # async fn main() {
//! let evidence = InProcessEvidence::new(
//!     EvidenceSettings::new(Scrubber::new(|text| text.to_owned())),
//!     MemoryScope::new("release-1"),
//! );
//! let now = Timestamp::now();
//! // One L1 scope's current evidence about one problem: totals over its window, not a delta.
//! let draft = EvidenceDraft::new(
//!     Audience::new("adam-coder"),
//!     "l1-scope-a",
//!     "the lockfile was stale",
//!     now,
//!     now,
//! )
//! .remedy("regenerate the lockfile")
//! .counts(5, 0, 5, 3)
//! .last_outcomes([Outcome::Success; 3]);
//! evidence.submit(draft.clone()).await.expect("the write is valid");
//! evidence.submit(draft).await.expect("a retried submission replaces the first");
//! assert_eq!(evidence.gather(now).await.expect("a readable store").len(), 1);
//! # }
//! ```
//!
//! The promotion rule is two pure functions between the ports (ADR 0093 decision 4): [`evidence`]
//! turns one L1 scope's problems into [`EvidenceDraft`]s, and [`candidates`] reads every L1 scope's
//! [`EvidenceRecord`]s and the lessons L2 holds, under a [`PromotionPolicy`]. One L1 scope alone is
//! never a candidate.
//!
//! ```
//! use adam_core::Timestamp;
//! use adam_memory::{
//!     Audience, EvidenceDraft, EvidenceSettings, MemoryScope, Outcome, PromotionPolicy, Scrubber,
//!     candidates, prepare_evidence,
//! };
//!
//! let now = Timestamp::now();
//! let settings = EvidenceSettings::new(Scrubber::new(|text| text.to_owned()));
//! let scope = MemoryScope::new("release-1");
//! let audience = Audience::new("adam-coder");
//! // What `Evidence::gather` would answer: one record per L1 scope and problem.
//! let record = |l1_scope: &str, (successes, failures, runs, conversations)| {
//!     let draft = EvidenceDraft::new(audience.clone(), l1_scope, "the lockfile was stale", now, now)
//!         .remedy("regenerate the lockfile")
//!         .counts(successes, failures, runs, conversations)
//!         .last_outcomes([Outcome::Success; 3]);
//!     prepare_evidence(&scope, draft, &settings, now).expect("a consistent record")
//! };
//! let policy = PromotionPolicy::default();
//! // One L1 scope alone, whatever it saw, is not a candidate.
//! assert!(candidates(&[record("l1-a", (100, 0, 100, 100))], &[], &policy, now).is_empty());
//! // Two scopes with 5 runs, 3 conversations and 6 clean successes (a Wilson lower bound of
//! // 0.61, above 0.6) are.
//! let both = [record("l1-a", (3, 0, 3, 2)), record("l1-b", (3, 0, 2, 1))];
//! let found = candidates(&both, &[], &policy, now);
//! assert_eq!(found.len(), 1);
//! assert_eq!(found[0].l1_scopes, ["l1-a", "l1-b"]);
//! // The score is a strategy (`SuccessScore`, ADR 0093): swap it, the other rules still hold.
//! let plain = PromotionPolicy::default().score(adam_memory::PlainRate);
//! assert_eq!(candidates(&both, &[], &plain, now).len(), 1);
//! assert!(candidates(&[record("l1-a", (100, 0, 100, 100))], &[], &plain, now).is_empty());
//! ```
//!
//! A [`Reviewer`] judges one [`Candidate`] and answers a closed [`Verdict`] (ADR 0093 decision 5); it
//! never writes L2. [`lesson_draft`] turns an approval into the [`LessonDraft`] the pass records
//! through [`Memory`], and a rejection into nothing. A reviewer that cannot answer is a
//! [`ReviewError`] of class `Transient`, never a rejection.
//!
//! ```
//! use adam_core::Timestamp;
//! use adam_memory::{
//!     Audience, EvidenceDraft, EvidenceSettings, InProcessMemory, LessonSettings, LessonState,
//!     Memory, MemoryScope, Outcome, PromotionPolicy, Scrubber, Verdict, candidates,
//!     lesson_draft, prepare_evidence,
//! };
//!
//! # #[tokio::main]
//! # async fn main() {
//! let now = Timestamp::now();
//! let scrubber = Scrubber::new(|text| text.to_owned());
//! let settings = EvidenceSettings::new(scrubber.clone());
//! let scope = MemoryScope::new("release-1");
//! let audience = Audience::new("adam-coder");
//! let record = |l1_scope: &str, (successes, failures, runs, conversations)| {
//!     let draft = EvidenceDraft::new(audience.clone(), l1_scope, "the lockfile was stale", now, now)
//!         .remedy("regenerate the lockfile")
//!         .counts(successes, failures, runs, conversations)
//!         .last_outcomes([Outcome::Success; 3]);
//!     prepare_evidence(&scope, draft, &settings, now).expect("a consistent record")
//! };
//! let both = [record("l1-a", (3, 0, 3, 2)), record("l1-b", (3, 0, 2, 1))];
//! let found = candidates(&both, &[], &PromotionPolicy::default(), now);
//!
//! // A rejection records nothing; an approval is one active lesson.
//! let reject = Verdict::reject("the remedy is a workaround").expect("a reason");
//! assert!(lesson_draft(&found[0], &reject, "reviewer-1").is_none());
//! let approve = Verdict::approve("it holds in two scopes").expect("a reason");
//! let draft = lesson_draft(&found[0], &approve, "reviewer-1").expect("an approval");
//! let memory = InProcessMemory::new(LessonSettings::new(scrubber), scope);
//! let lesson = memory.record(draft).await.expect("the draft is valid");
//! assert_eq!(lesson.state, LessonState::Active);
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod catalog;
mod catalog_memory;
mod catalog_store;
mod copies;
mod error;
mod evidence;
mod evidence_memory;
mod folder;
mod lesson;
mod lesson_memory;
mod memory;
mod pass;
mod promotion;
mod resolver;
mod reviewer;
mod rows;
mod scope;
mod shelf;
mod slug;
mod types;
mod validate;

pub use catalog::{
    CatalogEntry, CatalogPage, CatalogQuery, DEFAULT_PAGE, DynMemoryCatalog, MAX_AGENTS, MAX_PAGE,
    MAX_QUERY_BYTES, MemoryCatalog, Place, PlaceSummary, ProjectRole, Reader, SeenDevice, Source,
    Tier,
};
pub use catalog_memory::InProcessCatalog;
pub use catalog_store::{
    DynProjectMembers, NoProjects, ProjectMembers, ProjectName, StatedMembers, StoreCatalog,
};
pub use copies::{Change, Changes, Cursor, Forgotten, Origin, Pulled, pull};
pub use error::{MemoryError, MemoryResult};
pub use evidence::{
    EvidenceDraft, EvidenceLimits, EvidenceRecord, EvidenceSettings, EvidenceSource, PromotionId,
    prepare_evidence, sort_evidence_freshest_first,
};
pub use evidence_memory::{InProcessEvidence, InProcessEvidenceStore};
pub use folder::FolderSiMemory;
pub use lesson::{
    Audience, Lesson, LessonDraft, LessonLimits, LessonProvenance, LessonSettings, LessonState,
    MemoryScope, prepare, sort_newest_first as sort_lessons_newest_first,
};
pub use lesson_memory::{InProcessLessonStore, InProcessMemory};
pub use memory::InProcessSiMemory;
pub use pass::{
    BuiltinPass, Deferral, DynPromotionPass, PassError, PassInput, PassLocal, PassReport,
    PromotionPass, l1_label, l1_label_of,
};
pub use promotion::{
    Candidate, PlainRate, PromotionPolicy, Sources, SuccessScore, WilsonLowerBound, candidates,
    evidence, wilson_lower_bound,
};
pub use resolver::{
    Access, ConfiguredScope, DynScopeResolver, PersonScope, RunProject, RunScope, RunSubject,
    ScopeResolver,
};
pub use reviewer::{DynReviewer, MAX_REASON_BYTES, ReviewError, Reviewer, Verdict, lesson_draft};
pub use rows::{RowSiMemory, RowWork, RowWrite, ShelfRow, ShelfRows};
pub use scope::{Holder, Kind, Repository, Scope};
pub use types::{
    Attempt, AttemptDraft, AttemptId, Limits, Observation, Outcome, Problem, Provenance,
    REDACTION_MARKER, Scrubber, Settings,
};

use std::sync::Arc;

use adam_core::Timestamp;
use async_trait::async_trait;

/// The L1 self-improvement memory port.
///
/// An adapter keeps one L1, the agent's alone: a folder the deployment gave it, rows of the database
/// it keeps its own runs in ([`RowSiMemory`], for an agent whose disk does not outlive it), or a
/// process's memory for a test. A store that other agents share is L2 (ADR 0081 decision 2, amended
/// 2026-12-26).
///
/// A new required method breaks every implementer, so say so in the pull request and the crate
/// README (CLAUDE.md rule 2). Both ports are `#[async_trait]`, like `adam_core::Store`, so an
/// adapter that reaches a database awaits it directly and one that touches files moves that work
/// to a blocking thread itself (ADR 0093 decision 1).
#[async_trait]
pub trait SiMemory: Send + Sync + 'static {
    /// Open the problem named by `draft.root_cause`, or extend it with the draft's attempt.
    ///
    /// Every text is scrubbed first. A text that still holds [`REDACTION_MARKER`], a text over a
    /// bound, a new root cause in a full scope, or a further attempt on a full problem is refused
    /// and nothing is written. A second record whose attempt id the problem already holds is a
    /// no-op: a retried tool step writes one attempt.
    ///
    /// # Errors
    ///
    /// [`MemoryError`], whose class says whether to retry (a backend failure) or not (a refusal).
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem>;

    /// Stamp what an observer saw for one attempt.
    ///
    /// Only an attempt recorded in this copy is stamped here; another copy's is for that copy.
    ///
    /// The attempt is the key: the adapter finds the problem in `scope` that holds it, so an
    /// observer needs no root cause (ADR 0093 decision 2). The first observation is the record: a
    /// second one is ignored, so a replayed event does not move the outcome. The observation's
    /// text is scrubbed like every other.
    ///
    /// # Errors
    ///
    /// [`MemoryError::AttemptNotFound`] when no problem in `scope` holds `attempt`, or a refusal.
    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem>;

    /// The scope's problems, the freshest first, and no other scope's.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Corrupt`] when a stored problem does not parse, or a backend failure.
    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>>;

    /// Remove the attempts recorded before `before`, and the problems they leave empty; return how
    /// many attempts went. It is this copy's housekeeping, whoever wrote the attempts: it is no
    /// change to tell, and each copy sweeps itself.
    ///
    /// # Errors
    ///
    /// A backend failure.
    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64>;

    /// Forget the problem `scope` holds under `root_cause`: delete it and every attempt it holds,
    /// and say whether there was one.
    ///
    /// `root_cause` is the problem's stored root cause, as [`record`](Self::record) returned it
    /// (the scrubbed text), the key [`recall`](Self::recall) shows. Forgetting is a deletion, not
    /// a retirement: nothing of the problem's text stays in the adapter, so it is not recalled and
    /// no later pass can read it as a candidate. It reaches this scope only: another scope's
    /// problem with the same root cause stays. A problem that is not there is `Ok(false)`, so a
    /// retried forget lands once and a caller never needs to ask first.
    ///
    /// It takes the attempts of every copy, not only this one's, and leaves a **tombstone** with a
    /// digest of the root cause, which [`changes`](Self::changes) tells the other copies. It leaves
    /// one also when it answers `Ok(false)`, because another copy may hold the problem. A later
    /// `record` opens a new problem, in every copy.
    ///
    /// New required method (CLAUDE.md rule 2): every implementer must add it.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Corrupt`] when the stored problem does not parse or belongs to another scope,
    /// or a backend failure.
    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool>;

    /// Every scope that holds a problem, in a stable order.
    ///
    /// For the machinery that works through one memory scope by scope, such as the promotion pass.
    /// It is never an answer to an agent: a scope names a person.
    ///
    /// New required method (CLAUDE.md rule 2): every implementer must add it.
    ///
    /// # Errors
    ///
    /// A backend failure. A scope whose stored problems cannot be read is left out, so one damaged
    /// file never stops the work of the others; a [`recall`](Self::recall) of it says why.
    async fn scopes(&self) -> MemoryResult<Vec<Scope>>;

    /// What this copy of `scope` learned since `since`, oldest first: its own attempts, those it
    /// took from other copies, and what was forgotten. `None`, or a cursor of another copy, asks
    /// for everything.
    ///
    /// The answer names no scope: whoever carries it to another copy must know whose it is (see
    /// [`Change`]).
    ///
    /// New required method (CLAUDE.md rule 2): every implementer must add it.
    ///
    /// # Errors
    ///
    /// As [`recall`](Self::recall).
    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes>;

    /// Take a change another copy of `scope` told, and say whether it changed anything here.
    ///
    /// `scope` is the caller's word for whose memory it is, from the session it verified and never
    /// from the other side. An attempt is checked as [`record`](Self::record) checks one: the
    /// scrub, the marker, the addresses and the bounds. What this copy already knows, and what was
    /// forgotten since, is `Ok(false)`, so a change may come twice and in any order. A forget holds
    /// at once, also for a problem that arrives after it. Only its own copy may write an attempt:
    /// one that names this copy as its origin is `Ok(false)`.
    ///
    /// New required method (CLAUDE.md rule 2): every implementer must add it.
    ///
    /// # Errors
    ///
    /// [`MemoryError::BadChange`] for one no copy makes, [`MemoryError::TooManyCopies`], the
    /// refusals of `record`, or a backend failure.
    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool>;
}

/// A [`SiMemory`] held behind an `Arc`: what a host or a tool is given.
pub type DynSiMemory = Arc<dyn SiMemory>;

#[async_trait]
impl<T: SiMemory + ?Sized> SiMemory for Arc<T> {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        (**self).record(scope, draft).await
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        (**self).observe(scope, attempt, observation).await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        (**self).recall(scope).await
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        (**self).sweep(scope, before).await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        (**self).forget(scope, root_cause).await
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        (**self).scopes().await
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        (**self).changes(scope, since).await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        (**self).apply(scope, change).await
    }
}

/// The L2 memory port: the lessons that held across L1 scopes, shared across sessions.
///
/// An adapter is configured with one [`MemoryScope`] and never serves another's lessons; within
/// it, a lesson is keyed by its [`Audience`] and its root cause (ADR 0081 decision 4). A lesson is
/// reached over the network — a database is L2 even when one agent alone uses it — so this port
/// carries no folder and no local file (decision 2).
///
/// A new required method breaks every implementer, so say so in the pull request and the crate
/// README (CLAUDE.md rule 2).
#[async_trait]
pub trait Memory: Send + Sync + 'static {
    /// Record a lesson the reviewer approved, or update the one its audience already holds under
    /// the same root cause.
    ///
    /// Every lesson text is scrubbed first; the audience is a key, validated and bounded, never
    /// scrubbed; the provenance labels are scrubbed and bounded. A text that still holds
    /// [`REDACTION_MARKER`], a text over a bound, a text that names a repository, a path, a URL, a
    /// host or an e-mail address, or a write that would make the audience *serve* more than the
    /// limit is refused, and nothing is written. A second record for a key the audience holds
    /// updates it and keeps its creation time, so a retried approval is one lesson; a record for a
    /// retired lesson serves it again when a free slot remains.
    ///
    /// # Errors
    ///
    /// [`MemoryError`], whose class says whether to retry (a backend failure) or not (a refusal).
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson>;

    /// The audience's active lessons, the freshest first, and no other audience's or scope's.
    ///
    /// A retired lesson is kept and not served.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Corrupt`] when a stored lesson does not parse, or a backend failure.
    async fn recall(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>>;

    /// Retire the lesson its audience holds under `root_cause`, and return it as stored.
    ///
    /// `root_cause` is the lesson's stored root cause, as [`record`](Self::record) returned it —
    /// the scrubbed text. A root cause the scrub changed does not find the lesson, so the adapter
    /// answers [`MemoryError::LessonNotFound`]. Retiring a retired lesson is a no-op that returns
    /// the same record, so a retried step lands once. Nothing is deleted: a retired lesson is kept
    /// (ADR 0081 decision 10).
    ///
    /// # Errors
    ///
    /// [`MemoryError::LessonNotFound`], or a backend failure.
    async fn retire(&self, audience: &Audience, root_cause: &str) -> MemoryResult<Lesson>;

    /// Forget the lesson its audience holds under `root_cause`: delete it, whatever its state,
    /// and say whether there was one.
    ///
    /// Unlike [`retire`](Self::retire), which keeps the lesson and stops serving it, nothing of a
    /// forgotten lesson stays in the adapter, and a lesson that served frees its place under the
    /// audience's limit. `root_cause` is the lesson's stored, scrubbed root cause, as `retire`
    /// takes it. It reaches this configured scope and audience only. A lesson that is not there is
    /// `Ok(false)`, so a retried forget lands once. A later [`record`](Self::record) of the same
    /// root cause writes a new lesson, with a new creation time: whoever forgets must also stop the
    /// promotion that would write it again.
    ///
    /// New required method (CLAUDE.md rule 2): every implementer must add it.
    ///
    /// # Errors
    ///
    /// [`MemoryError::EmptyField`] for an empty audience or an adapter configured with an empty
    /// scope, or a backend failure.
    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool>;
}

/// A [`Memory`] held behind an `Arc`: what a host or a tool is given.
pub type DynMemory = Arc<dyn Memory>;

#[async_trait]
impl<T: Memory + ?Sized> Memory for Arc<T> {
    async fn record(&self, draft: LessonDraft) -> MemoryResult<Lesson> {
        (**self).record(draft).await
    }

    async fn recall(&self, audience: &Audience) -> MemoryResult<Vec<Lesson>> {
        (**self).recall(audience).await
    }

    async fn retire(&self, audience: &Audience, root_cause: &str) -> MemoryResult<Lesson> {
        (**self).retire(audience, root_cause).await
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        (**self).forget(audience, root_cause).await
    }
}

/// Opens the lessons of any [`MemoryScope`] over one store.
///
/// A [`Memory`] is one scope's. Where each person has a scope of their own, the run's
/// [`RunScope::l2`] says which one to open. An adapter opens over the connection it already has: no
/// call of its own, and no failure. Two scopes opened from one store never see each other's lessons.
pub trait MemoryScopes: Send + Sync + 'static {
    /// The lessons of `scope`.
    fn open(&self, scope: &MemoryScope) -> DynMemory;
}

/// A [`MemoryScopes`] held behind an `Arc`.
pub type DynMemoryScopes = Arc<dyn MemoryScopes>;

/// The L2 evidence port: what each L1 scope observed of each problem, for the promotion rule.
///
/// An adapter is configured with one [`MemoryScope`] and never serves another's evidence; every key
/// and query carries it (ADR 0093 decision 3, after ADR 0081 decision 4). A record is keyed, inside
/// the scope, by its [`PromotionId`] and the opaque label of the L1 scope that observed it.
///
/// **Nothing in `Evidence` is ever served to an agent.** It is read by the promotion rule alone; only
/// a [`Lesson`] the reviewer approved, recorded through [`Memory`], reaches an agent. `Evidence` is a
/// port of its own, so a store may implement one without the other and `Memory`'s implementers are
/// not broken again.
///
/// A new required method breaks every implementer, so say so in the pull request and the crate
/// README (CLAUDE.md rule 2).
#[async_trait]
pub trait Evidence: Send + Sync + 'static {
    /// Submit one L1 scope's current evidence about one problem, and return the record as stored.
    ///
    /// Every text is scrubbed first; the adapter computes the [`PromotionId`] from the scrubbed
    /// root cause and the audience, and stamps the submission time. A text that still holds
    /// [`REDACTION_MARKER`], a text over a bound, a text that names a repository, a path, a URL, a
    /// host or an e-mail address (whatever the audience), counts that contradict each other, or a
    /// new key in a scope that holds its limit of records, is refused and nothing is written.
    ///
    /// The write is an **upsert by `(promotion id, L1 scope label)`**: a submission is that L1
    /// scope's current evidence (totals over its window), not an increment, so a second submission
    /// for the key **replaces** the first, counts included, and a retried pass leaves one record.
    ///
    /// # Errors
    ///
    /// [`MemoryError`], whose class says whether to retry (a backend failure) or not (a refusal).
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord>;

    /// Every L1 scope's records in this [`MemoryScope`] whose last observation is at or after
    /// `since`, and no other scope's.
    ///
    /// The order is stable: the freshest last observation first, then by promotion id, then by L1
    /// scope label ([`sort_evidence_freshest_first`]). Nothing is deleted by reading.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Corrupt`] when a stored record does not parse, or a backend failure.
    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>>;

    /// Forget a problem: delete every record of it (from every L1 scope) and leave a **tombstone**
    /// for its [`PromotionId`], so no later pass can make it a candidate again. Say whether a record
    /// was deleted.
    ///
    /// `root_cause` is the problem's stored, scrubbed root cause, as [`Memory::forget`] takes it; the
    /// promotion id is computed from it and `audience`. Afterwards [`gather`](Self::gather) never
    /// returns a record of that id, and a [`submit`](Self::submit) for it is **accepted and dropped**
    /// (it answers the prepared record and stores nothing), so a pass that resubmits a forgotten
    /// problem never fails over it. The tombstone is permanent and reaches this configured scope and
    /// audience only. Forgetting twice, or a problem with no record, still leaves the tombstone and
    /// answers `false`. Deleting records frees their places under the bound; a tombstone takes none.
    ///
    /// New required method (CLAUDE.md rule 2): every implementer must add it.
    ///
    /// # Errors
    ///
    /// [`MemoryError::EmptyField`] for an empty audience or an adapter configured with an empty
    /// scope, or a backend failure.
    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool>;
}

/// An [`Evidence`] held behind an `Arc`: what a host or the promotion pass is given.
pub type DynEvidence = Arc<dyn Evidence>;

#[async_trait]
impl<T: Evidence + ?Sized> Evidence for Arc<T> {
    async fn submit(&self, draft: EvidenceDraft) -> MemoryResult<EvidenceRecord> {
        (**self).submit(draft).await
    }

    async fn gather(&self, since: Timestamp) -> MemoryResult<Vec<EvidenceRecord>> {
        (**self).gather(since).await
    }

    async fn forget(&self, audience: &Audience, root_cause: &str) -> MemoryResult<bool> {
        (**self).forget(audience, root_cause).await
    }
}

/// Opens the evidence of any [`MemoryScope`] over one store, as [`MemoryScopes`] opens its lessons.
pub trait EvidenceScopes: Send + Sync + 'static {
    /// The evidence of `scope`.
    fn open(&self, scope: &MemoryScope) -> DynEvidence;
}

/// An [`EvidenceScopes`] held behind an `Arc`.
pub type DynEvidenceScopes = Arc<dyn EvidenceScopes>;

/// Forget a lesson everywhere L2 holds it: leave the tombstone for its evidence, then delete the
/// lesson, whatever its state. Say whether a lesson was deleted.
///
/// The tombstone comes first, so a pass that starts afterwards cannot make the problem a candidate
/// again. A pass already judging it when this ran can still record the lesson once; forgetting
/// again deletes it, and the tombstone then holds. `root_cause` is the stored, scrubbed root cause.
///
/// # Errors
///
/// [`MemoryError`] from either port; when the lesson's deletion fails the tombstone stays, and
/// calling again is safe.
pub async fn forget_lesson(
    memory: &dyn Memory,
    evidence: &dyn Evidence,
    audience: &Audience,
    root_cause: &str,
) -> MemoryResult<bool> {
    evidence.forget(audience, root_cause).await?;
    memory.forget(audience, root_cause).await
}

/// The order a recall serves: the freshest problem first, then by root cause so the answer is
/// stable.
pub(crate) fn sort_newest_first(problems: &mut [Problem]) {
    problems.sort_by(|a, b| {
        b.updated
            .cmp(&a.updated)
            .then_with(|| a.root_cause.cmp(&b.root_cause))
    });
}
