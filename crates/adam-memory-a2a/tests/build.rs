//! `build_pass` (ADR 0096 decision 7): the pass a deployment configured, built and run over the
//! testkit's in-process stores. The built-in reviewer is `ModelReviewer` over a mock model.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_llm_agent::ModelReviewer;
use adam_memory::{PassInput, PassReport, PromotionPass as _, Scope, Scrubber, Settings};
use adam_memory_a2a::{PassParts, build_pass};
use adam_memory_testkit::PassFixture;
use adam_model::{MockModel, ModelError};
use adam_schedule::{PromotionSettings, parse_promotion};

fn settings(vars: &[(&str, &str)]) -> PromotionSettings {
    let mut problems = Vec::new();
    let get = |name: &str| {
        vars.iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| (*v).to_owned())
    };
    let settings = parse_promotion(&get, true, true, &mut problems);
    assert!(problems.is_empty(), "{problems:?}");
    settings.expect("the pass is switched on")
}

fn parts(fixture: &PassFixture, model: &Arc<MockModel>) -> PassParts {
    PassParts {
        l1: fixture.l1.clone(),
        l1_scope: fixture.l1_scope.clone(),
        l2: fixture.memory.clone(),
        lesson_settings: adam_memory::LessonSettings::new(Scrubber::new(|t: &str| t.to_owned())),
        memory_scope: fixture.memory_scope.clone(),
        reviewer: Arc::new(ModelReviewer::new(model.clone(), "reviewer-model")),
        evidence: Some(fixture.evidence.clone()),
    }
}

async fn run(
    pass: &adam_memory::DynPromotionPass,
    fixture: &PassFixture,
) -> Result<PassReport, adam_memory::PassError> {
    // Evidence is dated "just now": a moment later the pass's `now` is after it.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    pass.run(&PassInput::new(
        fixture.audience.clone(),
        adam_core::Timestamp::now(),
    ))
    .await
}

/// The decisive case of the slice: `MEMORY_PROMOTION=builtin` builds a pass that, over a fixture
/// with enough successes across two L1 scopes, promotes through the built-in reviewer.
#[tokio::test]
async fn the_builtin_pass_promotes_through_the_built_in_reviewer() {
    let fixture = PassFixture::standalone();
    fixture.make_candidate("the lockfile was stale").await;
    let model = Arc::new(MockModel::new());
    model.push_text("{\"decision\": \"approve\", \"reason\": \"a general practice\"}");
    let pass = build_pass(
        &settings(&[("MEMORY_PROMOTION", "builtin")]),
        parts(&fixture, &model),
    )
    .expect("the built-in pass builds");

    let report = run(&pass, &fixture).await.expect("a clean pass");
    assert_eq!(report.promoted, [fixture.id("the lockfile was stale")]);
    assert_eq!(fixture.lessons().await, ["the lockfile was stale"]);
    assert_eq!(
        model.requests().len(),
        1,
        "the reviewer asked the model once"
    );
}

/// A reviewer whose model is down skips the pass: nothing is written and the pass fails, so the
/// schedule keeps its watermark (the failure's class is transient).
#[tokio::test]
async fn a_down_reviewer_skips_the_pass_and_writes_nothing() {
    let fixture = PassFixture::standalone();
    fixture.make_candidate("the lockfile was stale").await;
    let model = Arc::new(MockModel::new());
    model.push_error(ModelError::Transient {
        message: "down".to_owned(),
        source: None,
    });
    let pass = build_pass(
        &settings(&[("MEMORY_PROMOTION", "builtin")]),
        parts(&fixture, &model),
    )
    .unwrap();
    let error = run(&pass, &fixture)
        .await
        .expect_err("the judge answered none");
    assert!(adam_error::Classify::is_retryable(&error), "{error}");
    assert!(fixture.lessons().await.is_empty());
}

/// A reviewer that rejects writes nothing, and the pass is still `Ok`.
#[tokio::test]
async fn a_rejection_writes_nothing() {
    let fixture = PassFixture::standalone();
    fixture.make_candidate("the lockfile was stale").await;
    let model = Arc::new(MockModel::new());
    model.push_text("{\"decision\": \"reject\", \"reason\": \"too narrow\"}");
    let pass = build_pass(
        &settings(&[("MEMORY_PROMOTION", "builtin")]),
        parts(&fixture, &model),
    )
    .unwrap();
    let report = run(&pass, &fixture).await.expect("a clean pass");
    assert!(report.promoted.is_empty());
    assert_eq!(report.rejected.len(), 1);
    assert!(fixture.lessons().await.is_empty());
}

/// `a2a` needs a delegate the settings name; a loopback `http` URL is accepted, and nothing is sent
/// until a pass runs.
#[tokio::test]
async fn an_a2a_pass_builds_over_its_delegate_and_sends_nothing_at_build() {
    let fixture = PassFixture::standalone();
    let model = Arc::new(MockModel::new());
    let pass = build_pass(
        &settings(&[
            ("MEMORY_PROMOTION", "a2a"),
            ("MEMORY_PROMOTION_URL", "http://127.0.0.1:1/a2a"),
            ("MEMORY_PROMOTION_TOKEN", "judge-token"),
        ]),
        parts(&fixture, &model),
    );
    assert!(pass.is_ok());
    assert!(
        model.requests().is_empty(),
        "the model is only the built-in judge's"
    );
    let _ = (
        Scope::agent("d", "c", "a"),
        Settings::new(Scrubber::new(|t: &str| t.to_owned())),
    );
}
