//! A run's worktree (one repository of its workspace): inspect, commit, push.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::code_host::{CodeHost, NewSignedCommit, TreeChange, TreeChangeKind};
use crate::error::{WorkspaceError, WorkspaceResult};
use crate::git::{GitCmd, GitPin};
use crate::repo::RepoRef;
use crate::safe_fs::{self, SlotDir};
use crate::workspace::{Inner, Meta, REMOTE_TRACKING_PREFIX};

/// A run's isolated working tree on its own branch.
///
/// Cheap to clone; clones refer to the same directory. Operations on one
/// worktree are not serialised against each other: drive a run from one task
/// at a time.
#[derive(Clone)]
pub struct Worktree {
    ws: Arc<Inner>,
    run: String,
    /// The slot's directory name in the run's workspace.
    dir: String,
    repo: RepoRef,
    path: PathBuf,
    /// The slot's directory, opened where the slot was checked and held from then on.
    root: Arc<SlotDir>,
    /// The name the work ends up under: the run's own branch, or the pushed branch this worktree
    /// continues (which only [`Worktree::publish`] moves).
    branch: String,
    /// The local branch that is checked out, always the run's own. Empty for a reference.
    local: String,
    /// A reference: a detached checkout of somebody else's repository, read and never written.
    reference: bool,
    mirror: PathBuf,
    /// The worktree's directory in the mirror's `worktrees/`, from the coder's metadata.
    admin: Option<PathBuf>,
    /// Which making of `admin` this is (see [`Worktree::git_dir_generation`]).
    admin_gen: Option<String>,
}

impl fmt::Debug for Worktree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Worktree")
            .field("run", &self.run)
            .field("dir", &self.dir)
            .field("path", &self.path)
            .field("branch", &self.branch)
            .finish_non_exhaustive()
    }
}

/// Author and committer of the commits [`Worktree::commit_all`] makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitIdentity {
    /// `user.name`.
    pub name: String,
    /// `user.email`.
    pub email: String,
}

impl GitIdentity {
    /// Build an identity.
    pub fn new(name: impl Into<String>, email: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            email: email.into(),
        }
    }

    pub(crate) fn validate(&self) -> WorkspaceResult<()> {
        let bad = |s: &str| s.trim().is_empty() || s.contains(['\n', '\r', '<', '>', '\0']);
        if bad(&self.name) || bad(&self.email) {
            return Err(WorkspaceError::Invalid(
                "git identity needs a non-empty name and email without newlines or angle brackets"
                    .to_owned(),
            ));
        }
        Ok(())
    }
}

/// What happened to a file, as reported by `git status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FileStatus {
    /// New and staged.
    Added,
    /// Content changed.
    Modified,
    /// Removed.
    Deleted,
    /// Renamed (the entry carries the new path).
    Renamed,
    /// Copied (the entry carries the new path).
    Copied,
    /// File type changed (e.g. file to symlink).
    TypeChanged,
    /// Not tracked by git.
    Untracked,
    /// Unmerged paths.
    Conflicted,
}

impl std::fmt::Display for FileStatus {
    /// The change in words a person reads: `modified`, `type changed`, ...
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
            Self::Copied => "copied",
            Self::TypeChanged => "type changed",
            Self::Untracked => "untracked",
            Self::Conflicted => "conflicted",
        })
    }
}

/// One entry of [`Worktree::status`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    /// Path relative to the worktree root.
    pub path: String,
    /// The change.
    pub status: FileStatus,
}

/// One file that differs between two commits ([`Worktree::changes_since`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    /// Where the file is now (where it was, for a deleted one), relative to the worktree root.
    pub path: String,
    /// The change: added, modified, deleted, renamed or type changed.
    pub status: FileStatus,
    /// Where a renamed file was.
    pub from: Option<String>,
    /// Lines added; `None` for a file git holds as binary.
    pub added: Option<u32>,
    /// Lines removed; `None` for a file git holds as binary.
    pub removed: Option<u32>,
}

/// Read `git diff --raw --numstat -z`: every file's change, then every file's line counts, each path
/// ended by a NUL (so no path is quoted). A renamed file has two paths, the old one first.
fn parse_changes(out: &[u8]) -> Vec<FileChange> {
    let mut fields = out.split(|b| *b == 0).map(String::from_utf8_lossy);
    let mut changes: Vec<FileChange> = Vec::new();
    let mut counts: HashMap<String, (Option<u32>, Option<u32>)> = HashMap::new();
    while let Some(head) = fields.next() {
        if head.starts_with(':') {
            let letter = head.rsplit(' ').next().and_then(|s| s.chars().next());
            let status = match letter {
                Some('A' | 'C') => FileStatus::Added,
                Some('D') => FileStatus::Deleted,
                Some('R') => FileStatus::Renamed,
                Some('T') => FileStatus::TypeChanged,
                _ => FileStatus::Modified,
            };
            let Some(first) = fields.next() else { break };
            // A copy names two paths as well; copies are not looked for, so none is expected.
            let second = matches!(letter, Some('R' | 'C'))
                .then(|| fields.next())
                .flatten();
            let (path, from) = match second {
                Some(now) => (
                    now,
                    (status == FileStatus::Renamed).then(|| first.into_owned()),
                ),
                None => (first, None),
            };
            changes.push(FileChange {
                path: path.into_owned(),
                status,
                from,
                added: None,
                removed: None,
            });
        } else {
            let mut parts = head.splitn(3, '\t');
            let (Some(added), Some(removed), Some(path)) =
                (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let lines = (added.parse().ok(), removed.parse().ok());
            let path = if path.is_empty() {
                fields.next();
                fields.next().unwrap_or_default().into_owned()
            } else {
                path.to_owned()
            };
            counts.insert(path, lines);
        }
    }
    for change in &mut changes {
        if let Some((added, removed)) = counts.remove(&change.path) {
            (change.added, change.removed) = (added, removed);
        }
    }
    changes
}

impl Worktree {
    /// The worktree that `meta` describes, in the slot `dir`, at `path`, whose directory is `root`.
    pub(crate) fn new(
        ws: Arc<Inner>,
        meta: &Meta,
        dir: String,
        root: Arc<SlotDir>,
        mirror: PathBuf,
    ) -> Self {
        Self {
            ws,
            run: meta.run.clone(),
            dir,
            repo: RepoRef::new(&meta.url, &meta.base_branch),
            path: root.path().to_path_buf(),
            root,
            branch: meta
                .remote_branch
                .clone()
                .unwrap_or_else(|| meta.branch.clone()),
            local: meta.branch.clone(),
            reference: meta.kind.as_deref() == Some(crate::workspace::REFERENCE_KIND),
            admin: meta
                .admin
                .as_deref()
                .filter(|name| is_admin_name(name))
                .map(|name| mirror.join("worktrees").join(name)),
            admin_gen: meta
                .admin
                .as_deref()
                .filter(|name| is_admin_name(name))
                .and(meta.admin_gen.as_deref())
                .filter(|token| crate::workspace::is_generation(token))
                .map(str::to_owned),
            mirror,
        }
    }

    /// The worktree directory: `<root>/workspaces/<run>/<dir>` for a slot of a
    /// [`RunWorkspace`](crate::RunWorkspace), `<root>/worktrees/<run>` for one made by
    /// [`Workspaces::prepare`](crate::Workspaces::prepare).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The worktree's directory, held open: what the coder's own file operations in the worktree
    /// are relative to, so that a command which renames the directory and puts a link at its name
    /// leads them nowhere ([`SlotDir`]).
    pub fn root(&self) -> &Arc<SlotDir> {
        &self.root
    }

    /// The bare mirror this worktree is linked to: `<root>/git/<host>/<owner>/<repo>.git`, or the
    /// person's `<root>/git/p-<label>/<host>/<owner>/<repo>.git` ([`MirrorScope`](crate::MirrorScope)).
    /// The worktree's `.git` file points into it, so a process that is to run `git` in the
    /// worktree (an environment other than the caller's own) must be able to read it.
    pub fn mirror(&self) -> &Path {
        &self.mirror
    }

    /// The name of the worktree's slot in the run's workspace: the repository's name, lowercased
    /// (see [`RunWorkspace::slots`](crate::RunWorkspace::slots)); the same for a worktree made by
    /// [`Workspaces::prepare`](crate::Workspaces::prepare), which is a slot of the legacy layout.
    pub fn dir(&self) -> &str {
        &self.dir
    }

    /// The branch this worktree's work ends up on, which is what a pull request is opened from:
    /// `agent/<run-short-id>`, or, for a worktree made by
    /// [`Workspaces::prepare_continuing`](crate::Workspaces::prepare_continuing), the pushed
    /// branch it continues. It is **not** where [`push`](Self::push) sends the commits: that is
    /// [`local_branch`](Self::local_branch), and the continued branch only receives them through
    /// [`publish`](Self::publish).
    pub fn branch(&self) -> &str {
        &self.branch
    }

    /// The run's own branch, `agent/<run-short-id>`: what is checked out, and what
    /// [`push`](Self::push) publishes.
    pub fn local_branch(&self) -> &str {
        &self.local
    }

    /// The pushed branch this worktree continues, if it continues one
    /// ([`Workspaces::prepare_continuing`](crate::Workspaces::prepare_continuing)): the branch
    /// that [`publish`](Self::publish) moves forward.
    pub fn continues(&self) -> Option<&str> {
        (self.branch != self.local).then_some(self.branch.as_str())
    }

    /// Whether this is a reference: a detached checkout with no branch of its own, which is read and
    /// never written ([`RunWorkspace::add_reference`](crate::RunWorkspace::add_reference)).
    /// [`commit_all`](Self::commit_all), [`push`](Self::push), [`publish`](Self::publish),
    /// [`add_base_checkout`](Self::add_base_checkout) and [`copy_into`](crate::copy_into) refuse it.
    pub fn is_reference(&self) -> bool {
        self.reference
    }

    /// The commit `HEAD` is at: the one a reference was checked out at.
    ///
    /// # Errors
    ///
    /// A git failure.
    pub async fn head_commit(&self) -> WorkspaceResult<String> {
        Ok(self
            .git()
            .args(["rev-parse", "--verify", "HEAD^{commit}"])
            .run()
            .await?
            .stdout_text())
    }

    /// The refusal of a write to a reference, `Ok` for any other worktree.
    fn writable(&self, what: &str) -> WorkspaceResult<()> {
        if self.reference {
            return Err(WorkspaceError::Invalid(format!(
                "{} is a reference: it is read and never changed, so {what} is refused",
                self.dir
            )));
        }
        Ok(())
    }

    /// The run this worktree belongs to.
    pub fn run(&self) -> &str {
        &self.run
    }

    /// The repository, with the base branch the worktree was created from.
    pub fn repo(&self) -> &RepoRef {
        &self.repo
    }

    /// `git` in the worktree, pinned to the git directory the coder recorded for it ([`GitPin`]), or
    /// refusing to run when there is none: never to wherever the slot's `.git` file points, which a
    /// command of the run can rewrite.
    fn git(&self) -> GitCmd {
        let git = self.ws.git().cwd(&self.path);
        match self.git_pin() {
            Some(pin) => git.pinned(pin),
            None => git.refusing(format!(
                "cannot tell which directory of {}/worktrees is the git directory of {}: remove the run's workspace and add the repository again",
                self.mirror.display(),
                self.path.display()
            )),
        }
    }

    /// The worktree's git directory: its directory in the mirror's `worktrees/`, as the coder
    /// recorded it when it made the worktree (not read from the worktree's `.git` file, which a
    /// command of the run can write). `None` when it cannot be told: metadata from before it was
    /// recorded, and a mirror with no or several candidates.
    pub fn git_dir(&self) -> Option<&Path> {
        self.admin.as_deref()
    }

    /// A token that is new each time the coder makes the directory [`git_dir`](Self::git_dir) names.
    /// The name is the same when a slot is removed and added again, the directory is not, and a run
    /// pod's mounts follow the directory it was made with: a caller that records what a pod mounts
    /// records this with the path, and makes the pod again when it changes. `None` for a worktree
    /// made before it was recorded, and without a git directory.
    pub fn git_dir_generation(&self) -> Option<&str> {
        self.admin.as_ref().and(self.admin_gen.as_deref())
    }

    /// Where `git` works for this worktree: [`git_dir`](Self::git_dir) and the mirror, with the
    /// worktree's directory as the work tree. `None` without a git directory.
    pub fn git_pin(&self) -> Option<GitPin> {
        self.admin.as_deref().map(|admin| {
            GitPin::worktree(admin, &self.mirror, &self.path, Arc::clone(&self.root))
                .with_sandbox(self.ws.sandbox())
        })
    }

    /// Changed files: staged, unstaged and untracked (each untracked file
    /// listed individually), from `git status --porcelain=v1 -z`.
    #[tracing::instrument(skip(self), fields(run = %self.run))]
    pub async fn status(&self) -> WorkspaceResult<Vec<ChangedFile>> {
        let out = self
            .git()
            .args(["status", "--porcelain=v1", "-z", "--untracked-files=all"])
            .run()
            .await?;
        Ok(parse_porcelain(&out.stdout))
    }

    /// Whether removing this worktree would lose work: it has changes that are not committed, or
    /// the run's branch has commits that no `origin` ref has (it was never pushed, or was moved
    /// on after the push). A reference never does: it is read and never written.
    ///
    /// The remote-tracking refs are the ones [`push`](Self::push) records, so "pushed" means "the
    /// remote took it", not "a branch of this name exists".
    ///
    /// # Errors
    ///
    /// A git failure. The caller must read it as "unknown", never as "nothing to lose".
    #[tracing::instrument(skip(self), fields(run = %self.run))]
    pub async fn has_unpushed_work(&self) -> WorkspaceResult<bool> {
        if self.reference {
            return Ok(false);
        }
        if !self.status().await?.is_empty() {
            return Ok(true);
        }
        let ahead = self
            .git()
            .args(["rev-list", "-n", "1"])
            .arg(format!("refs/heads/{}", self.local))
            .args(["--not", "--remotes=origin"])
            .run()
            .await?
            .stdout_text();
        Ok(!ahead.is_empty())
    }

    /// `git diff --stat` from the merge-base with `origin/<base_branch>` to the
    /// working tree: committed, staged, unstaged and untracked changes alike.
    ///
    /// Untracked files are counted through a temporary copy of the index, so
    /// the real index is not modified. The copy is made in a directory of the coder's own, outside
    /// the volume, from the index read as a regular file and not through a link (the index is in a
    /// directory the run's commands write): see [`safe_fs`](crate::safe_fs).
    #[tracing::instrument(skip(self), fields(run = %self.run))]
    pub async fn diff_stat(&self) -> WorkspaceResult<String> {
        let base_ref = format!("{REMOTE_TRACKING_PREFIX}{}", self.repo.base_branch);
        let merge_base = self
            .git()
            .args(["merge-base", "HEAD"])
            .arg(&base_ref)
            .run_status()
            .await?;
        // Unrelated histories have no merge-base; compare against the tip.
        let base = if merge_base.success {
            merge_base.stdout_text()
        } else {
            base_ref
        };

        // `git()` has refused already if there is no git directory.
        let Some(admin) = self.git_dir() else {
            return Err(WorkspaceError::Corrupt(
                "the worktree's git directory is not known".to_owned(),
            ));
        };
        let copy = safe_fs::private_copy_in(
            self.ws.private_dir().as_deref(),
            &admin.join("index"),
            safe_fs::MAX_INDEX_COPY,
        )
        .await
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::InvalidInput => {
                WorkspaceError::Corrupt(format!("the worktree's index cannot be used: {e}"))
            }
            _ => WorkspaceError::io("cannot copy the index", e),
        })?;

        self.git()
            .env("GIT_INDEX_FILE", copy.path())
            .args(["add", "-A", "--intent-to-add"])
            .run()
            .await?;
        self.git()
            .env("GIT_INDEX_FILE", copy.path())
            .args([
                "diff",
                "--stat",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
            ])
            .arg(&base)
            .arg("--")
            .run()
            .await
            .map(|out| out.stdout_text())
    }

    /// The commit this run's work begins at: where `HEAD` left the branch the run continues
    /// ([`continues`](Self::continues)), as last fetched, else `origin/<base_branch>`. `None` when
    /// the histories share no commit or the branch is not there.
    ///
    /// The branch a run continues moves to the run's commits when they are published
    /// ([`publish`](Self::publish)), so a caller that asks again later asks before that and keeps the
    /// answer.
    ///
    /// # Errors
    ///
    /// A git failure to start.
    pub async fn start_commit(&self) -> WorkspaceResult<Option<String>> {
        self.fork_point("HEAD", self.continues().unwrap_or(&self.repo.base_branch))
            .await
    }

    async fn fork_point(&self, rev: &str, branch: &str) -> WorkspaceResult<Option<String>> {
        let out = self
            .git()
            .args(["merge-base", rev])
            .arg(format!("{REMOTE_TRACKING_PREFIX}{branch}"))
            .run_status()
            .await?;
        let sha = out.stdout_text();
        Ok((out.success && !sha.is_empty()).then_some(sha))
    }

    /// The files that differ between `start` and `HEAD`, by path, with their line counts. Only what
    /// is committed counts.
    ///
    /// When the work since `start` took in newer commits of `origin/<base_branch>`, the files only
    /// they changed are left out: they are not this run's.
    ///
    /// # Errors
    ///
    /// A git failure, for one a `start` that is not a commit of the repository.
    #[tracing::instrument(skip(self), fields(run = %self.run))]
    pub async fn changes_since(&self, start: &str) -> WorkspaceResult<Vec<FileChange>> {
        let mut changes = self.changes_from(start).await?;
        let base = &self.repo.base_branch;
        let now = self.fork_point("HEAD", base).await?;
        if let Some(now) = now.filter(|now| now != start)
            && self.fork_point(start, base).await?.as_ref() != Some(&now)
        {
            let own: HashSet<String> = self
                .changes_from(&now)
                .await?
                .into_iter()
                .map(|change| change.path)
                .collect();
            changes.retain(|change| own.contains(&change.path));
        }
        Ok(changes)
    }

    async fn changes_from(&self, start: &str) -> WorkspaceResult<Vec<FileChange>> {
        let out = self
            .git()
            .args([
                "diff",
                "--raw",
                "--numstat",
                "-z",
                "--find-renames",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--end-of-options",
                start,
                "HEAD",
                "--",
            ])
            .run()
            .await?;
        Ok(parse_changes(&out.stdout))
    }

    /// Stage everything (`git add -A`) and commit as `author`. Returns the new
    /// commit's sha, or `None` if there was nothing to commit.
    ///
    /// The commit goes onto the run's own branch ([`local_branch`](Self::local_branch)), which is
    /// named and not followed from `HEAD`: `HEAD` is a file in the worktree's directory in the mirror
    /// that a command of the run can write. The branch moves only if its tip is still the one the
    /// commit was made on.
    ///
    /// Hooks and commit signing are disabled.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] for an unusable identity or empty message,
    /// or a git failure.
    #[tracing::instrument(skip(self, message, author), fields(run = %self.run))]
    pub async fn commit_all(
        &self,
        message: &str,
        author: &GitIdentity,
    ) -> WorkspaceResult<Option<String>> {
        self.writable("a commit")?;
        commit_all_in(|| self.git(), message, author, Some(&self.local)).await
    }

    /// Push the run's own branch ([`local_branch`](Self::local_branch), `agent/<run-short-id>`) to
    /// `origin` under the same name and set it as the branch's upstream.
    ///
    /// This is the publication of the run's commits, and it is the same for a worktree that
    /// continues a pushed branch: the run's work goes to its own branch first, and the branch it
    /// continues is only moved by [`publish`](Self::publish), when the caller has decided that work
    /// may be published there (a pull request that is open for that branch must not carry commits
    /// nobody has verified).
    ///
    /// Never forces: pushing a commit the remote already has is a no-op, so
    /// retrying after a lost response is safe. A remote that has diverged is
    /// [`WorkspaceError::Invalid`].
    #[tracing::instrument(skip(self), fields(run = %self.run, branch = %self.local))]
    pub async fn push(&self) -> WorkspaceResult<()> {
        self.writable("a push")?;
        let loc = self.repo.locate()?;
        let auth = self.ws.authorize(&self.repo, &loc).await?;
        // The mirror lock is held from the check of the configuration to the end of the push and
        // of the upstream bookkeeping: what carries the token runs on a configuration that was
        // just checked, and the branch config (the mirror's shared file, which concurrent pushes
        // of different runs would otherwise race on) is written by one at a time. The push is made
        // on the bare mirror: the branch is there, and it needs nothing of the worktree.
        let _guard = self.ws.lock_mirror(&self.mirror).await?;
        let url = loc.remote_url(&self.repo.url);
        self.ws
            .run_network(&self.mirror, url, auth, |git| {
                git.args(["push", "--quiet"])
                    .arg(url)
                    .arg(format!("refs/heads/{0}:refs/heads/{0}", self.local))
            })
            .await?;
        self.record_pushed(&self.local).await;

        self.set_upstream().await?;
        Ok(())
    }

    /// Equivalent of `--set-upstream`, done by hand.
    async fn set_upstream(&self) -> WorkspaceResult<()> {
        let key = |k: &str| format!("branch.{}.{k}", self.local);
        self.ws
            .mirror_git(&self.mirror)
            .args(["config", &key("remote"), "origin"])
            .run()
            .await?;
        self.ws
            .mirror_git(&self.mirror)
            .args([
                "config",
                &key("merge"),
                &format!("refs/heads/{}", self.local),
            ])
            .run()
            .await?;
        Ok(())
    }

    /// Publish the run's branch through the host's API, so that the host signs the commits
    /// ([`CodeHost::create_signed_commit`]), instead of `git push`.
    ///
    /// Each local commit that the remote does not have is replayed, in order, as one commit on the
    /// host with the same message and the same changes, on top of the remote's tip of this branch
    /// (or of `origin/<base_branch>` when the branch is new). A change of many files is still one
    /// commit. The branch is then moved to the last one, **never forced**, and the worktree's
    /// branch is moved onto it (the trees are identical, so the files and the index stay as they
    /// are). The local commits' authors are not sent: that is what lets the host sign.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Unsupported`] when the host cannot sign, or the commits cannot be replayed
    /// (a merge commit, a submodule, a branch that does not descend from the remote's): nothing was
    /// changed on the host, and a caller may push with [`push`](Self::push) instead.
    /// [`WorkspaceError::Conflict`] when the branch moved on the host. [`WorkspaceError::Corrupt`]
    /// if the host's commit does not have the tree of the local one (the host may have commits made
    /// on it that are not the run's): the local branch was not moved.
    #[tracing::instrument(skip(self, host), fields(run = %self.run, branch = %self.local))]
    pub async fn push_signed(&self, host: &dyn CodeHost) -> WorkspaceResult<()> {
        self.writable("a push")?;
        let loc = self.repo.locate()?;
        let auth = self.ws.authorize(&self.repo, &loc).await?;
        let _guard = self.ws.lock_mirror(&self.mirror).await?;
        let unsupported = |why: &str| WorkspaceError::Unsupported(why.to_owned());

        // Where the host's copy of the branch is, as far as this mirror knows: its own tip, or the
        // base it starts from.
        let tracked = |branch: &str| {
            let rev = format!("{REMOTE_TRACKING_PREFIX}{branch}^{{commit}}");
            async move {
                let out = self
                    .git()
                    .args(["rev-parse", "--verify", "--quiet"])
                    .arg(rev)
                    .run_status()
                    .await?;
                let sha = out.stdout_text();
                WorkspaceResult::Ok((out.success && !sha.is_empty()).then_some(sha))
            }
        };
        let parent = match tracked(&self.local).await? {
            Some(tip) => tip,
            None => self
                .base_commit()
                .await?
                .ok_or_else(|| unsupported("the branch has no base commit to build on"))?,
        };
        let head = self.head_commit().await?;
        if head == parent {
            return Ok(());
        }
        let is_ancestor = self
            .git()
            .args(["merge-base", "--is-ancestor"])
            .arg(&parent)
            .arg(&head)
            .run_status()
            .await?;
        if !is_ancestor.success {
            return Err(unsupported(
                "the branch does not descend from the host's copy of it",
            ));
        }
        let listed = self
            .git()
            .args(["rev-list", "--reverse", "--topo-order", "--parents"])
            .arg(format!("{parent}..{head}"))
            .run()
            .await?
            .stdout_text();
        let mut commits: Vec<(String, String)> = Vec::new();
        for line in listed.lines() {
            let mut ids = line.split_whitespace();
            let (Some(commit), Some(before), None) = (ids.next(), ids.next(), ids.next()) else {
                return Err(unsupported(
                    "a commit of the run is a merge or a root commit",
                ));
            };
            commits.push((commit.to_owned(), before.to_owned()));
        }

        // Replay each commit on the host. Nothing is on a branch until the last line.
        let mut onto = parent.clone();
        for (commit, before) in &commits {
            let raw = self
                .git()
                .args(["diff-tree", "-r", "-z", "--no-renames", "--no-commit-id"])
                .arg(before)
                .arg(commit)
                .run()
                .await?
                .stdout;
            let mut changes = Vec::new();
            let mut fields = raw.split(|b| *b == 0).filter(|f| !f.is_empty());
            while let Some(meta) = fields.next() {
                let meta = String::from_utf8_lossy(meta).into_owned();
                let path = fields
                    .next()
                    .map(|p| String::from_utf8_lossy(p).into_owned())
                    .ok_or_else(|| {
                        WorkspaceError::Corrupt("git diff-tree ended in a path".into())
                    })?;
                // ":<old mode> <new mode> <old sha> <new sha> <status>"
                let parts: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
                let [_, new_mode, _, new_sha, status] = parts.as_slice() else {
                    return Err(WorkspaceError::Corrupt(
                        "git diff-tree output not understood".into(),
                    ));
                };
                if *status == "D" {
                    changes.push(TreeChange {
                        path,
                        kind: TreeChangeKind::Delete,
                    });
                    continue;
                }
                if !matches!(*new_mode, "100644" | "100755" | "120000") {
                    return Err(unsupported(&format!(
                        "`{path}` has git mode {new_mode}, which a commit through the API does not carry"
                    )));
                }
                let content = self
                    .git()
                    .args(["cat-file", "blob"])
                    .arg(new_sha)
                    .run()
                    .await?
                    .stdout;
                changes.push(TreeChange {
                    path,
                    kind: TreeChangeKind::Write {
                        mode: (*new_mode).to_owned(),
                        content,
                    },
                });
            }
            let message = self
                .git()
                .args(["log", "-1", "--format=%B"])
                .arg(commit)
                .run()
                .await?
                .stdout_text();
            onto = host
                .create_signed_commit(NewSignedCommit {
                    repo: self.repo.clone(),
                    parent: onto,
                    message,
                    changes,
                })
                .await?;
        }
        host.move_branch(&self.repo, &self.local, &onto).await?;

        // Bring the host's commit here and put the branch on it: the same tree, so nothing in the
        // worktree changes.
        let url = loc.remote_url(&self.repo.url);
        self.ws
            .run_network(&self.mirror, url, auth, |git| {
                git.args(["fetch", "--quiet", "--no-tags"])
                    .arg(url)
                    .arg(format!("refs/heads/{}", self.local))
            })
            .await?;
        let tree_of = |rev: String| async move {
            WorkspaceResult::Ok(
                self.git()
                    .args(["rev-parse", "--verify"])
                    .arg(format!("{rev}^{{tree}}"))
                    .run()
                    .await?
                    .stdout_text(),
            )
        };
        if tree_of(onto.clone()).await? != tree_of(head.clone()).await? {
            return Err(WorkspaceError::Corrupt(format!(
                "the host's commit {onto} does not hold the files of the run's commit {head}; the \
                 local branch was not moved"
            )));
        }
        self.git()
            .args(["update-ref"])
            .arg(format!("refs/heads/{}", self.local))
            .arg(&onto)
            .arg(&head)
            .run()
            .await?;
        self.record_pushed(&self.local).await;
        self.set_upstream().await
    }

    /// Move the branch this worktree continues ([`branch`](Self::branch)) forward to the run's
    /// branch: `git push origin <local>:<branch>`, **never forced**, so the branch only ever gets
    /// this run's commits on top of what it had. A worktree that continues nothing has nothing to
    /// do and returns at once.
    ///
    /// Call it after [`push`](Self::push) (the commits are then on the remote already), once the
    /// work has earned its place on the branch. Repeating it is a no-op.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Conflict`] when the branch has moved on the remote since this worktree
    /// started from it (someone pushed to it: the run's commits are no longer a fast-forward of
    /// it), and it was not touched. Any other push failure as for [`push`](Self::push).
    #[tracing::instrument(skip(self), fields(run = %self.run, branch = %self.branch))]
    pub async fn publish(&self) -> WorkspaceResult<()> {
        self.writable("publishing a branch")?;
        if self.continues().is_none() {
            return Ok(());
        }
        let loc = self.repo.locate()?;
        let auth = self.ws.authorize(&self.repo, &loc).await?;
        let _guard = self.ws.lock_mirror(&self.mirror).await?;
        let url = loc.remote_url(&self.repo.url);
        let pushed = self
            .ws
            .run_network(&self.mirror, url, auth, |git| {
                git.args(["push", "--quiet"]).arg(url).arg(format!(
                    "refs/heads/{}:refs/heads/{}",
                    self.local, self.branch
                ))
            })
            .await;
        match pushed {
            Err(WorkspaceError::Invalid(message))
                if message.contains("non-fast-forward") || message.contains("fetch first") =>
            {
                Err(WorkspaceError::Conflict(format!(
                    "the branch {} moved on the remote since this worktree was started from it, \
                     so this run's commits cannot be added to it without overwriting what was \
                     pushed there; it was not changed",
                    self.branch
                )))
            }
            Err(e) => Err(e),
            Ok(_) => {
                self.record_pushed(&self.branch).await;
                Ok(())
            }
        }
    }

    /// Note in the mirror that `origin/<branch>` is now the run's branch tip, as `git push origin`
    /// would have: the pushes name the URL and not the remote called `origin`, which does not
    /// update the remote-tracking ref by itself, and `@{upstream}` and the next `prepare` read it.
    ///
    /// Best effort: the push has succeeded, and a failure here must not turn it into an error
    /// (the next fetch writes the same ref).
    async fn record_pushed(&self, branch: &str) {
        let noted = async {
            let tip = self
                .git()
                .args(["rev-parse", "--verify", "--quiet"])
                .arg(format!("refs/heads/{}^{{commit}}", self.local))
                .run()
                .await?
                .stdout_text();
            self.ws
                .mirror_git(&self.mirror)
                .args(["update-ref", "--no-deref"])
                .arg(format!("{REMOTE_TRACKING_PREFIX}{branch}"))
                .arg(tip)
                .run()
                .await
        }
        .await;
        if let Err(e) = noted {
            tracing::warn!(error = %e, branch, "cannot record the pushed tip in the mirror");
        }
    }

    /// Hold the lock of this worktree's mirror: the repository state that every run shares (refs,
    /// configuration) is changed by one at a time while it is held. For a caller that writes that
    /// state itself, such as undoing a change a command made to it.
    ///
    /// # Errors
    ///
    /// When the lock cannot be taken (see *Sharing a root between processes* in the README).
    pub async fn lock_mirror(&self) -> WorkspaceResult<MirrorLock> {
        Ok(MirrorLock {
            _guard: self.ws.lock_mirror(&self.mirror).await?,
        })
    }
}

/// A temporary detached checkout of the base branch next to a run's worktree, for running a check
/// on the code the run started from ([`Worktree::add_base_checkout`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseCheckout {
    path: PathBuf,
    commit: String,
    /// The symlinks made to the worktree's ignored files and directories.
    links: Vec<PathBuf>,
}

impl BaseCheckout {
    /// The directory of the checkout: `<run's workspace>/.adam-base/<slot>`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The commit it holds: the base branch's, `origin/<base_branch>`, as it was when it was made.
    pub fn commit(&self) -> &str {
        &self.commit
    }
}

/// Where a run's [`BaseCheckout`]s are, in its workspace; not a slot (slots are listed from metadata).
const BASE_CHECKOUTS_DIR: &str = ".adam-base";

impl Worktree {
    /// The commit `origin/<base_branch>` is at in the mirror, `None` without such a ref.
    ///
    /// # Errors
    ///
    /// A git failure other than a missing ref.
    pub async fn base_commit(&self) -> WorkspaceResult<Option<String>> {
        let rev = format!(
            "{REMOTE_TRACKING_PREFIX}{}^{{commit}}",
            self.repo.base_branch
        );
        let out = self
            .git()
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(&rev)
            .run_status()
            .await?;
        let sha = out.stdout_text();
        Ok((out.success && !sha.is_empty()).then_some(sha))
    }

    /// Check out [`base_commit`](Self::base_commit) detached in `<run's workspace>/.adam-base/<slot>`,
    /// where the run's environment can run a command as it does in the slot. What the slot has and
    /// git ignores (`node_modules`, `target`) is linked in. A leftover is replaced. `None` for a
    /// worktree of the old layout (`<root>/worktrees/<run>`) and without a base commit.
    ///
    /// # Errors
    ///
    /// A git or file system failure.
    #[tracing::instrument(skip(self), fields(run = %self.run))]
    pub async fn add_base_checkout(&self) -> WorkspaceResult<Option<BaseCheckout>> {
        self.writable("a checkout of the base for a check")?;
        let run_dir = self.ws.run_dir(&self.run);
        if self.path.parent() != Some(run_dir.as_path()) {
            return Ok(None);
        }
        let Some(commit) = self.base_commit().await? else {
            return Ok(None);
        };
        let base_dir = run_dir.join(BASE_CHECKOUTS_DIR);
        let path = base_dir.join(&self.dir);
        let leftover = BaseCheckout {
            path: path.clone(),
            commit: commit.clone(),
            links: Vec::new(),
        };
        self.remove_base_checkout(&leftover).await?;
        // The directory of the base checkouts is the run's to write: a link there, to a directory
        // anywhere, would have the checkout made (and later removed) where the link leads.
        make_plain_directory(&base_dir).await?;
        {
            let _guard = self.ws.lock_mirror(&self.mirror).await?;
            self.ws
                .add_linked(
                    &self.mirror,
                    &self.run,
                    &self.base_admin_name(),
                    &path,
                    |cmd, staging| cmd.arg("--detach").arg(staging).arg(&commit),
                )
                .await?;
        }
        let mut checkout = BaseCheckout {
            path,
            commit,
            links: Vec::new(),
        };
        match self.link_ignored(&mut checkout).await {
            Ok(()) => Ok(Some(checkout)),
            Err(e) => {
                let _ = self.remove_base_checkout(&checkout).await;
                Err(e)
            }
        }
    }

    /// Link what this worktree has and git ignores into `checkout`, where the base has nothing of
    /// its own at that path.
    async fn link_ignored(&self, checkout: &mut BaseCheckout) -> WorkspaceResult<()> {
        let listed = self
            .git()
            .args([
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
                "-z",
            ])
            .run()
            .await?;
        for entry in listed.stdout.split(|b| *b == 0).filter(|e| !e.is_empty()) {
            let Ok(entry) = std::str::from_utf8(entry) else {
                continue;
            };
            let relative = Path::new(entry.trim_end_matches('/'));
            if relative.is_absolute()
                || relative
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                continue;
            }
            let (from, to) = (self.path.join(relative), checkout.path.join(relative));
            if tokio::fs::symlink_metadata(&to).await.is_ok() {
                continue;
            }
            if let Some(parent) = to.parent() {
                tokio::fs::create_dir_all(parent).await.map_err(|e| {
                    WorkspaceError::io(format!("cannot make {}", parent.display()), e)
                })?;
            }
            if link_ignored_entry(&from, &to)
                .await
                .map_err(|e| WorkspaceError::io(format!("cannot link {}", to.display()), e))?
            {
                checkout.links.push(to);
            }
        }
        Ok(())
    }

    /// The name of this worktree's base checkout in the mirror's `worktrees/`: the slot's name and
    /// `+base`, after the run (see `admin_name`), so that it is one of the run's and no other's.
    fn base_admin_name(&self) -> String {
        crate::workspace::admin_name(&self.run, &format!("{}+base", self.dir))
    }

    /// Remove a checkout, its links first, and forget it in the mirror: its directory is removed by
    /// name, and nothing else of the mirror is touched (no `git worktree prune`, which judges every
    /// run's directories). Idempotent.
    ///
    /// The checkout is in the run's workspace, where the run's commands can put a link in place of
    /// `.adam-base` or of the checkout. A link is removed and not followed: it is not asked to
    /// `git worktree remove`, which would delete the worktree the link leads to.
    ///
    /// # Errors
    ///
    /// A git or file system failure; the directory is removed whatever git says.
    #[tracing::instrument(skip(self, checkout), fields(run = %self.run))]
    pub async fn remove_base_checkout(&self, checkout: &BaseCheckout) -> WorkspaceResult<()> {
        let run_dir = self.ws.run_dir(&self.run);
        let base_dir = run_dir.join(BASE_CHECKOUTS_DIR);
        let _guard = self.ws.lock_mirror(&self.mirror).await?;
        let forget = || async {
            crate::workspace::remove_dir_if_exists(
                &self.mirror.join("worktrees").join(self.base_admin_name()),
            )
            .await
        };
        if let Ok(meta) = tokio::fs::symlink_metadata(&base_dir).await
            && !meta.is_dir()
        {
            crate::safe_fs::remove_link(&base_dir).await.map_err(|e| {
                WorkspaceError::io("cannot remove a link in the run's workspace", e)
            })?;
            return forget().await;
        }
        if let Ok(meta) = tokio::fs::symlink_metadata(&checkout.path).await
            && !meta.is_dir()
        {
            crate::safe_fs::remove_link(&checkout.path)
                .await
                .map_err(|e| {
                    WorkspaceError::io("cannot remove a link in the run's workspace", e)
                })?;
            return forget().await;
        }
        for link in &checkout.links {
            let _ = crate::safe_fs::remove_link(link).await;
        }
        if tokio::fs::symlink_metadata(&checkout.path).await.is_ok() {
            let _ = self
                .ws
                .mirror_git(&self.mirror)
                .args(["worktree", "remove", "--force"])
                .arg(&checkout.path)
                .run_status()
                .await?;
        }
        crate::workspace::remove_dir_if_exists(&checkout.path).await?;
        forget().await
    }
}

/// Make `to` a symbolic link to `from`. Whether a link was made.
#[cfg(unix)]
async fn link_ignored_entry(from: &Path, to: &Path) -> std::io::Result<bool> {
    tokio::fs::symlink(from, to).await?;
    Ok(true)
}

/// No link is made on Windows, and the base checkout does not hold what git ignores in the slot (the
/// installed dependencies). A symbolic link needs a privilege that a user does not have by default, and a
/// junction (which needs none) is made by an API that this crate does not use, since it forbids `unsafe`.
/// The checkout is whole as git sees it; what a check needs of the ignored files it installs itself.
#[cfg(windows)]
#[allow(clippy::unused_async)]
async fn link_ignored_entry(_from: &Path, _to: &Path) -> std::io::Result<bool> {
    Ok(false)
}

/// `path` as a directory of its own: made when it is not there, and a link or a file in its place
/// is removed first.
async fn make_plain_directory(path: &Path) -> WorkspaceResult<()> {
    if let Ok(meta) = tokio::fs::symlink_metadata(path).await {
        if meta.is_dir() {
            return Ok(());
        }
        crate::safe_fs::remove_link(path)
            .await
            .map_err(|e| WorkspaceError::io(format!("cannot remove {}", path.display()), e))?;
    }
    tokio::fs::create_dir_all(path)
        .await
        .map_err(|e| WorkspaceError::io(format!("cannot make {}", path.display()), e))
}

/// Stage everything (`git add -A`) and commit as `author`, in the repository `git` runs in: the
/// sha, or `None` when there was nothing to commit. What [`Worktree::commit_all`] and
/// [`Scratch::commit_all`](crate::Scratch::commit_all) do.
///
/// With `branch` (a worktree's own branch) the commit is made with plumbing onto
/// `refs/heads/<branch>`, whatever `HEAD` says: the worktree's `HEAD` is a file in the worktree's
/// directory in the mirror, which the run's commands can write, and a `git commit` follows it. A
/// run that pointed it at another run's branch would have the coder commit its files there. The
/// new commit's parent is the branch's tip, and the branch moves only if it is still there
/// (`update-ref` with the old value).
pub(crate) async fn commit_all_in(
    git: impl Fn() -> GitCmd,
    message: &str,
    author: &GitIdentity,
    branch: Option<&str>,
) -> WorkspaceResult<Option<String>> {
    author.validate()?;
    if message.trim().is_empty() {
        return Err(WorkspaceError::Invalid(
            "commit message is empty".to_owned(),
        ));
    }
    git().args(["add", "-A"]).run().await?;
    if let Some(branch) = branch {
        return commit_staged_on(git, message, author, &format!("refs/heads/{branch}")).await;
    }
    let staged = git()
        .args([
            "diff",
            "--cached",
            "--quiet",
            "--no-ext-diff",
            "--no-textconv",
        ])
        .run_status()
        .await?;
    match staged.code {
        Some(0) => return Ok(None),
        Some(1) => {}
        _ => {
            return Err(WorkspaceError::Corrupt(
                "cannot tell whether anything is staged".to_owned(),
            ));
        }
    }
    git()
        .config("user.name", &author.name)
        .config("user.email", &author.email)
        .args(["commit", "--quiet", "-m"])
        .arg(message)
        .run()
        .await?;
    let sha = git().args(["rev-parse", "HEAD"]).run().await?;
    Ok(Some(sha.stdout_text()))
}

/// What `git commit` does for the index, onto `reference`, named and not followed from `HEAD`:
/// the tree of the index, a commit on the reference's tip, and the reference moved to it.
async fn commit_staged_on(
    git: impl Fn() -> GitCmd,
    message: &str,
    author: &GitIdentity,
    reference: &str,
) -> WorkspaceResult<Option<String>> {
    let tip = git()
        .args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("{reference}^{{commit}}"))
        .run()
        .await?
        .stdout_text();
    let tree = git().arg("write-tree").run().await?.stdout_text();
    let tip_tree = git()
        .args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("{tip}^{{tree}}"))
        .run()
        .await?
        .stdout_text();
    if tree == tip_tree {
        return Ok(None);
    }
    let commit = git()
        .config("user.name", &author.name)
        .config("user.email", &author.email)
        .args(["commit-tree", &tree, "-p", &tip, "-m"])
        .arg(message)
        .run()
        .await?
        .stdout_text();
    let subject = message.lines().next().unwrap_or_default();
    git()
        .args(["update-ref", "-m"])
        .arg(format!("commit: {subject}"))
        .arg(reference)
        .arg(&commit)
        .arg(&tip)
        .run()
        .await?;
    Ok(Some(commit))
}

/// The lock of a mirror, held by [`Worktree::lock_mirror`] until it is dropped.
#[must_use = "the lock is released when this is dropped"]
pub struct MirrorLock {
    _guard: crate::workspace::MirrorGuard,
}

/// Parse `git status --porcelain=v1 -z`: `XY <path>\0`, plus an extra
/// `<orig-path>\0` entry after renames and copies.
pub(crate) fn parse_porcelain(bytes: &[u8]) -> Vec<ChangedFile> {
    let mut files = Vec::new();
    let mut entries = bytes.split(|b| *b == 0).filter(|e| !e.is_empty());
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        let (x, y) = (entry[0], entry[1]);
        let path = String::from_utf8_lossy(&entry[3..]).into_owned();
        if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
            entries.next(); // original path
        }
        let status = match (x, y) {
            (b'!', b'!') => continue,
            (b'?', b'?') => FileStatus::Untracked,
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => FileStatus::Conflicted,
            (b'R', _) | (_, b'R') => FileStatus::Renamed,
            (b'C', _) | (_, b'C') => FileStatus::Copied,
            (b'A', _) => FileStatus::Added,
            (b'D', _) | (_, b'D') => FileStatus::Deleted,
            (b'T', _) | (_, b'T') => FileStatus::TypeChanged,
            _ => FileStatus::Modified,
        };
        files.push(ChangedFile { path, status });
    }
    files
}

/// Whether `name` can be the name of a directory in the mirror's `worktrees/`: one plain path
/// component. The name is read from the coder's metadata, but a path is built from it.
pub(crate) fn is_admin_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_parsing() {
        let raw = b" M src/lib.rs\0A  new.rs\0?? untracked dir/f.txt\0R  renamed.rs\0old.rs\0 D gone.rs\0UU merge.rs\0!! ignored\0";
        let got = parse_porcelain(raw);
        let want = [
            ("src/lib.rs", FileStatus::Modified),
            ("new.rs", FileStatus::Added),
            ("untracked dir/f.txt", FileStatus::Untracked),
            ("renamed.rs", FileStatus::Renamed),
            ("gone.rs", FileStatus::Deleted),
            ("merge.rs", FileStatus::Conflicted),
        ];
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (g, (path, status)) in got.iter().zip(want) {
            assert_eq!((g.path.as_str(), g.status), (path, status));
        }
    }

    #[test]
    fn a_status_is_said_in_words() {
        assert_eq!(FileStatus::Modified.to_string(), "modified");
        assert_eq!(FileStatus::TypeChanged.to_string(), "type changed");
    }

    #[test]
    fn identity_is_validated() {
        assert!(
            GitIdentity::new("Ada", "ada@example.com")
                .validate()
                .is_ok()
        );
        assert!(GitIdentity::new("", "a@b").validate().is_err());
        assert!(GitIdentity::new("A <x>", "a@b").validate().is_err());
    }
}
