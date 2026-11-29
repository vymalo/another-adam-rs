//! The L2 [`Memory`] port over MongoDB, proven by the conformance suite of ADR 0081 decisions 4, 5
//! and 10.
//!
//! ```sh
//! ADAM_TEST_MONGODB_URI=mongodb://localhost:27017 cargo test -p adam-store-mongodb --features memory
//! ```
//!
//! Skipped when the variable is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails), like the
//! run store's suite. The cases are written out rather than taken from `memory_conformance!`
//! because that macro expands `#[test]`s, and a `#[test]` cannot skip: each one here asks
//! [`memory`] for a store and returns when the variable is unset.
//!
//! Every case gets its own **collection** per process, shared by the two scopes of
//! `two_scopes_never_see_each_other` (they must sit on one store) and thrown away with the
//! process, so a second run starts from an empty store.
#![cfg(feature = "memory")]
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::OnceLock;

use adam_memory::{Audience, Memory, MemoryError, MemoryScope};
use adam_memory_testkit::{DynMemory, LessonPlan, lesson_draft};
use adam_store_mongodb::memory::MongoMemory;

/// The collection every case of this process shares.
fn collection() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("a clock after 1970")
            .as_nanos();
        format!("adam_memory_test_{nanos}")
    })
}

/// A memory over the test database for `scope`, or `None` when no MongoDB is configured.
async fn memory(plan: &LessonPlan, scope: &MemoryScope) -> Option<DynMemory> {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
    let database = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let client = mongodb::Client::with_uri_str(&uri)
        .await
        .expect("a MongoDB client");
    let memory = MongoMemory::new(
        &client.database(&database),
        collection(),
        plan.settings.clone(),
        scope.clone(),
    )
    .expect("a collection");
    Some(std::sync::Arc::new(memory))
}

/// A scope by its key.
fn scope(key: &str) -> MemoryScope {
    MemoryScope::new(key)
}

#[tokio::test(flavor = "multi_thread")]
async fn record_then_recall_round_trips() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("round-trip")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::record_then_recall_round_trips(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_record_lands_once_for_one_key() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("one-key")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::a_record_lands_once_for_one_key(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn recall_answers_only_its_audience() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("audiences")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::recall_answers_only_its_audience(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_audience_is_not_scrubbed() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("audience-key")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::an_audience_is_not_scrubbed(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_scopes_never_see_each_other() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("scope-a")).await else {
        return;
    };
    let Some(m1) = memory(&plan, &scope("scope-b")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::two_scopes_never_see_each_other(m0, m1, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_is_scrubbed_before_the_write() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("scrubbed")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::a_text_is_scrubbed_before_the_write(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_carrying_the_marker_is_refused() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("marker")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::a_text_carrying_the_marker_is_refused(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_field_over_the_bound_is_refused() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("field-bound")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::a_field_over_the_bound_is_refused(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_root_cause_over_the_bound_is_refused() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("root-cause-bound")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::a_root_cause_over_the_bound_is_refused(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_audience_refuses_another_lesson() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("audience-bound")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::a_full_audience_refuses_another_lesson(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lesson_refuses_an_address() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("addresses")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::a_lesson_refuses_an_address(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retired_lesson_is_kept_and_not_served() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("retired")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::a_retired_lesson_is_kept_and_not_served(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_audience_refuses_a_revived_lesson() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("revive-bound")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::a_full_audience_refuses_a_revived_lesson(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn retire_takes_the_stored_root_cause() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("retire-key")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::retire_takes_the_stored_root_cause(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sixteen_writers_share_one_audience() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("writers")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::sixteen_writers_share_one_audience(m0, plan).await;
}

/// An adapter configured with an empty scope refuses `record`, `recall` and `retire` before it
/// touches the database: every key carries the scope, and the port refuses an empty one.
///
/// No MongoDB is needed: the refusal comes first, so the address below is never reached.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_configured_scope_is_refused_by_every_method() {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .expect("a parseable URI");
    let memory = MongoMemory::new(
        &client.database("adam_test"),
        collection(),
        LessonPlan::default().settings,
        scope(""),
    )
    .expect("a collection");
    let audience = Audience::new("empty-scope");
    let refused = |error: MemoryError| {
        assert!(
            matches!(
                error,
                MemoryError::EmptyField {
                    field: "memory scope"
                }
            ),
            "{error}"
        );
    };
    refused(
        memory
            .record(lesson_draft(&audience, "the lockfile is stale"))
            .await
            .expect_err("record refuses an empty scope"),
    );
    refused(
        memory
            .recall(&audience)
            .await
            .expect_err("recall refuses an empty scope"),
    );
    refused(
        memory
            .retire(&audience, "the lockfile is stale")
            .await
            .expect_err("retire refuses an empty scope"),
    );
}

// --- The audience limit under concurrency and after a crash (ADR 0094 M1, G1) ------------------

use std::sync::Arc;

use adam_store_mongodb::memory::AUDIENCES_SUFFIX;
use mongodb::bson::{DateTime, Document, doc};

/// A memory with a limit of `limit` over its own scope, and the collection of its audience
/// documents.
async fn limited(
    scope_key: &str,
    limit: usize,
) -> Option<(Arc<MongoMemory>, mongodb::Collection<Document>)> {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
    let database = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let client = mongodb::Client::with_uri_str(&uri).await.expect("client");
    let mut plan = LessonPlan::default();
    plan.settings.limits.lessons_per_audience = limit;
    let database = client.database(&database);
    let memory = MongoMemory::new(&database, collection(), plan.settings, scope(scope_key))
        .expect("a collection");
    let slots = database.collection::<Document>(&format!("{}{AUDIENCES_SUFFIX}", collection()));
    Some((Arc::new(memory), slots))
}

fn audience_id(scope_key: &str, audience: &str) -> String {
    format!("{}:{scope_key}{audience}", scope_key.len())
}

/// M1: sixteen writers record sixteen different lessons on one audience whose limit is four: four
/// are stored, twelve are refused `AudienceFull`, and the audience serves exactly four. A check
/// before the write (the load-then-write form this replaced) lets several pass together.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_writers_on_one_audience_stay_within_its_limit() {
    let Some((memory, _)) = limited("limit-16", 4).await else {
        return;
    };
    for round in 0..5 {
        let audience = Arc::new(Audience::new(format!("limit-{round}")));
        let mut writers = Vec::new();
        for i in 0..16 {
            let memory = Arc::clone(&memory);
            let audience = Arc::clone(&audience);
            writers.push(tokio::spawn(async move {
                memory
                    .record(lesson_draft(&audience, &format!("lesson {i}")))
                    .await
            }));
        }
        let (mut stored, mut full) = (0, 0);
        for writer in writers {
            match writer.await.expect("a writer task does not panic") {
                Ok(_) => stored += 1,
                Err(MemoryError::AudienceFull { limit }) => {
                    assert_eq!(limit, 4);
                    full += 1;
                }
                Err(other) => panic!("round {round}: {other:?}"),
            }
        }
        assert_eq!((stored, full), (4, 12), "round {round}");
        assert_eq!(
            memory.recall(&audience).await.expect("recall").len(),
            4,
            "round {round}: the audience serves more than its limit"
        );
    }
}

/// Sixteen writers of one root cause land one lesson, and sixteen retirements of it free one slot.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_writers_of_one_root_cause_leave_one_lesson() {
    let Some((memory, slots)) = limited("one-cause", 2).await else {
        return;
    };
    let audience = Arc::new(Audience::new("one-cause"));
    let mut writers = Vec::new();
    for _ in 0..16 {
        let memory = Arc::clone(&memory);
        let audience = Arc::clone(&audience);
        writers.push(tokio::spawn(async move {
            memory
                .record(lesson_draft(&audience, "the same cause"))
                .await
        }));
    }
    for writer in writers {
        writer.await.expect("task").expect("every writer succeeds");
    }
    assert_eq!(memory.recall(&audience).await.unwrap().len(), 1);
    let held = slots
        .find_one(doc! { "_id": audience_id("one-cause", "one-cause") })
        .await
        .unwrap()
        .expect("the audience document");
    assert_eq!(held.get_array("slots").unwrap().len(), 1, "one slot");
    let mut retirements = Vec::new();
    for _ in 0..16 {
        let memory = Arc::clone(&memory);
        let audience = Arc::clone(&audience);
        retirements.push(tokio::spawn(async move {
            memory.retire(&audience, "the same cause").await
        }));
    }
    for retirement in retirements {
        retirement.await.expect("task").expect("every retirement");
    }
    assert!(memory.recall(&audience).await.unwrap().is_empty());
}

/// A crash between the slot and the lesson leaves a slot with no lesson. Recording its root cause
/// again converges; a full audience frees the slots nobody backs once they are older than the
/// grace, and keeps a fresh one (a writer between its two calls).
#[tokio::test(flavor = "multi_thread")]
async fn a_slot_without_a_lesson_converges() {
    let Some((memory, slots)) = limited("phantom", 2).await else {
        return;
    };
    let audience = Audience::new("phantom");
    let old = DateTime::from_millis(1_000);
    let fresh = DateTime::now();
    slots
        .insert_one(doc! {
            "_id": audience_id("phantom", "phantom"),
            "scope": "phantom",
            "audience": "phantom",
            "seeded": true,
            "slots": [ { "rc": "old ghost", "at": old }, { "rc": "fresh ghost", "at": fresh } ],
        })
        .await
        .expect("a crashed writer's audience document");
    // Full on paper (two slots), but one is old and nobody serves it: the reconcile frees it.
    memory
        .record(lesson_draft(&audience, "a real lesson"))
        .await
        .expect("the old ghost's slot is freed");
    // The fresh ghost may still be on its way to writing: its slot stays, so the audience is full.
    let full = memory
        .record(lesson_draft(&audience, "one more"))
        .await
        .expect_err("a fresh slot is kept");
    assert!(
        matches!(full, MemoryError::AudienceFull { limit: 2 }),
        "{full}"
    );
    // The ghost's root cause, recorded again, finds its slot and writes its lesson.
    memory
        .record(lesson_draft(&audience, "fresh ghost"))
        .await
        .expect("a root cause that holds its slot is not refused");
    assert_eq!(memory.recall(&audience).await.unwrap().len(), 2);
}

/// A crash between a retirement and the freeing of its slot leaves a slot held by a retired
/// lesson: retiring again frees it.
#[tokio::test(flavor = "multi_thread")]
async fn a_retired_lessons_slot_is_freed_by_retiring_again() {
    let Some((memory, slots)) = limited("retire-crash", 1).await else {
        return;
    };
    let audience = Audience::new("retire-crash");
    memory
        .record(lesson_draft(&audience, "first"))
        .await
        .unwrap();
    memory.retire(&audience, "first").await.unwrap();
    // Put the slot back, as if the crash had come before the pull.
    slots
        .update_one(
            doc! { "_id": audience_id("retire-crash", "retire-crash") },
            doc! { "$push": { "slots": { "rc": "first", "at": DateTime::now() } } },
        )
        .await
        .unwrap();
    memory.retire(&audience, "first").await.unwrap();
    memory
        .record(lesson_draft(&audience, "second"))
        .await
        .expect("the slot is free again");
}

/// Lessons written before the audience documents existed count: the first `record` seeds the slots
/// from what the audience serves, so a full audience stays full.
#[tokio::test(flavor = "multi_thread")]
async fn lessons_without_an_audience_document_are_counted() {
    let Some((memory, slots)) = limited("legacy", 2).await else {
        return;
    };
    let audience = Audience::new("legacy");
    memory.record(lesson_draft(&audience, "a")).await.unwrap();
    memory.record(lesson_draft(&audience, "b")).await.unwrap();
    slots
        .delete_one(doc! { "_id": audience_id("legacy", "legacy") })
        .await
        .unwrap();
    let full = memory
        .record(lesson_draft(&audience, "c"))
        .await
        .expect_err("the two served lessons fill the audience");
    assert!(
        matches!(full, MemoryError::AudienceFull { limit: 2 }),
        "{full}"
    );
    memory
        .record(lesson_draft(&audience, "a"))
        .await
        .expect("a served lesson is rewritten");
}
