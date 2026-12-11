//! A command's login shell in the sandbox (ADR 0116). The commands run as `bash -lc`, and a login shell reads the
//! machine's startup files: `/etc/profile` and everything in `/etc/profile.d`. Those are the desktop's, not the
//! sandbox's, and some start programs the sandbox refuses by design: on Ubuntu an input-method script logs through
//! `systemd-cat`, which opens the journal's unix socket, and every command printed "Failed to create stream fd:
//! Operation not permitted" before its own output, which led a model to think the command tool itself was denied.
//!
//! With a mount namespace the sandbox makes `/etc/profile` and `/etc/profile.d` its own and empty (the `PATH` the
//! login files would give is the sandbox's, set before the shell starts), so none of it runs.
//!
//! With `ADAM_TEST_REQUIRE_SANDBOX` set a machine that cannot make the full sandbox fails these tests.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Stdio;
use std::sync::Arc;

use adam_confine::{Sandbox, SandboxPolicy};
use adam_workspace::{Confine, ProcessLimits};
use tokio::process::Command;

const HELPER: &str = env!("CARGO_BIN_EXE_adam-sandbox-exec");

fn required() -> bool {
    std::env::var("ADAM_TEST_REQUIRE_SANDBOX").is_ok_and(|v| !v.is_empty())
}

struct Fx {
    base: tempfile::TempDir,
}

impl Fx {
    fn new() -> Self {
        let base = tempfile::Builder::new()
            .prefix("adam-login")
            .tempdir()
            .unwrap();
        for d in ["home/.cargo/bin", "work", "troot"] {
            std::fs::create_dir_all(base.path().join(d)).unwrap();
        }
        Self { base }
    }

    fn sandbox(&self) -> Option<Arc<Sandbox>> {
        let policy = SandboxPolicy::new(
            self.base.path().join("work"),
            self.base.path().join("troot"),
        )
        .with_home(self.base.path().join("home"))
        .with_helper(HELPER);
        let sb = adam_confine::sandbox_best_effort(policy);
        let got = sb.isolation();
        if got.is_full() {
            return Some(sb);
        }
        assert!(
            !required(),
            "ADAM_TEST_REQUIRE_SANDBOX is set but the full sandbox is not available here: {got}"
        );
        eprintln!("SKIPPED: the full sandbox is not available here: {got}");
        None
    }

    /// `shell` with `args`, in the sandbox: (exit code, stdout, stderr).
    async fn run(&self, sb: &Sandbox, shell: &str, args: &[&str]) -> (Option<i32>, String, String) {
        let mut cmd = Command::new(shell);
        cmd.args(args).current_dir(self.base.path().join("work"));
        let held = sb.confine(&mut cmd, &ProcessLimits::new()).unwrap();
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let out = cmd.output().await.unwrap();
        held.stop().await;
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

/// The control of the next test: on a machine whose login files print something, a login shell **outside** the
/// sandbox shows what the sandbox must not.
#[tokio::test]
async fn a_login_shell_in_the_sandbox_prints_nothing_before_the_commands_output() {
    let fx = Fx::new();
    let Some(sb) = fx.sandbox() else { return };
    for shell in ["bash", "sh"] {
        let (code, out, err) = fx.run(&sb, shell, &["-lc", "echo ONLY-THIS"]).await;
        assert_eq!(code, Some(0), "{shell}: {err}");
        assert_eq!(out.trim(), "ONLY-THIS", "{shell}");
        assert_eq!(
            err, "",
            "{shell}: a login shell must not print what the machine's startup files print"
        );
    }
}

#[tokio::test]
async fn the_machines_login_startup_files_do_not_run_and_the_toolchains_stay_on_path() {
    let fx = Fx::new();
    let Some(sb) = fx.sandbox() else { return };
    let (code, out, err) = fx
        .run(
            &sb,
            "bash",
            &[
                "-lc",
                "ls /etc/profile.d | wc -l; grep -c . /etc/profile; echo PATH=$PATH",
            ],
        )
        .await;
    assert_eq!(code, Some(0), "{err}");
    let mut lines = out.lines();
    assert_eq!(
        lines.next(),
        Some("0"),
        "no startup file of the machine is there: {out}"
    );
    // One comment line: `grep -c .` counts the non-empty lines of the sandbox's own `/etc/profile`.
    assert_eq!(lines.next(), Some("1"), "{out}");
    let path = lines.next().unwrap();
    let cargo_bin = fx.base.path().join("home/.cargo/bin");
    assert!(
        path.contains(&cargo_bin.to_string_lossy().into_owned()),
        "the toolchains stay on PATH: {path}"
    );
    assert!(path.contains("/usr/bin"), "{path}");
}

/// A shell that is not a login shell is as it was.
#[tokio::test]
async fn a_shell_that_is_not_a_login_shell_is_untouched() {
    let fx = Fx::new();
    let Some(sb) = fx.sandbox() else { return };
    let (code, out, err) = fx.run(&sb, "bash", &["-c", "echo $0; echo $PATH"]).await;
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("/usr/bin"));
}
