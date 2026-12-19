//! Windows (ADR 0114): type-check what the slices have ported for `x86_64-pc-windows-gnu`.
//!
//! - Every ported crate must check clean, with its tests. A Unix-only API anywhere in one fails this.
//!   adam-git-sandbox is one since slice 4 and adam-workspace since slice 7: every file of each has a
//!   Windows implementation, or a test that is Unix only for a stated reason (`#[cfg(unix)]` on the
//!   test, never on the code).
//! - adam-engine is one since slice 8, checked as a library (`--lib`): its tests need a C compiler
//!   for the target (`ring`, `aws-lc`), which this runner has not. Its tests are built and run by
//!   `windows-test`, on a Windows runner. Its Windows port is `adam-code-tools`, which it uses for
//!   the file tools of the local agent.
//! - adam-store-sqlite is one since slice 10: its lock is `File::try_lock` (`LockFileEx` on Windows). The bundled
//!   SQLite is a C build, so this check gives the C compiler and archiver of the target the no-op `true`: nothing is
//!   compiled or linked here, only type-checked. `windows-test` builds SQLite for real on a Windows runner.
//! - adam-code-tools is one since slice 11, with its unit tests: a test of a Unix-only feature (the permission
//!   bits, a FIFO, `/proc`, a non-UTF-8 name) is `#[cfg(unix)]`, each with its reason; the symbolic-link and
//!   file-identity tests run on both (`src/test_support.rs`).
//! - adam-confine is one since slice 10 of ADR 0114: its Unix modules are `#[cfg(unix)]`, its Windows backend (`JobLimits`)
//!   is a Job Object per command, and the tests of both are checked.
//! - No file is tolerated: there is no list of files that fail. A crate that is not in `PORTED` has
//!   not been ported.
//!
//! `self-test` plants a Unix-only import in the client of the sandbox, in the Windows slot directory
//! of adam-workspace, in the Job Object backend of adam-confine, in a file of its library that slice 7 ported, in one of its integration
//! tests and in the file tools of adam-code-tools that slice 8 ported, its command runner that slice 9 ported and the lock of adam-store-sqlite that slice 10 ported, and expects the check to fail
//! for each.

use anyhow::{Result, bail};
use clap::ValueEnum;

use crate::util::{Cmd, FileGuard};

const TARGET: &str = "x86_64-pc-windows-gnu";
const PORTED: [&str; 9] = [
    "adam-owner-pipe",
    "adam-process-job",
    "adam-confine",
    "adam-beneath-root",
    "adam-git-sandbox",
    "adam-workspace",
    "adam-engine",
    "adam-store-sqlite",
    "adam-code-tools",
];
const PLANTED: &str = "use std::os::unix::fs::PermissionsExt as _;\n";
const SELF_TEST_FILES: [&str; 8] = [
    "crates/adam-confine/src/windows.rs",
    "crates/adam-git-sandbox/src/client.rs",
    "crates/adam-workspace/src/safe_fs/slot_dir/windows.rs",
    "crates/adam-workspace/src/environment.rs",
    "crates/adam-workspace/tests/workspace.rs",
    "crates/adam-code-tools/src/find.rs",
    "crates/adam-code-tools/src/shell.rs",
    "crates/adam-store-sqlite/src/lib.rs",
];

#[derive(Clone, Copy, Default, ValueEnum)]
pub enum Mode {
    /// Check every ported crate
    #[default]
    Check,
    /// Plant a Unix-only import in eight files and expect the check to fail for each
    SelfTest,
}

/// `server` builds the allocator (a C build) and the binaries: a C build needs the target's C
/// compiler, which the runner has not. A crate that takes the library, as adam-workspace does,
/// takes it without them.
fn flags(pkg: &str) -> Vec<&'static str> {
    if pkg == "adam-git-sandbox" {
        vec!["--no-default-features"]
    } else {
        Vec::new()
    }
}

/// What of the crate is checked: its library and tests, or the library alone where a dev-dependency
/// needs a C compiler for the target (adam-engine; its tests run in `windows-test`).
fn what(pkg: &str) -> &'static str {
    if pkg == "adam-engine" {
        "--lib"
    } else {
        "--tests"
    }
}

fn check_cmd(pkg: &str) -> Cmd {
    let mut c = Cmd::new("cargo")
        // CI sets CARGO_TERM_COLOR=always; the error lines are matched as plain text.
        .env("CARGO_TERM_COLOR", "never")
        .args(["check", "-p", pkg]);
    c = c.args(flags(pkg));
    if pkg == "adam-store-sqlite" {
        // Type-checked, not built: the bundled SQLite's C build gets a no-op compiler and archiver.
        c = c
            .env("CC_x86_64_pc_windows_gnu", "true")
            .env("AR_x86_64_pc_windows_gnu", "true");
    }
    c.args([what(pkg), "--locked", "--target", TARGET])
}

fn check() -> Result<()> {
    for pkg in PORTED {
        println!("windows-check: {pkg} must check clean");
        check_cmd(pkg).run()?;
    }
    Ok(())
}

/// The output of the first crate that fails to check, or `None` when all pass.
fn check_captured() -> Result<Option<String>> {
    for pkg in PORTED {
        let out = check_cmd(pkg).capture()?;
        if !out.success() {
            return Ok(Some(out.combined()));
        }
    }
    Ok(None)
}

/// Plants a Unix-only import at the end of `file` and expects the check to fail because of it.
fn plant(file: &str) -> Result<()> {
    let guard = FileGuard::new(file)?;
    guard.write(&format!("{}{PLANTED}", guard.original()))?;
    let Some(out) = check_captured()? else {
        bail!("windows-check: self-test: the check passed with a Unix-only import in {file}");
    };
    // It must fail because of the planted line, not for another reason.
    if !out.contains(file) {
        bail!("windows-check: self-test: the check failed, but not in {file}\n{out}");
    }
    drop(guard);
    println!("windows-check: self-test: the check fails when {file} uses a Unix-only API");
    Ok(())
}

pub fn run(mode: Mode) -> Result<()> {
    match mode {
        Mode::Check => check(),
        Mode::SelfTest => {
            for file in SELF_TEST_FILES {
                plant(file)?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_sandbox_drops_its_default_features() {
        assert_eq!(flags("adam-git-sandbox"), ["--no-default-features"]);
        for pkg in PORTED.iter().filter(|p| **p != "adam-git-sandbox") {
            assert!(flags(pkg).is_empty(), "{pkg}");
        }
    }

    #[test]
    fn the_command_checks_the_crate_with_its_tests_for_the_windows_target() {
        assert_eq!(
            check_cmd("adam-workspace").line(),
            "+ cargo check -p adam-workspace --tests --locked --target x86_64-pc-windows-gnu"
        );
        assert_eq!(
            check_cmd("adam-git-sandbox").line(),
            "+ cargo check -p adam-git-sandbox --no-default-features --tests --locked --target x86_64-pc-windows-gnu"
        );
    }

    #[test]
    fn the_engine_is_checked_as_a_library_and_the_others_with_their_tests() {
        assert_eq!(
            check_cmd("adam-engine").line(),
            "+ cargo check -p adam-engine --lib --locked --target x86_64-pc-windows-gnu"
        );
        for pkg in PORTED.iter().filter(|p| **p != "adam-engine") {
            assert_eq!(what(pkg), "--tests", "{pkg}");
        }
    }

    #[test]
    fn the_store_is_checked_with_its_tests_and_the_sqlite_build_is_not_run() {
        assert_eq!(
            check_cmd("adam-store-sqlite").line(),
            "+ cargo check -p adam-store-sqlite --tests --locked --target x86_64-pc-windows-gnu"
        );
        assert!(PORTED.contains(&"adam-store-sqlite"));
    }

    #[test]
    fn the_code_tools_are_checked_with_their_unit_tests() {
        assert_eq!(
            check_cmd("adam-code-tools").line(),
            "+ cargo check -p adam-code-tools --tests --locked --target x86_64-pc-windows-gnu"
        );
    }

    #[test]
    fn the_planted_line_is_a_unix_only_import() {
        assert!(PLANTED.starts_with("use std::os::unix::"));
        assert!(PLANTED.ends_with('\n'));
    }

    #[test]
    fn every_self_test_file_exists() {
        for f in SELF_TEST_FILES {
            assert!(crate::util::root().join(f).is_file(), "{f}");
        }
    }
}
