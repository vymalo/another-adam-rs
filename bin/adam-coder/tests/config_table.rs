//! The table of `adam-coder` (ADR 0099, slice C2): one row for each variable `Config` reads, kept
//! whole by these tests. They use maps as the environment; none reads the process environment.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::Path;

use adam_coder::Config;
use adam_coder::config::{ENV_ONLY, keys};
use adam_config::testkit::{self, Env};
use adam_config::{Loader, Settings};
use adam_service::settings::lookup_with;
use adam_service::{DEPRECATED_ALIASES, KEYS};

/// Read outside `Config::from_lookup`, so no parser here asks for them: `RUST_LOG` and the two
/// `OTEL_*` names by `main` (through `Settings`, see the `adam-service` and `adam-otel` tests), and
/// the export's key by `adam-coder export`.
const READ_ELSEWHERE: &[&str] = &[
    "RUST_LOG",
    "OTEL_EXPORTER_OTLP_ENDPOINT",
    "OTEL_SERVICE_NAME",
    "EXPORT_PSEUDONYM_KEY",
];

fn env(pairs: &[(&str, &str)]) -> Env {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// A valid configuration for the role `all`, with `dir` holding the files it names.
fn base(dir: &Path) -> Env {
    let mut vars = env(&[
        ("DATABASE_URL", "postgres://u:hunter2@db/adam"),
        ("MODEL_BASE_URL", "https://gw.example/v1"),
        ("MODEL_API_KEY", "sk-secret"),
        ("MODEL", "coder-large"),
        ("GITHUB_TOKEN", "ghp_secret"),
        ("A2A_BEARER_TOKENS", "one"),
        ("PUBLIC_URL", "http://coder.svc:8080/"),
    ]);
    vars.insert("ADAM_TEST_DIR".into(), dir.display().to_string());
    // In a build with `signing` a worker needs a source: the base carries a turn key. An unsigned
    // build refuses the setting, so there the base carries none.
    #[cfg(feature = "signing")]
    vars.insert("TURN_SIGNING_KEY_FILE".into(), turn_key(dir));
    vars
}

/// The environments the parser is read in: each role, and the settings that make it read more
/// (the run certificates, the model's sign-in, the cluster, the GitHub App, the promotion pass).
fn scenarios(dir: &Path) -> Vec<Env> {
    let template = dir.join("pod.yaml");
    std::fs::write(&template, "kind: Pod\n").unwrap();
    let key = dir.join("app.pem");
    std::fs::write(&key, "pem").unwrap();
    let hooks = dir.join("hooks.json");
    std::fs::write(&hooks, r#"{"programs":[]}"#).unwrap();
    let hooks = hooks.display().to_string();
    let template = template.display().to_string();
    let key = key.display().to_string();
    let extras: Vec<Vec<(&str, &str)>> = vec![
        vec![],
        vec![("ROLE", "control-plane")],
        vec![("ROLE", "worker")],
        vec![("RUN_CERT_ISSUER", "openbao")],
        vec![("RUN_CERT_ISSUER", "broker")],
        vec![("MODEL_AUTH", "device")],
        vec![("MODEL_AUTH", "injector")],
        vec![("MODEL_WIRE", "chat")],
        vec![
            ("RUN_ENVIRONMENT", "kubernetes"),
            ("RUN_POD_INSTANCE", "adam"),
            ("RUN_POD_NAMESPACE", "adam-ns"),
            ("RUN_POD_TEMPLATE_FILE", &template),
        ],
        vec![
            ("GITHUB_TOKEN", ""),
            ("GITHUB_APP_ID", "1"),
            ("GITHUB_APP_INSTALLATION_ID", "2"),
            ("GITHUB_APP_PRIVATE_KEY_PATH", &key),
        ],
        vec![("MEMORY_PROMOTION", "a2a")],
        vec![("MEMORY_PROMOTION", "builtin")],
        vec![("A2A_PUSH_ALLOWED_URLS", "https://hooks.example/a2a/")],
        vec![("ADAM_HOOKS_FILE", &hooks)],
        vec![("WORKSPACE_PLACEMENT", "affinity"), ("WORKER_ID", "w1")],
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

/// `Config` as the parsers read it from `lookup`, as text (secrets are not in its `Debug`).
fn parse_lookup(lookup: impl Fn(&str) -> Option<String>) -> String {
    format!("{:?}", Config::from_lookup(lookup))
}

/// `Config` as `main` reads it: through the settings, with the keyless names from `env`.
fn parse_settings(settings: &Settings, env: &Env) -> String {
    let get = |name: &str| env.get(name).cloned();
    parse_lookup(lookup_with(settings, ENV_ONLY, get))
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
    let not_keyed: Vec<&str> = DEPRECATED_ALIASES
        .iter()
        .chain(ENV_ONLY.iter())
        .copied()
        .collect();
    testkit::assert_complete(keys(), &asked, &not_keyed, READ_ELSEWHERE);
}

#[test]
fn a_deprecated_alias_has_no_key() {
    for alias in DEPRECATED_ALIASES {
        assert!(keys().iter().all(|k| k.var != *alias), "{alias} has a key");
    }
    // The alias still works from the environment: with no key it is read as before.
    let dir = tempfile::tempdir().unwrap();
    let mut vars = base(dir.path());
    vars.insert("MODEL_CONTEXT_WINDOW".into(), "8192".into());
    let settings = Loader::new(keys(), &vars)
        .default_path(&dir.path().join("none.yaml"))
        .load()
        .unwrap();
    assert_eq!(settings.get("MODEL_CONTEXT_WINDOW"), None);
    let with_alias = parse_settings(&settings, &vars);
    vars.remove("MODEL_CONTEXT_WINDOW");
    let without = parse_settings(&settings, &vars);
    assert_ne!(with_alias, without, "the alias is read through the lookup");
}

#[test]
fn the_removed_variables_are_read_from_the_environment_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut vars = base(dir.path());
    vars.insert("OPENCODE_MODEL".into(), "x".into());
    let settings = Loader::new(keys(), &vars)
        .default_path(&dir.path().join("none.yaml"))
        .load()
        .unwrap();
    let config = Config::from_lookup(lookup_with(&settings, ENV_ONLY, |n| vars.get(n).cloned()))
        .expect("valid");
    assert!(config.ignored.contains(&"OPENCODE_MODEL"));
}

#[test]
fn each_key_alone_in_a_file_equals_its_variable_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut base = base(dir.path());
    // The shared base names these; the sample replaces one at a time.
    base.insert("ROLE".into(), "all".into());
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
        ("MODEL_BASE_URL", "https://other.example/v1"),
        ("MODEL_API_KEY", "sk-other"),
        ("MODEL_EXTRA_BODY", r#"{"temperature":0}"#),
        ("MODEL_INPUT_MODALITIES", "text,image"),
        ("MODEL_IMAGE_SOURCES", "person,mcp"),
        ("MODEL_PROMPT_CACHE_KEY", "conversation"),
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
        ("RUN_CERT_RENEW_FRACTION", "1/2"),
        ("MEMORY_PROMOTION", "off"),
        ("SI_MEMORY", "off"),
        ("LANGUAGE_SERVERS", "off"),
        ("MAX_ACCESS_TIER", "plan"),
        ("WORKSPACE_PLACEMENT", "isolated"),
        ("GITHUB_API_URL", "https://ghe.example/api/v3"),
        ("GITHUB_MCP_URL", "http://127.0.0.1:9082"),
        ("GITHUB_APP_INSTALLATION_ID", "42"),
        ("GITHUB_APP_OWNERS", "acme,widgets"),
        ("ALLOWED_REPO_HOSTS", "github.com,git.example:8443"),
        ("CREATE_REPO_OWNERS", "acme"),
        ("RUN_ENVIRONMENT", "local"),
        ("A2A_PUSH_ALLOWED_URLS", "https://hooks.example/a2a/"),
        ("A2A_DOCS", "false"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://otel:4318"),
        ("UPLOADS_INLINE_MAX_BYTES", "1048576"),
        ("DEFAULT_LOCALE", "fr-FR"),
        ("EXPORT_PSEUDONYM_KEY", "a-key"),
        ("ADAM_STORE_WRITE_PATH", "direct"),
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

// ---- the reference page ----

fn reference() -> String {
    testkit::reference_page(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

/// Every upper-case name in backticks in the page.
fn names_anywhere(page: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for part in page.split('`').skip(1).step_by(2) {
        if part.len() > 1
            && part.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && part
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            out.insert(part.to_owned());
        }
    }
    out
}

/// The names in the first column of the tables of the sections the agents read: from
/// `## Both binaries` to `### Removed` (the run signer, the egress proxy, the git sandbox, the local
/// stack and the tests come after it and are not the agents'). A name is a whole upper-case
/// backticked token in the first cell.
fn first_column_names(page: &str) -> BTreeSet<String> {
    let start = page.find("## Both binaries").expect("the section");
    let end = page.find("### Removed").expect("the removed section");
    let mut out = BTreeSet::new();
    for line in page[start..end].lines() {
        let Some(rest) = line.strip_prefix("| `") else {
            continue;
        };
        let cell = rest.split('|').next().unwrap_or_default();
        out.extend(names_anywhere(&format!("`{cell}")));
    }
    out
}

#[test]
fn the_reference_lists_the_tables_names() {
    let page = reference();
    let listed = names_anywhere(&page);
    let agent = adam_agent::config::keys();
    for (binary, table) in [("adam-coder", keys()), ("adam-agent", agent)] {
        let missing: Vec<&str> = table
            .iter()
            .map(|k| k.var)
            .filter(|v| !listed.contains(*v))
            .collect();
        assert!(
            missing.is_empty(),
            "{binary}: the reference page does not list {missing:?}"
        );
    }
    // And the reverse: a variable in the agents' sections that is in neither table is a variable no
    // key can set. The aliases and the removed names are the exceptions, and are named as such.
    let in_a_table: BTreeSet<&str> = keys().iter().chain(agent).map(|k| k.var).collect();
    let stray: Vec<String> = first_column_names(&page)
        .into_iter()
        .filter(|n| {
            !in_a_table.contains(n.as_str())
                && !DEPRECATED_ALIASES.contains(&n.as_str())
                && !ENV_ONLY.contains(&n.as_str())
        })
        .collect();
    assert!(
        stray.is_empty(),
        "the reference page lists {stray:?}, which no table has"
    );
    // Both tables hold the shared rows, in the same words.
    for shared in KEYS {
        assert!(
            keys().contains(shared) && agent.contains(shared),
            "{}",
            shared.key
        );
    }
}

// ---- the file at start ----

fn binary() -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_adam-coder"));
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
