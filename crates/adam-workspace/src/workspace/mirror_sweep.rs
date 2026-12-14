//! The sweep of idle mirrors (ADR 0041, the amendment on decision 3, issue 122).
//!
//! A mirror is a full bare clone, made on the first run of a repository (or of a person on it) and
//! kept. Nothing else removes one, so the volume grows with people times repositories, and the
//! shared mirrors of the layout before `PERSON_MODE` stay for good. [`Workspaces::sweep_idle_mirrors`]
//! removes the mirrors nobody has used for a while. It is off unless the deployment sets
//! `MIRROR_IDLE_TTL` (`coder.workspace.mirror_idle_ttl`).
//!
//! **Idle** is the age of the mirror's lock file `<mirror>.lock`: every operation on a mirror takes
//! that lock, and taking it stamps the file (see `Inner::lock_path`). The sweep itself does not.
//!
//! **In use**, and so never removed, is a mirror for which any of these holds. Each is read again
//! under the mirror's own lock, so a run that starts during the sweep either keeps the mirror or
//! makes it again from the remote:
//!
//! * its lock is held, by this process or another one on the same volume (the sweep never waits);
//! * `worktrees/` of the mirror has an entry: a run's workspace, finished or not, still has a
//!   worktree on it. A finished run's workspace goes with the run janitor, so the mirror becomes
//!   idle after it;
//! * a local `agent/*` branch has commits no `origin` ref has: the only copy of unpushed work
//!   (ADR 0065 decision 7);
//! * anything about it cannot be read: when in doubt the mirror stays.
//!
//! The lock file stays when a mirror goes: removing it would let two processes lock two different
//! files of one name.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::{Inner, Workspaces, mirror_lock_path};
use crate::error::{WorkspaceError, WorkspaceResult};

/// How deep under `git/` a mirror can be: `p-<label>/<host>/<owner>/<repo>.git` is four, and a host
/// with a group of sub-groups a few more.
const MAX_DEPTH: usize = 8;

/// What one sweep of idle mirrors did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MirrorSweep {
    /// The mirrors removed, as paths under `<root>/git/`.
    pub removed: Vec<PathBuf>,
    /// The mirrors left because they are in use (a lock held, a worktree on it, unpushed commits).
    pub in_use: usize,
    /// The mirrors left because they were used within the idle time.
    pub fresh: usize,
    /// The mirrors the sweep could not judge or remove (the reason is logged).
    pub failed: usize,
}

impl Workspaces {
    /// Remove the mirrors, of every person and the shared ones, that no operation has locked for
    /// longer than `idle` and that are not in use (a held lock, an entry in its `worktrees/`, or a
    /// local `agent/*` commit with no `origin` ref keeps a mirror). A mirror
    /// that goes is made again from the remote by the next run that needs it. Never touches a run's
    /// workspace, its notes or the lock files.
    ///
    /// A handle that does not keep person mirrors sweeps the same way: the scope of the handle
    /// does not matter, the sweep reads the whole `git/` directory.
    ///
    /// # Errors
    ///
    /// I/O errors listing `git/`. A mirror that fails is counted in [`MirrorSweep::failed`], and
    /// the sweep goes on.
    #[tracing::instrument(skip(self))]
    pub async fn sweep_idle_mirrors(&self, idle: Duration) -> WorkspaceResult<MirrorSweep> {
        let git_dir = self.inner.root().join("git");
        let mirrors = list_mirrors(&git_dir).await?;
        let mut report = MirrorSweep::default();
        for mirror in mirrors {
            match self.inner.sweep_one_mirror(&mirror, idle).await {
                Ok(Verdict::Removed) => {
                    let relative = mirror.strip_prefix(&git_dir).unwrap_or(&mirror);
                    report.removed.push(relative.to_owned());
                }
                Ok(Verdict::InUse) => report.in_use += 1,
                Ok(Verdict::Fresh) => report.fresh += 1,
                Err(e) => {
                    tracing::warn!(error = %e, "cannot sweep a mirror; it stays");
                    report.failed += 1;
                }
            }
        }
        Ok(report)
    }
}

enum Verdict {
    Removed,
    InUse,
    Fresh,
}

impl Inner {
    async fn sweep_one_mirror(&self, mirror: &Path, idle: Duration) -> WorkspaceResult<Verdict> {
        // A first look without the lock: most mirrors of a busy deployment are fresh.
        if !is_idle(mirror, idle).await {
            return Ok(Verdict::Fresh);
        }
        let Some(_guard) = self.try_lock_mirror(mirror).await? else {
            return Ok(Verdict::InUse);
        };
        // Again under the lock: a run may have used the mirror since.
        if !is_idle(mirror, idle).await {
            return Ok(Verdict::Fresh);
        }
        if has_worktree_entries(mirror).await? || self.has_unpushed_branches(mirror).await? {
            return Ok(Verdict::InUse);
        }
        // `remove_dir_all` does not follow a link inside the mirror; the mirror itself must be a
        // plain directory, not a link a run's command put in its place.
        let meta = tokio::fs::symlink_metadata(mirror)
            .await
            .map_err(|e| WorkspaceError::io("cannot read a mirror to sweep", e))?;
        if !meta.is_dir() {
            return Err(WorkspaceError::Corrupt(
                "a mirror to sweep is not a plain directory".to_owned(),
            ));
        }
        tokio::fs::remove_dir_all(mirror)
            .await
            .map_err(|e| WorkspaceError::io("cannot remove an idle mirror", e))?;
        Ok(Verdict::Removed)
    }

    /// Whether a local `agent/*` branch has commits no `origin` ref has. A git failure is "yes".
    async fn has_unpushed_branches(&self, mirror: &Path) -> WorkspaceResult<bool> {
        let out = self
            .mirror_git(mirror)
            .args(["rev-list", "-n", "1", "--branches=agent/*"])
            .args(["--not", "--remotes=origin"])
            .run_status()
            .await?;
        Ok(!out.success || !out.stdout_text().is_empty())
    }

    /// The lock of `mirror`, or `None` when someone holds it. Does not stamp the lock file, and
    /// never waits.
    async fn try_lock_mirror(&self, mirror: &Path) -> WorkspaceResult<Option<super::MirrorGuard>> {
        let Ok(local) = self.lock_for(mirror).try_lock_owned() else {
            return Ok(None);
        };
        let path = mirror_lock_path(mirror);
        let file = tokio::task::spawn_blocking(move || -> io::Result<Option<std::fs::File>> {
            let file = match std::fs::OpenOptions::new().write(true).open(&path) {
                Ok(file) => file,
                // No lock file: no operation ever took the lock; create it as everyone does.
                Err(e) if e.kind() == io::ErrorKind::NotFound => std::fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(&path)?,
                Err(e) => return Err(e),
            };
            match file.try_lock() {
                Ok(()) => Ok(Some(file)),
                Err(std::fs::TryLockError::WouldBlock) => Ok(None),
                Err(std::fs::TryLockError::Error(e)) => Err(e),
            }
        })
        .await
        .map_err(|e| WorkspaceError::io("the mirror lock task failed", io::Error::other(e)))?
        .map_err(|e| {
            WorkspaceError::io(
                "cannot lock the mirror (does the volume support file locks?)",
                e,
            )
        })?;
        Ok(file.map(|file| super::MirrorGuard {
            _file: file,
            _local: local,
        }))
    }
}

/// Whether nothing used the mirror for `idle`: the newer of its lock file's and its `HEAD`'s
/// modification time is older than that. Unreadable times count as used.
async fn is_idle(mirror: &Path, idle: Duration) -> bool {
    let mut newest: Option<SystemTime> = None;
    for path in [mirror_lock_path(mirror), mirror.join("HEAD")] {
        if let Ok(meta) = tokio::fs::symlink_metadata(&path).await
            && let Ok(at) = meta.modified()
        {
            newest = Some(newest.map_or(at, |n| n.max(at)));
        }
    }
    let Some(newest) = newest else {
        return false;
    };
    SystemTime::now()
        .duration_since(newest)
        .is_ok_and(|age| age >= idle)
}

/// Whether `<mirror>/worktrees/` has an entry. A missing directory has none; one that cannot be
/// read has.
async fn has_worktree_entries(mirror: &Path) -> WorkspaceResult<bool> {
    match tokio::fs::read_dir(mirror.join("worktrees")).await {
        Ok(mut entries) => Ok(entries
            .next_entry()
            .await
            .map_err(|e| WorkspaceError::io("cannot list the worktrees of a mirror", e))?
            .is_some()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(WorkspaceError::io(
            "cannot list the worktrees of a mirror",
            e,
        )),
    }
}

/// The bare mirrors under `git_dir`: directories named `*.git` that hold a `HEAD`, found without
/// following a link and without going into a mirror.
async fn list_mirrors(git_dir: &Path) -> WorkspaceResult<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut stack = vec![(git_dir.to_owned(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let mut entries = match tokio::fs::read_dir(&dir).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound && depth == 0 => return Ok(found),
            Err(e) if depth == 0 => {
                return Err(WorkspaceError::io("cannot list the mirrors", e));
            }
            Err(_) => continue,
        };
        while let Ok(Some(entry)) = entries.next_entry().await {
            let Ok(kind) = entry.file_type().await else {
                continue;
            };
            if !kind.is_dir() {
                continue;
            }
            let path = entry.path();
            let is_mirror = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".git"));
            if is_mirror {
                if tokio::fs::symlink_metadata(path.join("HEAD")).await.is_ok() {
                    found.push(path);
                }
            } else if depth + 1 < MAX_DEPTH {
                stack.push((path, depth + 1));
            }
        }
    }
    found.sort();
    Ok(found)
}
