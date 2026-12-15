//! The access check: a person who may push to one repository and not another gets the first and is
//! refused the second; every doubt is a refusal; and the token never reaches a log or a `Debug`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::io::Write;
use std::sync::{Arc, Mutex};

use adam_error::{Classify as _, ErrorClass};
use adam_person::testkit::{
    ManualClock, Minter, StaticKeys, StaticLeases, StaticRepos, claims, ticket,
};
use adam_person::{
    AccessRefusal, LeaseError, Need, PersonAccess, PersonGate, PersonMode, Presented,
    RepoAccessError,
};

const SUB: &str = "eS0NJsWmblsDIjjX9E61HizRvt6CSp6neMmNVf7ZraQ";
const THR: &str = "4fbcd5b6-5c1e-4d57-9b1e-0a6f4a9d2c11";
const IAT: i64 = 1_800_000_000;
/// Made up, and recognisable in any output.
const TOKEN: &str = "ghu_SENTINEL_person_token_do_not_log";
const ASSERTION: &str = "SENTINEL.assertion.do-not-log";

struct Rig {
    access: PersonAccess,
    leases: Arc<StaticLeases>,
    repos: Arc<StaticRepos>,
    clock: Arc<ManualClock>,
}

fn rig() -> Rig {
    let clock = ManualClock::at(IAT + 10);
    let leases = Arc::new(StaticLeases::new(TOKEN, 600, clock.clone()));
    let repos = Arc::new(StaticRepos::new(TOKEN));
    repos.list("acme", "alpha", true, true);
    repos.list("acme", "beta", true, false);
    let access = PersonAccess::with_clock(leases.clone(), repos.clone(), clock.clone());
    access.hold(ticket(SUB, THR, IAT + 300, ASSERTION));
    Rig {
        access,
        leases,
        repos,
        clock,
    }
}

#[tokio::test]
async fn a_person_who_can_push_to_a_but_not_b_gets_a_and_is_refused_b() {
    let rig = rig();
    rig.access
        .check(SUB, "acme", "alpha", Need::Write)
        .await
        .unwrap();
    rig.access
        .check(SUB, "acme", "beta", Need::Read)
        .await
        .unwrap();
    assert_eq!(
        rig.access.check(SUB, "acme", "beta", Need::Write).await,
        Err(AccessRefusal::NotAllowed(Need::Write))
    );
    // A repository the person cannot see is the same refusal.
    assert_eq!(
        rig.access.check(SUB, "acme", "secret", Need::Read).await,
        Err(AccessRefusal::NotAllowed(Need::Read))
    );
}

#[tokio::test]
async fn the_lease_is_redeemed_once_for_the_job_and_for_the_thread_of_the_assertion() {
    let rig = rig();
    for _ in 0..3 {
        rig.access
            .check(SUB, "acme", "alpha", Need::Read)
            .await
            .unwrap();
    }
    assert_eq!(
        rig.leases.asked(),
        vec![(THR.to_owned(), ASSERTION.to_owned())]
    );
}

#[tokio::test]
async fn a_lease_that_is_nearly_over_is_asked_for_again_while_the_assertion_lasts() {
    let rig = rig();
    rig.access.hold(ticket(SUB, THR, IAT + 3000, ASSERTION));
    rig.access
        .check(SUB, "acme", "alpha", Need::Read)
        .await
        .unwrap();
    rig.clock.advance(580); // 20 seconds of the 600 are left: inside the renewal margin
    rig.access
        .check(SUB, "acme", "alpha", Need::Read)
        .await
        .unwrap();
    assert_eq!(rig.leases.asked().len(), 2);
}

#[tokio::test]
async fn an_assertion_that_has_ended_cannot_lease_again() {
    let rig = rig();
    rig.access
        .check(SUB, "acme", "alpha", Need::Read)
        .await
        .unwrap();
    rig.clock.advance(400); // past the assertion's `exp` (IAT + 300), inside the lease
    assert_eq!(
        rig.access.check(SUB, "acme", "alpha", Need::Read).await,
        Err(AccessRefusal::NoAssertion)
    );
}

#[tokio::test]
async fn a_new_message_replaces_the_assertion_and_forgets_the_lease() {
    let rig = rig();
    rig.access
        .check(SUB, "acme", "alpha", Need::Read)
        .await
        .unwrap();
    rig.access
        .hold(ticket(SUB, "other-thread", IAT + 600, "second.assertion"));
    rig.access
        .check(SUB, "acme", "alpha", Need::Read)
        .await
        .unwrap();
    assert_eq!(rig.leases.asked().len(), 2);
    assert_eq!(rig.leases.asked()[1].0, "other-thread");
}

#[tokio::test]
async fn a_person_that_is_not_held_is_refused_and_nothing_is_asked() {
    let rig = rig();
    let refused = rig
        .access
        .check("someone-else", "acme", "alpha", Need::Read)
        .await;
    assert_eq!(refused, Err(AccessRefusal::NoAssertion));
    assert!(rig.leases.asked().is_empty());
    assert!(rig.repos.asked().is_empty());
}

#[tokio::test]
async fn every_refused_lease_is_a_refusal_and_github_is_never_asked() {
    for (error, class) in [
        (LeaseError::Refused, ErrorClass::Unauthenticated),
        (LeaseError::JobOver, ErrorClass::Rejected),
        (LeaseError::NotLinked, ErrorClass::NotFound),
        (LeaseError::NeedsRelink, ErrorClass::Rejected),
        (LeaseError::Unavailable, ErrorClass::Transient),
    ] {
        let rig = rig();
        rig.leases.refuse_with(Some(error));
        let refused = rig
            .access
            .check(SUB, "acme", "alpha", Need::Read)
            .await
            .unwrap_err();
        assert_eq!(refused, AccessRefusal::Lease(error));
        assert_eq!(refused.class(), class);
        assert!(rig.repos.asked().is_empty(), "{error:?}: GitHub was asked");
    }
}

#[tokio::test]
async fn a_github_that_is_stopped_means_refuse() {
    let rig = rig();
    rig.repos.set_down(true);
    let refused = rig
        .access
        .check(SUB, "acme", "alpha", Need::Write)
        .await
        .unwrap_err();
    assert_eq!(refused, AccessRefusal::Host(RepoAccessError::Unreachable));
    assert_eq!(refused.class(), ErrorClass::Transient);
    rig.repos.set_down(false);
    rig.access
        .check(SUB, "acme", "alpha", Need::Write)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_token_github_rejects_is_forgotten_and_leased_again() {
    let clock = ManualClock::at(IAT + 10);
    let leases = Arc::new(StaticLeases::new(TOKEN, 600, clock.clone()));
    // The host knows another token: this one is "revoked".
    let repos = Arc::new(StaticRepos::new("another-token"));
    let access = PersonAccess::with_clock(leases.clone(), repos, clock);
    access.hold(ticket(SUB, THR, IAT + 300, ASSERTION));
    for _ in 0..2 {
        assert_eq!(
            access.check(SUB, "acme", "alpha", Need::Read).await,
            Err(AccessRefusal::Host(RepoAccessError::TokenRejected))
        );
    }
    assert_eq!(leases.asked().len(), 2, "the lease was not reused");
}

#[tokio::test]
async fn nothing_is_refused_for_a_reason_that_names_a_secret() {
    let rig = rig();
    rig.repos.set_down(true);
    let mut said = vec![format!("{rig:?}", rig = rig.access)];
    for refusal in [
        rig.access
            .check(SUB, "acme", "alpha", Need::Read)
            .await
            .unwrap_err(),
        rig.access
            .check("x", "acme", "alpha", Need::Read)
            .await
            .unwrap_err(),
        AccessRefusal::Lease(LeaseError::Refused),
    ] {
        said.push(refusal.to_string());
        said.push(format!("{refusal:?}"));
    }
    let lease = adam_person::Lease::new(
        secrecy::SecretString::from(TOKEN.to_owned()),
        jiff::Timestamp::from_second(IAT).unwrap(),
    );
    said.push(format!("{lease:?}"));
    said.push(format!("{:?}", ticket(SUB, THR, IAT, ASSERTION)));
    for text in said {
        assert!(
            !text.contains("SENTINEL") && !text.contains(TOKEN),
            "{text}"
        );
    }
}

/// A writer that keeps what the `tracing` events of a test say.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Self;
    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test]
async fn the_token_and_the_assertion_never_reach_a_log() {
    let captured = Captured::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(captured.clone())
        .with_max_level(tracing::Level::TRACE)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    // The whole path, with a real assertion: the gate reads it, the access check leases and asks.
    let minter = Minter::new("k1", std::array::from_fn(|i| u8::try_from(i).unwrap()));
    let clock = ManualClock::at(IAT + 10);
    let gate = PersonGate::with_clock(
        PersonMode::Required,
        "https://orchestrator.example.test",
        "https://coder.example.test/.well-known/agent-card.json",
        Arc::new(StaticKeys::new(minter.key_set())),
        clock.clone(),
    );
    let assertion = minter.mint(&claims(
        "https://orchestrator.example.test",
        "https://coder.example.test/.well-known/agent-card.json",
        SUB,
        THR,
        "msg-1",
        IAT,
        300,
    ));
    let leases = Arc::new(StaticLeases::new(TOKEN, 600, clock.clone()));
    let repos = Arc::new(StaticRepos::new(TOKEN));
    repos.list("acme", "alpha", true, true);
    let access = PersonAccess::with_clock(leases.clone(), repos.clone(), clock.clone());
    let (person, held) = gate
        .read_with_ticket(Presented {
            activated: true,
            assertion: Some(&assertion),
            message_id: "msg-1",
            thread: Some(THR),
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(person.sub, SUB);
    access.hold(held);
    access
        .check(SUB, "acme", "alpha", Need::Write)
        .await
        .unwrap();
    let _ = access.check(SUB, "acme", "beta", Need::Write).await;
    repos.set_down(true);
    let _ = access.check(SUB, "acme", "alpha", Need::Write).await;
    leases.refuse_with(Some(LeaseError::Refused));
    let _ = access.check("nobody", "acme", "alpha", Need::Read).await;

    // The assertion reached the lease source: the sentinel is the real one.
    assert_eq!(leases.asked()[0].1, assertion);
    let log = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    for secret in [
        TOKEN,
        assertion.as_str(),
        assertion.split('.').nth(1).unwrap(),
    ] {
        assert!(!log.contains(secret), "a secret reached the log: {log}");
    }
}

#[tokio::test]
async fn a_flood_of_persons_is_bounded() {
    let rig = rig();
    for n in 0..(adam_person::MAX_HELD + 50) {
        rig.access
            .hold(ticket(&format!("p{n}"), THR, IAT + 300, ASSERTION));
    }
    // The first person is still held (the table was not emptied), the last ones were not taken.
    rig.access
        .check(SUB, "acme", "alpha", Need::Read)
        .await
        .unwrap();
    let last = format!("p{}", adam_person::MAX_HELD + 49);
    assert_eq!(
        rig.access.check(&last, "acme", "alpha", Need::Read).await,
        Err(AccessRefusal::NoAssertion)
    );
}
