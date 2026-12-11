//! A command starts in a process that is already nicer than the niceness commands are given (ADR 0065).
//!
//! Commands run at nice 10. `setpriority` may lower a process's priority, never raise it for itself, so in a
//! process that is already at nice 19 (a build run at idle priority, a test run under `nice`) asking for 10 fails
//! with `EACCES`, and **no command could start**. The niceness is now the larger of the two.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Stdio;

use adam_confine::Rlimits;
use adam_workspace::{Confine, ProcessLimits};
use tokio::process::Command;

const CHILD: &str = "ADAM_TEST_AT_NICE_19";

/// Run as a child of `nice -n 19` (the test binary again, this test alone): the real check.
#[tokio::test]
async fn a_command_starts_in_a_process_that_is_already_at_nice_19() {
    if std::env::var_os(CHILD).is_some() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg("echo started; cat /proc/self/stat | cut -d' ' -f19");
        let held = Rlimits::new()
            .confine(&mut cmd, &ProcessLimits::new())
            .unwrap();
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let out = cmd.output().await.expect("the command starts");
        held.stop().await;
        let said = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            out.status.success(),
            "{said} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(said.starts_with("started"), "{said}");
        // Not nicer than the process it came from.
        assert_eq!(said.lines().nth(1).map(str::trim), Some("19"), "{said}");
        return;
    }
    let me = std::env::current_exe().unwrap();
    let out = std::process::Command::new("nice")
        .args(["-n", "19"])
        .arg(me)
        .args([
            "--exact",
            "a_command_starts_in_a_process_that_is_already_at_nice_19",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
