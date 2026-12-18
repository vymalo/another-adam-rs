//! `Worktree::push_signed`: the run's commits are replayed on the host through its API (a fake host
//! here, which makes them on a bare repository with git's plumbing), the branch is moved to them,
//! and the worktree follows.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use adam_workspace::{
    CodeHost, GitIdentity, NewPullRequest, NewSignedCommit, PullRequest, RepoRef, StaticToken,
    TreeChange, TreeChangeKind, WorkspaceError, Workspaces,
};
use async_trait::async_trait;
use tempfile::TempDir;

fn git_env(dir: &Path, args: &[&str], stdin: Option<&[u8]>, index: Option<&Path>) -> Vec<u8> {
    use std::io::Write as _;
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Signing Host")
        .env("GIT_AUTHOR_EMAIL", "host@example.com")
        .env("GIT_COMMITTER_NAME", "Signing Host")
        .env("GIT_COMMITTER_EMAIL", "host@example.com")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    let mut child = cmd.spawn().expect("git runs");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.unwrap_or_default())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn git(dir: &Path, args: &[&str]) -> String {
    String::from_utf8_lossy(&git_env(dir, args, None, None))
        .trim()
        .to_owned()
}

/// A code host that signs: it makes each commit on the bare repository `remote` with its own
/// identity (`Signing Host`), as GitHub makes a commit with no author of its own.
struct FakeHost {
    remote: PathBuf,
    scratch: TempDir,
    /// Refuse every branch move as a non-fast-forward.
    diverged: bool,
    /// Do not implement the signing methods at all.
    unsupported: bool,
}

#[async_trait]
impl CodeHost for FakeHost {
    async fn open_pull_request(&self, _: NewPullRequest) -> Result<PullRequest, WorkspaceError> {
        unreachable!()
    }
    async fn find_pull_request(
        &self,
        _: &RepoRef,
        _: &str,
    ) -> Result<Option<PullRequest>, WorkspaceError> {
        unreachable!()
    }
    async fn find_pull_request_on_head(
        &self,
        _: &RepoRef,
        _: &str,
    ) -> Result<Option<PullRequest>, WorkspaceError> {
        unreachable!()
    }
    async fn comment_on_pull_request(
        &self,
        _: &RepoRef,
        _: u64,
        _: &str,
    ) -> Result<(), WorkspaceError> {
        unreachable!()
    }

    async fn create_signed_commit(&self, new: NewSignedCommit) -> Result<String, WorkspaceError> {
        if self.unsupported {
            return Err(WorkspaceError::Unsupported("no signing here".into()));
        }
        let index = self.scratch.path().join("index");
        let _ = std::fs::remove_file(&index);
        git_env(
            &self.remote,
            &["read-tree", &new.parent],
            None,
            Some(&index),
        );
        for change in &new.changes {
            match &change.kind {
                TreeChangeKind::Write { mode, content } => {
                    let blob = String::from_utf8(git_env(
                        &self.remote,
                        &["hash-object", "-w", "--stdin"],
                        Some(content),
                        None,
                    ))
                    .unwrap();
                    git_env(
                        &self.remote,
                        &[
                            "update-index",
                            "--add",
                            "--cacheinfo",
                            &format!("{mode},{},{}", blob.trim(), change.path),
                        ],
                        None,
                        Some(&index),
                    );
                }
                TreeChangeKind::Delete => {
                    // Mode 0 in `--index-info` removes the path (no work tree needed).
                    git_env(
                        &self.remote,
                        &["update-index", "--index-info"],
                        Some(format!("0 {}\t{}\n", "0".repeat(40), change.path).as_bytes()),
                        Some(&index),
                    );
                }
            }
        }
        let tree =
            String::from_utf8(git_env(&self.remote, &["write-tree"], None, Some(&index))).unwrap();
        let commit = String::from_utf8(git_env(
            &self.remote,
            &[
                "commit-tree",
                tree.trim(),
                "-p",
                &new.parent,
                "-m",
                &new.message,
            ],
            None,
            None,
        ))
        .unwrap();
        Ok(commit.trim().to_owned())
    }

    async fn move_branch(
        &self,
        _: &RepoRef,
        branch: &str,
        commit: &str,
    ) -> Result<(), WorkspaceError> {
        if self.diverged {
            return Err(WorkspaceError::Conflict("not a fast forward".into()));
        }
        git(
            &self.remote,
            &["update-ref", &format!("refs/heads/{branch}"), commit],
        );
        Ok(())
    }
}

struct Env {
    tmp: TempDir,
    remote: PathBuf,
    repo: RepoRef,
    ws: Workspaces,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("remote.git");
        let seed = tmp.path().join("seed");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::create_dir_all(seed.join("src")).unwrap();
        git(
            &remote,
            &["init", "--bare", "--quiet", "--initial-branch=main"],
        );
        git(&seed, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(seed.join("README.md"), "hello\n").unwrap();
        std::fs::write(seed.join("src/lib.rs"), "fn main() {}\n").unwrap();
        std::fs::write(seed.join("old.txt"), "old\n").unwrap();
        git(&seed, &["add", "-A"]);
        git(&seed, &["commit", "--quiet", "-m", "seed"]);
        git(
            &seed,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&seed, &["push", "--quiet", "origin", "main"]);
        let repo = RepoRef::new(remote.to_str().unwrap(), "main");
        let ws = Workspaces::new(
            tmp.path().join("workspaces"),
            Arc::new(StaticToken::new("ghp_FAKEtoken0123456789abcdefghijklmnop")),
        );
        Self {
            tmp,
            remote,
            repo,
            ws,
        }
    }

    fn host(&self, diverged: bool, unsupported: bool) -> FakeHost {
        FakeHost {
            remote: self.remote.clone(),
            scratch: tempfile::tempdir_in(self.tmp.path()).unwrap(),
            diverged,
            unsupported,
        }
    }
}

fn bot() -> GitIdentity {
    GitIdentity::new(
        "another-coder[bot]",
        "42+another-coder[bot]@users.noreply.github.com",
    )
}

#[tokio::test]
async fn a_multi_file_commit_is_one_commit_on_the_host_and_the_worktree_follows() {
    let env = Env::new();
    let host = env.host(false, false);
    let wt = env.ws.prepare(&env.repo, "run-signed-1").await.unwrap();

    std::fs::write(wt.path().join("new.txt"), "new\n").unwrap();
    std::fs::write(wt.path().join("src/lib.rs"), "fn main() { run(); }\n").unwrap();
    std::fs::remove_file(wt.path().join("old.txt")).unwrap();
    wt.commit_all("feat: one change, three files", &bot())
        .await
        .unwrap()
        .unwrap();
    let local_tree = git(wt.path(), &["rev-parse", "HEAD^{tree}"]);

    wt.push_signed(&host).await.unwrap();

    let branch = wt.local_branch().to_owned();
    let tip = git(&env.remote, &["rev-parse", &format!("refs/heads/{branch}")]);
    assert_eq!(
        git(
            &env.remote,
            &["rev-list", "--count", &format!("main..{tip}")]
        ),
        "1"
    );
    assert_eq!(
        git(&env.remote, &["rev-parse", &format!("{tip}^{{tree}}")]),
        local_tree
    );
    // The host's commit, not the run's: no author of ours rides along.
    assert_eq!(
        git(&env.remote, &["log", "-1", "--format=%an", &tip]),
        "Signing Host"
    );
    assert_eq!(git(wt.path(), &["rev-parse", "HEAD"]), tip);
    assert!(wt.status().await.unwrap().is_empty());
    assert!(!wt.has_unpushed_work().await.unwrap());
    assert_eq!(
        git(wt.path(), &["rev-parse", &format!("origin/{branch}")]),
        tip
    );
}

#[tokio::test]
async fn several_commits_are_replayed_in_order_and_a_later_one_goes_on_top() {
    let env = Env::new();
    let host = env.host(false, false);
    let wt = env.ws.prepare(&env.repo, "run-signed-4").await.unwrap();
    std::fs::write(wt.path().join("a.txt"), "a\n").unwrap();
    wt.commit_all("feat: first", &bot()).await.unwrap().unwrap();
    std::fs::write(wt.path().join("b.txt"), "b\n").unwrap();
    wt.commit_all("fix: second", &bot()).await.unwrap().unwrap();
    wt.push_signed(&host).await.unwrap();

    let branch = wt.local_branch().to_owned();
    let first_tip = git(&env.remote, &["rev-parse", &format!("refs/heads/{branch}")]);
    assert_eq!(
        git(
            &env.remote,
            &["log", "--format=%s", &format!("main..{first_tip}")]
        ),
        "fix: second\nfeat: first"
    );

    std::fs::write(wt.path().join("c.txt"), "c\n").unwrap();
    wt.commit_all("chore: third", &bot())
        .await
        .unwrap()
        .unwrap();
    wt.push_signed(&host).await.unwrap();
    let tip = git(&env.remote, &["rev-parse", &format!("refs/heads/{branch}")]);
    assert_eq!(
        git(&env.remote, &["rev-parse", &format!("{tip}^")]),
        first_tip
    );
    assert_eq!(git(wt.path(), &["rev-parse", "HEAD"]), tip);
}

#[tokio::test]
async fn a_branch_the_host_will_not_move_is_a_conflict_and_the_worktree_is_untouched() {
    let env = Env::new();
    let host = env.host(true, false);
    let wt = env.ws.prepare(&env.repo, "run-signed-2").await.unwrap();
    std::fs::write(wt.path().join("new.txt"), "new\n").unwrap();
    wt.commit_all("feat: x", &bot()).await.unwrap().unwrap();
    let before = git(wt.path(), &["rev-parse", "HEAD"]);

    let err = wt.push_signed(&host).await.unwrap_err();
    assert!(matches!(err, WorkspaceError::Conflict(_)), "{err:?}");
    assert_eq!(git(wt.path(), &["rev-parse", "HEAD"]), before);
}

#[tokio::test]
async fn a_host_that_cannot_sign_is_unsupported_and_pushes_nothing() {
    let env = Env::new();
    let host = env.host(false, true);
    let wt = env.ws.prepare(&env.repo, "run-signed-3").await.unwrap();
    std::fs::write(wt.path().join("new.txt"), "new\n").unwrap();
    wt.commit_all("feat: x", &bot()).await.unwrap().unwrap();

    let err = wt.push_signed(&host).await.unwrap_err();
    assert!(matches!(err, WorkspaceError::Unsupported(_)), "{err:?}");
    assert!(git(&env.remote, &["branch", "--list", "agent/*"]).is_empty());
}

#[allow(dead_code)]
fn _types(_: TreeChange) {}
