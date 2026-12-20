//! Windows (ADR 0114): the tests that run on a Windows runner (CI job `windows-test`). Run it there;
//! on another system the Windows-only tests are not built. A new Windows test goes into this file,
//! never only into `.github/workflows/ci.yml`.
//!
//! - adam-owner-pipe, adam-process-job and adam-beneath-root: the named pipe's access control, a Job
//!   Object that takes its child tree with it, the open beneath a handle.
//! - adam-confine (slice 10): `JobLimits`, a Job Object per command: a memory cap kills, a process count is
//!   refused, a CPU time limit stops, `describe()` says what is not enforced.
//! - adam-git-sandbox: its suites. `--no-default-features`: the server binaries and `tests/relay.rs`
//!   are not built here. The tests that need a shell script, a signal or a socket file are Unix only,
//!   each with its reason.
//! - adam-workspace (slice 7): its unit and integration tests. The git sandbox they use is built by
//!   the test itself (`testing_sandbox`), with its defaults. The tests that read `/proc`, make a
//!   named pipe in a directory or copy a symbolic link are Unix only, each with its reason.
//! - adam-engine (slice 8): its unit and integration tests, built here because `windows-check` only
//!   type-checks them. The tests that need a command or a link are Unix only, each with its reason. The
//!   resume tests (slice 12) run here: a killed process (`TerminateProcess`) resumes its run over the SQLite
//!   store, whose lock `LockFileEx` the system releases when the process dies. Two Windows tests show that a command runs and that a timeout
//!   kills its tree (slice 9).
//! - adam-scenarios: the `@windows` scenarios of `features/confine`, which Linux does not list.
//! - adam-store-sqlite (slice 10): its unit and integration tests, with its lock on `LockFileEx`. The
//!   symbolic-link test is Unix only, for it needs a privilege on Windows; a path with `..` is tested on both.
//! - adam-code-tools (slice 11): its unit tests and `tests/windows_commands.rs` (slice 9). The symbolic-link tests
//!   run here (the runner has the privilege) and assert that Windows refuses every link on a read. The tests of the permission bits, a FIFO, `/proc` and a non-UTF-8
//!   name are Unix only, each with its reason.

use anyhow::Result;

use crate::util::Cmd;

fn commands() -> Vec<Cmd> {
    vec![
        Cmd::new("cargo").args([
            "test",
            "-p",
            "adam-owner-pipe",
            "-p",
            "adam-process-job",
            "-p",
            "adam-beneath-root",
            "--locked",
        ]),
        // `--no-fail-fast`: one failing suite must not hide the others.
        Cmd::new("cargo").args(["test", "-p", "adam-confine", "--locked", "--no-fail-fast"]),
        Cmd::new("cargo").args([
            "test",
            "-p",
            "adam-git-sandbox",
            "--no-default-features",
            "--locked",
        ]),
        // `--no-fail-fast`: one failing suite must not hide the others.
        Cmd::new("cargo").args(["test", "-p", "adam-workspace", "--locked", "--no-fail-fast"]),
        Cmd::new("cargo").args(["test", "-p", "adam-engine", "--locked", "--no-fail-fast"]),
        // `--no-fail-fast`: one failing suite must not hide the others.
        Cmd::new("cargo").args([
            "test",
            "-p",
            "adam-store-sqlite",
            "--locked",
            "--no-fail-fast",
        ]),
        // `--no-fail-fast`: one failing suite must not hide the others.
        Cmd::new("cargo").args([
            "test",
            "-p",
            "adam-code-tools",
            "--locked",
            "--no-fail-fast",
        ]),
        // The `@windows` scenarios (`features/confine`) are listed on Windows only.
        Cmd::new("cargo").args(["test", "-p", "adam-scenarios", "--locked", "--no-fail-fast"]),
    ]
}

pub fn run() -> Result<()> {
    for c in commands() {
        c.run()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_eight_test_runs() {
        let lines: Vec<String> = commands().iter().map(Cmd::line).collect();
        assert_eq!(
            lines,
            [
                "+ cargo test -p adam-owner-pipe -p adam-process-job -p adam-beneath-root --locked",
                // `--no-fail-fast`: one failing suite must not hide the others.
                "+ cargo test -p adam-confine --locked --no-fail-fast",
                "+ cargo test -p adam-git-sandbox --no-default-features --locked",
                // `--no-fail-fast`: one failing suite must not hide the others.
                "+ cargo test -p adam-workspace --locked --no-fail-fast",
                "+ cargo test -p adam-engine --locked --no-fail-fast",
                // `--no-fail-fast`: one failing suite must not hide the others.
                "+ cargo test -p adam-store-sqlite --locked --no-fail-fast",
                // `--no-fail-fast`: one failing suite must not hide the others.
                "+ cargo test -p adam-code-tools --locked --no-fail-fast",
                "+ cargo test -p adam-scenarios --locked --no-fail-fast",
            ]
        );
    }
}
