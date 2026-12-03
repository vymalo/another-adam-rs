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
    .chain(signing_source(dir))
    .collect()
}

/// In a build with `signing` a worker needs a source: the table's base carries a turn key.
#[cfg(feature = "signing")]
fn signing_source(dir: &Path) -> Option<(String, String)> {
    Some(("TURN_SIGNING_KEY_FILE".to_owned(), turn_key(dir)))
}

/// An unsigned build refuses the setting: the base carries none.
#[cfg(not(feature = "signing"))]
fn signing_source(_dir: &Path) -> Option<(String, String)> {
    None
}

fn scenarios(dir: &Path) -> Vec<Env> {
    let hooks = dir.join("hooks.json");
    std::fs::write(&hooks, r#"{"programs":[]}"#).unwrap();
    let hooks = hooks.display().to_string();
    let extras: Vec<Vec<(&str, &str)>> = vec![
        vec![],
        vec![("RUN_CERT_ISSUER", "openbao")],
        vec![("RUN_CERT_ISSUER", "broker")],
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
        ("UPLOADS_INLINE_MAX_BYTES", "1048576"),
        ("DEFAULT_LOCALE", "fr-FR"),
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

/// A key for the turn signing a build with the `signing` feature needs (RFC 8032 section 7.1,
/// test 1's seed, as `openssl genpkey -algorithm ed25519` writes it).
#[cfg(feature = "signing")]
fn turn_key(dir: &Path) -> String {
    let path = dir.join("turn.pem");
    std::fs::write(&path, "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIJ1hsZ3v/VpguoRK9JLsLMREScVpezJpGXA7rAMcrn9g\n-----END PRIVATE KEY-----\n").unwrap();
    path.display().to_string()
}

fn problems(vars: &Env) -> Vec<String> {
    match Config::from_lookup(|n| vars.get(n).cloned()) {
        Ok(_) => Vec::new(),
        Err(e) => e.problems,
    }
}

/// A build without `signing` refuses any signing setting on every role, naming it and saying where
/// to go (Rule 4: never ignored silently). Row by row, so a new signing key is covered.
#[cfg(not(feature = "signing"))]
#[test]
fn an_unsigned_build_refuses_each_signing_setting() {
    let dir = tempfile::tempdir().unwrap();
    for key in keys()
        .iter()
        .filter(|k| k.key.starts_with("signing.turn.") || k.key.starts_with("run_cert."))
    {
        for role in ["all", "control-plane", "worker"] {
            let mut vars = base(dir.path());
            vars.insert("ROLE".into(), role.into());
            assert!(problems(&vars).is_empty(), "{role}: the base is valid");
            vars.insert(key.var.into(), "x".into());
            let found = problems(&vars);
            assert!(
                found.iter().any(|p| p.starts_with(key.var)
                    && p.contains("this build does not sign model calls")
                    && p.contains("coder-signed")),
                "{role} {}: {found:?}",
                key.var
            );
        }
    }
}

/// A build with `signing` starts only with exactly one source, on the roles that call a model.
#[cfg(feature = "signing")]
#[test]
fn a_signed_build_needs_exactly_one_signing_source() {
    let dir = tempfile::tempdir().unwrap();
    let key = turn_key(dir.path());
    let plain = |role: &str| {
        let mut vars = base(dir.path());
        vars.insert("ROLE".into(), role.into());
        // The base carries a source in a signed build: these cases start with none.
        vars.remove("TURN_SIGNING_KEY_FILE");
        vars
    };
    for role in ["all", "worker"] {
        let found = problems(&plain(role));
        assert!(
            found
                .iter()
                .any(|p| p.starts_with("no signing source is configured")),
            "{role}: {found:?}"
        );
        let mut vars = plain(role);
        vars.insert("TURN_SIGNING_KEY_FILE".into(), key.clone());
        assert!(problems(&vars).is_empty(), "{role}: {:?}", problems(&vars));
        vars.insert("RUN_CERT_ISSUER".into(), "broker".into());
        let found = problems(&vars);
        assert!(
            found.iter().any(|p| p.contains("are both set")
                && p.contains("TURN_SIGNING_KEY_FILE")
                && p.contains("RUN_CERT_ISSUER")),
            "{role}: {found:?}"
        );
    }
    // A control plane calls no model: no source needed, two still refused.
    let mut vars = plain("control-plane");
    assert!(problems(&vars).is_empty(), "{:?}", problems(&vars));
    vars.insert("TURN_SIGNING_KEY_FILE".into(), key);
    vars.insert("RUN_CERT_ISSUER".into(), "broker".into());
    assert!(problems(&vars).iter().any(|p| p.contains("are both set")));
}
