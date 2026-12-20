//! The table of `adam-agent` (ADR 0099, slice C2): one row for each variable `Config` and `export`
//! read, kept whole by these tests. Maps are the environment; none reads the process environment.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use adam_agent::Config;
use adam_agent::config::keys;
use adam_config::Settings;
use adam_config::testkit::{self, Env};
use adam_service::DEPRECATED_ALIASES;
use adam_service::settings::lookup_with;

/// Read outside `Config::from_lookup`: `RUST_LOG` and `OTEL_*` by `main`, the export's key by
/// `adam-agent export`.
const READ_ELSEWHERE: &[&str] = &[
    "RUST_LOG",
    "OTEL_EXPORTER_OTLP_ENDPOINT",
    "OTEL_SERVICE_NAME",
    "EXPORT_PSEUDONYM_KEY",
];

fn base(dir: &Path) -> Env {
    [
        ("DATABASE_URL", "postgres://u:hunter2@db/adam".to_owned()),
        ("MODEL_BASE_URL", "https://gw.example/v1".to_owned()),
        ("MODEL_API_KEY", "sk-secret".to_owned()),
        ("MODEL", "large".to_owned()),
        ("A2A_BEARER_TOKENS", "one".to_owned()),
        ("PUBLIC_URL", "http://agent.svc:8080/".to_owned()),
        ("ADAM_AGENT_DIR", dir.display().to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect::<Env>()
    .into_iter()
    .collect()
}

fn scenarios(dir: &Path) -> Vec<Env> {
    let hooks = dir.join("hooks.json");
    std::fs::write(&hooks, r#"{"programs":[]}"#).unwrap();
    let hooks = hooks.display().to_string();
    let extras: Vec<Vec<(&str, &str)>> = vec![
        vec![],
        vec![("MODEL_AUTH", "device")],
        vec![("MODEL_AUTH", "injector")],
        vec![("MODEL_WIRE", "chat")],
        vec![("MEMORY_PROMOTION", "a2a")],
        vec![("MEMORY_PROMOTION", "builtin")],
        vec![("A2A_PUSH_ALLOWED_URLS", "https://hooks.example/a2a/")],
        vec![("ADAM_HOOKS_FILE", &hooks)],
    ];
    let mut out = Vec::new();
    for role in ["all", "control-plane", "worker"] {
        for extra in &extras {
            let mut vars = base(dir);
            vars.insert("ROLE".into(), role.into());
            for (k, v) in extra {
                vars.insert((*k).into(), (*v).into());
            }
            out.push(vars);
        }
    }
    out
}

fn parse_lookup(lookup: impl Fn(&str) -> Option<String>) -> String {
    format!("{:?}", Config::from_lookup(lookup))
}

fn parse_settings(settings: &Settings, env: &Env) -> String {
    parse_lookup(lookup_with(settings, &[], |n| env.get(n).cloned()))
}

#[test]
fn the_table_is_well_formed() {
    testkit::check_table(keys());
}

#[test]
fn every_variable_a_parser_asks_for_is_in_the_table_once() {
    let dir = tempfile::tempdir().unwrap();
    let asked = testkit::asked_names(&scenarios(dir.path()), |lookup| {
        let _ = parse_lookup(lookup);
    });
    testkit::assert_complete(keys(), &asked, DEPRECATED_ALIASES, READ_ELSEWHERE);
}

#[test]
fn a_deprecated_alias_has_no_key() {
    for alias in DEPRECATED_ALIASES {
        assert!(keys().iter().all(|k| k.var != *alias), "{alias} has a key");
    }
}

#[test]
fn each_key_alone_in_a_file_equals_its_variable_alone() {
    let dir = tempfile::tempdir().unwrap();
    let base = base(dir.path());
    let samples = [
        ("ROLE", "worker"),
        ("DATABASE_URL", "postgres://u@db/other"),
        ("ADAM_DATABASE_DIRECT_URL", "postgres://u@db2/other"),
        ("MEMORY_URL", "redis://cache:6379"),
        ("PUBLIC_URL", "http://other.svc:8080/"),
        ("LISTEN_ADDR", "127.0.0.1:9000"),
        ("ACTIVITY_LISTEN_ADDR", "127.0.0.1:9001"),
        ("ACTIVITY_BEARER_TOKENS", "act"),
        ("A2A_BEARER_TOKENS", "tok1"),
        // A secret list goes into the file as one `${...}` element, so its sample has no comma; `one` is a token of the base.
        ("A2A_RESOURCES_BEARER_TOKENS", "one"),
        ("MODEL_API_KEY", "sk-other"),
        ("MODEL_EXTRA_BODY", r#"{"temperature":0}"#),
        ("MODEL_INPUT_MODALITIES", "text,image"),
        ("MODEL_IMAGE_SOURCES", "person,mcp"),
        ("MODEL_WIRE", "chat"),
        ("MODEL_PARK_LIMIT", "2h"),
        ("MODEL_SWITCH_CONFIRM", "off"),
        ("MODEL_URGENCY_CEILING", "deferred"),
        ("MODEL_URGENCY_DEFERRED_ORDER", "off-peak-first"),
        ("MODEL_URGENCY_FALLBACK", "fail"),
        ("MODEL_URGENCY_RETENTION", "forbid"),
        ("MODEL_BACKGROUND_WINDOW", "2h"),
        ("MODEL_BATCH", "true"),
        ("MODEL_SERVICE_TIER", "flex"),
        ("MODEL_PROVIDER", "together"),
        ("MODEL_TIER_BUDGET_RETRIES", "3"),
        ("MODEL_TIER_BUDGET_BACKOFF", "500ms"),
        ("MODEL_TIER_BUDGET_MAX_WAIT", "20s"),
        ("MODEL_JOB_MAX_WAIT", "6h"),
        ("MODEL_PEAK_HOURS", "Mon-Fri 01:00-04:00 UTC"),
        ("RUN_RETENTION_DAYS", "30"),
        ("COMMAND_MEMORY_MAX", "2GB"),
        ("COMMAND_CPU_MAX", "500m"),
        ("SI_MEMORY", "off"),
        ("MEMORY_PROMOTION", "off"),
        ("A2A_PUSH_ALLOWED_URLS", "https://hooks.example/a2a/"),
        ("A2A_DOCS", "false"),
        ("A2A_BINDINGS", "standard"),
        ("UPLOADS_INLINE_MAX_BYTES", "1048576"),
        ("DEFAULT_LOCALE", "fr-FR"),
        ("PERSON_MODE", "off"),
        ("PERSON_REQUIRED", "false"),
        ("PERSON_ISSUER", "https://orchestrator.example"),
        (
            "PERSON_AUDIENCE",
            "https://agent.example/.well-known/agent-card.json",
        ),
        (
            "PERSON_JWKS_URL",
            "https://orchestrator.example/identity/v1/jwks.json",
        ),
        ("EXPORT_PSEUDONYM_KEY", "a-key"),
    ];
    testkit::each_key_alone_equals_its_variable_alone(keys(), &base, &samples, parse_settings);
}

#[test]
fn a_default_in_the_table_is_what_the_parser_assumes() {
    let dir = tempfile::tempdir().unwrap();
    testkit::defaults_equal_the_parsers(
        keys(),
        &scenarios(dir.path()),
        |env| parse_lookup(|name| env.get(name).cloned()),
        parse_settings,
    );
}

// ---- the file at start ----

fn binary() -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_adam-agent"));
    command.env_clear();
    command
}

#[test]
fn a_config_path_that_is_missing_is_78_on_standard_error() {
    let out = binary()
        .args(["--config", "/nonexistent/adam.yaml"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(78));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("/nonexistent/adam.yaml"), "{err}");
}

#[test]
fn an_unknown_key_is_78_and_a_key_in_the_file_reaches_the_parser() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.yaml");
    std::fs::write(&bad, "model:\n  base_ur: x\n").unwrap();
    let out = binary().arg("--config").arg(&bad).output().unwrap();
    assert_eq!(out.status.code(), Some(78));
    assert!(String::from_utf8_lossy(&out.stderr).contains("model.base_url"));
    // A valid file with nothing else set: the parser then reports what is still missing, by variable
    // name (it read the file's role and nothing of the environment).
    let ok = dir.path().join("adam.yaml");
    std::fs::write(&ok, "role: worker\n").unwrap();
    let out = binary().arg("--config").arg(&ok).output().unwrap();
    assert_eq!(out.status.code(), Some(78));
    let log =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(log.contains("configuration file read"), "{log}");
    assert!(log.contains("role"), "{log}");
}

fn problems(vars: &Env) -> Vec<String> {
    match Config::from_lookup(|n| vars.get(n).cloned()) {
        Ok(_) => Vec::new(),
        Err(e) => e.problems,
    }
}

/// A retired signing setting is refused on every role, naming it (Rule 4: never ignored silently).
#[test]
fn a_retired_signing_setting_is_refused_on_every_role() {
    let dir = tempfile::tempdir().unwrap();
    for var in [
        "TURN_SIGNING_KEY_FILE",
        "TURN_SIGNING_KEY_ID",
        "TURN_VERIFY_KEYS_FILE",
        "RUN_CERT_ISSUER",
        "RUN_CERT_ISSUER_URL",
        "RUN_CERT_TOKEN_FILE",
        "RUN_CERT_CA_FILE",
        "RUN_CERT_RENEW_FRACTION",
    ] {
        for role in ["all", "control-plane", "worker"] {
            let mut vars = base(dir.path());
            vars.insert("ROLE".into(), role.into());
            assert!(problems(&vars).is_empty(), "{role}: the base is valid");
            vars.insert(var.into(), "x".into());
            let found = problems(&vars);
            assert!(
                found
                    .iter()
                    .any(|p| p.starts_with(var) && p.contains("no longer signs model calls")),
                "{role} {var}: {found:?}"
            );
        }
    }
}
