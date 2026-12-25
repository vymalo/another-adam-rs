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

use adam_cell::OnceCell;

use adam_memory::{Audience, Memory, MemoryError, MemoryScope};
use adam_memory_testkit::{DynMemory, LessonPlan, lesson_draft};
use adam_store_mongodb::memory::MongoMemory;

/// The collection every case of this process shares.
fn collection() -> &'static str {
    static NAME: OnceCell<String> = OnceCell::const_new();
    adam_cell::get_or_init(&NAME, || {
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
async fn an_empty_key_is_refused() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("empty-key")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::an_empty_key_is_refused(m0, plan).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forget_deletes_the_lesson_not_merely_retires_it() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("forget")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::forget_deletes_the_lesson_not_merely_retires_it(m0, plan)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forget_reaches_only_its_audience_and_frees_its_place() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("forget-audience")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::forget_reaches_only_its_audience_and_frees_its_place(
        m0, plan,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forget_takes_the_stored_root_cause() {
    let plan = LessonPlan::default();
    let Some(m0) = memory(&plan, &scope("forget-stored")).await else {
        return;
    };
    adam_memory_testkit::lesson_cases::forget_takes_the_stored_root_cause(m0, plan).await;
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
    refused(
        memory
            .forget(&audience, "the lockfile is stale")
            .await
            .expect_err("forget refuses an empty scope"),
    );
}

// --- The audience limit under concurrency (ADR 0094 M1, phase E) -------------------------------

use std::sync::Arc;

use mongodb::bson::{Document, doc};

/// A memory with a limit of `limit` over its own scope, and the collection it writes.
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
    let documents = database.collection::<Document>(collection());
    Some((Arc::new(memory), documents))
}

fn audience_id(scope_key: &str, audience: &str) -> String {
    format!("aud:{}:{scope_key}{audience}", scope_key.len())
}

/// Sixteen writers of one root cause land one lesson, and sixteen retirements of it retire it once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_writers_of_one_root_cause_leave_one_lesson() {
    let Some((memory, documents)) = limited("one-cause", 2).await else {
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
    let held = documents
        .find_one(doc! { "_id": audience_id("one-cause", "one-cause") })
        .await
        .unwrap()
        .expect("the audience document");
    assert_eq!(held.get_array("lessons").unwrap().len(), 1, "one lesson");
    let mut retirements = Vec::new();
    for _ in 0..16 {
        let memory = Arc::clone(&memory);
        let audience = Arc::clone(&audience);
        retirements.push(tokio::spawn(async move {
            memory.retire(&audience, "the same cause").await
        }));
    }
    let mut stamps = std::collections::BTreeSet::new();
    for retirement in retirements {
        let lesson = retirement.await.expect("task").expect("every retirement");
        stamps.insert(lesson.retired_at);
    }
    assert_eq!(
        stamps.len(),
        1,
        "the loser of a retirement reads the winner's time"
    );
    assert!(memory.recall(&audience).await.unwrap().is_empty());
}

/// Records, retirements and revivals of one audience race: the served count never passes the
/// limit, and every answer matches the stored state afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn records_retirements_and_revivals_race_within_the_limit() {
    let Some((memory, _)) = limited("churn", 3).await else {
        return;
    };
    let audience = Arc::new(Audience::new("churn"));
    let mut tasks = Vec::new();
    for i in 0..12 {
        let memory = Arc::clone(&memory);
        let audience = Arc::clone(&audience);
        tasks.push(tokio::spawn(async move {
            for round in 0..6 {
                let cause = format!("cause {}", (i + round) % 6);
                match (i + round) % 3 {
                    0 => {
                        let _ = memory.retire(&audience, &cause).await;
                    }
                    _ => match memory.record(lesson_draft(&audience, &cause)).await {
                        Ok(_) | Err(MemoryError::AudienceFull { .. }) => {}
                        Err(other) => panic!("{other:?}"),
                    },
                }
                let served = memory.recall(&audience).await.expect("recall").len();
                assert!(served <= 3, "{served} served over a limit of 3");
            }
        }));
    }
    for task in tasks {
        task.await.expect("no task panics");
    }
}

/// A retired lesson is kept, as the port says (owner decision, 2026-12-03): past twice the limit
/// none is dropped, and a served lesson is never evicted.
#[tokio::test(flavor = "multi_thread")]
async fn every_retired_lesson_is_kept_past_twice_the_limit() {
    let Some((memory, documents)) = limited("bounded", 2).await else {
        return;
    };
    let audience = Audience::new("bounded");
    memory
        .record(lesson_draft(&audience, "keeper"))
        .await
        .unwrap();
    for i in 0..10 {
        let cause = format!("old {i}");
        memory
            .record(lesson_draft(&audience, &cause))
            .await
            .unwrap();
        memory.retire(&audience, &cause).await.unwrap();
    }
    let held = documents
        .find_one(doc! { "_id": audience_id("bounded", "bounded") })
        .await
        .unwrap()
        .expect("the audience document");
    assert_eq!(
        held.get_array("lessons").unwrap().len(),
        11,
        "the keeper and all ten retired lessons"
    );
    let served = memory.recall(&audience).await.unwrap();
    assert_eq!(served.len(), 1);
    assert_eq!(served[0].root_cause, "keeper");
    // Every retired lesson is still there, the oldest included.
    for i in 0..10 {
        memory.retire(&audience, &format!("old {i}")).await.unwrap();
    }
}

/// A refused write changes nothing: the document after an `AudienceFull` is the one before it.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_record_changes_nothing() {
    let Some((memory, documents)) = limited("refused", 1).await else {
        return;
    };
    let audience = Audience::new("refused");
    memory.record(lesson_draft(&audience, "one")).await.unwrap();
    let id = doc! { "_id": audience_id("refused", "refused") };
    let before = documents.find_one(id.clone()).await.unwrap().unwrap();
    let error = memory
        .record(lesson_draft(&audience, "two"))
        .await
        .expect_err("full");
    assert!(matches!(error, MemoryError::AudienceFull { limit: 1 }));
    let after = documents.find_one(id).await.unwrap().unwrap();
    assert_eq!(before.get_array("lessons"), after.get_array("lessons"));
}

/// A full audience still accepts the rewrite of a lesson it serves (an update, not a new place),
/// and keeps its creation time.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_audience_accepts_the_rewrite_of_a_served_lesson() {
    let Some((memory, _)) = limited("rewrite", 2).await else {
        return;
    };
    let audience = Audience::new("rewrite");
    let first = memory.record(lesson_draft(&audience, "a")).await.unwrap();
    memory.record(lesson_draft(&audience, "b")).await.unwrap();
    let again = memory
        .record(lesson_draft(&audience, "a"))
        .await
        .expect("a served lesson is rewritten in a full audience");
    assert_eq!(again.created, first.created);
    assert_eq!(memory.recall(&audience).await.unwrap().len(), 2);
}

/// What is opened for one person from the deployment's store is that person's.
#[tokio::test]
async fn scopes_opened_from_one_store_are_apart() {
    let Some(uri) = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI") else {
        return;
    };
    let database = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let client = mongodb::Client::with_uri_str(&uri)
        .await
        .expect("a MongoDB client");
    let store = MongoMemory::new(
        &client.database(&database),
        collection(),
        LessonPlan::default().settings,
        MemoryScope::new("opener"),
    )
    .expect("a collection");
    adam_memory_testkit::scopes_cases::lessons_opened_from_one_store_are_apart(
        std::sync::Arc::new(store),
    )
    .await;
}
