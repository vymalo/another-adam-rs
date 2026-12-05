//! The settings of the check of a call on `/rpc` and of `identity.mode` (ADR 0108 and 0110): their defaults, and what is a
//! problem (exit 78).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::collections::HashMap;

use adam_a2a::IdentityMode;
use adam_service::RpcConfig;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

fn parse(pairs: &[(&str, &str)]) -> (RpcConfig, Vec<String>) {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    let mut problems = Vec::new();
    let config = RpcConfig::parse(&|name| map.get(name).cloned(), &mut problems);
    (config, problems)
}

fn key() -> String {
    URL_SAFE_NO_PAD.encode([7u8; 32])
}

#[test]
fn with_nothing_set_there_is_no_rpc_and_the_mode_is_stamp() {
    let (config, problems) = parse(&[]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(config.verify.is_none());
    assert_eq!(config.identity.mode, IdentityMode::Stamp);
    assert_eq!(config.identity.prompt_audience, None);
    // The values the file layer fills in from the table's defaults are not a contradiction.
    let (_, problems) = parse(&[
        ("VERIFY_REDIS_CLUSTER", "false"),
        ("VERIFY_RECORDS_PREFIX", "edge:"),
        ("IDENTITY_MODE", "stamp"),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn the_defaults_are_the_documented_ones() {
    let key_text = key();
    let (config, problems) = parse(&[
        ("VERIFY_REDIS_URL", "redis://idp-redis:6379"),
        ("VERIFY_IDP_KEY", &key_text),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
    let verify = config.verify.unwrap();
    assert!(!verify.cluster);
    assert_eq!(verify.ca_file, None);
    assert_eq!(verify.records_prefix, "edge:");
    assert_eq!(
        verify.replay_prefix, None,
        "agent:<name>: is made when the name is known"
    );
    assert_eq!(verify.idp_keys, vec![vec![7u8; 32]]);
    // The table's defaults are the parser's.
    for (var, want) in [
        ("VERIFY_REDIS_CLUSTER", "false"),
        ("VERIFY_RECORDS_PREFIX", "edge:"),
        ("IDENTITY_MODE", "stamp"),
    ] {
        let row = adam_service::KEYS.iter().find(|k| k.var == var).unwrap();
        assert_eq!(row.default, Some(want), "{var}");
    }
    // The debug form hides the URL.
    assert!(!format!("{verify:?}").contains("idp-redis"));
}

#[test]
fn a_rotation_names_several_keys() {
    let (a, b) = (key(), URL_SAFE_NO_PAD.encode([9u8; 32]));
    let (config, problems) = parse(&[
        ("VERIFY_REDIS_URL", "rediss://idp-redis:6380"),
        ("VERIFY_IDP_KEY", &format!("{a}, {b}")),
        ("VERIFY_REDIS_CLUSTER", "true"),
        ("VERIFY_REPLAY_PREFIX", "agent:chat:"),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
    let verify = config.verify.unwrap();
    assert_eq!(verify.idp_keys.len(), 2);
    assert!(verify.cluster);
    assert_eq!(verify.replay_prefix.as_deref(), Some("agent:chat:"));
}

#[test]
fn a_bad_setting_is_a_problem_for_each() {
    let k = key();
    for (pairs, wanted) in [
        (
            vec![
                ("VERIFY_REDIS_URL", "http://x"),
                ("VERIFY_IDP_KEY", k.as_str()),
            ],
            "redis://",
        ),
        (
            vec![("VERIFY_REDIS_URL", "redis://x")],
            "VERIFY_IDP_KEY is required",
        ),
        (
            vec![
                ("VERIFY_REDIS_URL", "redis://x"),
                ("VERIFY_IDP_KEY", "short"),
            ],
            "32 bytes",
        ),
        (
            vec![
                ("VERIFY_REDIS_URL", "redis://x"),
                ("VERIFY_IDP_KEY", k.as_str()),
                ("VERIFY_REDIS_CLUSTER", "maybe"),
            ],
            "true or false",
        ),
        (
            vec![
                ("VERIFY_REDIS_URL", "redis://x"),
                ("VERIFY_IDP_KEY", k.as_str()),
                ("VERIFY_REDIS_CA_FILE", "/no/such/file"),
            ],
            "not a file",
        ),
        (
            vec![
                ("VERIFY_REDIS_URL", "redis://x"),
                ("VERIFY_IDP_KEY", k.as_str()),
                ("VERIFY_REPLAY_PREFIX", "edge:"),
            ],
            "must not be VERIFY_RECORDS_PREFIX",
        ),
        (
            vec![
                ("VERIFY_REDIS_URL", "redis://x"),
                ("VERIFY_IDP_KEY", k.as_str()),
                ("VERIFY_RECORDS_PREFIX", "a b"),
            ],
            "no space",
        ),
        (vec![("IDENTITY_MODE", "both")], "`stamp` or `envelope`"),
        (
            vec![("VERIFY_REDIS_CLUSTER", "true")],
            "does not fit without VERIFY_REDIS_URL",
        ),
        (
            vec![("VERIFY_RECORDS_PREFIX", "idp:")],
            "does not fit without VERIFY_REDIS_URL",
        ),
        (
            vec![("VERIFY_IDP_KEY", k.as_str())],
            "does not fit without VERIFY_REDIS_URL",
        ),
        (
            vec![
                ("VERIFY_REDIS_URL", "redis://x"),
                ("VERIFY_IDP_KEY", k.as_str()),
                ("IDENTITY_MODE", "envelope"),
            ],
            "IDENTITY_PROMPT_AUDIENCE is required",
        ),
        (
            vec![
                ("VERIFY_REDIS_URL", "redis://x"),
                ("VERIFY_IDP_KEY", k.as_str()),
                ("IDENTITY_PROMPT_AUDIENCE", "not an origin"),
            ],
            "must be an origin",
        ),
    ] {
        let (_, problems) = parse(&pairs);
        assert!(
            problems.iter().any(|p| p.contains(wanted)),
            "{pairs:?}: wanted {wanted:?} in {problems:?}"
        );
    }
}

#[test]
fn the_agent_names_are_a_list_and_default_to_none() {
    let k = key();
    let (config, problems) = parse(&[
        ("VERIFY_REDIS_URL", "redis://x"),
        ("VERIFY_IDP_KEY", &k),
        ("IDENTITY_AGENT_NAMES", "chat, orchestrator-chat"),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(config.identity.agent_names, ["chat", "orchestrator-chat"]);
    assert!(parse(&[]).0.identity.agent_names.is_empty());
}

#[test]
fn the_envelope_mode_with_its_audience_is_valid() {
    let k = key();
    let (config, problems) = parse(&[
        ("VERIFY_REDIS_URL", "redis://x"),
        ("VERIFY_IDP_KEY", &k),
        ("IDENTITY_MODE", "envelope"),
        ("IDENTITY_PROMPT_AUDIENCE", "https://api.example.com"),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(config.identity.mode, IdentityMode::Envelope);
}
