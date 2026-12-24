//! macOS: the tests that run on a Mac (CI job `macos-test`). Run it there; on another system the macOS-only
//! tests are not built. A new macOS test goes into this file, never only into `.github/workflows/ci.yml`.
//!
//! - adam-confine: `DarwinBackground` (rlimits, background priority, the memory watchdog) and the Seatbelt
//!   sandbox, attacked: each escape runs without the sandbox first, where it must work. The lint runs here
//!   too, because no Linux job compiles this code.

use anyhow::Result;

use crate::util::Cmd;

fn commands() -> Vec<Cmd> {
    vec![
        Cmd::new("cargo").args([
            "clippy",
            "-p",
            "adam-confine",
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ]),
        // `--no-fail-fast`: one failing suite must not hide the others.
        Cmd::new("cargo").args(["test", "-p", "adam-confine", "--locked", "--no-fail-fast"]),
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
    fn the_lint_then_the_tests() {
        let lines: Vec<String> = commands().iter().map(Cmd::line).collect();
        assert_eq!(
            lines,
            [
                "+ cargo clippy -p adam-confine --all-targets --locked -- -D warnings",
                "+ cargo test -p adam-confine --locked --no-fail-fast",
            ]
        );
    }
}
