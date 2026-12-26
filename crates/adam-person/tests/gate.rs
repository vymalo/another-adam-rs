//! The key cache and the gate: the modes, the message's own checks, and what an outage does.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_core::turn::KeySet;
use adam_person::testkit::{ManualClock, Minter, StaticKeys, claims};
use adam_person::{
    AssertionError, GithubLink, KEY_TTL, MIN_REFRESH, PersonGate, PersonMemory, PersonMode,
    Presented, Project, ProjectMemory, ProjectRole, Refusal, VerifiedPerson,
};

const ISS: &str = "https://orchestrator.example.test";
const AUD: &str = "https://coder.example.test/.well-known/agent-card.json";
const SUB: &str = "eS0NJsWmblsDIjjX9E61HizRvt6CSp6neMmNVf7ZraQ";
const THR: &str = "4fbcd5b6-5c1e-4d57-9b1e-0a6f4a9d2c11";
const IAT: i64 = 1_800_000_000;

fn minter() -> Minter {
    Minter::new("k1", std::array::from_fn(|i| u8::try_from(i).unwrap()))
}

struct Rig {
    gate: PersonGate,
    keys: Arc<StaticKeys>,
    clock: Arc<ManualClock>,
}

fn rig(mode: PersonMode) -> Rig {
    let keys = Arc::new(StaticKeys::new(minter().key_set()));
    let clock = ManualClock::at(IAT + 10);
    let gate = PersonGate::with_clock(mode, ISS, AUD, keys.clone(), clock.clone());
    Rig { gate, keys, clock }
}

fn token(jti: &str) -> String {
    minter().mint(&claims(ISS, AUD, SUB, THR, jti, IAT, 300))
}

fn sent<'a>(token: Option<&'a str>, message_id: &'a str) -> Presented<'a> {
    Presented {
        activated: true,
        assertion: token,
        message_id,
        thread: None,
    }
}

#[tokio::test]
async fn off_reads_nothing_and_fetches_nothing() {
    let rig = rig(PersonMode::Off);
    let t = token("m1");
    assert_eq!(rig.gate.read(sent(Some(&t), "m1")).await, Ok(None));
    assert_eq!(rig.gate.read(sent(Some("garbage"), "m1")).await, Ok(None));
    assert_eq!(rig.keys.fetches(), 0);
    assert!(!rig.gate.is_on());
}

#[tokio::test]
async fn a_valid_assertion_names_the_person_in_both_modes() {
    for mode in [PersonMode::Optional, PersonMode::Required] {
        let rig = rig(mode);
        let t = token("m1");
        let person = rig.gate.read(sent(Some(&t), "m1")).await.unwrap().unwrap();
        assert_eq!(person.sub, SUB);
        assert_eq!(person.github, None);
        assert_eq!(person.facts(), serde_json::json!({ "sub": SUB }));
    }
}

#[tokio::test]
async fn no_assertion_is_no_person_when_optional_and_a_refusal_when_required() {
    let optional = rig(PersonMode::Optional);
    assert_eq!(optional.gate.read(sent(None, "m1")).await, Ok(None));
    assert_eq!(optional.gate.read(sent(Some(""), "m1")).await, Ok(None));
    let required = rig(PersonMode::Required);
    assert_eq!(
        required.gate.read(sent(None, "m1")).await,
        Err(Refusal::Missing)
    );
    assert_eq!(
        required.gate.read(sent(Some(""), "m1")).await,
        Err(Refusal::Missing)
    );
}

#[tokio::test]
async fn an_assertion_in_a_request_that_did_not_activate_the_extension_is_not_read() {
    let t = token("m1");
    let not_activated = Presented {
        activated: false,
        ..sent(Some(&t), "m1")
    };
    assert_eq!(
        rig(PersonMode::Optional).gate.read(not_activated).await,
        Ok(None)
    );
    // The mode `required` cannot be walked around by leaving the header out.
    assert_eq!(
        rig(PersonMode::Required).gate.read(not_activated).await,
        Err(Refusal::Missing)
    );
}

#[tokio::test]
async fn a_bad_assertion_is_refused_in_every_mode_that_reads() {
    for mode in [PersonMode::Optional, PersonMode::Required] {
        let rig = rig(mode);
        let mut forged = token("m1");
        forged.pop();
        forged.push('A');
        let result = rig.gate.read(sent(Some(&forged), "m1")).await;
        assert!(
            matches!(result, Err(Refusal::Unauthenticated(_))),
            "{mode:?}: {result:?}"
        );
        let result = rig.gate.read(sent(Some("not.a.token"), "m1")).await;
        assert!(matches!(result, Err(Refusal::Unauthenticated(_))));
        // The wrong audience: another agent's assertion is refused here.
        let other = minter().mint(&claims(
            ISS,
            "https://x.example.test/c",
            SUB,
            THR,
            "m1",
            IAT,
            300,
        ));
        assert_eq!(
            rig.gate.read(sent(Some(&other), "m1")).await,
            Err(Refusal::Unauthenticated(AssertionError::Audience))
        );
    }
}

#[tokio::test]
async fn an_expired_assertion_is_refused_and_a_late_clock_does_not_help_it() {
    let rig = rig(PersonMode::Required);
    let t = token("m1");
    assert!(rig.gate.read(sent(Some(&t), "m1")).await.unwrap().is_some());
    rig.clock.advance(300 + 30);
    assert_eq!(
        rig.gate.read(sent(Some(&t), "m1")).await,
        Err(Refusal::Unauthenticated(AssertionError::Expired))
    );
}

#[tokio::test]
async fn the_assertion_belongs_to_one_message_and_one_thread() {
    let rig = rig(PersonMode::Required);
    let t = token("m1");
    // jti is the message id.
    assert_eq!(
        rig.gate.read(sent(Some(&t), "m2")).await,
        Err(Refusal::NotThisMessage)
    );
    // thr is the grant's thread, when the message carries a grant.
    let other_thread = Presented {
        thread: Some("11111111-1111-4111-8111-111111111111"),
        ..sent(Some(&t), "m1")
    };
    assert_eq!(
        rig.gate.read(other_thread).await,
        Err(Refusal::NotThisMessage)
    );
    let same_thread = Presented {
        thread: Some(THR),
        ..sent(Some(&t), "m1")
    };
    assert!(rig.gate.read(same_thread).await.unwrap().is_some());
}

#[tokio::test]
async fn keys_that_cannot_be_had_fail_closed_and_a_later_try_works() {
    let rig = rig(PersonMode::Required);
    rig.keys.set_down(true);
    let t = token("m1");
    assert_eq!(
        rig.gate.read(sent(Some(&t), "m1")).await,
        Err(Refusal::KeysUnavailable)
    );
    // Not asked again inside the bound, even when the source is back.
    rig.keys.set_down(false);
    assert_eq!(
        rig.gate.read(sent(Some(&t), "m1")).await,
        Err(Refusal::KeysUnavailable)
    );
    assert_eq!(rig.keys.fetches(), 1);
    rig.clock
        .advance(i64::try_from(MIN_REFRESH.as_secs()).unwrap());
    assert!(rig.gate.read(sent(Some(&t), "m1")).await.unwrap().is_some());
    assert_eq!(rig.keys.fetches(), 2);
}

#[tokio::test]
async fn the_keys_are_kept_for_the_ttl_and_not_longer_even_when_the_source_is_down() {
    let rig = rig(PersonMode::Required);
    let t = token("m1");
    assert!(rig.gate.read(sent(Some(&t), "m1")).await.unwrap().is_some());
    assert!(rig.gate.read(sent(Some(&t), "m1")).await.unwrap().is_some());
    assert_eq!(rig.keys.fetches(), 1, "the second message used the cache");
    // Past the TTL the source is asked again; down, the old set is not trusted any more. The
    // assertion is made to still be valid by a long lifetime.
    let long = minter().mint(&claims(ISS, AUD, SUB, THR, "m2", IAT, 3600));
    rig.clock.advance(i64::try_from(KEY_TTL.as_secs()).unwrap());
    rig.keys.set_down(true);
    assert_eq!(
        rig.gate.read(sent(Some(&long), "m2")).await,
        Err(Refusal::KeysUnavailable)
    );
    rig.keys.set_down(false);
    rig.clock
        .advance(i64::try_from(MIN_REFRESH.as_secs()).unwrap());
    assert!(
        rig.gate
            .read(sent(Some(&long), "m2"))
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn a_new_key_is_fetched_once_and_an_unknown_one_cannot_make_the_agent_hammer() {
    let rig = rig(PersonMode::Required);
    let t = token("m1");
    assert!(rig.gate.read(sent(Some(&t), "m1")).await.unwrap().is_some());
    // The orchestrator rotates: a second key is published and signs.
    let second = Minter::new("k2", std::array::from_fn(|i| 32 + u8::try_from(i).unwrap()));
    let mut both = KeySet::new();
    minter().add_to(&mut both);
    second.add_to(&mut both);
    rig.keys.publish(both);
    let new = second.mint(&claims(ISS, AUD, SUB, THR, "m3", IAT, 300));
    // Inside the bound the unknown key is refused without a fetch...
    assert_eq!(
        rig.gate.read(sent(Some(&new), "m3")).await,
        Err(Refusal::Unauthenticated(AssertionError::UnknownKey))
    );
    assert_eq!(rig.keys.fetches(), 1);
    // ...and after it, one fetch brings it in.
    rig.clock
        .advance(i64::try_from(MIN_REFRESH.as_secs()).unwrap());
    assert!(
        rig.gate
            .read(sent(Some(&new), "m3"))
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(rig.keys.fetches(), 2);
    // A key nobody published, tried again and again, costs one fetch in each window.
    let ghost = Minter::new("k9", [9; 32]).mint(&claims(ISS, AUD, SUB, THR, "m4", IAT, 300));
    for _ in 0..20 {
        assert!(rig.gate.read(sent(Some(&ghost), "m4")).await.is_err());
    }
    assert!(rig.keys.fetches() <= 3);
}

#[test]
fn the_facts_round_trip_and_hold_no_more_than_the_assertion_said() {
    let person = VerifiedPerson {
        sub: SUB.to_owned(),
        github: Some(GithubLink::Linked {
            id: 583_231,
            login: "octocat".into(),
        }),
        project: None,
        memory: None,
    };
    let facts = person.facts();
    assert_eq!(
        facts,
        serde_json::json!({"sub": SUB, "links": {"github": {"state": "linked", "id": 583231, "login": "octocat"}}})
    );
    assert_eq!(VerifiedPerson::from_facts(&facts), Some(person));
    let relink = VerifiedPerson {
        sub: SUB.to_owned(),
        github: Some(GithubLink::NeedsRelink),
        project: None,
        memory: None,
    };
    assert_eq!(VerifiedPerson::from_facts(&relink.facts()), Some(relink));
    assert_eq!(VerifiedPerson::from_facts(&serde_json::json!({})), None);
    assert_eq!(
        VerifiedPerson::from_facts(
            &serde_json::json!({"sub": SUB, "links": {"github": {"state": "x"}}})
        ),
        None
    );
}

#[test]
fn the_debug_of_a_person_names_no_pseudonym_and_no_account() {
    let person = VerifiedPerson {
        sub: SUB.to_owned(),
        github: Some(GithubLink::Linked {
            id: 583_231,
            login: "octocat".into(),
        }),
        project: None,
        memory: None,
    };
    let text = format!("{person:?}");
    assert!(!text.contains(SUB) && !text.contains("octocat") && !text.contains("583231"));
}

#[test]
fn the_project_is_a_fact_and_work_that_starts_later_keeps_it_without_its_memory() {
    let project = Project {
        id: "p-1".to_owned(),
        role: ProjectRole::Member,
        memory: Some(ProjectMemory::Write),
    };
    let person = VerifiedPerson {
        sub: SUB.to_owned(),
        github: None,
        project: Some(project),
        memory: None,
    };
    let facts = person.facts();
    assert_eq!(
        facts,
        serde_json::json!({"sub": SUB, "project": {"id": "p-1", "role": "member", "memory": "write"}})
    );
    assert_eq!(VerifiedPerson::from_facts(&facts), Some(person.clone()));
    assert_eq!(
        person.for_later().facts()["project"],
        serde_json::json!({"id": "p-1", "role": "member"})
    );
    // A project nobody can read is no person at all, never a person outside a project.
    let unreadable = serde_json::json!({"sub": SUB, "project": {"id": "p-1", "role": "guest"}});
    assert_eq!(VerifiedPerson::from_facts(&unreadable), None);
}

#[test]
fn what_a_run_may_do_with_the_persons_memory_is_a_fact_and_work_that_starts_later_only_reads() {
    let person = |memory| VerifiedPerson {
        sub: SUB.to_owned(),
        github: None,
        project: None,
        memory,
    };
    for (right, word, later) in [
        (PersonMemory::Write, "write", "read"),
        (PersonMemory::Read, "read", "read"),
        (PersonMemory::None, "none", "none"),
    ] {
        let person = person(Some(right));
        let facts = person.facts();
        assert_eq!(facts, serde_json::json!({"sub": SUB, "memory": word}));
        assert_eq!(VerifiedPerson::from_facts(&facts), Some(person.clone()));
        assert_eq!(person.for_later().facts()["memory"], later);
    }
    assert_eq!(person(None).for_later(), person(None));
    // A word nobody knows is no person, never one whose agent may learn.
    let unreadable = serde_json::json!({"sub": SUB, "memory": "all"});
    assert_eq!(VerifiedPerson::from_facts(&unreadable), None);
}
