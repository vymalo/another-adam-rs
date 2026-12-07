//! `adam-agent config print` and `adam-agent config check` (profile `coder`) as a process (ADR 0099, slice C3): the exit codes, every
//! problem at once, `--config` before and after the subcommand, and no secret in any output.
//! Offline: the command connects to nothing.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_adam-agent");
const MODEL_KEY: &str = "sk-PLANTED-model-8a1";
const DB_PASSWORD: &str = "pw-PLANTED-db-3c9";
const TOKEN: &str = "a2a-PLANTED-token-7e4";
const FILE_SECRET: &str = "PLANTED-from-a-file-2b6";

/// The binary over an empty environment (plus `PATH`), with `vars` and `args`.
fn run(vars: &[(&str, &str)], args: &[&str]) -> Output {
    Command::new(BIN)
        .env_clear()
        .env("ADAM_PROFILE", "coder")
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .envs(vars.iter().copied())
        .args(args)
        .output()
        .expect("the binary runs")
}

fn text(o: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// A valid environment for the role `all`, with the planted secrets in it.
fn valid(dir: &str) -> Vec<(&'static str, String)> {
    let _ = dir;
    let mut v: Vec<(&'static str, String)> = vec![
        (
            "DATABASE_URL",
            format!("postgres://u:{DB_PASSWORD}@db/adam"),
        ),
        ("MODEL_BASE_URL", "https://gw.example/v1".into()),
        ("MODEL_API_KEY", MODEL_KEY.into()),
        ("A2A_BEARER_TOKENS", TOKEN.into()),
    ];
    for (k, x) in [
        ("GITHUB_TOKEN", "ghp-PLANTED-token-5d2"),
        ("PUBLIC_URL", "http://coder.svc:8080/"),
        ("MODEL", "coder-large"),
    ] {
        v.push((k, x.to_owned()));
    }
    v
}

fn as_refs<'a>(v: &'a [(&'static str, String)]) -> Vec<(&'static str, &'a str)> {
    v.iter().map(|(k, x)| (*k, x.as_str())).collect()
}

fn write(dir: &Path, name: &str, body: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path.display().to_string()
}

#[test]
fn config_check_exits_78_with_every_problem() {
    let dir = tempfile::tempdir().unwrap();
    // Nothing set: every missing required value at once.
    let o = run(&[], &["config", "check"]);
    assert_eq!(o.status.code(), Some(78), "{}", text(&o));
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(err.matches("\n  - ").count() >= 3, "one line each:\n{err}");
    assert!(
        err.contains("DATABASE_URL") && err.contains("A2A_BEARER_TOKENS"),
        "{err}"
    );
    // A file with an unknown key and a literal secret: both, without the value.
    let file = write(
        dir.path(),
        "bad.yaml",
        &format!("modle:\n  base_url: x\na2a:\n  bearer_tokens: [\"{FILE_SECRET}\"]\n"),
    );
    let o = run(&[], &["config", "check", "--config", &file]);
    assert_eq!(o.status.code(), Some(78), "{}", text(&o));
    let all = text(&o);
    assert!(all.contains("modle"), "the unknown key is named:\n{all}");
    assert!(
        all.contains("a2a.bearer_tokens"),
        "the literal secret's key is named:\n{all}"
    );
    assert!(!all.contains(FILE_SECRET), "the value is printed:\n{all}");
    // A missing explicit file is 78 as well.
    let o = run(&[], &["config", "check", "--config", "/no/such/adam.yaml"]);
    assert_eq!(o.status.code(), Some(78), "{}", text(&o));
}

#[test]
fn config_check_is_0_for_a_valid_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let vars = valid(dir.path().to_str().unwrap());
    let o = run(&as_refs(&vars), &["config", "check"]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(text(&o).contains("configuration valid"), "{}", text(&o));
}

#[test]
fn config_works_before_and_after_the_subcommand() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(
        dir.path(),
        "adam.yaml",
        "workers: 3\nlimits:\n  max_processes: 9\n",
    );
    let vars = valid(dir.path().to_str().unwrap());
    let vars = as_refs(&vars);
    let before = run(&vars, &["--config", &file, "config", "print", "--sources"]);
    let after = run(&vars, &["config", "print", "--sources", "--config", &file]);
    let joined = run(&vars, &["config", "print", "--config="]);
    assert_eq!(before.status.code(), Some(0), "{}", text(&before));
    assert_eq!(before.stdout, after.stdout);
    let out = String::from_utf8_lossy(&before.stdout).into_owned();
    assert!(out.contains("workers: 3  # file"), "{out}");
    assert!(out.contains("max_processes: 9  # file"), "{out}");
    // `--config=` with no path is a problem, not a silent default.
    assert_eq!(joined.status.code(), Some(78), "{}", text(&joined));
    // `check` reads the same file from either side.
    for args in [
        vec!["--config", file.as_str(), "config", "check"],
        vec!["config", "check", "--config", file.as_str()],
    ] {
        let o = run(&vars, &args);
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", text(&o));
        assert!(
            text(&o).contains("2 keys from the file"),
            "{args:?}: {}",
            text(&o)
        );
    }
}

#[test]
fn no_command_prints_a_planted_secret() {
    let dir = tempfile::tempdir().unwrap();
    let carried = write(dir.path(), "secret.txt", &format!("{FILE_SECRET}\n"));
    let file = write(
        dir.path(),
        "adam.yaml",
        &format!(
            "a2a:\n  docs: false\nmemory:\n  promotion:\n    token: \"${{file:{carried}}}\"\n"
        ),
    );
    let vars = valid(dir.path().to_str().unwrap());
    let vars = as_refs(&vars);
    for args in [
        vec!["config", "print"],
        vec!["config", "print", "--sources"],
        vec!["config", "check"],
        vec!["config", "print", "--emit-file"],
        vec!["config", "--help"],
    ] {
        let mut full: Vec<&str> = vec!["--config", &file];
        full.extend(args.iter().copied());
        let o = run(&vars, &full);
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", text(&o));
        let all = text(&o);
        for planted in [MODEL_KEY, DB_PASSWORD, TOKEN, FILE_SECRET, "ghp-PLANTED"] {
            assert!(!all.contains(planted), "{args:?} prints {planted}:\n{all}");
        }
    }
    let printed = run(&vars, &["--config", &file, "config", "print", "--sources"]);
    let out = String::from_utf8_lossy(&printed.stdout).into_owned();
    assert!(out.contains("api_key: \"<redacted>\"  # env"), "{out}");
    assert!(out.contains("token: \"<redacted>\"  # file"), "{out}");
    assert!(out.contains("docs: false  # file"), "{out}");
    // The adopted file names the variables, not their values.
    let emitted = run(&vars, &["config", "print", "--emit-file"]);
    let out = String::from_utf8_lossy(&emitted.stdout).into_owned();
    assert!(out.contains("api_key: \"${MODEL_API_KEY}\""), "{out}");
    assert!(out.contains("url: \"${DATABASE_URL}\""), "{out}");
}

#[test]
fn emit_file_to_a_path_refuses_to_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let vars = valid(dir.path().to_str().unwrap());
    let vars = as_refs(&vars);
    let target = dir.path().join("adam.yaml");
    let path = target.to_str().unwrap();
    let o = run(&vars, &["config", "print", "--emit-file", path]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    let written = std::fs::read_to_string(&target).unwrap();
    assert!(
        written.starts_with("# yaml-language-server: $schema="),
        "{written}"
    );
    // The file it wrote is the configuration it came from.
    let secrets: Vec<(&str, &str)> = vars
        .iter()
        .copied()
        .filter(|(k, _)| {
            [
                "DATABASE_URL",
                "MODEL_API_KEY",
                "A2A_BEARER_TOKENS",
                "GITHUB_TOKEN",
            ]
            .contains(k)
        })
        .collect();
    let o = run(&secrets, &["config", "print", "--config", path]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("base_url: \"https://gw.example/v1\""),
        "{}",
        text(&o)
    );
    let again = run(&vars, &["config", "print", "--emit-file", path]);
    assert_ne!(
        again.status.code(),
        Some(0),
        "an existing file was overwritten"
    );
}

#[test]
fn a_wrong_config_command_is_64() {
    for args in [
        vec!["config", "frobnicate"],
        vec!["config", "print", "--nope"],
        vec!["config", "print", "--sources", "--emit-file"],
        vec!["config", "check", "extra"],
    ] {
        let o = run(&[], &args);
        assert_eq!(o.status.code(), Some(64), "{args:?}: {}", text(&o));
        assert!(
            text(&o).contains("config <command>"),
            "usage is shown: {}",
            text(&o)
        );
    }
    let o = run(&[], &["config", "--help"]);
    assert_eq!(o.status.code(), Some(0));
}
