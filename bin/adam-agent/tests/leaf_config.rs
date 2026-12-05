//! `MODEL_AUTH=leaf` and `LEAF_SOURCE` at start (ADR 0109): a deployment that asks for a signed model call without a
//! leaf source stops with exit 78, naming the setting, on both profiles; with a leaf source it is a valid configuration.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

fn binary(profile: &str, dir: &Path, extra: &[(&str, &str)]) -> std::process::Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_adam-agent"));
    command.env_clear();
    for (k, v) in [
        ("ADAM_PROFILE", profile),
        ("DATABASE_URL", "postgres://u:p@127.0.0.1:1/adam"),
        ("MODEL_BASE_URL", "https://gw.example/v1"),
        ("MODEL", "large"),
        ("A2A_BEARER_TOKENS", "one"),
        ("PUBLIC_URL", "http://agent.svc:8080/"),
        ("ADAM_AGENT_DIR", dir.to_str().unwrap()),
    ] {
        command.env(k, v);
    }
    // The coder needs its own settings to read; the profile's other variables are not what this test is about.
    if profile == "coder" {
        command
            .env("GITHUB_TOKEN", "t")
            .env("ALLOWED_REPO_HOSTS", "github.com");
    }
    for (k, v) in extra {
        command.env(k, v);
    }
    command.arg("config").arg("check");
    command.output().unwrap()
}

fn text(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

#[test]
fn model_auth_leaf_without_a_leaf_source_is_78_on_every_profile() {
    let dir = tempfile::tempdir().unwrap();
    for profile in ["chat", "coder"] {
        let out = binary(profile, dir.path(), &[("MODEL_AUTH", "leaf")]);
        assert_eq!(out.status.code(), Some(78), "{profile}: {}", text(&out));
        assert!(
            text(&out).contains("MODEL_AUTH=leaf needs a leaf"),
            "{profile}: {}",
            text(&out)
        );
    }
}

#[test]
fn a_leaf_source_is_a_valid_configuration_and_needs_its_settings() {
    let dir = tempfile::tempdir().unwrap();
    for profile in ["chat", "coder"] {
        let out = binary(
            profile,
            dir.path(),
            &[
                ("LEAF_SOURCE", "issuer"),
                ("LEAF_ISSUER_URL", "http://issuer.test:8091"),
            ],
        );
        assert_eq!(out.status.code(), Some(0), "{profile}: {}", text(&out));
        let out = binary(profile, dir.path(), &[("LEAF_SOURCE", "issuer")]);
        assert_eq!(out.status.code(), Some(78), "{profile}: {}", text(&out));
        assert!(
            text(&out).contains("LEAF_ISSUER_URL is required"),
            "{}",
            text(&out)
        );
    }
}
