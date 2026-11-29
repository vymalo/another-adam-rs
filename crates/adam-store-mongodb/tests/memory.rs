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
