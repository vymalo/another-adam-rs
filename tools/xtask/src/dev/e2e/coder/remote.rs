//! What the git server of the dev stack holds, and which repositories it was asked for.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use super::outcome::Pushed;
use super::{Run, Variant};
use crate::dev::a2a::fetch;
use crate::util::{Cmd, Report, TempDir, env_or};

/// git's tree with no file in it.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Its address for this machine.
pub struct GitServer(pub String);

impl GitServer {
    /// Whether it has the repository `<owner>/<name>`. An owner with no repository is a 404.
    pub fn lists(&self, repo: &str) -> Result<bool> {
        let (owner, name) = repo.split_once('/').context("a repository has an owner")?;
        let work = TempDir::new("listing")?;
        let answer = fetch(&work, &format!("{}/__repos/{owner}/", self.0), "", None, 30)?;
        if answer.code == 404 {
            return Ok(false);
        }
        if let Some(problem) = answer.problem() {
            bail!("the git server's listing of {owner}: {problem}");
        }
        let listing = answer.json();
        let all = listing.as_array().context("the listing is no list")?;
        Ok(all
            .iter()
            .any(|r: &Value| r["name"] == format!("{name}.git")))
    }

    fn clone(&self, repo: &str, branch: &str, into: &Path) -> Result<()> {
        let url = format!("{}/{repo}.git", self.0);
        let clone = ["clone", "-q", "--branch", branch, &url];
        let out = Cmd::new("git").args(clone).arg(into).capture()?;
        if !out.success() {
            bail!("clone {branch} of {repo}: {}", out.stderr.trim());
        }
        Ok(())
    }
}

/// How many lines of the git server's access log name `local/library`.
pub fn library_requests() -> Result<usize> {
    let command = env_or(
        "GIT_SERVER_LOGS",
        "docker compose logs --no-color git-server",
    );
    let logs = Cmd::new("sh").args(["-c", &command]).capture()?;
    if !logs.success() {
        bail!(
            "cannot read the git server's log (GIT_SERVER_LOGS names a command that prints it): {}",
            logs.stderr.trim()
        );
    }
    let lines = logs.stdout.lines();
    Ok(lines.filter(|l| l.contains("/local/library.git")).count())
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Cmd::new("git").arg("-C").arg(dir).args(args).capture()?;
    if !out.success() {
        bail!("git {}: {}", args.join(" "), out.stderr.trim());
    }
    Ok(out.stdout.trim().into())
}

fn check_file(report: &mut Report, dir: &Path, name: &str, want: &str) {
    let got = std::fs::read_to_string(dir.join(name)).ok();
    let got = got.as_deref().map(str::trim_end);
    report.check(
        got == Some(want),
        format!("{name} on the branch is '{want}'"),
        format!("{name} on the branch is {got:?}, want '{want}'"),
    );
}

/// The branch is at the commit, with the file of the task.
pub fn check(report: &mut Report, run: &Run, server: &GitServer, pushed: &Pushed) -> Result<()> {
    let work = TempDir::new("clones")?;
    let clone = work.path().join("branch");
    server.clone(&run.repo, &pushed.branch, &clone)?;
    let head = git(&clone, &["rev-parse", "HEAD"])?;
    report.check(
        head == pushed.commit,
        format!(
            "the git server has the branch {} at that commit",
            pushed.branch
        ),
        format!(
            "the branch is at {head}, the artifact says {}",
            pushed.commit
        ),
    );
    let tree = git(&clone, &["rev-parse", "HEAD^{tree}"])?;
    report.check(
        tree == pushed.tree,
        "the tree that was checked is the tree that was pushed",
        format!(
            "the pushed tree is {tree}, the checks ran on {}",
            pushed.tree
        ),
    );
    match run.variant {
        Variant::Default | Variant::Files => check_file(report, &clone, "hello.txt", "hello"),
        Variant::SecondRepo => check_file(report, &clone, "hello.txt", "hello from library"),
        Variant::Scratch | Variant::CreateRepo => {
            check_file(report, &clone, "fib.sh", "echo 0 1 1 2 3 5 8");
            check_main(report, run, server, &work.path().join("main"))?;
        }
    }
    Ok(())
}

/// The repository was empty. The coder gave it one commit of nothing, to be the base of the pull request, and that is all
/// main holds: the work went to the branch.
fn check_main(report: &mut Report, run: &Run, server: &GitServer, dir: &Path) -> Result<()> {
    server.clone(&run.repo, "main", dir)?;
    let tree = git(dir, &["rev-parse", "HEAD^{tree}"])?;
    let commits = git(dir, &["rev-list", "--count", "HEAD"])?;
    report.check(
        tree == EMPTY_TREE && commits == "1",
        "main is the one empty commit the coder gave the new repository",
        format!("main has {commits} commit(s) and the tree {tree}, want one empty commit"),
    );
    Ok(())
}
