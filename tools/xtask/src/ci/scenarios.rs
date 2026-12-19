//! The Gherkin scenarios of `adam-scenarios`, one nextest test each (CI job `scenarios`). A new
//! check goes into this file, never only into `.github/workflows/ci.yml`.
//!
//! The `ci` profile has no retries, so a flaky scenario fails the job. A scenario tagged for one OS
//! runs on that OS only. `--no-tests=fail` makes a run that lists nothing fail.

use anyhow::Result;

use crate::util::Cmd;

fn command() -> Cmd {
    Cmd::new("cargo").args([
        "nextest",
        "run",
        "-p",
        "adam-scenarios",
        "--locked",
        "--profile",
        "ci",
        "--no-tests=fail",
    ])
}

pub fn run() -> Result<()> {
    command().run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nextest_runs_the_crate_on_the_ci_profile() {
        assert_eq!(
            command().line(),
            "+ cargo nextest run -p adam-scenarios --locked --profile ci --no-tests=fail"
        );
    }
}
