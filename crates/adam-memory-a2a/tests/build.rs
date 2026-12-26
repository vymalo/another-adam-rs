//! `build_pass` (ADR 0096 decision 7): the pass a deployment configured, built and run over the
//! testkit's in-process stores. The built-in reviewer is `ModelReviewer` over a mock model.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_llm_agent::ModelReviewer;
use adam_memory::{
    PassInput, PassReport, Place, PromotionPass as _, Reader, Scope, Scrubber, Settings,
};
use adam_memory_a2a::{PassOver, PassParts, build_pass};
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
        over: PassOver::Configured {
            l1: fixture.l1_scope.clone(),
            l2: fixture.memory_scope.clone(),
        },
        l2: fixture.lesson_scopes(),
        lesson_settings: adam_memory::LessonSettings::new(Scrubber::new(|t: &str| t.to_owned())),
        reviewer: Arc::new(ModelReviewer::new(model.clone(), "reviewer-model")),
        evidence: Some(fixture.evidence_scopes()),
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

/// One agent with `person`, over the stores of `fixture`.
fn of_person(fixture: &PassFixture, person: &str) -> PassFixture {
    let place = Place::Agent("writer".to_owned());
    fixture.of_holder(&Scope::of(&Reader::new(person), &place))
}

fn each_holder(fixture: &PassFixture, model: &Arc<MockModel>) -> adam_memory::DynPromotionPass {
    let parts = PassParts {
        over: PassOver::of_agent("writer", true),
        ..parts(fixture, model)
    };
    build_pass(&settings(&[("MEMORY_PROMOTION", "builtin")]), parts).expect("the pass builds")
}

/// Over each holder, a person's lesson is made from that person's evidence and served to them
/// alone. A calling server's memory is passed over.
#[tokio::test]
async fn a_pass_over_each_holder_keeps_every_persons_lessons_theirs() {
    let fixture = PassFixture::standalone();
    fixture.make_candidate("a problem of the server").await;
    let ada = of_person(&fixture, "ada");
    ada.make_candidate("a problem of ada").await;
    let ben = of_person(&fixture, "ben");
    ben.make_candidate("a problem of ben").await;
    let model = Arc::new(MockModel::new());
    for _ in 0..2 {
        model.push_text("{\"decision\": \"approve\", \"reason\": \"it held\"}");
    }
    let report = run(&each_holder(&fixture, &model), &fixture)
        .await
        .expect("a clean pass");
    assert_eq!(report.promoted.len(), 2, "{report:?}");
    assert_eq!(report.evidence_submitted, 2);
    assert_eq!(ada.lessons().await, ["a problem of ada"]);
    assert_eq!(ben.lessons().await, ["a problem of ben"]);
    assert!(
        fixture.lessons().await.is_empty(),
        "the server's is not made"
    );
}

/// One person's own chats are proof enough: six of them agree, and no second L1 scope exists.
#[tokio::test]
async fn one_persons_chats_agree_with_each_other() {
    let fixture = PassFixture::standalone();
    let ada = of_person(&fixture, "ada");
    ada.observe("a problem of ada", 6).await;
    let model = Arc::new(MockModel::new());
    model.push_text("{\"decision\": \"approve\", \"reason\": \"it held\"}");
    let report = run(&each_holder(&fixture, &model), &fixture)
        .await
        .expect("a clean pass");
    assert_eq!(report.promoted.len(), 1, "{report:?}");
    assert_eq!(ada.lessons().await, ["a problem of ada"]);
}

/// What two people each saw never adds up: the same problem, half the evidence with each, is
/// nobody's candidate.
#[tokio::test]
async fn two_peoples_evidence_never_adds_up() {
    let fixture = PassFixture::standalone();
    for person in ["ada", "ben"] {
        of_person(&fixture, person)
            .observe("the same problem", 3)
            .await;
    }
    let model = Arc::new(MockModel::new());
    let report = run(&each_holder(&fixture, &model), &fixture)
        .await
        .expect("a clean pass");
    assert_eq!(report.evidence_submitted, 2);
    assert!(report.promoted.is_empty() && model.requests().is_empty());
}

/// Two agents of one project file into one place, each under its own label: neither replaces what the
/// other saw, and the lesson one of them proves is the project's.
#[tokio::test]
async fn the_agents_of_a_project_do_not_replace_each_others_evidence() {
    let fixture = PassFixture::standalone();
    let place = Place::Project("p-1".to_owned());
    let project = fixture.of_holder(&Scope::of(&Reader::new("ada"), &place));
    project.observe("a problem of the project", 6).await;
    let model = Arc::new(MockModel::new());
    model.push_text("{\"decision\": \"reject\", \"reason\": \"not yet\"}");
    model.push_text("{\"decision\": \"approve\", \"reason\": \"it held\"}");
    for agent in ["writer", "coder"] {
        let parts = PassParts {
            over: PassOver::of_agent(agent, true),
            ..parts(&fixture, &model)
        };
        let settings = settings(&[("MEMORY_PROMOTION", "builtin")]);
        let pass = build_pass(&settings, parts).expect("the pass builds");
        run(&pass, &fixture).await.expect("a clean pass");
    }
    assert_eq!(project.lessons().await, ["a problem of the project"]);
    let since = adam_core::Timestamp::UNIX_EPOCH;
    let held = project.evidence.gather(since).await.expect("the evidence");
    assert_eq!(held.len(), 2, "{held:?}");
}

/// A holder whose judge fails does not stop the next one, and the run still answers the failure,
/// so the schedule keeps its watermark.
#[tokio::test]
async fn a_failed_holder_does_not_stop_the_others() {
    let fixture = PassFixture::standalone();
    let ada = of_person(&fixture, "ada");
    ada.make_candidate("a problem of ada").await;
    let ben = of_person(&fixture, "ben");
    ben.make_candidate("a problem of ben").await;
    let model = Arc::new(MockModel::new());
    model.push_error(ModelError::Transient {
        message: "down".to_owned(),
        source: None,
    });
    model.push_text("{\"decision\": \"approve\", \"reason\": \"it held\"}");
    let error = run(&each_holder(&fixture, &model), &fixture)
        .await
        .expect_err("one holder failed");
    assert!(adam_error::Classify::is_retryable(&error), "{error}");
    let made = ada.lessons().await.len() + ben.lessons().await.len();
    assert_eq!(made, 1, "the other holder's pass went on");
}
