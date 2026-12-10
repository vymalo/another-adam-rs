//! What a command may do to the work folder's git directory, and what is undone afterwards.
//!
//! A git run **without** the sandbox (the person's terminal, the app) obeys the repository. It runs
//! the hooks in `.git/hooks` (or in the directory `core.hooksPath` names), the program named by
//! `core.fsmonitor` in `.git/config`, and reads its configuration from wherever `.git/commondir`
//! points (checked with plain `git status`: a `commondir` that names a directory with a hostile
//! `config` runs its `core.fsmonitor`). So these are the files a command must not leave changed.
//!
//! Two things are done, both decided **once**, from the policy, before any command runs, and never
//! read again from the folder:
//!
//! * the plan of the git directories ([`GitPlan`]): a plain `.git` directory, a linked worktree whose
//!   `.git` file is *proven*, or nothing. A `.git` file that cannot be proven makes the sandbox
//!   `Partial`; it is never followed. Proven means: the directory it names sits under
//!   `<common>/worktrees/`, **outside** the work folder (a real worktree's common directory is the
//!   main repository's; one inside the folder is a forgery), `<common>` is a git directory, and the
//!   worktree directory's own `gitdir` file names this `.git` file back;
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
pub(crate) struct GitPlan {
    /// The folder, canonical: nothing is ever written back outside it.
    work: PathBuf,
    kind: Kind,
    /// `core.hooksPath` of the repository's own `config`, when it names a directory **inside** the
    /// folder (`.husky`, `.githooks`): git runs what is in it just as it runs `.git/hooks`.
    hooks_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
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
        let work = std::fs::canonicalize(work).unwrap_or_else(|_| work.to_path_buf());
        let kind = Self::decide_kind(&work);
        let hooks_path = match &kind {
            Kind::Dir(d) => hooks_path_of(d, &work),
            Kind::Worktree { common, .. } => hooks_path_of(common, &work),
            _ => None,
        };
        Self {
            work,
            kind,
            hooks_path,
        }
    }

    fn decide_kind(work: &Path) -> Kind {
        let dot = work.join(".git");
        let Ok(meta) = std::fs::symlink_metadata(&dot) else {
            return Kind::None;
        };
        if meta.is_dir() {
            return Kind::Dir(dot);
        }
        let unproven = |why: &str| Kind::Unproven(format!("the folder's .git: {why}"));
        if !meta.is_file() {
            return unproven("is a link, not a file or a directory");
        }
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
        if gitdir.starts_with(work) {
            return unproven("names a directory inside the folder, which a worktree's never is");
        }
        let Some(common) = gitdir
            .parent()
            .filter(|p| p.file_name().is_some_and(|n| n == "worktrees"))
            .and_then(Path::parent)
            .map(Path::to_path_buf)
        else {
            return unproven("names a directory that is not under <common>/worktrees/");
        };
        if !common.join("HEAD").is_file() || common.starts_with(work) {
            return unproven("names a worktree whose common directory is not a git directory");
        }
        // The back-link: the worktree directory's `gitdir` file names this very `.git` file.
        let back = std::fs::read_to_string(gitdir.join("gitdir"))
            .ok()
            .and_then(|t| std::fs::canonicalize(t.trim()).ok());
        if back.as_deref() != Some(dot.as_path()) {
            return unproven("is not named back by the worktree directory it points to");
        }
        Kind::Worktree {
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
            return Self::none();
        };
        let file = work.join(".git");
        let Some(gitdir) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| Some(PathBuf::from(t.trim().strip_prefix("gitdir:")?.trim())))
            .and_then(|p| std::fs::canonicalize(p).ok())
        else {
            return Self::none();
        };
        Self {
            work,
            kind: Kind::Worktree {
                file,
                common: gitdir.clone(),
                gitdir,
            },
            hooks_path: None,
        }
    }

    #[cfg(feature = "test-util")]
    #[allow(dead_code)]
    fn none() -> Self {
        Self {
            work: PathBuf::new(),
            kind: Kind::None,
            hooks_path: None,
        }
    }

    /// Why git cannot be trusted here, when it cannot.
    pub(crate) fn problem(&self) -> Option<&str> {
        match &self.kind {
            Kind::Unproven(why) => Some(why),
            _ => None,
        }
    }

    /// The directories git writes in (they are bound read-write, and granted to Landlock).
    pub(crate) fn writable(&self) -> Vec<PathBuf> {
        match &self.kind {
            Kind::Worktree { gitdir, common, .. } => vec![gitdir.clone(), common.clone()],
            _ => Vec::new(),
        }
    }

    /// The directories whose `config`, `hooks` and the like are protected: the git directories, and
    /// the other worktrees' (a `config.worktree` there is read by the git run in that worktree).
    fn roots(&self) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = match &self.kind {
            Kind::Dir(d) => vec![d.clone()],
            Kind::Worktree { gitdir, common, .. } => vec![gitdir.clone(), common.clone()],
            _ => return Vec::new(),
        };
        let base = roots[roots.len() - 1].join("worktrees");
        if let Ok(entries) = std::fs::read_dir(&base) {
            for e in entries.flatten() {
                let p = e.path();
                if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) && !roots.contains(&p) {
                    roots.push(p);
                }
            }
        }
        roots
    }

    /// Every bind of the git directories, in the order bwrap must make them: `(flag, from, to)`. A
    /// directory that holds mount points can be moved, so `.git` is a mount point of its own; the
    /// other worktrees' directories are read-only (ours, written, is bound on top of that); then the
    /// files and directories that change what git runs, read-only. An empty directory (`empty`) is
    /// bound over a `hooks` that is not there, so that none can be made.
    pub(crate) fn binds(&self, empty: &Path) -> Vec<(&'static str, PathBuf, PathBuf)> {
        let mut out: Vec<(&'static str, PathBuf, PathBuf)> = Vec::new();
        let mut same =
            |flag: &'static str, p: &Path| out.push((flag, p.to_path_buf(), p.to_path_buf()));
        match &self.kind {
            Kind::Dir(d) => {
                same("--bind", d);
                let wt = d.join("worktrees");
                if wt.is_dir() {
                    same("--ro-bind", &wt);
                }
            }
            Kind::Worktree {
                file,
                gitdir,
                common,
            } => {
                same("--bind", common);
                let wt = common.join("worktrees");
                if wt.is_dir() {
                    same("--ro-bind", &wt);
                }
                same("--bind", gitdir);
                same("--ro-bind", file);
            }
            _ => return out,
        }
        let own: Vec<PathBuf> = match &self.kind {
            Kind::Dir(d) => vec![d.clone()],
            Kind::Worktree { gitdir, common, .. } => vec![gitdir.clone(), common.clone()],
            _ => Vec::new(),
        };
        for root in own {
            for name in FILES {
                let p = root.join(name);
                if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
                    out.push(("--ro-bind", p.clone(), p));
                }
            }
            for name in DIRS {
                let p = root.join(name);
                if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) {
                    out.push(("--ro-bind", p.clone(), p));
                } else if *name == "hooks" {
                    out.push(("--ro-bind", empty.to_path_buf(), p));
                }
            }
        }
        if let Some(h) = &self.hooks_path
            && h.is_dir()
        {
            out.push(("--ro-bind", h.clone(), h.clone()));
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
            // `worktrees` is git's to write; only that it is not made where there was none.
            let wt = root.join("worktrees");
            if !wt.exists() {
                dirs.insert(wt, None);
            }
        }
        if let Some(h) = &self.hooks_path {
            dirs.insert(h.clone(), read_tree(h));
        }
        Snapshot {
            work: self.work.clone(),
            files,
            dirs,
        }
    }
}

/// The files of a git directory that change what git runs.
const FILES: &[&str] = &["config", "config.worktree", "commondir", "info/attributes"];
/// The directories that do: hooks, and the submodules' git directories.
const DIRS: &[&str] = &["hooks", "modules"];

/// `core.hooksPath` of `<git_dir>/config`, when it names a directory inside `work`.
fn hooks_path_of(git_dir: &Path, work: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(git_dir.join("config")).ok()?;
    let mut in_core = false;
    for line in text.lines() {
        let line = line.trim();
        if let Some(section) = line.strip_prefix('[') {
            in_core = section
                .trim_end_matches(']')
                .trim()
                .eq_ignore_ascii_case("core");
        } else if in_core
            && let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("hookspath")
        {
            let value = PathBuf::from(value.trim().trim_matches('"'));
            let value = if value.is_absolute() {
                value
            } else {
                work.join(value)
            };
            let real = std::fs::canonicalize(&value).ok()?;
            return real.starts_with(work).then_some(real);
        }
    }
    None
}

/// The most a protected file may hold and still be snapshotted; a bigger one is not restored.
const MAX_BYTES: u64 = 4 << 20;

fn read_small(p: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::symlink_metadata(p).ok()?;
    (meta.is_file() && meta.len() <= MAX_BYTES)
        .then(|| std::fs::read(p).ok())
        .flatten()
}

/// The files below `dir`, by path.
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
    work: PathBuf,
    files: BTreeMap<PathBuf, Option<Vec<u8>>>,
    dirs: BTreeMap<PathBuf, Option<BTreeMap<PathBuf, Vec<u8>>>>,
}

impl Snapshot {
    /// Whether writing `p` stays inside the folder: its parent, with every link resolved, is below
    /// the folder. A command that swapped a directory of `.git` for a link cannot make the restore
    /// write through it.
    fn inside(&self, p: &Path) -> bool {
        p.parent()
            .and_then(|d| std::fs::canonicalize(d).ok())
            .is_some_and(|d| d.starts_with(&self.work))
    }

    fn put(&self, p: &Path, bytes: &[u8]) {
        if self.inside(p) {
            let _ = std::fs::remove_file(p);
            let _ = std::fs::write(p, bytes);
        }
    }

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
                Some(bytes) => self.put(p, bytes),
                None if self.inside(p) => {
                    let _ = std::fs::remove_file(p);
                }
                None => {}
            }
        }
        for (dir, before) in &self.dirs {
            let now = read_tree(dir);
            if &now == before {
                continue;
            }
            changed.push(dir.clone());
            // A link or a file where a directory was (or was not): the link itself goes, never what
            // it points to.
            if std::fs::symlink_metadata(dir).is_ok_and(|m| !m.is_dir()) && self.inside(dir) {
                let _ = std::fs::remove_file(dir);
            }
            match (before, read_tree(dir)) {
                // The directory was not there: it is not now.
                (None, _) => {
                    if self.inside(dir) && std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
                    {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                }
                (Some(before), now) => {
                    if let Some(now) = &now {
                        for p in now.keys().filter(|p| !before.contains_key(*p)) {
                            if self.inside(p) {
                                let _ = std::fs::remove_file(p);
                            }
                        }
                    } else if self.inside(dir) {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    for (p, bytes) in before {
                        if now.as_ref().and_then(|n| n.get(p)) != Some(bytes) {
                            self.put(p, bytes);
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
        assert!(matches!(GitPlan::decide(d.path()).kind, Kind::Dir(_)));
        let none = tempfile::tempdir().unwrap();
        assert_eq!(GitPlan::decide(none.path()).kind, Kind::None);
    }

    #[test]
    fn a_git_file_is_followed_only_when_the_worktree_names_it_back() {
        let d = tempfile::tempdir().unwrap();
        let main = d.path().join("main");
        let work = d.path().join("wt");
        let gitdir = main.join(".git/worktrees/wt");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(main.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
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
        assert!(matches!(GitPlan::decide(&work).kind, Kind::Worktree { .. }));
        // A forged file naming any other directory is refused, back-link or not.
        let evil = d.path().join("evil");
        std::fs::create_dir_all(&evil).unwrap();
        std::fs::write(work.join(".git"), format!("gitdir: {}\n", evil.display())).unwrap();
        assert!(GitPlan::decide(&work).problem().is_some());
    }

    #[test]
    fn a_worktree_directory_inside_the_folder_is_a_forgery_even_with_its_back_link() {
        let d = tempfile::tempdir().unwrap();
        let work = d.path().join("w").canonicalize().unwrap_or_else(|_| {
            std::fs::create_dir_all(d.path().join("w")).unwrap();
            d.path().join("w").canonicalize().unwrap()
        });
        let fake = work.join("fake/.git/worktrees/x");
        std::fs::create_dir_all(&fake).unwrap();
        std::fs::write(work.join("fake/.git/HEAD"), "x").unwrap();
        std::fs::write(
            fake.join("gitdir"),
            format!("{}\n", work.join(".git").display()),
        )
        .unwrap();
        std::fs::write(work.join(".git"), format!("gitdir: {}\n", fake.display())).unwrap();
        assert!(
            GitPlan::decide(&work)
                .problem()
                .is_some_and(|p| p.contains("inside the folder")),
            "{:?}",
            GitPlan::decide(&work)
        );
    }

    #[test]
    fn a_hooks_path_inside_the_folder_is_protected_like_the_hooks_folder() {
        let d = repo();
        std::fs::write(
            d.path().join(".git/config"),
            "[core]\n\thooksPath = .husky\n",
        )
        .unwrap();
        std::fs::create_dir_all(d.path().join(".husky")).unwrap();
        std::fs::write(d.path().join(".husky/pre-commit"), "ok").unwrap();
        let plan = GitPlan::decide(d.path());
        assert_eq!(
            plan.hooks_path.as_deref(),
            Some(d.path().canonicalize().unwrap().join(".husky").as_path())
        );
        let snap = plan.snapshot();
        std::fs::write(d.path().join(".husky/pre-commit"), "evil").unwrap();
        std::fs::write(d.path().join(".husky/post-checkout"), "evil").unwrap();
        snap.restore();
        assert_eq!(
            std::fs::read_to_string(d.path().join(".husky/pre-commit")).unwrap(),
            "ok"
        );
        assert!(!d.path().join(".husky/post-checkout").exists());
        // A hooks path outside the folder is not the folder's to protect.
        std::fs::write(d.path().join(".git/config"), "[core]\n\thooksPath = /usr\n").unwrap();
        assert!(GitPlan::decide(d.path()).hooks_path.is_none());
    }

    #[test]
    fn another_worktrees_config_is_put_back_and_worktrees_is_not_made() {
        let d = repo();
        let git = d.path().join(".git");
        std::fs::create_dir_all(git.join("worktrees/other")).unwrap();
        let snap = GitPlan::decide(d.path()).snapshot();
        std::fs::write(
            git.join("worktrees/other/config.worktree"),
            "[core]\nfsmonitor=x",
        )
        .unwrap();
        snap.restore();
        assert!(!git.join("worktrees/other/config.worktree").exists());
        let d = repo();
        let snap = GitPlan::decide(d.path()).snapshot();
        std::fs::create_dir_all(d.path().join(".git/worktrees/x")).unwrap();
        std::fs::write(d.path().join(".git/worktrees/x/config.worktree"), "x").unwrap();
        snap.restore();
        assert!(!d.path().join(".git/worktrees").exists());
    }

    #[test]
    fn a_link_in_place_of_a_directory_is_removed_and_never_written_through() {
        let d = repo();
        let victim = tempfile::tempdir().unwrap();
        std::fs::write(victim.path().join("keep"), "untouched").unwrap();
        std::fs::write(d.path().join(".git/hooks/pre-commit.sample"), "sample").unwrap();
        let snap = GitPlan::decide(d.path()).snapshot();
        // The command swaps `hooks` for a link to a directory outside the folder.
        std::fs::remove_dir_all(d.path().join(".git/hooks")).unwrap();
        std::os::unix::fs::symlink(victim.path(), d.path().join(".git/hooks")).unwrap();
        snap.restore();
        assert!(d.path().join(".git/hooks").is_dir());
        assert!(
            !std::fs::symlink_metadata(d.path().join(".git/hooks"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(d.path().join(".git/hooks/pre-commit.sample")).unwrap(),
            "sample"
        );
        // Nothing was written into, or removed from, what the link pointed to.
        assert_eq!(std::fs::read_dir(victim.path()).unwrap().count(), 1);
        assert_eq!(
            std::fs::read_to_string(victim.path().join("keep")).unwrap(),
            "untouched"
        );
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
