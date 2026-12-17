//! The job `release.yml` waits for exists in `coder.yml`.
//!
//! `release.yml`'s gate polls the jobs API for a `coder.yml` job by its `name:` (the API offers nothing
//! stabler) and passes only when that job succeeded on the tag's commit. When `coder.yml` split its
//! image job in two and renamed it, the name `release.yml` waited for stopped existing, so no release
//! could pass the gate. The name is a contract: this check reads it from `release.yml`'s `JOB:` and
//! fails when `coder.yml` has no job with exactly that `name:`.

use anyhow::{Result, bail};

use crate::util::read;

/// The job named by `JOB:` in the release workflow, or why there is not exactly one.
pub fn job_of(release: &str) -> Result<String, String> {
    let jobs: Vec<&str> = release
        .lines()
        .filter_map(|l| {
            let t = l.trim_start();
            t.strip_prefix("JOB:").map(str::trim_start)
        })
        .collect();
    match jobs.as_slice() {
        [] => Err("release.yml has no JOB: line naming the coder.yml job it waits for".into()),
        [""] => Err("release.yml has no JOB: line naming the coder.yml job it waits for".into()),
        [one] => Ok((*one).to_string()),
        _ => Err("release.yml has more than one JOB: line; the gate waits for one job".into()),
    }
}

/// A job's `name:` is indented four spaces, directly under its id; a step's is deeper.
pub fn has_job(coder: &str, job: &str) -> bool {
    let want = format!("    name: {job}");
    coder.lines().any(|l| l == want)
}

pub fn run() -> Result<()> {
    let job = match job_of(&read(".github/workflows/release.yml")?) {
        Ok(j) => j,
        Err(m) => bail!("{m}"),
    };
    if !has_job(&read(".github/workflows/coder.yml")?, &job) {
        eprintln!(
            "release.yml waits for the coder.yml job named '{job}', and coder.yml has no job with that name."
        );
        eprintln!("Rename one to match the other: the name is a contract between the two files.");
        bail!("gate-job: no such job");
    }
    println!("coder.yml has the job '{job}' that release.yml waits for");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_job_is_read_from_the_one_job_line() {
        assert_eq!(
            job_of("env:\n  JOB: push the image\n").unwrap(),
            "push the image"
        );
    }

    #[test]
    fn no_job_line_and_two_job_lines_fail() {
        assert!(
            job_of("env:\n  X: 1\n")
                .unwrap_err()
                .contains("no JOB: line")
        );
        assert!(
            job_of("  JOB: a\n  JOB: b\n")
                .unwrap_err()
                .contains("more than one")
        );
    }

    #[test]
    fn only_a_job_level_name_counts() {
        let coder = "jobs:\n  a:\n    name: push the image\n    steps:\n      - name: other\n        name: x\n";
        assert!(has_job(coder, "push the image"));
        assert!(!has_job(coder, "other"));
        assert!(!has_job(coder, "push the"));
    }
}
