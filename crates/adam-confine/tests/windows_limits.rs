//! `JobLimits` on a Windows runner (CI job `windows-test`): each limit stops, refuses or says what it
//! cannot. The Unix backends have `tests/conformance.rs`; its commands are `sh` scripts, so these are
//! written for `cmd` and PowerShell. *Unverified* until the job has run.

#![cfg(windows)]

use adam_confine::JobLimits;
use adam_workspace::{Confine, Enforcement, NoConfine, ProcessLimits, Stopped};
use tokio::process::Command;

const MIB: u64 = 1 << 20;

fn powershell(script: &str) -> Command {
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    cmd
}

fn cmd_exe(line: &str) -> Command {
    let mut cmd = Command::new("cmd.exe");
    cmd.args(["/c", line]);
    cmd
}

/// Commits `megabytes` of memory, one megabyte at a time, and says so when it finishes.
fn hog(megabytes: u32) -> Command {
    powershell(&format!(
        "$ErrorActionPreference = 'Stop'; \
         for ($i = 0; $i -lt {megabytes}; $i++) {{ \
           [void][System.Runtime.InteropServices.Marshal]::AllocHGlobal(1MB) }}; \
         'hog-finished'"
    ))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_confined_command_still_runs() {
    let limits = ProcessLimits::new()
        .with_memory(512 * MIB)
        .with_cpu_millicores(1000)
        .with_cpu_seconds(60)
        .with_max_processes(16)
        .with_file_size(MIB);
    let (ran, _) =
        adam_confine_testkit::run_command(&JobLimits::new(), &limits, cmd_exe("echo case-ok"))
            .await;
    assert_eq!(ran.ended.code, Some(0), "{ran:?}");
    assert!(ran.stdout.contains("case-ok"), "{ran:?}");
    assert_eq!(ran.stopped, None, "a command that passed was not stopped");
}

/// The memory-hog proof and its control: unconfined the hog finishes; held to 512 MiB it does not,
/// and the backend says it was the memory.
#[tokio::test(flavor = "multi_thread")]
async fn the_memory_hog_finishes_unconfined_and_is_stopped_confined() {
    let limits = ProcessLimits::new().with_memory(512 * MIB);

    let (free, _) = adam_confine_testkit::run_command(&NoConfine, &limits, hog(1536)).await;
    assert!(
        free.stdout.contains("hog-finished"),
        "control: with no confinement the hog finishes: {free:?}"
    );

    let (held, _) = adam_confine_testkit::run_command(&JobLimits::new(), &limits, hog(1536)).await;
    assert!(
        !held.stdout.contains("hog-finished"),
        "under a job memory limit the hog is stopped: {held:?}"
    );
    assert_eq!(
        held.stopped,
        Some(Stopped::Memory { limit: 512 * MIB }),
        "{held:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_over_its_cpu_time_is_stopped_as_cpu() {
    let limits = ProcessLimits::new().with_cpu_seconds(2);
    let spinner = powershell("while ($true) { }");
    let (ran, _) = adam_confine_testkit::run_command(&JobLimits::new(), &limits, spinner).await;
    assert_eq!(ran.stopped, Some(Stopped::Cpu { seconds: 2 }), "{ran:?}");
}

/// A command may not have more processes than its limit: the second program does not run. The control
/// shows the same line passes under a higher limit.
#[tokio::test(flavor = "multi_thread")]
async fn a_process_over_the_count_is_refused() {
    let line = "ping -n 2 127.0.0.1 >nul";

    let roomy = ProcessLimits::new().with_max_processes(8);
    let (ok, _) = adam_confine_testkit::run_command(&JobLimits::new(), &roomy, cmd_exe(line)).await;
    assert_eq!(ok.ended.code, Some(0), "control: with room it runs: {ok:?}");

    let tight = ProcessLimits::new().with_max_processes(1);
    let (refused, _) =
        adam_confine_testkit::run_command(&JobLimits::new(), &tight, cmd_exe(line)).await;
    assert_ne!(
        refused.ended.code,
        Some(0),
        "the second process was to be refused: {refused:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_ends_the_whole_tree() {
    let mut cmd = cmd_exe("ping -n 60 127.0.0.1 >nul");
    let confined = JobLimits::new()
        .confine(&mut cmd, &ProcessLimits::new())
        .unwrap();
    let mut child = confined
        .spawn(&mut cmd)
        .expect("the job starts it")
        .unwrap();
    confined.stop().await;
    let waited = tokio::time::timeout(std::time::Duration::from_secs(10), child.wait()).await;
    assert!(waited.is_ok(), "the command outlived its job");
}

#[test]
fn describe_says_a_file_size_is_not_enforced() {
    assert_eq!(
        JobLimits::new().describe(),
        Enforcement::Partial(vec!["file size"])
    );
}

#[test]
fn a_limit_windows_cannot_take_is_refused_before_the_command_starts() {
    let mut cmd = cmd_exe("echo never");
    let err = JobLimits::new()
        .confine(&mut cmd, &ProcessLimits::new().with_max_processes(0))
        .unwrap_err();
    assert!(
        matches!(err, adam_workspace::ConfineError::Invalid(_)),
        "{err:?}"
    );
}
