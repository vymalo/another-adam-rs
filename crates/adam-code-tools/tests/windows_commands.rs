//! A command runs on Windows in a Job Object, and its whole process tree is ended on a timeout, a
//! cancel and `kill_group` (ADR 0114, slice 9). They run in CI's `windows-test` job only: the shell is
//! the `bash.exe` (else `sh.exe`) on `PATH`, as for `adam-workspace`.
//!
//! These are an integration test, not unit tests, because the unit tests of this crate do not build for Windows
//! yet (see the README). A command that starts a second process and keeps it alive tests the tree: a
//! survivor would create `survivor` in the working directory, after the timeout has passed.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::time::{Duration, Instant};

use adam_code_tools::shell::{GroupKill, run_in, shell_spec, spawn_prepared, try_kill_group};
use adam_runtime::CancelToken;
use adam_workspace::{EnvSession as _, LocalSession};

/// A background process that would create `survivor` after `delay` seconds, and a foreground one
/// that keeps the command running.
fn tree(delay: u64) -> String {
    format!("(sleep {delay}; touch survivor) & echo started; sleep 60")
}

#[tokio::test]
async fn a_command_runs_in_the_job_and_reports_its_exit_code_and_output() {
    let dir = tempfile::tempdir().unwrap();
    let out = run_in(
        &LocalSession,
        shell_spec(dir.path(), "echo ran; exit 3"),
        Duration::from_secs(60),
        1024,
        &CancelToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(out.exit_code, Some(3), "{out:?}");
    assert!(!out.timed_out);
    assert!(out.tail.contains("ran"), "{:?}", out.tail);
}

#[tokio::test]
async fn a_timeout_ends_the_whole_tree() {
    let dir = tempfile::tempdir().unwrap();
    // Time for a login shell to start and print; the background process outlives the timeout.
    let timeout = Duration::from_secs(5);
    let delay = 8;
    let started = Instant::now();
    let out = run_in(
        &LocalSession,
        shell_spec(dir.path(), &tree(delay)),
        timeout,
        1024,
        &CancelToken::new(),
    )
    .await
    .unwrap();
    assert!(out.timed_out, "{out:?}");
    assert!(out.tail.contains("started"), "{:?}", out.tail);
    assert!(
        started.elapsed() < timeout + Duration::from_secs(5),
        "it returned after the timeout, not after the sleeps"
    );
    tokio::time::sleep_until((started + timeout + Duration::from_secs(delay + 1)).into()).await;
    assert!(
        !dir.path().join("survivor").exists(),
        "the background process was ended with the job"
    );
}

#[tokio::test]
async fn a_cancel_ends_the_whole_tree_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let cancel = CancelToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(4)).await;
        stopper.cancel();
    });
    let started = Instant::now();
    let result = run_in(
        &LocalSession,
        shell_spec(dir.path(), &tree(8)),
        Duration::from_secs(60),
        1024,
        &cancel,
    )
    .await;
    assert!(result.is_err(), "a cancelled run is an error: {result:?}");
    assert!(started.elapsed() < Duration::from_secs(10));
    tokio::time::sleep_until((started + Duration::from_secs(10)).into()).await;
    assert!(!dir.path().join("survivor").exists());
}

#[tokio::test]
async fn a_spawned_command_is_in_a_job_that_kill_group_ends() {
    let dir = tempfile::tempdir().unwrap();
    let prepared = LocalSession
        .prepare(&shell_spec(dir.path(), "sleep 60"))
        .unwrap();
    let mut child = spawn_prepared(&prepared).unwrap();
    let pid = child.id().expect("the command runs");
    assert!(
        tokio::time::timeout(Duration::from_millis(500), child.wait())
            .await
            .is_err(),
        "the command was to still run"
    );

    assert_eq!(try_kill_group(pid).await, GroupKill::Killed);

    let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .expect("the job ended the command")
        .unwrap();
    assert!(!status.success());
    assert_eq!(
        try_kill_group(pid).await,
        GroupKill::Gone,
        "a job that was ended is gone"
    );
}
