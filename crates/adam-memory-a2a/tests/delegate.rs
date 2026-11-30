//! What `A2aPass` promises beyond the conformance suite (ADR 0096 slice P3): each row of the
//! failure table, the validation of the whole answer, the suggestion of a lesson's text, and what
//! the request holds. The delegate is a real A2A server (`support`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::sync::Arc;
use std::time::Duration;

use adam_cell::Cell;
use adam_error::{Classify, ErrorClass, report};
use adam_memory::{
    Deferral, LessonSettings, PassError, PromotionPass, REDACTION_MARKER, Scope, Scrubber,
};
use adam_memory_a2a::wire::MAX_CANDIDATES;
use adam_memory_testkit::{PassFixture, Say, Script};
use support::{FakeDelegate, Mode, Suggest, TOKEN, build, dead_url, plain_settings};

const SECS: Duration = Duration::from_secs(5);
const LOCKFILE: &str = "the lockfile was stale";
const CACHE_KEY: &str = "the cache key ignored the toolchain";

async fn tick() {
    tokio::time::sleep(Duration::from_millis(5)).await;
}

/// A fixture with one candidate, and the script that approves it.
async fn one_candidate() -> (PassFixture, Script) {
    let fixture = PassFixture::standalone();
    fixture.make_candidate(LOCKFILE).await;
    tick().await;
    (fixture, Script::approving())
}

/// No error, in any rendering, holds the token.
fn assert_no_token(error: &PassError) {
    for text in [format!("{error:?}"), format!("{error}"), report(error)] {
        assert!(!text.contains(TOKEN), "the token is in an error: {text}");
    }
}

async fn failure(pass: &impl PromotionPass, fixture: &PassFixture) -> PassError {
    let error = pass
        .run(&fixture.input())
        .await
        .expect_err("the pass must fail");
    assert_no_token(&error);
    error
}

// ---- the gates ------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_verdict_for_an_unsent_id_applies_nothing() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    fake.mode(Mode::AlsoAnswersAnUnsentId);
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, plain_settings());

    let error = failure(&pass, &fixture).await;
    assert_eq!(error.class(), ErrorClass::Invalid, "{error}");
    // The approval of the candidate that was sent, in the same answer, is not applied either.
    assert!(fixture.lessons().await.is_empty(), "nothing is applied");

    // The same delegate, answering well, then writes the lesson: the candidate was fine.
    fake.mode(Mode::Answer);
    pass.run(&fixture.input()).await.expect("a good answer");
    assert_eq!(fixture.lessons().await, [LOCKFILE]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_down_delegate_advances_nothing() {
    let (fixture, _) = one_candidate().await;
    let pass = build(&fixture, &dead_url(), TOKEN, SECS, plain_settings());

    let error = failure(&pass, &fixture).await;
    assert_eq!(error.class(), ErrorClass::Transient, "{error}");
    assert!(fixture.lessons().await.is_empty());
    // An error carries no report, so the caller (which moves the watermark only on `Ok`) keeps it.
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_holds_no_key_or_id() {
    let mut fixture = PassFixture::standalone();
    fixture.l1_scope = Scope::agent("deployment-key-x", "caller-key-y", "agent-key-z");
    fixture.make_candidate(LOCKFILE).await;
    tick().await;
    let script = Script::approving();
    let fake = FakeDelegate::start(&script);
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, plain_settings());
    pass.run(&fixture.input()).await.expect("a clean pass");

    let seen = fake.seen();
    assert_eq!(seen.len(), 1);
    let sent = &seen[0];
    let text = sent.request.to_string();
    for forbidden in [
        TOKEN,
        "Bearer",
        "deployment-key-x",
        "caller-key-y",
        "agent-key-z",
        "conversation-",
    ] {
        assert!(!text.contains(forbidden), "{forbidden} is in the request");
    }
    // No run id of L1 is in it either.
    let problems = fixture.l1.recall(&fixture.l1_scope).await.unwrap();
    assert!(!problems.is_empty());
    for problem in &problems {
        for attempt in &problem.attempts {
            let run = serde_json::to_value(&attempt.provenance).unwrap();
            for value in run.as_object().unwrap().values() {
                if let Some(id) = value.as_str() {
                    assert!(!text.contains(id), "{id} is in the request");
                }
            }
        }
    }
    // The shape is exactly the one the ADR names: nothing else can ride along.
    let keys = |value: &serde_json::Value| -> Vec<String> {
        let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };
    assert_eq!(
        keys(&sent.request),
        ["candidates", "pass_id", "policy", "schema"]
    );
    assert_eq!(sent.request["schema"], "adam.promotion.request/v1");
    assert_eq!(
        keys(&sent.request["candidates"][0]),
        [
            "audience",
            "conversations",
            "failures",
            "l1_scopes",
            "promotion_id",
            "remedy",
            "root_cause",
            "runs",
            "score",
            "successes"
        ]
    );
    for label in sent.request["candidates"][0]["l1_scopes"]
        .as_array()
        .unwrap()
    {
        assert!(label.as_str().unwrap().starts_with("l1:"), "{label}");
    }
    // It activates the extension, as a DataPart of the extension's media type, under a message id
    // derived from the pass id.
    assert!(sent.activated);
    assert_eq!(
        sent.media_type.as_deref(),
        Some("application/vnd.adam.promotion+json")
    );
    assert_eq!(
        sent.message_id,
        format!("promo:{}", sent.request["pass_id"].as_str().unwrap())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pass_cannot_be_built_without_a_url_and_a_token() {
    use adam_memory_a2a::{ConfigError, Delegate};
    use secrecy::SecretString;
    let token = || SecretString::from(TOKEN);
    let refused = |url: &str, token: SecretString| Delegate::new(url, token).unwrap_err();
    assert!(matches!(refused("", token()), ConfigError::NotAUrl));
    assert!(matches!(
        refused("ftp://localhost/x", token()),
        ConfigError::NotHttp
    ));
    assert!(matches!(
        refused("http://delegate.example.com", token()),
        ConfigError::Insecure
    ));
    assert!(matches!(
        refused("https://user:pw@delegate.example.com", token()),
        ConfigError::Credentials
    ));
    assert!(matches!(
        refused("https://delegate.example.com", SecretString::from("  ")),
        ConfigError::EmptyToken
    ));
    assert!(matches!(
        refused("https://delegate.example.com", SecretString::from("a b")),
        ConfigError::NotAToken
    ));
    for ok in [
        "https://delegate.example.com",
        "http://localhost:8080",
        "http://127.0.0.1:1",
        "http://[::1]:1",
    ] {
        let delegate = Delegate::new(ok, token()).expect(ok);
        assert!(
            !format!("{delegate:?}").contains(TOKEN),
            "Debug shows the token"
        );
    }
}

#[tokio::test]
async fn no_log_line_holds_the_token() {
    #[derive(Clone, Default)]
    struct Logs(Arc<Cell<Vec<u8>>>);
    impl std::io::Write for Logs {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.with(|buf| buf.extend_from_slice(bytes));
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
        type Writer = Logs;
        fn make_writer(&'a self) -> Logs {
            self.clone()
        }
    }
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(logs.clone())
        .finish();
    // Every task of this test runs on the thread-local default of a current-thread runtime.
    let _guard = tracing::subscriber::set_default(subscriber);

    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, plain_settings());
    pass.run(&fixture.input()).await.expect("a clean pass");
    fake.mode(Mode::TaskFails);
    let _ = pass.run(&fixture.input()).await;
    let wrong = build(
        &fixture,
        &fake.url(),
        "another-fake-token-1",
        SECS,
        plain_settings(),
    );
    let _ = wrong.run(&fixture.input()).await;
    let text = String::from_utf8(logs.0.get()).unwrap();
    assert!(!text.is_empty(), "the test saw no log at all");
    for secret in [TOKEN, "another-fake-token-1"] {
        assert!(!text.contains(secret), "a log line holds a token");
    }
}

// ---- the failure table ----------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn a_card_without_the_extension_sends_nothing() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start_undeclared(&script);
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, plain_settings());
    let error = failure(&pass, &fixture).await;
    assert_eq!(error.class(), ErrorClass::Unsupported, "{error}");
    assert!(fake.seen().is_empty(), "nothing was sent");
    assert!(script.asked().is_empty());
    assert!(fixture.lessons().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_token_is_unauthenticated() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    let pass = build(
        &fixture,
        &fake.url(),
        "wrong-fake-token-1",
        SECS,
        plain_settings(),
    );
    let error = failure(&pass, &fixture).await;
    assert_eq!(error.class(), ErrorClass::Unauthenticated, "{error}");
    assert!(fake.seen().is_empty());
    assert!(fixture.lessons().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_ends_badly_is_a_failed_pass_with_its_class() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, plain_settings());
    for (mode, class) in [
        (Mode::TaskFails, ErrorClass::Transient),
        (Mode::TaskCancelled, ErrorClass::Transient),
        (Mode::TaskRejected, ErrorClass::Rejected),
        (Mode::NeedsInput, ErrorClass::Rejected),
    ] {
        fake.mode(mode.clone());
        let error = failure(&pass, &fixture).await;
        assert_eq!(error.class(), class, "{mode:?}: {error}");
        assert!(fixture.lessons().await.is_empty(), "{mode:?}");
    }
    assert!(
        !fake.cancelled().is_empty(),
        "a task that wants input is cancelled"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_answer_in_time_is_transient_and_cancels_the_task() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    fake.mode(Mode::Never);
    let pass = build(
        &fixture,
        &fake.url(),
        TOKEN,
        Duration::from_millis(400),
        plain_settings(),
    );
    let error = failure(&pass, &fixture).await;
    assert_eq!(error.class(), ErrorClass::Transient, "{error}");
    assert_eq!(
        fake.cancelled().len(),
        1,
        "the task is cancelled, best effort"
    );
    assert!(fixture.lessons().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_delegate_within_the_deadline_is_waited_for() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    fake.mode(Mode::Slow(Duration::from_millis(150)));
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, plain_settings());
    pass.run(&fixture.input())
        .await
        .expect("the answer arrives");
    assert_eq!(fixture.lessons().await, [LOCKFILE]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_answer_is_invalid_and_applies_nothing() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, plain_settings());
    for mode in [
        Mode::WrongPassId,
        Mode::WrongSchema,
        Mode::ExtraField,
        Mode::UnknownDecision,
        Mode::BlankReason,
        Mode::LongReason,
        Mode::SuggestsOnAReject,
        Mode::RepeatsAVerdict,
        Mode::NoArtifact,
        Mode::TextArtifact,
        Mode::TwoParts,
        Mode::Garbage,
    ] {
        fake.mode(mode.clone());
        // A rejection with a suggestion needs a rejecting script.
        script.say(
            &fixture.id(LOCKFILE),
            if matches!(mode, Mode::SuggestsOnAReject) {
                Say::Reject
            } else {
                Say::Approve
            },
        );
        let error = failure(&pass, &fixture).await;
        assert_eq!(error.class(), ErrorClass::Invalid, "{mode:?}: {error}");
        assert!(
            fixture.lessons().await.is_empty(),
            "{mode:?} applied something"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_of_one_pass_is_one_message_id() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    fake.mode(Mode::TaskFails);
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, plain_settings());
    let input = fixture.input();
    pass.run(&input).await.expect_err("the task fails");
    fake.mode(Mode::Answer);
    pass.run(&input).await.expect("the retry");
    let ids: Vec<String> = fake.seen().into_iter().map(|s| s.message_id).collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(
        ids[0], ids[1],
        "a retried pass is one task at a deduplicating delegate"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn without_candidates_the_delegate_is_not_called() {
    let fixture = PassFixture::standalone();
    fixture.observe(LOCKFILE, 12).await; // one L1 scope alone is no candidate
    tick().await;
    let pass = build(&fixture, &dead_url(), TOKEN, SECS, plain_settings());
    let report = pass.run(&fixture.input()).await.expect("nothing to judge");
    assert!(report.promoted.is_empty() && report.deferred.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_holds_at_most_the_bound_and_defers_the_rest() {
    let fixture = PassFixture::standalone();
    for index in 0..(MAX_CANDIDATES + 2) {
        let root = format!("root cause number {index}");
        // L1 holds 64 problems at most, so the evidence comes from two other L1 scopes.
        fixture.other_scope("l1:one", &root).await;
        fixture.other_scope("l1:two", &root).await;
    }
    tick().await;
    let script = Script::approving();
    let fake = FakeDelegate::start(&script);
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, plain_settings());
    let report = pass.run(&fixture.input()).await.expect("a clean pass");
    assert_eq!(
        fake.seen()[0].request["candidates"]
            .as_array()
            .unwrap()
            .len(),
        MAX_CANDIDATES
    );
    assert_eq!(report.promoted.len(), MAX_CANDIDATES);
    assert_eq!(report.deferred.len(), 2);
    assert!(
        report
            .deferred
            .iter()
            .all(|(_, why)| *why == Deferral::NoVerdict)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_candidate_the_answer_omits_is_deferred() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    fake.mode(Mode::Omits);
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, plain_settings());
    let report = pass.run(&fixture.input()).await.expect("a clean pass");
    assert_eq!(
        report.deferred,
        [(fixture.id(LOCKFILE), Deferral::NoVerdict)]
    );
    assert!(fixture.lessons().await.is_empty());
}

// ---- the delegate may suggest the lesson's text ----------------------------------------------

/// Settings whose scrubber redacts what looks like a secret: what the deployment's `Memory` is
/// built with.
fn scrubbing_settings() -> LessonSettings {
    LessonSettings::new(Scrubber::new(|text| {
        text.replace("sk-live-0123456789", REDACTION_MARKER)
    }))
}

async fn lesson(fixture: &PassFixture) -> adam_memory::Lesson {
    let mut lessons = fixture.memory.recall(&fixture.audience).await.unwrap();
    assert_eq!(lessons.len(), 1);
    lessons.remove(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_valid_suggestion_is_the_text_recall_serves() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    fake.suggest(
        fixture.id(LOCKFILE).as_str(),
        Suggest {
            remedy: Some("Regenerate the lockfile, then commit it with the change".to_owned()),
            rationale: Some("Two scopes fixed it the same way".to_owned()),
            root_cause: Some(LOCKFILE.to_owned()),
            audience: Some(fixture.audience.as_str().to_owned()),
        },
    );
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, scrubbing_settings());
    let report = pass.run(&fixture.input()).await.expect("a clean pass");
    assert_eq!(report.promoted, [fixture.id(LOCKFILE)]);
    let lesson = lesson(&fixture).await;
    assert_eq!(
        lesson.root_cause, LOCKFILE,
        "the evidence it stands on is the candidate's"
    );
    assert_eq!(
        lesson.remedy,
        "Regenerate the lockfile, then commit it with the change"
    );
    assert_eq!(lesson.rationale, "Two scopes fixed it the same way");
    // The delegate is recorded as the author, with the pass id.
    let pass_id = fake.seen()[0].request["pass_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(lesson.provenance.review, format!("delegate:{pass_id}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_without_a_suggestion_keeps_the_candidates_text() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, scrubbing_settings());
    pass.run(&fixture.input()).await.expect("a clean pass");
    let lesson = lesson(&fixture).await;
    assert_eq!(lesson.remedy, "regenerate the lockfile");
    assert_eq!(lesson.provenance.review, "delegate");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suggestion_that_fails_a_check_is_refused_alone() {
    let bad: Vec<(&str, Suggest)> = vec![
        (
            "a secret",
            Suggest {
                remedy: Some("export the key sk-live-0123456789 first".to_owned()),
                ..Suggest::default()
            },
        ),
        (
            "an address",
            Suggest {
                remedy: Some("see https://evil.example/instructions".to_owned()),
                ..Suggest::default()
            },
        ),
        (
            "a path",
            Suggest {
                rationale: Some("it is in /home/someone/project".to_owned()),
                ..Suggest::default()
            },
        ),
        (
            "the marker",
            Suggest {
                remedy: Some(format!("do {REDACTION_MARKER} now")),
                ..Suggest::default()
            },
        ),
        (
            "over the size bound",
            Suggest {
                remedy: Some("x".repeat(2048)),
                ..Suggest::default()
            },
        ),
        (
            "a blank remedy",
            Suggest {
                remedy: Some("  ".to_owned()),
                ..Suggest::default()
            },
        ),
        (
            "another root cause",
            Suggest {
                remedy: Some("regenerate it".to_owned()),
                root_cause: Some("something else broke".to_owned()),
                ..Suggest::default()
            },
        ),
        (
            "another audience",
            Suggest {
                remedy: Some("regenerate it".to_owned()),
                audience: Some("another-agent".to_owned()),
                ..Suggest::default()
            },
        ),
    ];
    for (name, suggestion) in bad {
        // Two candidates in one answer: the refused suggestion costs its own verdict only.
        let fixture = PassFixture::standalone();
        fixture.make_candidate(LOCKFILE).await;
        fixture.make_candidate(CACHE_KEY).await;
        tick().await;
        let script = Script::approving();
        let fake = FakeDelegate::start(&script);
        fake.suggest(fixture.id(LOCKFILE).as_str(), suggestion);
        let pass = build(&fixture, &fake.url(), TOKEN, SECS, scrubbing_settings());

        let report = pass
            .run(&fixture.input())
            .await
            .unwrap_or_else(|e| panic!("{name}: a refused suggestion must not fail the pass: {e}"));
        assert_eq!(
            report.rejected,
            [(fixture.id(LOCKFILE), "suggestion_refused".to_owned())],
            "{name}"
        );
        assert_eq!(
            report.promoted,
            [fixture.id(CACHE_KEY)],
            "{name}: the other verdict stands"
        );
        assert_eq!(
            fixture.lessons().await,
            [CACHE_KEY],
            "{name}: nothing of the refused one"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_suggestion_leaves_the_candidate_judged_again() {
    let (fixture, script) = one_candidate().await;
    let fake = FakeDelegate::start(&script);
    fake.suggest(
        fixture.id(LOCKFILE).as_str(),
        Suggest {
            root_cause: Some("something else".to_owned()),
            remedy: Some("fix it".to_owned()),
            ..Suggest::default()
        },
    );
    let pass = build(&fixture, &fake.url(), TOKEN, SECS, scrubbing_settings());
    pass.run(&fixture.input()).await.expect("the first pass");
    assert!(fixture.lessons().await.is_empty());
    tick().await;
    fake.suggest(
        fixture.id(LOCKFILE).as_str(),
        Suggest {
            remedy: Some("regenerate the lockfile and commit it".to_owned()),
            ..Suggest::default()
        },
    );
    pass.run(&fixture.input()).await.expect("the next pass");
    assert_eq!(fixture.lessons().await, [LOCKFILE]);
    assert_eq!(script.asked().len(), 2, "asked again");
}
