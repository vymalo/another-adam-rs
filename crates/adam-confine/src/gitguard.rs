//! The work folder's git directory, which a command may read and never write.
//!
//! A git run **without** the sandbox (the person's terminal, the app) obeys the repository. It runs
//! the hooks in `.git/hooks` (or in the directory `core.hooksPath` names), the program named by
//! `core.fsmonitor` in `.git/config` or in a file it includes, and reads its configuration from
//! wherever `.git/commondir` points (checked with plain `git status`: a `commondir` that names a
//! directory with a hostile `config` ran its `core.fsmonitor`). So a command must not be able to
//! write any of it.
//!
//! The rule is the simplest that holds: **the sandbox never writes to, restores or deletes anything
//! of the person's.** A command that could not be trusted with the person's git is not trusted with
//! it; it is kept out:
//!
//! * with a mount namespace, the folder's `.git` (and a linked worktree's git directory and common
//!   directory) is mounted **read-only, whole**: a command reads history (`status`, `diff`, `log`,
//!   with `GIT_OPTIONAL_LOCKS=0`) and edits files, and cannot commit, switch branch or configure. A
//!   command that needs to write to git is one the app asks for, outside this mode. The files the
//!   configuration includes, and a `core.hooksPath` folder, when they are inside the work folder, are
//!   read-only too;
//! * without one, the sandbox is `Partial` and says the folder's git is not protected;
//! * the plan of the git directories is decided **once**, when the policy is made, and never read
//!   again from the folder: a plain `.git` directory, a linked worktree whose `.git` file is *proven*
//!   (the directory it names sits under `<common>/worktrees/`, **outside** the work folder, `<common>`
//!   is a git directory, and the worktree directory's own `gitdir` file names this `.git` file back),
//!   or nothing. Anything that cannot be proven, or that a command could still create (a
//!   `core.hooksPath` folder or an included file that does not exist yet), makes the sandbox
//!   `Partial` and is named;
//! * a `.git` that **appears** where the plan found none makes the sandbox `Partial` until the host
//!   makes a new policy, with the person's say. Nothing is deleted.
//!
//! What this does not cover, and the sandbox says so: a repository a command creates in a subfolder.
//! The app's own git must not trust a repository it did not see at start (see the ADR).

use std::path::{Path, PathBuf};

/// The git directories of the work folder, decided at policy time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitPlan {
    /// The folder, canonical.
    work: PathBuf,
    kind: Kind,
    /// `core.hooksPath` of the repository's configuration (as `git` reads it, includes and all), when
    /// it names a directory **inside** the folder (`.husky`, `.githooks`).
    hooks_path: Option<PathBuf>,
    /// The files the configuration includes (`include.path`, `includeIf`) below the folder.
    includes: Vec<PathBuf>,
    /// What the plan could not make safe, in words a person reads.
    issues: Vec<String>,
    /// What `<work>/.git` was, for a worktree: a `.git` that is not this any more is a change.
    dot_git_file: Option<Vec<u8>>,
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
        let mut plan = Self {
            kind: Self::decide_kind(&work),
            work,
            hooks_path: None,
            includes: Vec::new(),
            issues: Vec::new(),
            dot_git_file: None,
        };
        if matches!(plan.kind, Kind::None | Kind::Unproven(_)) {
            return plan;
        }
        if matches!(plan.kind, Kind::Worktree { .. }) {
            plan.dot_git_file = std::fs::read(plan.work.join(".git")).ok();
        }
        match config_facts(&plan.work, &plan.own_roots()) {
            Ok(facts) => {
                plan.hooks_path = facts.hooks_path;
                plan.includes = facts.includes;
                plan.issues = facts.issues;
            }
            Err(why) => plan.kind = Kind::Unproven(why),
        }
        plan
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
        let none = |work: PathBuf| Self {
            work,
            kind: Kind::None,
            hooks_path: None,
            includes: Vec::new(),
            issues: Vec::new(),
            dot_git_file: None,
        };
        let Ok(work) = std::fs::canonicalize(work) else {
            return none(PathBuf::new());
        };
        let file = work.join(".git");
        let Some(gitdir) = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| Some(PathBuf::from(t.trim().strip_prefix("gitdir:")?.trim())))
            .and_then(|p| std::fs::canonicalize(p).ok())
        else {
            return none(work);
        };
        Self {
            kind: Kind::Worktree {
                file,
                common: gitdir.clone(),
                gitdir,
            },
            ..none(work)
        }
    }

    /// Why git cannot be left to the command, in words a person reads: a `.git` that could not be
    /// proven, and what a command could still create (a hooks folder or an included file that is not
    /// there yet).
    pub(crate) fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Kind::Unproven(why) = &self.kind {
            out.push(why.clone());
        }
        out.extend(self.issues.iter().cloned());
        out
    }

    /// What the folder's `.git` is **now** compared with what the plan was made from, when it is not
    /// the same: a `.git` that appeared where there was none, one that is not a directory any more, a
    /// worktree's file that changed. The sandbox answers `Partial` until the host makes a new policy;
    /// nothing is deleted.
    pub(crate) fn drift(&self) -> Option<String> {
        let dot = self.work.join(".git");
        let now_is_dir = std::fs::symlink_metadata(&dot).ok().map(|m| m.is_dir());
        match (&self.kind, now_is_dir) {
            (Kind::None, Some(_)) => Some(
                "a .git appeared in the folder after the policy was made: its hooks and configuration are not the person's; make a new policy"
                    .to_owned(),
            ),
            (Kind::Dir(_), now) if now != Some(true) => {
                Some("the folder's .git is not the directory the policy was made from".to_owned())
            }
            (Kind::Worktree { .. }, _) if std::fs::read(&dot).ok() != self.dot_git_file => {
                Some("the folder's .git file is not the one the policy was made from".to_owned())
            }
            _ => None,
        }
    }

    /// The git directories outside the folder that a command may read (Landlock reads them).
    pub(crate) fn read_dirs(&self) -> Vec<PathBuf> {
        match &self.kind {
            Kind::Worktree { gitdir, common, .. } => vec![gitdir.clone(), common.clone()],
            _ => Vec::new(),
        }
    }

    fn own_roots(&self) -> Vec<PathBuf> {
        match &self.kind {
            Kind::Dir(d) => vec![d.clone()],
            Kind::Worktree { gitdir, common, .. } => vec![gitdir.clone(), common.clone()],
            _ => Vec::new(),
        }
    }

    /// Every read-only bind of the git directories, in the order bwrap makes them: `(from, to)`. The
    /// whole `.git` (or the worktree's git directory, common directory and `.git` file) is read-only,
    /// which also makes it a mount point that cannot be renamed or removed; the included files and
    /// the `core.hooksPath` folder that exist are read-only too.
    pub(crate) fn ro_binds(&self) -> Vec<(PathBuf, PathBuf)> {
        let mut out: Vec<PathBuf> = Vec::new();
        match &self.kind {
            Kind::Dir(d) => out.push(d.clone()),
            Kind::Worktree {
                file,
                gitdir,
                common,
            } => out.extend([common.clone(), gitdir.clone(), file.clone()]),
            _ => return Vec::new(),
        }
        out.extend(self.includes.iter().filter(|p| p.exists()).cloned());
        if let Some(h) = self.hooks_path.as_ref().filter(|h| h.exists()) {
            out.push(h.clone());
        }
        out.into_iter().map(|p| (p.clone(), p)).collect()
    }
}

/// What `git config --list --show-origin -z` of the repository says that matters here.
struct Facts {
    hooks_path: Option<PathBuf>,
    includes: Vec<PathBuf>,
    issues: Vec<String>,
}

/// `git config --list --show-origin -z` of the repository, read once: `core.hooksPath` when it names a
/// directory inside the folder, and the configuration files (other than the repository's own) below
/// the folder. Also the targets of `[include*] path` lines of the repository's own file, which an
/// `includeIf` that is not active now would bring in later. A folder or a file that is named and not
/// there yet is an issue: a command could make it.
fn config_facts(work: &Path, own: &[PathBuf]) -> Result<Facts, String> {
    let git = ["/usr/bin/git", "/usr/local/bin/git", "/bin/git"]
        .into_iter()
        .map(Path::new)
        .find(|p| p.is_file())
        .ok_or("git is not at a fixed path, so the repository's configuration cannot be read")?;
    let mut cmd = std::process::Command::new(git);
    cmd.arg("-C")
        .arg(work)
        .args(["config", "--list", "--show-origin", "-z"])
        .env_clear()
        .env("PATH", "/usr/bin:/bin");
    if let Some(home) = std::env::var_os("HOME") {
        cmd.env("HOME", home);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("git cannot be started to read the configuration: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git cannot read the repository's configuration: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let mut facts = Facts {
        hooks_path: None,
        includes: Vec::new(),
        issues: Vec::new(),
    };
    let mut hooks_path: Option<PathBuf> = None;
    let mut tokens = out.stdout.split(|b| *b == 0);
    while let (Some(origin), Some(kv)) = (tokens.next(), tokens.next()) {
        let origin = String::from_utf8_lossy(origin);
        if let Some(file) = origin.strip_prefix("file:") {
            let file = work.join(file);
            if let Ok(real) = std::fs::canonicalize(&file)
                && real.starts_with(work)
                && !own.iter().any(|o| real.parent() == Some(o.as_path()))
                && !facts.includes.contains(&real)
            {
                facts.includes.push(real);
            }
        }
        let kv = String::from_utf8_lossy(kv);
        if let Some((key, value)) = kv.split_once('\n')
            && key == "core.hookspath"
        {
            hooks_path = Some(PathBuf::from(value));
        }
    }
    // `[include] path` lines of the repository's own file, active or not.
    for own_dir in own {
        for name in ["config", "config.worktree"] {
            let Ok(text) = std::fs::read_to_string(own_dir.join(name)) else {
                continue;
            };
            for target in include_targets(&text, own_dir) {
                match std::fs::canonicalize(&target) {
                    Ok(real) if real.starts_with(work) => {
                        if !facts.includes.contains(&real) {
                            facts.includes.push(real);
                        }
                    }
                    Ok(_) => {}
                    Err(_) => {
                        let lexical = lexical(&target);
                        if lexical.starts_with(work) {
                            facts.issues.push(format!(
                                "the configuration includes {}, which does not exist yet: a command could make it",
                                lexical.display()
                            ));
                        }
                    }
                }
            }
        }
    }
    if let Some(h) = hooks_path {
        let h = if h.is_absolute() { h } else { work.join(h) };
        // A directory that is not there yet is still the folder's: where a command could make one.
        let real = std::fs::canonicalize(&h).unwrap_or_else(|_| lexical(&h));
        if real.starts_with(work) {
            if !real.exists() {
                facts.issues.push(format!(
                    "core.hooksPath names {}, which does not exist yet: a command could make it",
                    real.display()
                ));
            }
            facts.hooks_path = Some(real);
        }
    }
    // A file or folder below the top level can be swapped by renaming its parent (a mount point keeps
    // the file where it is, and the command makes a new folder in its place): only what is directly
    // in the folder is held. A deeper one is named, and the sandbox is `Partial`.
    let mut deeper: Vec<PathBuf> = facts
        .includes
        .iter()
        .filter(|p| p.parent() != Some(work))
        .cloned()
        .collect();
    if let Some(h) = facts
        .hooks_path
        .as_ref()
        .filter(|h| h.parent() != Some(work))
    {
        deeper.push(h.clone());
    }
    for p in deeper {
        facts.issues.push(format!(
            "{} is deeper than the folder's top level: a command could rename its parent folder and put its own there, so it cannot be held read-only",
            p.display()
        ));
    }
    Ok(facts)
}

/// `path` with `.` and `..` resolved without touching the file system.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// The `path = ...` values of the `[include]` and `[includeIf "..."]` sections of a git configuration
/// file, relative ones resolved against `base` (the file's own directory).
fn include_targets(text: &str, base: &Path) -> Vec<PathBuf> {
    let mut targets = Vec::new();
    let mut in_include = false;
    for line in text.lines() {
        let mut line = line.trim();
        if let Some(rest) = line.strip_prefix('[') {
            let (section, after) = rest.split_once(']').unwrap_or((rest, ""));
            let name = section.split_whitespace().next().unwrap_or("");
            in_include =
                name.eq_ignore_ascii_case("include") || name.eq_ignore_ascii_case("includeif");
            line = after.trim();
        }
        if in_include
            && let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("path")
        {
            let value = PathBuf::from(value.trim().trim_matches('"'));
            targets.push(if value.is_absolute() {
                value
            } else {
                base.join(value)
            });
        }
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for dir in [".git/hooks", ".git/objects", ".git/refs"] {
            std::fs::create_dir_all(d.path().join(dir)).unwrap();
        }
        std::fs::write(d.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(d.path().join(".git/config"), "[core]\n").unwrap();
        d
    }

    fn linked() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let main = d.path().join("main");
        let gitdir = main.join(".git/worktrees/wt");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::create_dir_all(main.join(".git/objects")).unwrap();
        std::fs::create_dir_all(main.join(".git/refs")).unwrap();
        std::fs::write(main.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/wt\n").unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        let work = d.path().join("wt");
        std::fs::create_dir_all(&work).unwrap();
        let work = work.canonicalize().unwrap();
        std::fs::write(work.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        (d, work, gitdir)
    }

    #[test]
    fn a_plain_repository_is_a_dir_plan_and_a_folder_without_git_is_none() {
        let d = repo();
        let plan = GitPlan::decide(d.path());
        assert!(matches!(plan.kind, Kind::Dir(_)));
        assert!(plan.problems().is_empty(), "{:?}", plan.problems());
        let work = d.path().canonicalize().unwrap();
        assert_eq!(
            plan.ro_binds(),
            vec![(work.join(".git"), work.join(".git"))]
        );
        let none = tempfile::tempdir().unwrap();
        let plan = GitPlan::decide(none.path());
        assert_eq!(plan.kind, Kind::None);
        assert!(plan.ro_binds().is_empty());
    }

    #[test]
    fn a_git_file_is_followed_only_when_the_worktree_names_it_back() {
        let (_d, work, gitdir) = linked();
        // No back-link yet: refused.
        assert!(!GitPlan::decide(&work).problems().is_empty());
        std::fs::write(
            gitdir.join("gitdir"),
            format!("{}\n", work.join(".git").display()),
        )
        .unwrap();
        let plan = GitPlan::decide(&work);
        assert!(
            matches!(plan.kind, Kind::Worktree { .. }),
            "{:?}",
            plan.kind
        );
        // The git directory, the common directory and the file are all read-only.
        let binds = plan.ro_binds();
        assert!(
            binds
                .iter()
                .any(|(f, _)| f == &gitdir.canonicalize().unwrap())
        );
        assert!(binds.iter().any(|(f, _)| f == &work.join(".git")));
        // A forged file naming any other directory is refused, back-link or not.
        let evil = work.parent().unwrap().join("evil");
        std::fs::create_dir_all(&evil).unwrap();
        std::fs::write(work.join(".git"), format!("gitdir: {}\n", evil.display())).unwrap();
        assert!(!GitPlan::decide(&work).problems().is_empty());
    }

    #[test]
    fn a_worktree_directory_inside_the_folder_is_a_forgery_even_with_its_back_link() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("w")).unwrap();
        let work = d.path().join("w").canonicalize().unwrap();
        let fake = work.join("fake/.git/worktrees/x");
        std::fs::create_dir_all(&fake).unwrap();
        std::fs::write(work.join("fake/.git/HEAD"), "x").unwrap();
        std::fs::write(
            fake.join("gitdir"),
            format!("{}\n", work.join(".git").display()),
        )
        .unwrap();
        std::fs::write(work.join(".git"), format!("gitdir: {}\n", fake.display())).unwrap();
        let problems = GitPlan::decide(&work).problems();
        assert!(
            problems.iter().any(|p| p.contains("inside the folder")),
            "{problems:?}"
        );
    }

    #[test]
    fn the_hooks_path_is_found_in_every_spelling_git_accepts() {
        for line in [
            "[core]\n\thooksPath = .h\n",
            "[Core]\n\tHOOKSPATH=.h\n",
            "[core] hooksPath = .h\n",
        ] {
            let d = repo();
            std::fs::create_dir_all(d.path().join(".h")).unwrap();
            std::fs::write(d.path().join(".git/config"), line).unwrap();
            let work = d.path().canonicalize().unwrap();
            let plan = GitPlan::decide(&work);
            assert_eq!(
                plan.hooks_path.as_deref(),
                Some(work.join(".h").as_path()),
                "{line:?}"
            );
            assert!(
                plan.problems().is_empty(),
                "{line:?}: {:?}",
                plan.problems()
            );
            assert!(plan.ro_binds().iter().any(|(f, _)| f == &work.join(".h")));
        }
    }

    #[test]
    fn a_hooks_folder_that_does_not_exist_yet_is_named_and_one_outside_is_not_the_folders() {
        let d = repo();
        std::fs::write(
            d.path().join(".git/config"),
            "[core]\n\thooksPath = .husky\n",
        )
        .unwrap();
        let work = d.path().canonicalize().unwrap();
        let problems = GitPlan::decide(&work).problems();
        assert!(
            problems
                .iter()
                .any(|p| p.contains("hooksPath") && p.contains(".husky")),
            "{problems:?}"
        );
        std::fs::write(d.path().join(".git/config"), "[core]\n\thooksPath = /usr\n").unwrap();
        let plan = GitPlan::decide(&work);
        assert!(plan.hooks_path.is_none() && plan.problems().is_empty());
    }

    #[test]
    fn includes_inside_the_folder_are_found_whichever_way_they_are_written() {
        let d = repo();
        let work = d.path().canonicalize().unwrap();
        std::fs::write(work.join("local.cfg"), "[user]\n\tname = a\n").unwrap();
        std::fs::write(work.join("later.cfg"), "[user]\n\tname = b\n").unwrap();
        std::fs::write(
            work.join(".git/config"),
            "[core]\n[Include]\n\tpath = ../local.cfg\n[includeIf \"onbranch:never\"]\n\tpath = ../later.cfg\n[core \"x\"]\n\ta = b\n",
        )
        .unwrap();
        let plan = GitPlan::decide(&work);
        assert!(plan.problems().is_empty(), "{:?}", plan.problems());
        assert!(
            plan.includes.contains(&work.join("local.cfg")),
            "{:?}",
            plan.includes
        );
        assert!(
            plan.includes.contains(&work.join("later.cfg")),
            "the inactive one too"
        );
        let binds = plan.ro_binds();
        assert!(binds.iter().any(|(f, _)| f == &work.join("later.cfg")));
        // One that is not there yet is named.
        std::fs::remove_file(work.join("later.cfg")).unwrap();
        let problems = GitPlan::decide(&work).problems();
        assert!(
            problems.iter().any(|p| p.contains("later.cfg")),
            "{problems:?}"
        );
    }

    #[test]
    fn an_include_or_a_hooks_folder_below_the_top_level_is_named_because_its_parent_can_be_renamed()
    {
        let d = repo();
        let work = d.path().canonicalize().unwrap();
        std::fs::create_dir_all(work.join("sub")).unwrap();
        std::fs::write(work.join("sub/local.cfg"), "[user]\n\tname = a\n").unwrap();
        std::fs::write(
            work.join(".git/config"),
            "[include]\n\tpath = ../sub/local.cfg\n",
        )
        .unwrap();
        let problems = GitPlan::decide(&work).problems();
        assert!(
            problems
                .iter()
                .any(|p| p.contains("sub/local.cfg") && p.contains("deeper")),
            "{problems:?}"
        );
        std::fs::create_dir_all(work.join("tools/hooks")).unwrap();
        std::fs::write(
            work.join(".git/config"),
            "[core]\n\thooksPath = tools/hooks\n",
        )
        .unwrap();
        let problems = GitPlan::decide(&work).problems();
        assert!(
            problems
                .iter()
                .any(|p| p.contains("tools/hooks") && p.contains("deeper")),
            "{problems:?}"
        );
        // At the top level it is held and is not a problem.
        std::fs::write(work.join("top.cfg"), "[user]\n").unwrap();
        std::fs::write(work.join(".git/config"), "[include]\n\tpath = ../top.cfg\n").unwrap();
        assert!(GitPlan::decide(&work).problems().is_empty());
    }

    #[test]
    fn a_dot_git_that_appears_is_a_drift_and_nothing_is_deleted() {
        let d = tempfile::tempdir().unwrap();
        let plan = GitPlan::decide(d.path());
        assert!(plan.drift().is_none());
        std::fs::create_dir_all(d.path().join(".git/hooks")).unwrap();
        std::fs::write(d.path().join(".git/hooks/pre-commit"), "x").unwrap();
        assert!(plan.drift().is_some_and(|m| m.contains("appeared")));
        assert!(d.path().join(".git/hooks/pre-commit").exists());
    }
}
