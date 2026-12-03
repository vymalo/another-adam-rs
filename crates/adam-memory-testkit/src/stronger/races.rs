//! The memory ports under concurrency (ADR 0095, T6).
//!
//! [`memory_races!`](crate::memory_races), [`si_memory_races!`](crate::si_memory_races) and
//! [`evidence_races!`](crate::evidence_races) write one test per case. A case takes a [`Pair`] (two handles on **one**
//! store, so two pools, two processes' worth of connections, contend for the same rows; an adapter that cannot be
//! opened twice names one handle twice) and a [`Load`] (workers and rounds). Every case follows one shape:
//!
//! 1. a round names its audience, scope or key afresh, so rounds never see each other;
//! 2. `together` starts `workers` tasks behind a barrier, alternating between the two handles, and bounds the round at
//!    [`ROUND_LIMIT`]: an adapter that deadlocks fails the case instead of hanging it;
//! 3. when the dust settles the case checks the **answers** (exactly the bound's worth of writers won, every loser was
//!    refused with the bound's own error) and the **stored state** read through the other handle.
//!
//! The invariants, one case each:
//!
//! | Port | Case | Invariant |
//! |---|---|---|
//! | `Memory` | `the_audience_limit_holds_under_writers` | an audience never serves more than its limit, and the writers that won are the lessons served |
//! | `Memory` | `the_last_slot_goes_to_one_writer_when_a_new_lesson_and_a_revival_race` | a revival and a new lesson share the one free slot |
//! | `Memory` | `a_retried_record_lands_once_under_writers` | one key is one lesson with one creation time |
//! | `Memory` | `a_record_and_a_retire_leave_one_lesson_in_one_state` | the lesson survives the race whole, and a retire still retires it |
//! | `Memory` | `concurrent_retirements_answer_one_record` | the retirement is stamped once |
//! | `Memory` | `two_scopes_racing_never_cross` | each configured scope holds its own limit |
//! | `SiMemory` | `the_scope_limit_holds_under_writers` | a scope never holds more problems than its limit |
//! | `SiMemory` | `the_attempt_limit_holds_under_writers` | a problem never holds more attempts than its limit |
//! | `SiMemory` | `a_retried_record_lands_once_under_writers` | one attempt id is one attempt |
//! | `SiMemory` | `the_first_observation_is_the_record_under_writers` | an attempt is observed once, and every answer agrees with the stored one |
//! | `SiMemory` | `two_scopes_racing_never_cross` | each scope holds its own limit |
//! | `Evidence` | `the_scope_limit_holds_under_writers` | a scope never holds more records than its limit |
//! | `Evidence` | `a_resubmission_replaces_whole_under_writers` | a record is one writer's evidence, never a mix |
//! | `Evidence` | `two_scopes_racing_never_cross` | each configured scope holds its own limit |
//!
//! A flaky case is a bug in the case or the adapter, never something to retry: every assertion holds for every
//! interleaving, and none depends on who wins. `ADAM_TEST_RACE_WORKERS` (default 32) and `ADAM_TEST_RACE_ROUNDS`
//! (default 20) set the [`Load`].

use std::collections::BTreeSet;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use adam_memory::{
    AttemptId, EvidenceLimits, Lesson, LessonLimits, LessonState, Limits, MemoryError, Observation,
    Outcome, Problem,
};

use crate::{
    DynEvidence, DynMemory, DynSiMemory, EvidencePlan, LessonPlan, Plan, audience, draft,
    evidence_draft, lesson_draft, memory_scope, scope,
};

use super::seeds::{fresh, kind};

/// What a round may take before it is called a deadlock.
pub const ROUND_LIMIT: Duration = Duration::from_secs(60);

/// The bound the race plans run with (every port): more than the properties', so a round has room to overshoot.
pub const LIMIT: usize = 8;

/// Two handles on one store: the first and the second take turns as workers.
#[derive(Clone)]
pub struct Pair<T> {
    /// The first handle.
    pub first: T,
    /// The second handle, over the same data.
    pub second: T,
}

impl<T: Clone> Pair<T> {
    /// The handle worker `i` uses.
    pub fn pick(&self, i: usize) -> T {
        if i.is_multiple_of(2) {
            self.first.clone()
        } else {
            self.second.clone()
        }
    }
}

/// How hard a case pushes.
#[derive(Clone, Copy, Debug)]
pub struct Load {
    /// Tasks started together in a round. More than a pool's connections on purpose.
    pub workers: usize,
    /// Rounds of a case.
    pub rounds: usize,
}

impl Load {
    /// The default load: 32 workers, 20 rounds.
    pub const DEFAULT: Load = Load {
        workers: 32,
        rounds: 20,
    };

    /// The load of the environment (`ADAM_TEST_RACE_WORKERS`, `ADAM_TEST_RACE_ROUNDS`).
    #[must_use]
    pub fn from_env() -> Self {
        fn read(name: &str, default: usize) -> usize {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<usize>().ok())
                .filter(|n| *n > 0)
                .unwrap_or(default)
        }
        Self {
            workers: read("ADAM_TEST_RACE_WORKERS", Self::DEFAULT.workers).max(2),
            rounds: read("ADAM_TEST_RACE_ROUNDS", Self::DEFAULT.rounds),
        }
    }
}

/// Always available: the hook of a suite that needs no server.
#[must_use]
pub fn always() -> bool {
    true
}

/// The plan an L2 race runs with: [`LIMIT`] lessons per audience.
#[must_use]
pub fn lesson_plan() -> LessonPlan {
    let mut limits = LessonLimits::default();
    limits.lessons_per_audience = LIMIT;
    LessonPlan::with_limits(LessonPlan::default().settings.scrubber, limits)
}

/// The plan an L1 race runs with: [`LIMIT`] problems per scope and [`LIMIT`] attempts per problem.
#[must_use]
pub fn si_plan() -> Plan {
    let mut limits = Limits::default();
    limits.problems_per_scope = LIMIT;
    limits.attempts_per_problem = LIMIT;
    Plan::with_limits(Plan::default().settings.scrubber, limits)
}

/// The plan an evidence race runs with: [`LIMIT`] records per scope.
#[must_use]
pub fn evidence_plan() -> EvidencePlan {
    let mut limits = EvidenceLimits::default();
    limits.records_per_scope = LIMIT;
    EvidencePlan::with_limits(EvidencePlan::default().settings.scrubber, limits)
}

/// Run `f(0..n)` as `n` tasks that start together, and return their outputs in order. A round that takes longer than
/// [`ROUND_LIMIT`] fails: a deadlock is a failure, not a hang.
pub async fn together<T, F, Fut>(n: usize, f: F) -> Vec<T>
where
    T: Send + 'static,
    F: Fn(usize) -> Fut,
    Fut: Future<Output = T> + Send + 'static,
{
    let gate = Arc::new(tokio::sync::Barrier::new(n));
    let tasks: Vec<_> = (0..n)
        .map(|i| {
            let gate = gate.clone();
            let work = f(i);
            tokio::spawn(async move {
                gate.wait().await;
                work.await
            })
        })
        .collect();
    let joined = tokio::time::timeout(ROUND_LIMIT, async {
        let mut out = Vec::new();
        for task in tasks {
            out.push(task.await);
        }
        out
    })
    .await
    .expect("a round did not finish in 60 s: the adapter deadlocked");
    joined
        .into_iter()
        .map(|r| r.expect("a worker task panicked"))
        .collect()
}

fn refusals_are_all<'a>(
    what: &str,
    refused: impl Iterator<Item = (usize, &'a MemoryError)>,
    want: &str,
) {
    for (i, error) in refused {
        assert_eq!(
            kind(error),
            want,
            "{what}: worker {i}: a loser must be refused with {want}, got {error:?}"
        );
    }
}

/// The L2 [`Memory`](adam_memory::Memory) cases.
pub mod memory {
    use super::*;

    fn causes(lessons: &[Lesson]) -> BTreeSet<String> {
        lessons.iter().map(|l| l.root_cause.clone()).collect()
    }

    /// `workers` writers each record a **new** lesson of one audience (the bound is [`LIMIT`], the workers outnumber
    /// it): exactly [`LIMIT`] win, every loser is `AudienceFull`, and the audience serves exactly the winners'
    /// lessons, read through both handles. A limit checked after the write, or on a count read before it, fails here.
    ///
    /// # Panics
    ///
    /// When the audience serves more or fewer lessons than its bound, or a loser is refused for another reason.
    pub async fn the_audience_limit_holds_under_writers(
        pair: Pair<DynMemory>,
        _plan: LessonPlan,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let audience = Arc::new(audience(&format!("limit-{round}-{}", fresh(0))));
            let results = together(load.workers, |i| {
                let (memory, audience) = (pair.pick(i), audience.clone());
                async move {
                    let draft = lesson_draft(&audience, &format!("lesson {i}"));
                    (i, memory.record(draft).await.map(|l| l.root_cause))
                }
            })
            .await;
            let winners: BTreeSet<String> = results
                .iter()
                .filter_map(|(_, r)| r.as_ref().ok().cloned())
                .collect();
            assert_eq!(
                winners.len(),
                LIMIT.min(load.workers),
                "round {round}: exactly the bound's worth of writers may win, got {winners:?}"
            );
            refusals_are_all(
                &format!("round {round}"),
                results
                    .iter()
                    .filter_map(|(i, r)| r.as_ref().err().map(|e| (*i, e))),
                "AudienceFull",
            );
            for handle in [&pair.first, &pair.second] {
                let served = handle.recall(&audience).await.expect("a recall");
                assert_eq!(
                    causes(&served),
                    winners,
                    "round {round}: the audience serves what the winners wrote, no more and no fewer"
                );
            }
        }
    }

    /// One slot is free (the audience serves [`LIMIT`] minus one lessons and holds one retired lesson). Half the
    /// writers revive the retired lesson, half write a new one. The slot has one taker: either the revival (and
    /// every revival writer is `Ok`: the first revives, the others update) or exactly one new lesson (and every
    /// reviver is refused). The audience serves [`LIMIT`] lessons either way.
    ///
    /// # Panics
    ///
    /// When the audience serves another number of lessons than its bound, or two takers share the slot.
    pub async fn the_last_slot_goes_to_one_writer_when_a_new_lesson_and_a_revival_race(
        pair: Pair<DynMemory>,
        _plan: LessonPlan,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let audience = Arc::new(audience(&format!("slot-{round}-{}", fresh(0))));
            for n in 0..LIMIT - 1 {
                pair.first
                    .record(lesson_draft(&audience, &format!("held {n}")))
                    .await
                    .expect("a free slot");
            }
            pair.first
                .record(lesson_draft(&audience, "revive me"))
                .await
                .expect("a free slot");
            pair.first
                .retire(&audience, "revive me")
                .await
                .expect("the lesson is there");
            let results = together(load.workers, |i| {
                let (memory, audience) = (pair.pick(i), audience.clone());
                async move {
                    let cause = if i % 2 == 0 {
                        "revive me".to_owned()
                    } else {
                        format!("new {i}")
                    };
                    let outcome = memory
                        .record(lesson_draft(&audience, &cause))
                        .await
                        .map(|l| l.root_cause);
                    (i, outcome)
                }
            })
            .await;
            refusals_are_all(
                &format!("round {round}"),
                results
                    .iter()
                    .filter_map(|(i, r)| r.as_ref().err().map(|e| (*i, e))),
                "AudienceFull",
            );
            let served = pair.second.recall(&audience).await.expect("a recall");
            assert_eq!(
                served.len(),
                LIMIT,
                "round {round}: the free slot has one taker and the audience serves exactly its bound, got {:?}",
                causes(&served)
            );
            let revived = served.iter().any(|l| l.root_cause == "revive me");
            let new: Vec<_> = served
                .iter()
                .filter(|l| l.root_cause.starts_with("new "))
                .collect();
            assert!(
                revived != (new.len() == 1) && new.len() <= 1,
                "round {round}: the slot went to the revival or to one new lesson, never both or neither: revived {revived}, new {}",
                new.len()
            );
            for (i, result) in &results {
                if let Ok(cause) = result {
                    assert!(
                        served.iter().any(|l| &l.root_cause == cause),
                        "round {round}: worker {i} was told its lesson {cause:?} was stored, and it is not served"
                    );
                }
            }
        }
    }

    /// `workers` writers record the **same** lesson: all are `Ok`, one lesson is stored, and every answer names the
    /// one creation time (a second record updates and keeps it).
    ///
    /// # Panics
    ///
    /// When a writer is refused, or two answers name two creation times, or the key holds more than one lesson.
    pub async fn a_retried_record_lands_once_under_writers(
        pair: Pair<DynMemory>,
        _plan: LessonPlan,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let audience = Arc::new(audience(&format!("retry-{round}-{}", fresh(0))));
            let results = together(load.workers, |i| {
                let (memory, audience) = (pair.pick(i), audience.clone());
                async move {
                    (
                        i,
                        memory
                            .record(lesson_draft(&audience, "the same lesson"))
                            .await,
                    )
                }
            })
            .await;
            let mut created = BTreeSet::new();
            for (i, result) in results {
                let lesson = result.unwrap_or_else(|e| {
                    panic!("round {round}: worker {i}: a retried record is not refused: {e:?}")
                });
                created.insert(lesson.created.to_string());
            }
            assert_eq!(
                created.len(),
                1,
                "round {round}: a second record keeps the creation time of the first, got {created:?}"
            );
            let served = pair.first.recall(&audience).await.expect("a recall");
            assert_eq!(served.len(), 1, "round {round}: one key is one lesson");
            assert_eq!(
                served[0].created.to_string(),
                *created.iter().next().unwrap()
            );
        }
    }

    /// Half the workers retire a lesson, half record it again. Nobody is refused (a slot is free), the lesson is one
    /// lesson with its first creation time, and it ends served or retired as the order fell; a final retire retires it.
    ///
    /// # Panics
    ///
    /// When a writer is refused, the lesson is duplicated, lost, or its creation time moves.
    pub async fn a_record_and_a_retire_leave_one_lesson_in_one_state(
        pair: Pair<DynMemory>,
        _plan: LessonPlan,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let audience = Arc::new(audience(&format!("flip-{round}-{}", fresh(0))));
            let first = pair
                .first
                .record(lesson_draft(&audience, "flip"))
                .await
                .expect("a free slot");
            let results = together(load.workers, |i| {
                let (memory, audience) = (pair.pick(i), audience.clone());
                async move {
                    if i % 4 < 2 {
                        memory.retire(&audience, "flip").await
                    } else {
                        memory.record(lesson_draft(&audience, "flip")).await
                    }
                }
            })
            .await;
            for (i, result) in results.into_iter().enumerate() {
                let lesson = result.unwrap_or_else(|e| {
                    panic!("round {round}: worker {i}: nobody is refused here: {e:?}")
                });
                assert_eq!(
                    lesson.created, first.created,
                    "round {round}: worker {i}: the creation time moved"
                );
                assert_eq!(
                    lesson.retired_at.is_some(),
                    lesson.state == LessonState::Retired,
                    "round {round}: worker {i}: an answer is Retired exactly when it carries `retired_at`: {lesson:?}"
                );
            }
            let served = pair.second.recall(&audience).await.expect("a recall");
            assert!(served.len() <= 1, "round {round}: one key, one lesson");
            let retired = pair
                .second
                .retire(&audience, "flip")
                .await
                .expect("the lesson survived the race");
            assert_eq!(retired.state, LessonState::Retired);
            assert_eq!(retired.created, first.created);
            assert!(
                pair.first
                    .recall(&audience)
                    .await
                    .expect("a recall")
                    .is_empty(),
                "round {round}: a retired lesson is not served"
            );
        }
    }

    /// `workers` writers retire one lesson together: all are `Ok` and answer the same record (the retirement is
    /// stamped once; the losers read the winner's).
    ///
    /// # Panics
    ///
    /// When a retirement is refused or two answers differ.
    pub async fn concurrent_retirements_answer_one_record(
        pair: Pair<DynMemory>,
        _plan: LessonPlan,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let audience = Arc::new(audience(&format!("retire-{round}-{}", fresh(0))));
            pair.first
                .record(lesson_draft(&audience, "retire me"))
                .await
                .expect("a free slot");
            let results = together(load.workers, |i| {
                let (memory, audience) = (pair.pick(i), audience.clone());
                async move { (i, memory.retire(&audience, "retire me").await) }
            })
            .await;
            let mut answers: Vec<Lesson> = Vec::new();
            for (i, result) in results {
                answers.push(result.unwrap_or_else(|e| {
                    panic!("round {round}: worker {i}: retiring a lesson that is there: {e:?}")
                }));
            }
            for answer in &answers {
                assert_eq!(
                    answer, &answers[0],
                    "round {round}: a retirement is stamped once, every answer reads that record"
                );
            }
            assert_eq!(answers[0].state, LessonState::Retired);
        }
    }

    /// Two configured scopes on one store race on **one audience name**: each holds its own bound, exactly
    /// [`LIMIT`] writers of each scope win, and neither serves the other's lessons.
    ///
    /// # Panics
    ///
    /// When a scope serves another number of lessons than its bound, or one of the other scope's.
    pub async fn two_scopes_racing_never_cross(
        pair: Pair<DynMemory>,
        other: Pair<DynMemory>,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let audience = Arc::new(audience(&format!("cross-{round}-{}", fresh(0))));
            let results = together(load.workers, |i| {
                let (memory, audience) = if i % 2 == 0 {
                    (pair.pick(i / 2), audience.clone())
                } else {
                    (other.pick(i / 2), audience.clone())
                };
                async move {
                    let side = if i % 2 == 0 { "a" } else { "b" };
                    let draft = lesson_draft(&audience, &format!("{side} lesson {i}"));
                    (i, memory.record(draft).await.map(|l| l.root_cause))
                }
            })
            .await;
            for (side, handle, prefix) in [("a", &pair.first, "a "), ("b", &other.first, "b ")] {
                let served = handle.recall(&audience).await.expect("a recall");
                assert_eq!(
                    served.len(),
                    LIMIT.min(load.workers / 2),
                    "round {round}: scope {side} holds its own bound, got {:?}",
                    causes(&served)
                );
                assert!(
                    served.iter().all(|l| l.root_cause.starts_with(prefix)),
                    "round {round}: scope {side} serves a lesson of the other scope: {:?}",
                    causes(&served)
                );
            }
            for (i, result) in &results {
                if let Err(error) = result {
                    assert_eq!(
                        kind(error),
                        "AudienceFull",
                        "round {round}: worker {i}: {error:?}"
                    );
                }
            }
        }
    }
}

/// The L1 [`SiMemory`](adam_memory::SiMemory) cases.
pub mod si_memory {
    use super::*;

    /// `workers` writers each open a **new** problem in one scope (the bound is [`LIMIT`]): exactly [`LIMIT`] win, every
    /// loser is `ScopeFull`, and the scope holds exactly the winners' problems.
    ///
    /// # Panics
    ///
    /// When the scope holds more or fewer problems than its bound, or a loser is refused for another reason.
    pub async fn the_scope_limit_holds_under_writers(
        pair: Pair<DynSiMemory>,
        _plan: Plan,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let scope = Arc::new(scope(&format!("limit-{round}-{}", fresh(0))));
            let results = together(load.workers, |i| {
                let (memory, scope) = (pair.pick(i), scope.clone());
                async move {
                    let outcome = memory
                        .record(
                            &scope,
                            draft(&format!("problem {i}"), &format!("run/tool:{i}")),
                        )
                        .await
                        .map(|p| p.root_cause);
                    (i, outcome)
                }
            })
            .await;
            let winners: BTreeSet<String> = results
                .iter()
                .filter_map(|(_, r)| r.as_ref().ok().cloned())
                .collect();
            assert_eq!(
                winners.len(),
                LIMIT.min(load.workers),
                "round {round}: exactly the bound's worth of writers may win, got {winners:?}"
            );
            refusals_are_all(
                &format!("round {round}"),
                results
                    .iter()
                    .filter_map(|(i, r)| r.as_ref().err().map(|e| (*i, e))),
                "ScopeFull",
            );
            for handle in [&pair.first, &pair.second] {
                let held: BTreeSet<String> = handle
                    .recall(&scope)
                    .await
                    .expect("a recall")
                    .into_iter()
                    .map(|p| p.root_cause)
                    .collect();
                assert_eq!(
                    held, winners,
                    "round {round}: the scope holds what the winners wrote"
                );
            }
        }
    }

    /// `workers` writers each add a **new** attempt to one problem (the bound is [`LIMIT`]): exactly [`LIMIT`] win,
    /// every loser is `ProblemFull`, and the problem holds exactly the winners' attempts.
    ///
    /// # Panics
    ///
    /// When the problem holds more or fewer attempts than its bound, or a loser is refused for another reason.
    pub async fn the_attempt_limit_holds_under_writers(
        pair: Pair<DynSiMemory>,
        _plan: Plan,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let scope = Arc::new(scope(&format!("attempts-{round}-{}", fresh(0))));
            let results = together(load.workers, |i| {
                let (memory, scope) = (pair.pick(i), scope.clone());
                async move {
                    let id = format!("run/tool:{i}");
                    let outcome = memory
                        .record(&scope, draft("the one problem", &id))
                        .await
                        .map(|_| id);
                    (i, outcome)
                }
            })
            .await;
            let winners: BTreeSet<String> = results
                .iter()
                .filter_map(|(_, r)| r.as_ref().ok().cloned())
                .collect();
            assert_eq!(
                winners.len(),
                LIMIT.min(load.workers),
                "round {round}: exactly the bound's worth of writers may win, got {winners:?}"
            );
            refusals_are_all(
                &format!("round {round}"),
                results
                    .iter()
                    .filter_map(|(i, r)| r.as_ref().err().map(|e| (*i, e))),
                "ProblemFull",
            );
            for handle in [&pair.first, &pair.second] {
                let problems = handle.recall(&scope).await.expect("a recall");
                assert_eq!(
                    problems.len(),
                    1,
                    "round {round}: one root cause is one problem"
                );
                let held: BTreeSet<String> = problems[0]
                    .attempts
                    .iter()
                    .map(|a| a.id.as_str().to_owned())
                    .collect();
                assert_eq!(
                    held, winners,
                    "round {round}: the problem holds the winners' attempts"
                );
                assert_eq!(
                    problems[0].attempts.len(),
                    held.len(),
                    "round {round}: no attempt is written twice"
                );
            }
        }
    }

    /// `workers` writers record the **same** attempt: all are `Ok`, one attempt is stored, and every answer names
    /// the one recording time.
    ///
    /// # Panics
    ///
    /// When a writer is refused, the attempt is written twice, or two answers name two recording times.
    pub async fn a_retried_record_lands_once_under_writers(
        pair: Pair<DynSiMemory>,
        _plan: Plan,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let scope = Arc::new(scope(&format!("retry-{round}-{}", fresh(0))));
            let results = together(load.workers, |i| {
                let (memory, scope) = (pair.pick(i), scope.clone());
                async move {
                    (
                        i,
                        memory
                            .record(&scope, draft("the problem", "run/tool:1"))
                            .await,
                    )
                }
            })
            .await;
            let mut recorded = BTreeSet::new();
            for (i, result) in results {
                let problem = result.unwrap_or_else(|e| {
                    panic!("round {round}: worker {i}: a retried record is not refused: {e:?}")
                });
                assert_eq!(
                    problem.attempts.len(),
                    1,
                    "round {round}: worker {i}: one attempt"
                );
                recorded.insert(problem.attempts[0].recorded.to_string());
            }
            assert_eq!(
                recorded.len(),
                1,
                "round {round}: one attempt, one recording time: {recorded:?}"
            );
            let held = pair.first.recall(&scope).await.expect("a recall");
            assert_eq!(held.len(), 1);
            assert_eq!(
                held[0].attempts.len(),
                1,
                "round {round}: a retry lands once"
            );
        }
    }

    /// `workers` observers stamp one attempt with different outcomes: all are `Ok`, and every answer carries the
    /// observation the attempt ends with (the first one is the record; the others are ignored).
    ///
    /// # Panics
    ///
    /// When an observer is refused, or an answer carries an observation other than the stored one.
    pub async fn the_first_observation_is_the_record_under_writers(
        pair: Pair<DynSiMemory>,
        _plan: Plan,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let scope = Arc::new(scope(&format!("observe-{round}-{}", fresh(0))));
            pair.first
                .record(&scope, draft("the problem", "run/tool:1"))
                .await
                .expect("a free slot");
            let results = together(load.workers, |i| {
                let (memory, scope) = (pair.pick(i), scope.clone());
                async move {
                    let outcome = if i % 2 == 0 {
                        Outcome::Success
                    } else {
                        Outcome::Failure
                    };
                    let observation = Observation::new(outcome, format!("seen by {i}"));
                    (
                        i,
                        memory
                            .observe(&scope, &AttemptId::new("run/tool:1"), observation)
                            .await,
                    )
                }
            })
            .await;
            let stored = pair.second.recall(&scope).await.expect("a recall");
            let stored = stored[0].attempts[0]
                .observed
                .clone()
                .expect("an observation was stored");
            for (i, result) in results {
                let problem = result.unwrap_or_else(|e| {
                    panic!("round {round}: worker {i}: an observation of a known attempt: {e:?}")
                });
                assert_eq!(
                    problem.attempts[0].observed.as_ref(),
                    Some(&stored),
                    "round {round}: worker {i}: an answer reads the one observation the attempt keeps"
                );
            }
        }
    }

    /// Two scopes on one store race: each holds its own bound of problems.
    ///
    /// # Panics
    ///
    /// When a scope holds another number of problems than its bound, or one of the other scope's.
    pub async fn two_scopes_racing_never_cross(pair: Pair<DynSiMemory>, _plan: Plan, load: Load) {
        for round in 0..load.rounds {
            let tag = fresh(0);
            let scopes = [
                Arc::new(scope(&format!("cross-a-{round}-{tag}"))),
                Arc::new(scope(&format!("cross-b-{round}-{tag}"))),
            ];
            let results = together(load.workers, |i| {
                let memory = pair.pick(i);
                let scope = scopes[i % 2].clone();
                async move {
                    let side = if i % 2 == 0 { "a" } else { "b" };
                    memory
                        .record(
                            &scope,
                            draft(&format!("{side} problem {i}"), &format!("run/tool:{i}")),
                        )
                        .await
                        .map(|_| ())
                }
            })
            .await;
            for error in results.iter().filter_map(|r| r.as_ref().err()) {
                assert_eq!(kind(error), "ScopeFull", "round {round}: {error:?}");
            }
            for (side, scope) in [("a", &scopes[0]), ("b", &scopes[1])] {
                let held = pair.first.recall(scope).await.expect("a recall");
                assert_eq!(
                    held.len(),
                    LIMIT.min(load.workers / 2),
                    "round {round}: scope {side} holds its own bound"
                );
                assert!(
                    held.iter()
                        .all(|p: &Problem| p.root_cause.starts_with(&format!("{side} "))),
                    "round {round}: scope {side} holds a problem of the other scope"
                );
            }
        }
    }
}

/// Builds two handles on one fresh configured scope: the bound of evidence is per scope, so a round that fills it needs a
/// scope of its own.
pub type BuildEvidence<'a> = dyn Fn(adam_memory::MemoryScope) -> std::pin::Pin<Box<dyn Future<Output = Pair<DynEvidence>>>>
    + 'a;

/// The L2 [`Evidence`](adam_memory::Evidence) cases.
pub mod evidence {
    use super::*;

    /// `workers` writers each submit a record under a **new** key (the bound is [`LIMIT`]): exactly [`LIMIT`] win,
    /// every loser is `EvidenceFull`, and the scope gathers exactly the winners' records.
    ///
    /// # Panics
    ///
    /// When the scope holds more or fewer records than its bound, or a loser is refused for another reason.
    pub async fn the_scope_limit_holds_under_writers(build: &BuildEvidence<'_>, load: Load) {
        for round in 0..load.rounds {
            let pair = build(race_scope("round")).await;
            let audience = Arc::new(audience(&format!("limit-{round}-{}", fresh(0))));
            let results = together(load.workers, |i| {
                let (evidence, audience) = (pair.pick(i), audience.clone());
                async move {
                    let label = format!("l1-{i}");
                    let outcome = evidence
                        .submit(evidence_draft(&audience, &label, "the lockfile was stale"))
                        .await
                        .map(|r| r.l1_scope);
                    (i, outcome)
                }
            })
            .await;
            let winners: BTreeSet<String> = results
                .iter()
                .filter_map(|(_, r)| r.as_ref().ok().cloned())
                .collect();
            assert_eq!(
                winners.len(),
                LIMIT.min(load.workers),
                "round {round}: exactly the bound's worth of writers may win, got {winners:?}"
            );
            refusals_are_all(
                &format!("round {round}"),
                results
                    .iter()
                    .filter_map(|(i, r)| r.as_ref().err().map(|e| (*i, e))),
                "EvidenceFull",
            );
            for handle in [&pair.first, &pair.second] {
                let held: BTreeSet<String> = handle
                    .gather(adam_core::Timestamp::UNIX_EPOCH)
                    .await
                    .expect("a gather")
                    .into_iter()
                    .filter(|r| r.audience == *audience)
                    .map(|r| r.l1_scope)
                    .collect();
                assert_eq!(
                    held, winners,
                    "round {round}: the scope holds what the winners wrote"
                );
            }
        }
    }

    /// `workers` writers submit **one key** with counts of their own: all are `Ok`, one record is stored, and it is
    /// one writer's evidence whole (a submission replaces, it never merges).
    ///
    /// # Panics
    ///
    /// When a writer is refused, the key holds more than one record, or the record is a mix of two writers'.
    pub async fn a_resubmission_replaces_whole_under_writers(
        build: &BuildEvidence<'_>,
        load: Load,
    ) {
        for round in 0..load.rounds {
            let pair = build(race_scope("round")).await;
            let audience = Arc::new(audience(&format!("replace-{round}-{}", fresh(0))));
            let results = together(load.workers, |i| {
                let (evidence, audience) = (pair.pick(i), audience.clone());
                async move {
                    let n = u32::try_from(i).unwrap_or(0);
                    let draft = evidence_draft(&audience, "l1-a", "the lockfile was stale")
                        .remedy(format!("remedy {i}"))
                        .counts(n + 1, 0, 1, 1)
                        .last_outcomes([Outcome::Success]);
                    (i, evidence.submit(draft).await)
                }
            })
            .await;
            for (i, result) in results {
                result.unwrap_or_else(|e| {
                    panic!("round {round}: worker {i}: a replacement is not refused: {e:?}")
                });
            }
            let held: Vec<_> = pair
                .second
                .gather(adam_core::Timestamp::UNIX_EPOCH)
                .await
                .expect("a gather")
                .into_iter()
                .filter(|r| r.audience == *audience)
                .collect();
            assert_eq!(held.len(), 1, "round {round}: one key is one record");
            let record = &held[0];
            let writer: usize = record
                .remedy
                .strip_prefix("remedy ")
                .and_then(|n| n.parse().ok())
                .unwrap_or_else(|| {
                    panic!("round {round}: an unexpected remedy {:?}", record.remedy)
                });
            assert_eq!(
                record.successes,
                u32::try_from(writer).unwrap_or(0) + 1,
                "round {round}: the record is writer {writer}'s evidence whole, not a mix: {record:?}"
            );
        }
    }

    /// Two scopes on one store race on one audience name: each holds its own bound of records.
    ///
    /// # Panics
    ///
    /// When a scope holds another number of records than its bound.
    pub async fn two_scopes_racing_never_cross(build: &BuildEvidence<'_>, load: Load) {
        for round in 0..load.rounds {
            let pair = build(race_scope("a")).await;
            let other = build(race_scope("b")).await;
            let audience = Arc::new(audience(&format!("cross-{round}-{}", fresh(0))));
            let results = together(load.workers, |i| {
                let evidence = if i % 2 == 0 {
                    pair.pick(i / 2)
                } else {
                    other.pick(i / 2)
                };
                let audience = audience.clone();
                async move {
                    evidence
                        .submit(evidence_draft(
                            &audience,
                            &format!("l1-{i}"),
                            "the lockfile was stale",
                        ))
                        .await
                        .map(|_| ())
                }
            })
            .await;
            for result in results {
                if let Err(error) = result {
                    assert_eq!(kind(&error), "EvidenceFull", "round {round}: {error:?}");
                }
            }
            for (side, handle) in [("a", &pair.first), ("b", &other.first)] {
                let held = handle
                    .gather(adam_core::Timestamp::UNIX_EPOCH)
                    .await
                    .expect("a gather")
                    .into_iter()
                    .filter(|r| r.audience == *audience)
                    .count();
                assert_eq!(
                    held,
                    LIMIT.min(load.workers / 2),
                    "round {round}: scope {side} holds its own bound"
                );
            }
        }
    }
}

/// A scope name for a race, unique per case.
#[must_use]
pub fn race_scope(case: &str) -> adam_memory::MemoryScope {
    memory_scope(&format!("race-{case}-{}", fresh(0)))
}

/// Write the race cases of an L2 [`Memory`](adam_memory::Memory) adapter (ADR 0095, T6).
///
/// `$make` is an `async fn(&LessonPlan, &MemoryScope) -> DynMemory`, the one `memory_conformance!` takes: it is called
/// twice per case for the one scope (two handles on one store, so two pools, in a database adapter that has one: build
/// each with **fewer connections than workers**), and twice more for the second scope of the isolation case.
#[macro_export]
macro_rules! memory_races {
    ($make:path) => {
        $crate::memory_races!($make, $crate::stronger::races::always);
    };
    ($make:path, $available:path) => {
        $crate::memory_races!(@cases $make, $available;
            the_audience_limit_holds_under_writers,
            the_last_slot_goes_to_one_writer_when_a_new_lesson_and_a_revival_race,
            a_retried_record_lands_once_under_writers,
            a_record_and_a_retire_leave_one_lesson_in_one_state,
            concurrent_retirements_answer_one_record,
        );

        #[::tokio::test(flavor = "multi_thread", worker_threads = 8)]
        async fn two_scopes_racing_never_cross() {
            if !$available() { return; }
            let plan = $crate::stronger::races::lesson_plan();
            let (a, b) = (
                $crate::stronger::races::race_scope("a"),
                $crate::stronger::races::race_scope("b"),
            );
            let first = $crate::stronger::races::Pair { first: $make(&plan, &a).await, second: $make(&plan, &a).await };
            let second = $crate::stronger::races::Pair { first: $make(&plan, &b).await, second: $make(&plan, &b).await };
            $crate::stronger::races::memory::two_scopes_racing_never_cross(first, second, $crate::stronger::races::Load::from_env()).await;
        }
    };
    (@cases $make:path, $available:path; $($case:ident),* $(,)?) => {
        $(
            #[::tokio::test(flavor = "multi_thread", worker_threads = 8)]
            async fn $case() {
                if !$available() { return; }
                let plan = $crate::stronger::races::lesson_plan();
                let scope = $crate::stronger::races::race_scope(stringify!($case));
                let pair = $crate::stronger::races::Pair {
                    first: $make(&plan, &scope).await,
                    second: $make(&plan, &scope).await,
                };
                $crate::stronger::races::memory::$case(pair, plan, $crate::stronger::races::Load::from_env()).await;
            }
        )*
    };
}

/// Write the race cases of an L1 [`SiMemory`](adam_memory::SiMemory) adapter (ADR 0095, T6).
///
/// `$make` is an `async fn(&Plan) -> DynSiMemory`, the one `si_memory_conformance!` takes: it is called twice per case
/// (two handles on one store; an adapter that is one process's alone, like the folder's, returns the one it shares).
#[macro_export]
macro_rules! si_memory_races {
    ($make:path) => {
        $crate::si_memory_races!($make, $crate::stronger::races::always);
    };
    ($make:path, $available:path) => {
        $crate::si_memory_races!(@cases $make, $available;
            the_scope_limit_holds_under_writers,
            the_attempt_limit_holds_under_writers,
            a_retried_record_lands_once_under_writers,
            the_first_observation_is_the_record_under_writers,
            two_scopes_racing_never_cross,
        );
    };
    (@cases $make:path, $available:path; $($case:ident),* $(,)?) => {
        $(
            #[::tokio::test(flavor = "multi_thread", worker_threads = 8)]
            async fn $case() {
                if !$available() { return; }
                let plan = $crate::stronger::races::si_plan();
                let pair = $crate::stronger::races::Pair {
                    first: $make(&plan).await,
                    second: $make(&plan).await,
                };
                $crate::stronger::races::si_memory::$case(pair, plan, $crate::stronger::races::Load::from_env()).await;
            }
        )*
    };
}

/// Write the race cases of an L2 [`Evidence`](adam_memory::Evidence) adapter (ADR 0095, T6).
///
/// `$make` is an `async fn(&EvidencePlan, &MemoryScope) -> DynEvidence`, the one `evidence_conformance!` takes. A case
/// builds two handles on one **fresh** scope per round (the bound of evidence is per scope), so `$make` is called twice
/// per round; a database adapter builds each with **fewer connections than workers**.
#[macro_export]
macro_rules! evidence_races {
    ($make:path) => {
        $crate::evidence_races!($make, $crate::stronger::races::always);
    };
    ($make:path, $available:path) => {
        $crate::evidence_races!(@cases $make, $available;
            the_scope_limit_holds_under_writers,
            a_resubmission_replaces_whole_under_writers,
            two_scopes_racing_never_cross,
        );
    };
    (@cases $make:path, $available:path; $($case:ident),* $(,)?) => {
        $(
            #[::tokio::test(flavor = "multi_thread", worker_threads = 8)]
            async fn $case() {
                if !$available() { return; }
                let plan = $crate::stronger::races::evidence_plan();
                $crate::stronger::races::evidence::$case(
                    &|scope: $crate::MemoryScope| {
                        let plan = plan.clone();
                        ::std::boxed::Box::pin(async move {
                            $crate::stronger::races::Pair {
                                first: $make(&plan, &scope).await,
                                second: $make(&plan, &scope).await,
                            }
                        })
                    },
                    $crate::stronger::races::Load::from_env(),
                ).await;
            }
        )*
    };
}
