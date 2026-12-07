//! The profiles of the one binary (ADR 0109, decision 7) as a process: `chat` is the default,
//! `ADAM_PROFILE=coder` serves the coder, a profile that does not exist is exit 78, and a setting of
//! the other profile is exit 78 naming the variable and never its value. Offline: a SQLite store.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping
#![allow(dead_code)] // each helper module serves other test files too

#[path = "common/mod.rs"]
mod agent_common;
#[path = "../../../crates/adam-coder/tests/common/mod.rs"]
mod coder_common;

use std::net::SocketAddr;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_adam-agent");

/// The binary over an empty environment (plus `PATH` and `HOME`), with `vars`.
fn command(vars: &[(&str, &str)]) -> Command {
    let mut command = Command::new(BIN);
    command
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", std::env::var("HOME").unwrap_or_default())
        .envs(vars.iter().copied())
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn output(vars: &[(&str, &str)]) -> (Option<i32>, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = command(vars).output().await.expect("the binary runs");
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr)
    );
    (status.code(), text)
}

/// A server of `profile` over a SQLite file, over `agent_dir`, until its card has been read: the
/// card's JSON.
async fn card_of(
    profile: Option<&str>,
    agent_dir: &std::path::Path,
    extra: &[(&str, &str)],
) -> Value {
    let work = tempfile::tempdir().unwrap();
    let db = format!("sqlite://{}", work.path().join("adam.sqlite").display());
    let dir = agent_dir.to_string_lossy().into_owned();
    let workspace = work.path().join("work").to_string_lossy().into_owned();
    let mut vars = vec![
        ("DATABASE_URL", db.as_str()),
        ("ADAM_AGENT_DIR", dir.as_str()),
        ("MODEL_BASE_URL", "http://127.0.0.1:9/v1"),
        ("MODEL_API_KEY", ""),
        ("MODEL", "test-model"),
        ("A2A_BEARER_TOKENS", "profile-test-token"),
        ("PUBLIC_URL", "http://profile.test:8080/"),
        ("LISTEN_ADDR", "127.0.0.1:0"),
    ];
    vars.extend_from_slice(extra);
    if let Some(profile) = profile {
        vars.push(("ADAM_PROFILE", profile));
    }
    let _ = workspace;
    let mut child = command(&vars)
        .current_dir(work.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary starts");
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let deadline = Instant::now() + Duration::from_secs(60);
    let addr: SocketAddr = loop {
        let line = tokio::time::timeout(
            deadline.saturating_duration_since(Instant::now()),
            lines.next_line(),
        )
        .await
        .expect("it logs its address in time")
        .expect("stdout reads")
        .expect("it did not exit before serving");
        let Ok(log) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if log["fields"]["message"] == "listening" {
            break log["fields"]["addr"].as_str().unwrap().parse().unwrap();
        }
    };
    let (status, card) = agent_common::raw(addr, "GET", "/.well-known/agent-card.json", None).await;
    assert_eq!(status, 200, "{card}");
    let _ = child.kill().await;
    agent_common::json_of(&card)
}

#[tokio::test]
async fn the_default_profile_is_chat() {
    // No `ADAM_PROFILE`: the chat profile's folder is required, and says so.
    let (code, text) = output(&[]).await;
    assert_eq!(code, Some(78), "{text}");
    assert!(text.contains("ADAM_AGENT_DIR is required"), "{text}");
    // And it serves the folder it is given, whose card is that folder's.
    let folder = agent_common::chat();
    let card = card_of(None, folder.path(), &[]).await;
    assert_eq!(card["name"], "Chat", "{card}");
    let explicit = card_of(Some("chat"), folder.path(), &[]).await;
    assert_eq!(explicit["name"], "Chat", "{explicit}");
}

/// The `entry` of `uri` among the extensions a card lists, if it lists it.
fn extension<'a>(card: &'a Value, uri: &str) -> Option<&'a Value> {
    card["capabilities"]["extensions"]
        .as_array()?
        .iter()
        .find(|e| e["uri"] == uri)
}

/// Both profiles list `access-tier/v1` and `uploads/v1` (parity issues #274 and #282): the tiers up
/// to `MAX_ACCESS_TIER` (`auto` unless it says otherwise), and the upload entry with no params.
#[tokio::test]
async fn the_chat_card_lists_the_access_tiers_up_to_the_cap_and_uploads() {
    use adam_a2a::{ACCESS_TIER_EXTENSION, UPLOADS_EXTENSION};
    let folder = agent_common::chat();
    let card = card_of(None, folder.path(), &[]).await;
    let tiers = extension(&card, ACCESS_TIER_EXTENSION).expect("the card lists access-tier/v1");
    assert_eq!(
        tiers["params"]["tiers"],
        serde_json::json!(["plan", "edits", "auto"])
    );
    assert_eq!(tiers["params"]["default"], "auto");
    let uploads = extension(&card, UPLOADS_EXTENSION).expect("the card lists uploads/v1");
    assert!(
        uploads
            .get("params")
            .is_none_or(|p| p.as_object().is_none_or(|o| o.is_empty())),
        "{uploads}"
    );

    let capped = card_of(None, folder.path(), &[("MAX_ACCESS_TIER", "edits")]).await;
    let tiers = extension(&capped, ACCESS_TIER_EXTENSION).unwrap();
    assert_eq!(
        tiers["params"]["tiers"],
        serde_json::json!(["plan", "edits"])
    );
    assert_eq!(tiers["params"]["default"], "edits");
    let open = card_of(None, folder.path(), &[("MAX_ACCESS_TIER", "bypass")]).await;
    let tiers = extension(&open, ACCESS_TIER_EXTENSION).unwrap();
    assert_eq!(
        tiers["params"]["tiers"],
        serde_json::json!(["plan", "edits", "auto", "bypass"])
    );
}

/// A word that is not a tier stops the process (exit 78), naming the variable.
#[tokio::test]
async fn a_cap_that_is_no_tier_is_78_under_chat() {
    let folder = agent_common::chat();
    let dir = folder.path().to_string_lossy().into_owned();
    let (code, text) = output(&[("ADAM_AGENT_DIR", &dir), ("MAX_ACCESS_TIER", "root")]).await;
    assert_eq!(code, Some(78), "{text}");
    assert!(text.contains("MAX_ACCESS_TIER"), "{text}");
}

#[tokio::test]
async fn the_coder_profile_serves_the_coder_card() {
    // The shipped coder folder without the `mcp.json` that names the GitHub server's sidecar.
    let folder = coder_common::plain_folder();
    let work = tempfile::tempdir().unwrap();
    let workspace = work.path().to_string_lossy().into_owned();
    let card = card_of(
        Some("coder"),
        folder.path(),
        &[
            ("GITHUB_TOKEN", "profile-test-github"),
            ("WORKSPACE_ROOT", &workspace),
        ],
    )
    .await;
    assert_eq!(card["name"], "Adam", "{card}");
    assert!(
        card.to_string().contains("pull request"),
        "the coder's card says what it does: {card}"
    );
    // Both profiles list the access tiers and the uploads (parity issues #274 and #282).
    assert!(
        extension(&card, adam_a2a::ACCESS_TIER_EXTENSION).is_some(),
        "{card}"
    );
    assert!(
        extension(&card, adam_a2a::UPLOADS_EXTENSION).is_some(),
        "{card}"
    );
}

#[tokio::test]
async fn an_unknown_profile_is_78_naming_the_variable() {
    for value in ["both", "Coder", "agent"] {
        let (code, text) = output(&[("ADAM_PROFILE", value)]).await;
        assert_eq!(code, Some(78), "{value}: {text}");
        assert!(
            text.contains("ADAM_PROFILE must be one of `chat`, `coder`"),
            "{text}"
        );
    }
}

#[tokio::test]
async fn a_coder_setting_under_chat_is_78_naming_it_and_never_its_value() {
    for (profile, vars) in [(None, "GITHUB_TOKEN"), (Some("chat"), "WORKSPACE_ROOT")] {
        let mut env = vec![(vars, "planted-value-7f3")];
        if let Some(profile) = profile {
            env.push(("ADAM_PROFILE", profile));
        }
        let (code, text) = output(&env).await;
        assert_eq!(code, Some(78), "{vars}: {text}");
        assert!(
            text.contains(vars) && text.contains("`coder` profile"),
            "{text}"
        );
        assert!(!text.contains("planted-value-7f3"), "{text}");
    }
    // What other programs read too is no coder setting: git's own identity is fine under chat.
    let (code, text) = output(&[("GIT_AUTHOR_NAME", "someone")]).await;
    assert_eq!(code, Some(78), "{text}");
    assert!(text.contains("ADAM_AGENT_DIR is required"), "{text}");
}

#[tokio::test]
async fn a_chat_setting_under_coder_is_78_naming_it_and_never_its_value() {
    let (code, text) = output(&[
        ("ADAM_PROFILE", "coder"),
        ("A2A_ALLOW_INSECURE_REMOTES", "planted-value-9c1"),
    ])
    .await;
    assert_eq!(code, Some(78), "{text}");
    assert!(
        text.contains("A2A_ALLOW_INSECURE_REMOTES") && text.contains("`chat` profile"),
        "{text}"
    );
    assert!(!text.contains("planted-value-9c1"), "{text}");
}

/// `--version` and `--help` answer before the profile is checked: a CI runner sets `GITHUB_API_URL`
/// (a `coder` setting) for every step, so the release's check of the binary, and a package's
/// `test do`, ran `adam-agent --version` under the default `chat` profile with it set and got exit 78.
/// A server start is still refused, naming the variable.
#[tokio::test]
async fn version_and_help_answer_whatever_the_environment_holds() {
    for flag in ["--version", "-V", "--help"] {
        let mut cmd = command(&[("GITHUB_API_URL", "https://api.github.com")]);
        cmd.arg(flag);
        let out = cmd.output().await.expect("the binary runs");
        let text = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(0), "{flag}: {text}");
        assert!(text.contains("adam-agent"), "{flag}: {text}");
    }
    let (code, text) = output(&[("GITHUB_API_URL", "https://api.github.com")]).await;
    assert_eq!(code, Some(78), "{text}");
    assert!(text.contains("GITHUB_API_URL"), "{text}");
}
