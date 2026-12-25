//! The dev stack's hook program (`dev/hooks/no-git-push.sh`, ADR 0050 slices P1 and P2) decides
//! every way the coder has to push, through the real adapter and the real file the stack mounts.
//! `cargo xtask dev e2e hooks` runs the same program in the compose stack; this test is its unit: each shape
//! of call is decided here, so the e2e only has to show that the wiring holds.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // tests assert by unwrapping

use std::path::PathBuf;

use adam_plugin::{Decision, HookSet, HookedCall};
use adam_service::HooksSettings;
use serde_json::{Value, json};

/// The set the dev stack's file makes for the coder: the program started and asked hello.
fn dev_set() -> HookSet {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../dev/hooks/hooks.json");
    let file = file.canonicalize().expect("dev/hooks/hooks.json exists");
    let lookup = |name: &str| match name {
        "ADAM_HOOKS_FILE" => Some(file.display().to_string()),
        "HOOKS_ALLOW_PROGRAMS" => Some("true".to_owned()),
        _ => None,
    };
    let mut problems = Vec::new();
    let settings = HooksSettings::parse(&lookup, &mut problems);
    assert!(problems.is_empty(), "{problems:?}");
    settings
        .hook_set_for("coder", str::to_owned)
        .expect("the dev program starts")
}

fn decide(set: &HookSet, tool: &str, mut arguments: Value) -> Decision {
    set.before_tool(&mut HookedCall {
        tool,
        arguments: &mut arguments,
    })
    .unwrap_or_else(|e| panic!("{tool} {arguments}: the program did not decide: {e}"))
}

fn refused(decision: &Decision) -> bool {
    matches!(decision, Decision::Deny(reason) if reason.contains("denies a push"))
}

#[test]
fn every_way_to_push_is_refused_with_a_reason() {
    let set = dev_set();
    // The tools that push by themselves.
    for tool in ["commit_and_push", "publish_scratch"] {
        let decision = decide(&set, tool, json!({}));
        assert!(refused(&decision), "{tool}: {decision:?}");
    }
    // A command that names `git` and `push`, in the shapes a model writes.
    for command in [
        "git push",
        "git push origin HEAD",
        "git   push --force origin main",
        "git -C /work/repo push",
        "cd repo && git push",
        "GIT_TRACE=1 git push origin x",
        "git send-pack origin main",
        "echo done; git\tpush",
    ] {
        for tool in ["run_command", "run"] {
            let decision = decide(&set, tool, json!({ "command": command }));
            assert!(refused(&decision), "{tool} {command:?}: {decision:?}");
        }
    }
}

#[test]
fn everything_else_goes_on() {
    let set = dev_set();
    for (tool, arguments) in [
        ("run_command", json!({"command": "ls -la"})),
        ("run_command", json!({"command": "git status"})),
        ("run_command", json!({"command": "cargo test"})),
        ("read_file", json!({"path": "git-push-notes.md"})),
        (
            "write_file",
            json!({"path": "a.txt", "content": "git push"}),
        ),
        ("run_checks", json!({})),
    ] {
        let decision = decide(&set, tool, arguments.clone());
        assert_eq!(decision, Decision::Continue, "{tool} {arguments}");
    }
}

/// The model chooses a call's arguments. Words in them that look like the protocol's own lines must
/// neither stop the program nor let a push through, and the program's name (which has `git` and
/// `push` in it) must not refuse a call that does not push.
#[test]
fn the_arguments_of_a_call_cannot_steer_the_program() {
    let set = dev_set();
    let decision = decide(
        &set,
        "run_command",
        json!({"command": "ls", "type": "shutdown", "note": {"type": "hello"}}),
    );
    assert_eq!(decision, Decision::Continue);
    // The program is still there and still refuses.
    let decision = decide(
        &set,
        "run_command",
        json!({"command": "git push", "type": "shutdown"}),
    );
    assert!(refused(&decision), "{decision:?}");
    let decision = decide(&set, "commit_and_push", json!({"type": "event", "id": "9"}));
    assert!(refused(&decision), "{decision:?}");
}

/// Fail closed (ADR 0050, decision 8): a program that is not there never lets a push through. The
/// deployment's file that names it refuses to start the process (exit 78 in a binary).
#[test]
fn a_program_that_is_not_there_does_not_start_the_process() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("hooks.json");
    std::fs::write(
        &file,
        r#"{"programs":[{"name":"no-git-push","command":"./not-there.sh",
            "agents":["coder"],"points":{"decide":["tool.before"]}}]}"#,
    )
    .unwrap();
    let lookup = |name: &str| match name {
        "ADAM_HOOKS_FILE" => Some(file.display().to_string()),
        "HOOKS_ALLOW_PROGRAMS" => Some("true".to_owned()),
        _ => None,
    };
    let mut problems = Vec::new();
    let settings = HooksSettings::parse(&lookup, &mut problems);
    assert!(problems.is_empty(), "{problems:?}");
    let error = settings
        .hook_set_for("coder", str::to_owned)
        .expect_err("a program that cannot start is an error, not an empty set");
    assert_eq!(
        adam_error::Classify::class(&error),
        adam_error::ErrorClass::Invalid
    );
}
