//! `verify`: the contract's known-answer vectors and every refusal.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_core::turn::KeySet;
use adam_person::testkit::{Minter, claims};
use adam_person::{
    AssertionError, Claims, Expect, GithubLink, PersonMemory, Project, ProjectMemory, ProjectRole,
    SKEW_SECS, verify,
};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

const ISS: &str = "https://orchestrator.example.test";
const AUD: &str = "https://coder.example.test/.well-known/agent-card.json";
const SUB: &str = "eS0NJsWmblsDIjjX9E61HizRvt6CSp6neMmNVf7ZraQ";
const THR: &str = "4fbcd5b6-5c1e-4d57-9b1e-0a6f4a9d2c11";
const IAT: i64 = 1_800_000_000;

// The orchestrator's vectors (`docs/api/person-v1.md` of vymalo/another-agentic-system, "Known-answer
// vectors"): the keys are made up for the tests.
const JWKS: &str = r#"{"keys":[{"kty":"OKP","crv":"Ed25519","x":"A6EHv_POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg","kid":"k1","alg":"EdDSA","use":"sig"},{"kty":"OKP","crv":"Ed25519","x":"Kay64UG8yvCyLhqU000LxzYeUm0L_hLIl5S8kyKWbdc","kid":"k0","alg":"EdDSA","use":"sig"}]}"#;
const MAIN: &str = "eyJhbGciOiJFZERTQSIsInR5cCI6InBlcnNvbitqd3QiLCJraWQiOiJrMSJ9.eyJpc3MiOiJodHRwczovL29yY2hlc3RyYXRvci5leGFtcGxlLnRlc3QiLCJhdWQiOiJodHRwczovL2NvZGVyLmV4YW1wbGUudGVzdC8ud2VsbC1rbm93bi9hZ2VudC1jYXJkLmpzb24iLCJzdWIiOiJlUzBOSnNXbWJsc0RJampYOUU2MUhpelJ2dDZDU3A2bmVNbU5WZjdacmFRIiwidGhyIjoiNGZiY2Q1YjYtNWMxZS00ZDU3LTliMWUtMGE2ZjRhOWQyYzExIiwiam9iIjozLCJjYWxsZXIiOiJtYWluIiwiZGVwdGgiOjAsImp0aSI6Im1zZy0wMDAxIiwiaWF0IjoxODAwMDAwMDAwLCJleHAiOjE4MDAwMDAzMDB9.gJrS7wfgsJk1KCYOgywN-zmLeYDEzNTx0kYk1UXWzIXfYoCZ0ELNoL7aqBXxfRUQLwOnWySGhfADPFSe46Z0Dg";
const ASKED: &str = "eyJhbGciOiJFZERTQSIsInR5cCI6InBlcnNvbitqd3QiLCJraWQiOiJrMSJ9.eyJpc3MiOiJodHRwczovL29yY2hlc3RyYXRvci5leGFtcGxlLnRlc3QiLCJhdWQiOiJodHRwczovL2NvZGVyLmV4YW1wbGUudGVzdC8ud2VsbC1rbm93bi9hZ2VudC1jYXJkLmpzb24iLCJzdWIiOiJlUzBOSnNXbWJsc0RJampYOUU2MUhpelJ2dDZDU3A2bmVNbU5WZjdacmFRIiwidGhyIjoiNGZiY2Q1YjYtNWMxZS00ZDU3LTliMWUtMGE2ZjRhOWQyYzExIiwiam9iIjozLCJjYWxsZXIiOiJhc2s6MiIsImRlcHRoIjoxLCJqdGkiOiJtc2ctMDAwMiIsImlhdCI6MTgwMDAwMDAwMCwiZXhwIjoxODAwMDAwMzAwLCJsaW5rcyI6eyJnaXRodWIiOnsic3RhdGUiOiJsaW5rZWQiLCJpZCI6NTgzMjMxLCJsb2dpbiI6Im9jdG9jYXQifX19.hqq0C0ATPLChQQaBd3u2GCbkF7QKiC1b_ByEmzmbihpzm9ZkPRSOo4jI2AYRqiKWGVP9sRwrwd_slEVzHI5BCw";
const IN_PROJECT: &str = "eyJhbGciOiJFZERTQSIsInR5cCI6InBlcnNvbitqd3QiLCJraWQiOiJrMSJ9.eyJpc3MiOiJodHRwczovL29yY2hlc3RyYXRvci5leGFtcGxlLnRlc3QiLCJhdWQiOiJodHRwczovL2NvZGVyLmV4YW1wbGUudGVzdC8ud2VsbC1rbm93bi9hZ2VudC1jYXJkLmpzb24iLCJzdWIiOiJlUzBOSnNXbWJsc0RJampYOUU2MUhpelJ2dDZDU3A2bmVNbU5WZjdacmFRIiwidGhyIjoiNGZiY2Q1YjYtNWMxZS00ZDU3LTliMWUtMGE2ZjRhOWQyYzExIiwiam9iIjozLCJjYWxsZXIiOiJtYWluIiwiZGVwdGgiOjAsImp0aSI6Im1zZy0wMDA0IiwiaWF0IjoxODAwMDAwMDAwLCJleHAiOjE4MDAwMDAzMDAsInByb2plY3QiOnsiaWQiOiIwYjhmMWM1Mi02ZDBlLTRiN2EtOWY0My0yYzVkN2U4YTliMTAiLCJyb2xlIjoibWVtYmVyIiwibWVtb3J5Ijoid3JpdGUifX0.Nq5t3oAm0-jR9ZJqgwvkqcHXmN8MSl_QDlzqEDPpqEYL6wX3LMM0V4QxtM4SZGszW-5CHljPoFJUTF1NbSlDCw";

fn at(second: i64) -> Timestamp {
    Timestamp::from_second(second).unwrap()
}

fn expect() -> Expect<'static> {
    Expect {
        issuer: ISS,
        audience: AUD,
    }
}

fn seed(from: u8) -> [u8; 32] {
    std::array::from_fn(|i| from + u8::try_from(i).unwrap())
}

fn minter() -> Minter {
    Minter::new("k1", seed(0))
}

fn fine() -> Claims {
    claims(ISS, AUD, SUB, THR, "msg-0001", IAT, 300)
}

#[test]
fn the_orchestrators_vectors_verify() {
    let keys = KeySet::from_jwks_slice(JWKS.as_bytes()).unwrap();
    let main = verify(&keys, MAIN, expect(), at(IAT + 100)).unwrap();
    assert_eq!(main.sub, SUB);
    assert_eq!(main.caller, "main");
    assert_eq!(main.jti, "msg-0001");
    assert_eq!(main.links, None);
    let asked = verify(&keys, ASKED, expect(), at(IAT + 100)).unwrap();
    assert_eq!(asked.caller, "ask:2");
    assert_eq!(asked.depth, 1);
    assert_eq!(
        asked.links.unwrap().github,
        GithubLink::Linked {
            id: 583_231,
            login: "octocat".into()
        }
    );
}

#[test]
fn our_minter_writes_the_orchestrators_bytes() {
    let mut main = fine();
    main.job = 3;
    assert_eq!(minter().mint(&main), MAIN);
    main.jti = "msg-0004".into();
    main.project = Some(Project {
        id: "0b8f1c52-6d0e-4b7a-9f43-2c5d7e8a9b10".into(),
        role: ProjectRole::Member,
        memory: Some(ProjectMemory::Write),
    });
    assert_eq!(minter().mint(&main), IN_PROJECT);
    let keys = KeySet::from_jwks_slice(JWKS.as_bytes()).unwrap();
    let read = verify(&keys, IN_PROJECT, expect(), at(IAT + 100)).unwrap();
    assert_eq!(read, main);
}

#[test]
fn the_project_is_read_whole_or_the_assertion_is_refused() {
    let keys = minter().key_set();
    let read = |project: Project| {
        let token = minter().mint(&Claims {
            project: Some(project),
            ..fine()
        });
        verify(&keys, &token, expect(), at(IAT + 100)).map(|claims| claims.project)
    };
    let project = |id: &str, memory| Project {
        id: id.to_owned(),
        role: ProjectRole::Manager,
        memory,
    };
    for memory in [None, Some(ProjectMemory::Read), Some(ProjectMemory::Write)] {
        let sent = project("0c5c2f0e-6f0b-4a51-8b2f-0d3c1b7a9e11", memory);
        assert_eq!(read(sent.clone()), Ok(Some(sent)));
    }
    for id in ["", " ", &"x".repeat(65)] {
        assert_eq!(read(project(id, None)), Err(AssertionError::Claims));
    }
    let wire = |text: serde_json::Value| serde_json::from_value::<Project>(text).is_ok();
    assert!(wire(serde_json::json!({"id": "p", "role": "owner"})));
    for bad in [
        serde_json::json!({"id": "p"}),
        serde_json::json!({"id": "p", "role": "guest"}),
        serde_json::json!({"id": "p", "role": "owner", "memory": "all"}),
        serde_json::json!({"id": "p", "role": "owner", "name": "a name"}),
    ] {
        assert!(!wire(bad.clone()), "{bad}");
    }
}

#[test]
fn the_right_to_the_persons_memory_is_one_of_three_and_never_beside_a_project() {
    let keys = minter().key_set();
    let read = |memory, project| {
        let token = minter().mint(&Claims {
            memory: Some(memory),
            project,
            ..fine()
        });
        verify(&keys, &token, expect(), at(IAT + 100)).map(|claims| claims.memory)
    };
    for memory in [PersonMemory::Write, PersonMemory::Read, PersonMemory::None] {
        assert_eq!(read(memory, None), Ok(Some(memory)));
        let project = Project {
            id: "p-1".to_owned(),
            role: ProjectRole::Owner,
            memory: None,
        };
        assert_eq!(read(memory, Some(project)), Err(AssertionError::Claims));
    }
    assert!(serde_json::from_value::<PersonMemory>(serde_json::json!("all")).is_err());
}

#[test]
fn every_refusal_names_its_check() {
    let keys = minter().key_set();
    let now = at(IAT + 100);
    let run = |token: &str| verify(&keys, token, expect(), now);
    let good = minter().mint(&fine());
    assert!(run(&good).is_ok());

    // A one-character change of the claims, or of the signature.
    let mut parts: Vec<String> = good.split('.').map(str::to_owned).collect();
    let mut claims_text = parts[1].clone().into_bytes();
    claims_text[10] = if claims_text[10] == b'A' { b'B' } else { b'A' };
    parts[1] = String::from_utf8(claims_text).unwrap();
    assert_eq!(run(&parts.join(".")), Err(AssertionError::Signature));
    // Another key, same kid.
    let other = Minter::new("k1", seed(32)).mint(&fine());
    assert_eq!(run(&other), Err(AssertionError::Signature));
    // A kid nobody published.
    let unknown = Minter::new("k9", seed(0)).mint(&fine());
    assert_eq!(run(&unknown), Err(AssertionError::UnknownKey));

    let mut wrong = fine();
    wrong.iss = "https://elsewhere.example.test".into();
    assert_eq!(run(&minter().mint(&wrong)), Err(AssertionError::Issuer));
    let mut wrong = fine();
    wrong.aud = "https://other.example.test/.well-known/agent-card.json".into();
    assert_eq!(run(&minter().mint(&wrong)), Err(AssertionError::Audience));
    // Neither a prefix nor a trailing slash is the issuer.
    let mut wrong = fine();
    wrong.iss = format!("{ISS}/");
    assert_eq!(run(&minter().mint(&wrong)), Err(AssertionError::Issuer));

    // The time: 29 seconds past `exp` is read, 30 is not; `iat` 30 seconds ahead is read, 31 is not.
    let token = minter().mint(&fine());
    let exp = IAT + 300;
    assert!(verify(&keys, &token, expect(), at(exp + SKEW_SECS - 1)).is_ok());
    assert_eq!(
        verify(&keys, &token, expect(), at(exp + SKEW_SECS)),
        Err(AssertionError::Expired)
    );
    assert!(verify(&keys, &token, expect(), at(IAT - SKEW_SECS)).is_ok());
    assert_eq!(
        verify(&keys, &token, expect(), at(IAT - SKEW_SECS - 1)),
        Err(AssertionError::NotYetValid)
    );
}

#[test]
fn the_header_is_fixed_whatever_key_it_names() {
    let keys = minter().key_set();
    let now = at(IAT + 100);
    let body = serde_json::to_vec(&fine()).unwrap();
    for header in [
        r#"{"alg":"none","typ":"person+jwt","kid":"k1"}"#,
        r#"{"alg":"HS256","typ":"person+jwt","kid":"k1"}"#,
        r#"{"alg":"ES256","typ":"person+jwt","kid":"k1"}"#,
        r#"{"alg":"EdDSA","typ":"JWT","kid":"k1"}"#,
        r#"{"alg":"EdDSA","typ":"thread-tools+jwt","kid":"k1"}"#,
        r#"{"alg":"EdDSA","typ":"person+jwt"}"#,
        r#"{"alg":"EdDSA","typ":"person+jwt","kid":"k1","jku":"https://evil.example"}"#,
        r"[]",
    ] {
        let token = minter().sign_parts(header.as_bytes(), &body);
        assert_eq!(
            verify(&keys, &token, expect(), now),
            Err(AssertionError::Header),
            "{header}"
        );
    }
    // `none` with an empty signature, and a token the public key was used to sign as an HMAC key.
    let none = format!(
        "{}.{}.",
        URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"person+jwt","kid":"k1"}"#),
        URL_SAFE_NO_PAD.encode(&body)
    );
    assert_eq!(
        verify(&keys, &none, expect(), now),
        Err(AssertionError::Header)
    );
}

#[test]
fn a_token_that_is_not_one_is_malformed() {
    let keys = minter().key_set();
    let now = at(IAT + 100);
    let good = minter().mint(&fine());
    for token in [
        String::new(),
        "a.b".to_owned(),
        format!("{good}.x"),
        "a.b.c".to_owned(),
        format!("{good}="),
        format!("{}{good}", " "),
        "x".repeat(adam_person::MAX_ASSERTION_BYTES + 1),
    ] {
        assert_eq!(
            verify(&keys, &token, expect(), now),
            Err(AssertionError::Malformed),
            "{}",
            token.len()
        );
    }
}

#[test]
fn claims_that_break_the_contract_are_refused_even_when_signed() {
    let keys = minter().key_set();
    let now = at(IAT + 100);
    let mut cases: Vec<(&str, Claims)> = Vec::new();
    for (why, change) in [
        ("job 0", (|c: &mut Claims| c.job = 0) as fn(&mut Claims)),
        ("main with depth", |c| c.depth = 1),
        ("ask with depth 0", |c| c.caller = "ask:1".into()),
        ("ask 0", |c| {
            c.caller = "ask:0".into();
            c.depth = 1;
        }),
        ("another caller", |c| c.caller = "root".into()),
        ("empty sub", |c| c.sub = String::new()),
        ("empty jti", |c| c.jti = String::new()),
        ("empty thread", |c| c.thr = String::new()),
        ("exp before iat", |c| c.exp = c.iat - 1),
    ] {
        let mut c = fine();
        change(&mut c);
        cases.push((why, c));
    }
    for (why, c) in cases {
        assert_eq!(
            verify(&keys, &minter().mint(&c), expect(), now),
            Err(AssertionError::Claims),
            "{why}"
        );
    }
    // A member the contract does not have, and one missing.
    let mut value = serde_json::to_value(fine()).unwrap();
    value["admin"] = true.into();
    let token = minter().sign_parts(
        br#"{"alg":"EdDSA","typ":"person+jwt","kid":"k1"}"#,
        &serde_json::to_vec(&value).unwrap(),
    );
    assert_eq!(
        verify(&keys, &token, expect(), now),
        Err(AssertionError::Claims)
    );
    let mut value = serde_json::to_value(fine()).unwrap();
    value.as_object_mut().unwrap().remove("jti");
    let token = minter().sign_parts(
        br#"{"alg":"EdDSA","typ":"person+jwt","kid":"k1"}"#,
        &serde_json::to_vec(&value).unwrap(),
    );
    assert_eq!(
        verify(&keys, &token, expect(), now),
        Err(AssertionError::Claims)
    );
}

#[test]
fn a_revoked_key_verifies_nothing() {
    let mut keys = minter().key_set();
    keys.revoke(adam_core::turn::KeyId::new("k1").unwrap());
    assert_eq!(
        verify(&keys, &minter().mint(&fine()), expect(), at(IAT + 100)),
        Err(AssertionError::UnknownKey)
    );
}
