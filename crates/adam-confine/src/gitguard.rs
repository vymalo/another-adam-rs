//! What a command may do to the work folder's git directory, and what is undone afterwards.
//!
//! A git run **without** the sandbox (the person's terminal, the app) obeys the repository: it runs
//! the hooks in `.git/hooks`, the program named by `core.fsmonitor` in `.git/config`, and reads its
//! configuration from wherever `.git/commondir` points (checked with plain `git status`: a
//! `commondir` that names a directory with a hostile `config` runs its `core.fsmonitor`). So these
//! are the files a command must not leave changed.
//!
//! Two things are done, both decided **once**, from the policy, before any command runs:
//!
//! * the plan of the git directories ([`GitPlan`]): a plain `.git` directory, a linked worktree whose
//!   `.git` file is *proven* (its directory sits under `<common>/worktrees/`, and that directory's own
//!   `gitdir` file names this `.git` file back), or nothing. A `.git` file that cannot be proven makes
//!   the sandbox `Partial`; it is never followed;
//! * what is protected in them: mounted read-only where there is a mount namespace, and in every case
//!   **restored after the command** from a snapshot (a file a command changed, added or removed; a
//!   file that did not exist and does now).
//!
//! What this cannot do: stop a command creating a repository of its own (a nested one, or a `.git` in
//! a folder that had none) whose hooks and configuration are then the command's. The app's own git
//! must not trust a repository it did not see at start: see the ADR.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The git directories of the work folder, decided at policy time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitPlan {
    /// No `.git` at all.
    None,
    /// `<work>/.git` is a directory.
    Dir(PathBuf),
    /// `<work>/.git` is a file naming a worktree directory under a common directory, proven.
    Worktree {
        /// The file `<work>/.git`.
        file: PathBuf,
        /// `<common>/worktrees/<name>`.
        gitdir: PathBuf,
        /// `<common>`.
        common: PathBuf,
    },
    /// A `.git` that could not be proven: not followed.
    Unproven(String),
}

impl GitPlan {
    /// Decide from the folder as it is **now**. Called once, when the policy is made.
    pub(crate) fn decide(work: &Path) -> Self {
        let Ok(work) = std::fs::canonicalize(work) else {
            return Self::None;
        };
        let dot = work.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&dot) else {
            return Self::None;
        };
        if meta.is_dir() {
            return Self::Dir(dot);
        }
        if !meta.is_file() {
            return Self::Unproven("the folder's .git is a link or not a file".to_owned());
        }
        let unproven = |why: &str| Self::Unproven(format!("the folder's .git file: {why}"));
        let Ok(text) = std::fs::read_to_string(&dot) else {
            return unproven("cannot be read");
        };
        let Some(path) = text.trim().strip_prefix("gitdir:") else {
            return unproven("has no gitdir line");
        };
        let path = PathBuf::from(path.trim());
        let path = if path.is_absolute() {
            path
        } else {
            work.join(path)
        };
        let Ok(gitdir) = std::fs::canonicalize(&path) else {
            return unproven("names a directory that is not there");
        };
        let Some(common) = gitdir
            .parent()
            .filter(|p| p.file_name().is_some_and(|n| n == "worktrees"))
            .and_then(Path::parent)
            .map(Path::to_path_buf)
        else {
            return unproven("names a directory that is not under <common>/worktrees/");
        };
        // The back-link: the worktree directory's `gitdir` file names this very `.git` file.
        let back = std::fs::read_to_string(gitdir.join("gitdir"))
            .ok()
            .and_then(|t| std::fs::canonicalize(t.trim()).ok());
        if back.as_deref() != Some(dot.as_path()) {
            return unproven("is not named back by the worktree directory it points to");
        }
        Self::Worktree {
            file: dot,
            gitdir,
            common,
        }
    }

    /// What the first version did, for the mutation run that shows the proof is what stops a forged
    /// `.git` file: follow any `gitdir:` line, read at the time of the command.
    #[cfg(feature = "test-util")]
    #[allow(dead_code)]
    pub(crate) fn loose(work: &Path) -> Self {
        let Ok(work) = std::fs::canonicalize(work) else {
            return Self::None;
        };
        let file = work.join(".git");
        let Some(gitdir) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| Some(PathBuf::from(t.trim().strip_prefix("gitdir:")?.trim())))
            .and_then(|p| std::fs::canonicalize(p).ok())
        else {
            return Self::None;
        };
        Self::Worktree {
            file,
            common: gitdir.clone(),
            gitdir,
        }
    }

    /// Why git cannot be trusted here, when it cannot.
    pub(crate) fn problem(&self) -> Option<&str> {
        match self {
            Self::Unproven(why) => Some(why),
            _ => None,
        }
    }

    /// The directories that are made mount points of their own (bound onto themselves), so that none
    /// can be renamed or removed.
    pub(crate) fn mount_points(&self) -> Vec<PathBuf> {
        match self {
            Self::Dir(d) => vec![d.clone()],
            _ => Vec::new(),
        }
    }

    /// The directories git writes in (they are bound read-write).
    pub(crate) fn writable(&self) -> Vec<PathBuf> {
        match self {
            Self::Worktree { gitdir, common, .. } => vec![gitdir.clone(), common.clone()],
            _ => Vec::new(),
        }
    }

    /// The directories whose `config`, `hooks` and the like are protected.
    fn roots(&self) -> Vec<PathBuf> {
        match self {
            Self::Dir(d) => vec![d.clone()],
            Self::Worktree { gitdir, common, .. } => vec![gitdir.clone(), common.clone()],
            _ => Vec::new(),
        }
    }

    /// The files that exist now and are bound read-only, and the directories (`hooks`) that are bound
    /// read-only too (an empty one is bound over a missing `hooks`, from `empty`).
    pub(crate) fn read_only_binds(&self, empty: &Path) -> Vec<(PathBuf, PathBuf)> {
        let mut out = Vec::new();
        if let Self::Worktree { file, .. } = self {
            out.push((file.clone(), file.clone()));
        }
        for root in self.roots() {
            for name in FILES {
                let p = root.join(name);
                if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
                    out.push((p.clone(), p));
                }
            }
            for name in DIRS {
                let p = root.join(name);
                if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
                    out.push((p.clone(), p));
                } else if *name == "hooks" {
                    out.push((empty.to_path_buf(), p));
                }
            }
        }
        out
    }

    /// What a command must leave as it found it.
    pub(crate) fn snapshot(&self) -> Snapshot {
        let mut files: BTreeMap<PathBuf, Option<Vec<u8>>> = BTreeMap::new();
        let mut dirs: BTreeMap<PathBuf, Option<BTreeMap<PathBuf, Vec<u8>>>> = BTreeMap::new();
        for root in self.roots() {
            for name in FILES {
                let p = root.join(name);
                files.insert(p.clone(), read_small(&p));
            }
            for name in DIRS {
                let p = root.join(name);
                dirs.insert(p.clone(), read_tree(&p));
            }
        }
        Snapshot { files, dirs }
    }
}

/// The files of a git directory that change what git runs.
const FILES: &[&str] = &["config", "config.worktree", "commondir", "info/attributes"];
/// The directories that do: hooks, and the submodules' git directories.
const DIRS: &[&str] = &["hooks", "modules"];

/// The most a protected file may hold and still be snapshotted; a bigger one is not restored.
const MAX_BYTES: u64 = 4 << 20;

fn read_small(p: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::symlink_metadata(p).ok()?;
    (meta.is_file() && meta.len() <= MAX_BYTES)
        .then(|| std::fs::read(p).ok())
        .flatten()
}

/// The files below `dir` (one level deep is enough for `hooks`; `modules` is walked), by path.
fn read_tree(dir: &Path) -> Option<BTreeMap<PathBuf, Vec<u8>>> {
    let meta = std::fs::symlink_metadata(dir).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    let mut seen = 0usize;
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            seen += 1;
            if seen > 4096 {
                return Some(out);
            }
            let p = e.path();
            match std::fs::symlink_metadata(&p) {
                Ok(m) if m.is_dir() => stack.push(p),
                Ok(m) if m.is_file() && m.len() <= MAX_BYTES => {
                    if let Ok(bytes) = std::fs::read(&p) {
                        out.insert(p, bytes);
                    }
                }
                _ => {}
            }
        }
    }
    Some(out)
}

/// What the protected files were before a command.
#[derive(Debug)]
pub(crate) struct Snapshot {
    files: BTreeMap<PathBuf, Option<Vec<u8>>>,
    dirs: BTreeMap<PathBuf, Option<BTreeMap<PathBuf, Vec<u8>>>>,
}

impl Snapshot {
    /// Put back what a command changed. Returns what it found changed, for the log.
    pub(crate) fn restore(&self) -> Vec<PathBuf> {
        let mut changed = Vec::new();
        for (p, before) in &self.files {
            let now = read_small(p);
            if &now == before {
                continue;
            }
            changed.push(p.clone());
            match before {
                Some(bytes) => {
                    let _ = std::fs::remove_file(p);
                    let _ = std::fs::write(p, bytes);
                }
                None => {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
        for (dir, before) in &self.dirs {
            let now = read_tree(dir);
            if &now == before {
                continue;
            }
            changed.push(dir.clone());
            match (before, &now) {
                // The directory was not there: it is not now.
                (None, _) => {
                    let _ = std::fs::remove_dir_all(dir);
                }
                (Some(before), now) => {
                    if let Some(now) = now {
                        for p in now.keys().filter(|p| !before.contains_key(*p)) {
                            let _ = std::fs::remove_file(p);
                        }
                    }
                    for (p, bytes) in before {
                        if now.as_ref().and_then(|n| n.get(p)) != Some(bytes) {
                            let _ = std::fs::remove_file(p);
                            let _ = std::fs::write(p, bytes);
                        }
                    }
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".git/hooks")).unwrap();
        std::fs::write(d.path().join(".git/config"), "[core]\n").unwrap();
        d
    }

    #[test]
    fn a_plain_repository_is_a_dir_plan() {
        let d = repo();
        assert!(matches!(GitPlan::decide(d.path()), GitPlan::Dir(_)));
        let none = tempfile::tempdir().unwrap();
        assert_eq!(GitPlan::decide(none.path()), GitPlan::None);
    }

    #[test]
    fn a_git_file_is_followed_only_when_the_worktree_names_it_back() {
        let d = tempfile::tempdir().unwrap();
        let main = d.path().join("main");
        let work = d.path().join("wt");
        let gitdir = main.join(".git/worktrees/wt");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let work = work.canonicalize().unwrap();
        std::fs::write(work.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        // No back-link yet: refused.
        assert!(GitPlan::decide(&work).problem().is_some());
        std::fs::write(
            gitdir.join("gitdir"),
            format!("{}\n", work.join(".git").display()),
        )
        .unwrap();
        assert!(matches!(GitPlan::decide(&work), GitPlan::Worktree { .. }));
        // A forged file naming any other directory is refused, back-link or not.
        let evil = d.path().join("evil");
        std::fs::create_dir_all(&evil).unwrap();
        std::fs::write(work.join(".git"), format!("gitdir: {}\n", evil.display())).unwrap();
        assert!(GitPlan::decide(&work).problem().is_some());
    }

    #[test]
    fn a_planted_commondir_a_changed_config_and_a_new_hook_are_undone() {
        let d = repo();
        let plan = GitPlan::decide(d.path());
        let snap = plan.snapshot();
        let git = d.path().join(".git");
        std::fs::write(git.join("commondir"), "/elsewhere").unwrap();
        std::fs::write(git.join("config"), "[core]\nfsmonitor = x\n").unwrap();
        std::fs::write(git.join("hooks/pre-commit"), "#!/bin/sh\n").unwrap();
        std::fs::create_dir_all(git.join("modules/x")).unwrap();
        std::fs::write(git.join("modules/x/config"), "x").unwrap();
        let changed = snap.restore();
        assert!(changed.len() >= 4, "{changed:?}");
        assert!(!git.join("commondir").exists());
        assert_eq!(
            std::fs::read_to_string(git.join("config")).unwrap(),
            "[core]\n"
        );
        assert!(!git.join("hooks/pre-commit").exists());
        assert!(!git.join("modules").exists());
        assert!(snap.restore().is_empty());
    }
}
