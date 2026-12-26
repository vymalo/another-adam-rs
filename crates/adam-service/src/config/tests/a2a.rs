//! Tests of the A2A settings and the signing key.

use super::*;

#[test]
fn nothing_of_a2a_is_on_by_default() {
    let config = parse(&full()).unwrap();
    assert!(config.a2a.push.is_none() && config.a2a.card_signing.is_none());
    // A role that does not serve A2A reads none of it, and is not stopped by a bad value.
    let mut vars = with_role("worker");
    vars.insert("A2A_PUSH_ALLOWED_URLS", "not a url at all");
    vars.insert("A2A_CARD_SIGNING_KEY_FILE", "/nonexistent");
    let config = parse(&vars).unwrap();
    assert!(config.a2a.push.is_none() && config.a2a.card_signing.is_none());
}

#[test]
fn schedules_are_off_unless_asked_for_and_their_limits_are_checked() {
    assert!(
        parse(&full()).unwrap().a2a.schedules.is_none(),
        "off by default"
    );
    let mut vars = full();
    vars.insert("A2A_SCHEDULES", "true");
    let on = parse(&vars).unwrap().a2a.schedules.unwrap();
    assert_eq!(on.limits, adam_schedule::OwnedLimits::default());
    vars.insert("A2A_SCHEDULES_MAX_PER_CALLER", "3");
    vars.insert("A2A_SCHEDULES_MIN_INTERVAL_SECS", "5");
    let tuned = parse(&vars).unwrap().a2a.schedules.unwrap();
    assert_eq!(tuned.limits.max_per_caller, 3);
    assert_eq!(tuned.limits.min_interval.as_secs(), 5);
    for (name, value) in [
        ("A2A_SCHEDULES_MAX_PER_CALLER", "0"),
        ("A2A_SCHEDULES_MIN_INTERVAL_SECS", "999999"),
        ("A2A_SCHEDULES_MAX_PROMPT_BYTES", "lots"),
    ] {
        let mut vars = full();
        vars.insert("A2A_SCHEDULES", "true");
        vars.insert(name, value);
        assert!(mentions(&problems_of(&vars), name), "{name}={value}");
    }
    let mut vars = full();
    vars.insert("A2A_SCHEDULES", "maybe");
    assert!(mentions(&problems_of(&vars), "A2A_SCHEDULES"));
}

/// The memory of a person is shown to that person alone, so a deployment that verifies nobody cannot
/// turn it on.
#[test]
fn the_memory_is_off_unless_asked_for_and_needs_verified_people() {
    assert!(!parse(&full()).unwrap().a2a.memory, "off by default");
    let mut vars = full();
    vars.insert("A2A_MEMORY", "true");
    assert!(mentions(
        &problems_of(&vars),
        "A2A_MEMORY needs PERSON_MODE"
    ));
    vars.insert("PERSON_MODE", "optional");
    vars.insert("PERSON_ISSUER", "https://orchestrator.example.test");
    vars.insert("PERSON_AUDIENCE", "https://agent.example.test");
    vars.insert("PERSON_JWKS_URL", "https://orchestrator.example.test/keys");
    assert!(parse(&vars).unwrap().a2a.memory);
}

#[test]
fn the_docs_and_the_bindings_are_off_unless_asked_for() {
    let config = parse(&full()).unwrap();
    assert!(
        !config.a2a.docs && !config.a2a.standard && !config.a2a.signed,
        "none by default"
    );
    // Any, both or none (ADR 0108, amended 2026-12-06): `signed` needs the VERIFY settings, so it is tried apart.
    for (value, standard) in [("", false), ("standard", true), (" standard ", true)] {
        let mut vars = full();
        vars.insert("A2A_BINDINGS", value);
        assert_eq!(
            parse(&vars).unwrap().a2a.standard,
            standard,
            "A2A_BINDINGS={value:?}"
        );
    }
    let mut vars = full();
    vars.insert("A2A_BINDINGS", "standard,standard");
    assert!(problems_of(&vars).iter().any(|p| p.contains("twice")));
    let mut vars = full();
    vars.insert("A2A_BINDINGS", "standard");
    vars.insert("A2A_DOCS", "true");
    assert!(parse(&vars).unwrap().a2a.docs);
    // The docs describe the standard bindings.
    let mut vars = full();
    vars.insert("A2A_DOCS", "true");
    assert!(
        problems_of(&vars)
            .iter()
            .any(|p| p.contains("needs `standard` in A2A_BINDINGS"))
    );
    let mut vars = full();
    vars.insert("A2A_DOCS", "maybe");
    assert!(mentions(&problems_of(&vars), "A2A_DOCS"));
    // A word that is no binding, and the variable this replaces, are refused by name.
    let mut vars = full();
    vars.insert("A2A_BINDINGS", "standard,rest");
    assert!(mentions(&problems_of(&vars), "A2A_BINDINGS"));
    let mut vars = full();
    vars.insert("A2A_STANDARD", "true");
    assert!(
        problems_of(&vars)
            .iter()
            .any(|p| p.contains("A2A_STANDARD is retired"))
    );
    // A role that serves no A2A reads none of it.
    let mut vars = with_role("worker");
    vars.insert("A2A_DOCS", "maybe");
    assert!(parse(&vars).is_ok());
}

#[test]
fn the_signed_binding_and_the_verify_settings_go_together() {
    let mut vars = full();
    vars.insert("A2A_BINDINGS", "signed");
    assert!(
        problems_of(&vars)
            .iter()
            .any(|p| p.contains("`signed`, which needs VERIFY_REDIS_URL")),
        "signed with no VERIFY settings"
    );
    let mut vars = full();
    vars.insert("VERIFY_REDIS_URL", "redis://localhost:6379");
    vars.insert(
        "VERIFY_IDP_KEY",
        "KGqrXh_xrtPcJ_3nBd_TIJ9WeHGZ_E2yK9yi6A5SKLc",
    );
    assert!(
        problems_of(&vars)
            .iter()
            .any(|p| p.contains("does not name `signed`")),
        "VERIFY settings with no signed"
    );
    vars.insert("A2A_BINDINGS", "signed,standard");
    let config = parse(&vars).unwrap();
    assert!(config.a2a.signed && config.a2a.standard);
    assert!(config.rpc.verify.is_some());
    vars.insert("A2A_BINDINGS", "signed");
    let config = parse(&vars).unwrap();
    assert!(config.a2a.signed && !config.a2a.standard);
}

#[test]
fn push_is_turned_on_by_an_allow_list_and_nothing_else() {
    let mut vars = full();
    vars.insert(
        "A2A_PUSH_ALLOWED_URLS",
        " https://hooks.example.com/a2a/ , *.partner.io,, ",
    );
    let push = parse(&vars).unwrap().a2a.push.expect("on");
    assert_eq!(
        push.allowed_urls,
        ["https://hooks.example.com/a2a/", "*.partner.io"]
    );
    assert!(!push.allow_private_addresses);
    assert_eq!(push.give_up_after.as_secs(), 3600);
    assert_eq!(push.request_timeout.as_secs(), 15);
    let policy = push.policy().unwrap();
    assert!(policy.is_enabled() && !policy.allows_private_addresses());
    assert!(policy.check("https://hooks.example.com/a2a/x").is_ok());
    assert!(policy.check("https://hooks.example.com/other").is_err());

    vars.insert("A2A_PUSH_ALLOW_PRIVATE", "true");
    vars.insert("A2A_PUSH_GIVE_UP_AFTER_SECS", "60");
    vars.insert("A2A_PUSH_REQUEST_TIMEOUT_SECS", "5");
    let push = parse(&vars).unwrap().a2a.push.unwrap();
    assert!(push.allow_private_addresses);
    assert_eq!(
        (push.give_up_after.as_secs(), push.request_timeout.as_secs()),
        (60, 5)
    );

    // Blank means off.
    let mut off = full();
    off.insert("A2A_PUSH_ALLOWED_URLS", "  ");
    assert!(parse(&off).unwrap().a2a.push.is_none());
}

#[test]
fn a_bad_push_setting_names_its_variable() {
    for (name, value) in [
        ("A2A_PUSH_ALLOWED_URLS", "ftp://hooks.example.com/"),
        ("A2A_PUSH_ALLOWED_URLS", "hooks.example.com/path"),
        ("A2A_PUSH_GIVE_UP_AFTER_SECS", "0"),
        ("A2A_PUSH_GIVE_UP_AFTER_SECS", "999999999"),
        ("A2A_PUSH_GIVE_UP_AFTER_SECS", "soon"),
        ("A2A_PUSH_REQUEST_TIMEOUT_SECS", "121"),
        ("A2A_PUSH_ALLOW_PRIVATE", "maybe"),
    ] {
        let mut vars = full();
        vars.insert("A2A_PUSH_ALLOWED_URLS", "hooks.example.com");
        vars.insert(name, value);
        assert!(mentions(&problems_of(&vars), name), "{name}={value}");
    }
}

#[test]
fn the_card_signing_key_is_read_checked_and_never_shown() {
    use std::io::Write as _;
    let dir = std::env::temp_dir().join(format!("adam-service-sign-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let good = dir.join("key.pem");
    std::fs::File::create(&good)
        .unwrap()
        .write_all(adam_a2a::generate_signing_key_pem(false).as_bytes())
        .unwrap();
    let bad = dir.join("bad.pem");
    std::fs::write(&bad, "not a key").unwrap();
    let (good, bad) = (
        good.to_str().unwrap().to_owned(),
        bad.to_str().unwrap().to_owned(),
    );
    let (good, bad): (&'static str, &'static str) = (
        Box::leak(good.into_boxed_str()),
        Box::leak(bad.into_boxed_str()),
    );

    let mut vars = full();
    vars.insert("A2A_CARD_SIGNING_KEY_FILE", good);
    vars.insert("A2A_CARD_SIGNING_KEY_ID", "key-1");
    vars.insert(
        "A2A_CARD_SIGNING_JKU",
        "https://agent.example.com/.well-known/jwks.json",
    );
    let config = parse(&vars).unwrap();
    let signing = config.a2a.card_signing.as_ref().expect("signing is on");
    assert_eq!(signing.signer.kid(), "key-1");
    assert_eq!(
        signing.signer.jku(),
        Some("https://agent.example.com/.well-known/jwks.json")
    );
    let shown = format!("{config:?}");
    assert!(
        !shown.contains("PRIVATE") && !shown.contains("MIG"),
        "{shown}"
    );

    // Without a kid, the thumbprint; a key that is not one, a missing file, and a kid or a
    // jku without a key are problems that name their variable and never the key.
    vars.remove("A2A_CARD_SIGNING_KEY_ID");
    vars.remove("A2A_CARD_SIGNING_JKU");
    assert!(
        !parse(&vars)
            .unwrap()
            .a2a
            .card_signing
            .unwrap()
            .signer
            .kid()
            .is_empty()
    );
    vars.insert("A2A_CARD_SIGNING_KEY_FILE", bad);
    let problems = problems_of(&vars);
    assert!(
        mentions(&problems, "A2A_CARD_SIGNING_KEY_FILE"),
        "{problems:?}"
    );
    assert!(!problems.join(" ").contains("not a key"));
    vars.insert("A2A_CARD_SIGNING_KEY_FILE", "/does/not/exist.pem");
    assert!(mentions(&problems_of(&vars), "A2A_CARD_SIGNING_KEY_FILE"));
    vars.remove("A2A_CARD_SIGNING_KEY_FILE");
    vars.insert("A2A_CARD_SIGNING_KEY_ID", "orphan");
    assert!(mentions(&problems_of(&vars), "A2A_CARD_SIGNING_KEY_ID"));
    vars.remove("A2A_CARD_SIGNING_KEY_ID");
    vars.insert("A2A_CARD_SIGNING_JKU", "https://x.example/jwks");
    assert!(mentions(&problems_of(&vars), "A2A_CARD_SIGNING_JKU"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn debug_output_hides_secrets() {
    let c = parse(&full()).unwrap();
    let text = format!("{c:?}");
    // The short tokens are checked in their quoted form: a bare "one" is inside "None".
    for secret in ["hunter2", "\"one\"", "\"two\""] {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }
}

#[test]
fn a_config_error_lists_every_problem_and_is_invalid() {
    let e = ConfigError::new(vec!["A is required".into(), "B is invalid".into()]);
    assert_eq!(
        e.to_string(),
        "invalid configuration:\n  - A is required\n  - B is invalid"
    );
    assert_eq!(e.class(), ErrorClass::Invalid);
    assert!(ConfigError::check(Vec::new()).is_ok());
    assert!(ConfigError::check(vec!["x".into()]).is_err());
}

#[test]
fn parse_or_and_parse_flag_collect_problems_and_fall_back() {
    let vars: Vars = HashMap::from([
        ("N", " 7 "),
        ("BAD", "seven"),
        ("YES", "TRUE"),
        ("ONE", "1"),
        ("NO", "false"),
        ("ZERO", "0"),
        ("MAYBE", "maybe"),
    ]);
    let get = |name: &str| vars.get(name).map(|v| (*v).to_owned());
    let mut problems = Vec::new();
    assert_eq!(parse_or(&get, "N", 1u32, &mut problems), 7);
    assert_eq!(parse_or(&get, "UNSET", 1u32, &mut problems), 1);
    assert!(problems.is_empty());
    assert_eq!(parse_or(&get, "BAD", 3u32, &mut problems), 3);
    assert!(mentions(&problems, "BAD"), "{problems:?}");

    let mut problems = Vec::new();
    assert!(parse_flag(&get, "YES", &mut problems));
    assert!(parse_flag(&get, "ONE", &mut problems));
    assert!(!parse_flag(&get, "NO", &mut problems));
    assert!(!parse_flag(&get, "ZERO", &mut problems));
    assert!(!parse_flag(&get, "UNSET", &mut problems));
    assert!(problems.is_empty());
    assert!(!parse_flag(&get, "MAYBE", &mut problems));
    assert!(
        problems[0].starts_with("MAYBE must be true or false"),
        "{problems:?}"
    );
}

#[test]
fn resources_are_on_by_default_and_name_no_recipient() {
    let settings = parse(&full()).unwrap().a2a.resources.unwrap();
    assert!(settings.recipients.is_empty(), "{settings:?}");
    // A blank list is no recipient too, and not a problem.
    let mut vars = full();
    vars.insert("A2A_RESOURCES_BEARER_TOKENS", " , ");
    assert!(
        parse(&vars)
            .unwrap()
            .a2a
            .resources
            .unwrap()
            .recipients
            .is_empty()
    );
}

#[test]
fn a_resources_recipient_is_the_subject_of_its_a2a_token() {
    let mut vars = full();
    vars.insert("A2A_RESOURCES_BEARER_TOKENS", " two ,one, two");
    let settings = parse(&vars).unwrap().a2a.resources.unwrap();
    // `one, two` are `token-0` and `token-1`; each is named once, in the order given.
    assert_eq!(settings.recipients, ["token-1", "token-0"]);
}

#[test]
fn a_resources_token_that_is_not_an_a2a_token_stops_the_process() {
    let mut vars = full();
    vars.insert("A2A_RESOURCES_BEARER_TOKENS", "one,stranger");
    let error = parse(&vars).unwrap_err();
    assert!(
        mentions(&error.problems, "A2A_RESOURCES_BEARER_TOKENS"),
        "{error:?}"
    );
    assert_eq!(crate::exit_code(&error), 78);
    // Off, the list is not read at all.
    vars.insert("A2A_RESOURCES", "false");
    assert!(parse(&vars).is_ok());
}

#[test]
fn resources_are_off_with_a2a_resources_false_and_a_bad_flag_is_a_problem() {
    let mut vars = full();
    vars.insert("A2A_RESOURCES", "false");
    assert!(parse(&vars).unwrap().a2a.resources.is_none());
    vars.insert("A2A_RESOURCES", "maybe");
    assert!(mentions(&problems_of(&vars), "A2A_RESOURCES"));
    // A role that does not serve A2A reads none of it.
    let mut vars = with_role("worker");
    vars.insert("A2A_RESOURCES_BEARER_TOKENS", "stranger");
    assert!(parse(&vars).unwrap().a2a.resources.is_none());
}
