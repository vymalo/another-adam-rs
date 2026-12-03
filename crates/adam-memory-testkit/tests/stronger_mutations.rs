//! ADR 0095, T6: the stronger suites must fail on an adapter that checks a limit after the write, and the race suites on
//! one that checks it in a step of its own. A suite that cannot fail proves nothing.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use adam_memory::{
    DynEvidence, DynMemory, DynSiMemory, InProcessEvidenceStore, InProcessLessonStore, MemoryScope,
};
use adam_memory_testkit::stronger::evidence as evidence_property;
use adam_memory_testkit::stronger::lessons as lessons_property;
use adam_memory_testkit::stronger::mutants::{
    MutantEvidence, MutantMemory, MutantSiMemory, Mutation,
};
use adam_memory_testkit::stronger::problems as problems_property;
use adam_memory_testkit::stronger::races::{self, Load, Pair};

type Case = Pin<Box<dyn Future<Output = ()>>>;

/// Run `case` on a runtime of its own and return the message it panicked with; fail when it did not panic.
fn panic_of(case: impl FnOnce() -> Case + Send + 'static) -> String {
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(8)
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(case());
    });
    let payload = thread
        .join()
        .expect_err("the suite accepted an adapter that breaks the limit");
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(ToString::to_string))
        .unwrap_or_default()
}

const LOAD: Load = Load {
    workers: 32,
    rounds: 3,
};

#[test]
fn a_limit_checked_after_the_write_fails_the_memory_property() {
    let message = panic_of(|| {
        Box::pin(async {
            lessons_property::run(
                &|plan, scope| {
                    Box::pin(async move {
                        Arc::new(MutantMemory::new(
                            &plan.settings,
                            scope,
                            Mutation::AfterTheWrite,
                        )) as DynMemory
                    })
                },
                "a_limit_checked_after_the_write",
            )
            .await;
        })
    });
    assert!(
        message.contains("the adapter disagrees with the model"),
        "{message}"
    );
    assert!(message.contains("replay: ADAM_TEST_SEED="), "{message}");
}

#[test]
fn a_limit_checked_after_the_write_fails_the_audience_race() {
    let message = panic_of(|| {
        Box::pin(async {
            let plan = races::lesson_plan();
            let store = InProcessLessonStore::new();
            let make = || {
                Arc::new(MutantMemory::over(
                    &plan.settings,
                    MemoryScope::new("mutant"),
                    Mutation::AfterTheWrite,
                    store.clone(),
                )) as DynMemory
            };
            let pair = Pair {
                first: make(),
                second: make(),
            };
            races::memory::the_audience_limit_holds_under_writers(pair, plan.clone(), LOAD).await;
        })
    });
    assert!(message.contains("round 0"), "{message}");
}

#[test]
fn a_limit_checked_in_a_step_of_its_own_fails_the_audience_race() {
    let message = panic_of(|| {
        Box::pin(async {
            let plan = races::lesson_plan();
            let store = InProcessLessonStore::new();
            let make = || {
                Arc::new(MutantMemory::over(
                    &plan.settings,
                    MemoryScope::new("mutant"),
                    Mutation::CheckThenWrite,
                    store.clone(),
                )) as DynMemory
            };
            let pair = Pair {
                first: make(),
                second: make(),
            };
            races::memory::the_audience_limit_holds_under_writers(pair, plan.clone(), LOAD).await;
        })
    });
    assert!(
        message.contains("exactly the bound's worth of writers may win"),
        "{message}"
    );
}

#[test]
fn a_limit_checked_after_the_write_fails_the_si_memory_property() {
    let message = panic_of(|| {
        Box::pin(async {
            problems_property::run(
                &|plan| {
                    Box::pin(async move {
                        Arc::new(MutantSiMemory::new(&plan.settings, Mutation::AfterTheWrite))
                            as DynSiMemory
                    })
                },
                "a_limit_checked_after_the_write",
            )
            .await;
        })
    });
    assert!(
        message.contains("the adapter disagrees with the model"),
        "{message}"
    );
}

#[test]
fn a_limit_checked_after_the_write_fails_the_scope_race() {
    let message = panic_of(|| {
        Box::pin(async {
            let plan = races::si_plan();
            let memory: DynSiMemory =
                Arc::new(MutantSiMemory::new(&plan.settings, Mutation::AfterTheWrite));
            let pair = Pair {
                first: memory.clone(),
                second: memory,
            };
            races::si_memory::the_scope_limit_holds_under_writers(pair, plan, LOAD).await;
        })
    });
    assert!(message.contains("round 0"), "{message}");
}

#[test]
fn a_limit_checked_in_a_step_of_its_own_fails_the_scope_race() {
    let message = panic_of(|| {
        Box::pin(async {
            let plan = races::si_plan();
            let memory: DynSiMemory = Arc::new(MutantSiMemory::new(
                &plan.settings,
                Mutation::CheckThenWrite,
            ));
            let pair = Pair {
                first: memory.clone(),
                second: memory,
            };
            races::si_memory::the_scope_limit_holds_under_writers(pair, plan, LOAD).await;
        })
    });
    assert!(
        message.contains("exactly the bound's worth of writers may win"),
        "{message}"
    );
}

#[test]
fn a_limit_checked_after_the_write_fails_the_evidence_property() {
    let message = panic_of(|| {
        Box::pin(async {
            evidence_property::run(
                &|plan, scope| {
                    Box::pin(async move {
                        Arc::new(MutantEvidence::over(
                            &plan.settings,
                            scope,
                            Mutation::AfterTheWrite,
                            InProcessEvidenceStore::new(),
                        )) as DynEvidence
                    })
                },
                "a_limit_checked_after_the_write",
            )
            .await;
        })
    });
    assert!(
        message.contains("the adapter disagrees with the model"),
        "{message}"
    );
}

#[test]
fn a_limit_checked_after_the_write_fails_the_record_race() {
    let message = panic_of(|| {
        Box::pin(async {
            let plan = races::evidence_plan();
            let store = InProcessEvidenceStore::new();
            let build = |scope: MemoryScope| -> Pin<Box<dyn Future<Output = Pair<DynEvidence>>>> {
                let (plan, store) = (plan.clone(), store.clone());
                Box::pin(async move {
                    let make = || {
                        Arc::new(MutantEvidence::over(
                            &plan.settings,
                            scope.clone(),
                            Mutation::AfterTheWrite,
                            store.clone(),
                        )) as DynEvidence
                    };
                    Pair {
                        first: make(),
                        second: make(),
                    }
                })
            };
            races::evidence::the_scope_limit_holds_under_writers(&build, LOAD).await;
        })
    });
    assert!(message.contains("round 0"), "{message}");
}

#[test]
fn a_limit_checked_in_a_step_of_its_own_fails_the_record_race() {
    let message = panic_of(|| {
        Box::pin(async {
            let plan = races::evidence_plan();
            let store = InProcessEvidenceStore::new();
            let build = |scope: MemoryScope| -> Pin<Box<dyn Future<Output = Pair<DynEvidence>>>> {
                let (plan, store) = (plan.clone(), store.clone());
                Box::pin(async move {
                    let make = || {
                        Arc::new(MutantEvidence::over(
                            &plan.settings,
                            scope.clone(),
                            Mutation::CheckThenWrite,
                            store.clone(),
                        )) as DynEvidence
                    };
                    Pair {
                        first: make(),
                        second: make(),
                    }
                })
            };
            races::evidence::the_scope_limit_holds_under_writers(&build, LOAD).await;
        })
    });
    assert!(
        message.contains("exactly the bound's worth of writers may win"),
        "{message}"
    );
}
