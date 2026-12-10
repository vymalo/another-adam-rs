//! What a command may do to the work folder's git directory, and what is undone afterwards.
//!
//! A git run **without** the sandbox (the person's terminal, the app) obeys the repository. It runs
//! the hooks in `.git/hooks` (or in the directory `core.hooksPath` names), the program named by
//! `core.fsmonitor` in `.git/config` or in a file it includes, and reads its configuration from
//! wherever `.git/commondir` points (checked with plain `git status`: a `commondir` that names a
//! directory with a hostile `config` ran its `core.fsmonitor`). So these are the files a command must
//! not leave changed.
//!
//! Two things are done, both decided **once**, from the policy, before any command runs, and never
//! read again from the folder:
//!
//! * the plan of the git directories ([`GitPlan`]): a plain `.git` directory, a linked worktree whose
//!   `.git` file is *proven*, or nothing. A `.git` file that cannot be proven, a protected file or
//!   directory that is too big to be seen whole (4 MiB, 4096 entries) or is a link, and a
//!   configuration `git` cannot read, make the sandbox `Partial`; nothing is ever followed or
//!   removed on a guess. Proven means: the directory the `.git` file names sits under
//!   `<common>/worktrees/`, **outside** the work folder (a real worktree's common directory is the
//!   main repository's; one inside the folder is a forgery), `<common>` is a git directory, and the
//!   worktree directory's own `gitdir` file names this `.git` file back;
//! * what is protected in them: mounted read-only where there is a mount namespace, and in every case
//!   **restored after the command** from a snapshot (a file a command changed, added or removed; a
//!   file that did not exist and does now). The snapshot is shared by the commands that overlap in
//!   time (the first takes it, the last restores it), so a file one planted is never taken for normal
//!   by another. Restore writes only below the folder and the plan's git directories, and never
//!   through a link.
//!
//! What this cannot do, and the sandbox says so: a `.git` that **appears** where the plan found none
//! (the sandbox answers `Partial` until the host makes a new policy, with the person's say; nothing is
//! deleted), and a repository a command creates in a subfolder (a nested one), whose hooks and
//! configuration are then the command's. The app's own git must not trust a repository it did not see
//! at start: see the ADR.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The most a protected file may hold and still be snapshotted whole.
const MAX_BYTES: u64 = 4 << 20;
/// The most entries a protected directory may hold and still be snapshotted whole.
const MAX_ENTRIES: usize = 4096;

/// The git directories of the work folder, decided at policy time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitPlan {
    /// The folder, canonical: nothing is ever written back outside it and the git directories.
    work: PathBuf,
    kind: Kind,
    /// `core.hooksPath` of the repository's configuration (as `git` reads it, includes and all), when
    /// it names a directory **inside** the folder (`.husky`, `.githooks`): git runs what is in it
    /// just as it runs `.git/hooks`.
    hooks_path: Option<PathBuf>,
    /// The files the configuration includes (`include.path`, `includeIf`) that a command could write:
    /// below the folder or the git directories. Each can set `core.hooksPath` or `core.fsmonitor`.
    includes: Vec<PathBuf>,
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
    /// A `.git` that could not be proven, or protected files that cannot be seen whole: not followed.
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
            dot_git_file: None,
        };
        if matches!(plan.kind, Kind::None | Kind::Unproven(_)) {
            return plan;
        }
        if matches!(plan.kind, Kind::Worktree { .. }) {
            plan.dot_git_file = std::fs::read(plan.work.join(".git")).ok();
        }
        match config_facts(&plan.work, &plan.roots_allowed(), &plan.own_roots()) {
            Ok((hooks_path, includes)) => {
                plan.hooks_path = hooks_path;
                plan.includes = includes;
            }
            Err(why) => plan.kind = Kind::Unproven(why),
        }
        // Everything protected must be seen whole, or the sandbox says it is not.
        if !matches!(plan.kind, Kind::Unproven(_))
            && let Err(why) = plan.snapshot()
        {
            plan.kind = Kind::Unproven(why);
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
            includes: Vec::new(),
            dot_git_file: None,
        }
    }

    #[cfg(feature = "test-util")]
    #[allow(dead_code)]
    fn none() -> Self {
        Self {
            work: PathBuf::new(),
            kind: Kind::None,
            hooks_path: None,
            includes: Vec::new(),
            dot_git_file: None,
        }
    }

    /// Why git cannot be trusted here, when it cannot.
    pub(crate) fn problem(&self) -> Option<&str> {
        match &self.kind {
            Kind::Unproven(why) => Some(why),
            _ => None,
        }
    }

    /// What the folder's `.git` is **now** compared with what the plan was made from, when it is not
    /// the same: a `.git` that appeared where there was none, one that is not a directory any more,
    /// a worktree's file that changed. The sandbox answers `Partial` until the host makes a new
    /// policy; nothing is deleted.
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

    /// The directories git writes in (they are bound read-write, and granted to Landlock).
    pub(crate) fn writable(&self) -> Vec<PathBuf> {
        match &self.kind {
            Kind::Worktree { gitdir, common, .. } => vec![gitdir.clone(), common.clone()],
            _ => Vec::new(),
        }
    }

    /// Where a restore may write: the folder, and the git directories of the plan.
    fn roots_allowed(&self) -> Vec<PathBuf> {
        let mut v = vec![self.work.clone()];
        v.extend(self.writable());
        v
    }

    /// The git directories themselves (not the other worktrees').
    fn own_roots(&self) -> Vec<PathBuf> {
        match &self.kind {
            Kind::Dir(d) => vec![d.clone()],
            Kind::Worktree { gitdir, common, .. } => vec![gitdir.clone(), common.clone()],
            _ => Vec::new(),
        }
    }

    /// The directories whose `config`, `hooks` and the like are protected: the git directories, and
    /// the other worktrees' (a `config.worktree` there is read by the git run in that worktree).
    fn roots(&self) -> Vec<PathBuf> {
        let mut roots = self.own_roots();
        let Some(last) = roots.last() else {
            return roots;
        };
        let base = last.join("worktrees");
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
    /// bound over a `hooks` (or a `core.hooksPath`) that is not there, so that none can be made.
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
        for root in self.own_roots() {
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
        for f in &self.includes {
            if std::fs::symlink_metadata(f).is_ok_and(|m| m.is_file()) {
                out.push(("--ro-bind", f.clone(), f.clone()));
            }
        }
        if let Some(h) = &self.hooks_path {
            if h.is_dir() {
                out.push(("--ro-bind", h.clone(), h.clone()));
            } else {
                out.push(("--ro-bind", empty.to_path_buf(), h.clone()));
            }
        }
        out
    }

    /// What a command must leave as it found it, or why it cannot be seen whole.
    ///
    /// # Errors
    ///
    /// A protected file or directory that is over the caps or is a link: what is past a cap is neither
    /// seen nor restorable, and **nothing is ever removed on a guess**.
    pub(crate) fn snapshot(&self) -> Result<Snapshot, String> {
        let mut files: BTreeMap<PathBuf, File> = BTreeMap::new();
        let mut dirs: BTreeMap<PathBuf, Tree> = BTreeMap::new();
        for root in self.roots() {
            for name in FILES {
                let p = root.join(name);
                files.insert(p.clone(), read_file(&p));
            }
            for name in DIRS {
                let p = root.join(name);
                dirs.insert(p.clone(), read_tree(&p));
            }
            // `worktrees` is git's to write; only that it is not made where there was none.
            let wt = root.join("worktrees");
            if !wt.exists() {
                dirs.insert(wt, Tree::Absent);
            }
        }
        for f in &self.includes {
            files.insert(f.clone(), read_file(f));
        }
        if let Some(h) = &self.hooks_path {
            dirs.insert(h.clone(), read_tree(h));
        }
        if let Some((p, _)) = files.iter().find(|(_, f)| **f == File::Opaque) {
            return Err(format!(
                "{} is a link or larger than {} MiB: it cannot be put back, so it is not trusted",
                p.display(),
                MAX_BYTES >> 20
            ));
        }
        if let Some((p, _)) = dirs.iter().find(|(_, t)| **t == Tree::Opaque) {
            return Err(format!(
                "{} is a link, larger than {} MiB in a file or over {MAX_ENTRIES} entries: it cannot be put back, so it is not trusted",
                p.display(),
                MAX_BYTES >> 20
            ));
        }
        Ok(Snapshot {
            allowed: self.roots_allowed(),
            files,
            dirs,
        })
    }
}

/// The files of a git directory that change what git runs.
const FILES: &[&str] = &["config", "config.worktree", "commondir", "info/attributes"];
/// The directories that do: hooks, and the submodules' git directories.
const DIRS: &[&str] = &["hooks", "modules"];

/// `git config --list --show-origin -z` of the repository, read once: `core.hooksPath` when it names a
/// directory inside the folder, and the configuration files (other than the repository's own) that
/// a command could write. Also the targets of `[include*] path` lines of the repository's own file,
/// which an `includeIf` that is not active now would bring in later.
fn config_facts(
    work: &Path,
    allowed: &[PathBuf],
    own: &[PathBuf],
) -> Result<(Option<PathBuf>, Vec<PathBuf>), String> {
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
    let mut hooks_path: Option<PathBuf> = None;
    let mut includes: Vec<PathBuf> = Vec::new();
    let mut tokens = out.stdout.split(|b| *b == 0);
    while let (Some(origin), Some(kv)) = (tokens.next(), tokens.next()) {
        let origin = String::from_utf8_lossy(origin);
        if let Some(file) = origin.strip_prefix("file:") {
            let file = work.join(file);
            if let Ok(real) = std::fs::canonicalize(&file)
                && allowed.iter().any(|a| real.starts_with(a))
                && !own.iter().any(|o| real.parent() == Some(o.as_path()))
                && !includes.contains(&real)
            {
                includes.push(real);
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
            if let Ok(text) = std::fs::read_to_string(own_dir.join(name)) {
                for target in include_targets(&text, own_dir) {
                    if let Ok(real) = std::fs::canonicalize(&target)
                        && allowed.iter().any(|a| real.starts_with(a))
                        && !includes.contains(&real)
                    {
                        includes.push(real);
                    }
                }
            }
        }
    }
    let hooks_path = hooks_path.and_then(|h| {
        let h = if h.is_absolute() { h } else { work.join(h) };
        // A directory that is not there yet is still the folder's: where a command could make one.
        let real = std::fs::canonicalize(&h).unwrap_or_else(|_| lexical(&h));
        real.starts_with(work).then_some(real)
    });
    Ok((hooks_path, includes))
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

/// What a protected file was.
#[derive(Debug, Clone, PartialEq, Eq)]
enum File {
    Absent,
    Bytes(Vec<u8>),
    /// A link, a directory, or too big or unreadable: never touched.
    Opaque,
}

/// What a protected directory was.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tree {
    Absent,
    Files(BTreeMap<PathBuf, Vec<u8>>),
    /// A link, a file, or too big: never touched.
    Opaque,
}

fn read_file(p: &Path) -> File {
    let Ok(meta) = std::fs::symlink_metadata(p) else {
        return File::Absent;
    };
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return File::Opaque;
    }
    std::fs::read(p).map_or(File::Opaque, File::Bytes)
}

/// The files below `dir`, by path.
fn read_tree(dir: &Path) -> Tree {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return Tree::Absent;
    };
    if !meta.is_dir() {
        return Tree::Opaque;
    }
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    let mut seen = 0usize;
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            return Tree::Opaque;
        };
        for e in entries.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES {
                return Tree::Opaque;
            }
            let p = e.path();
            match std::fs::symlink_metadata(&p) {
                Ok(m) if m.is_dir() => stack.push(p),
                Ok(m) if m.is_file() && m.len() <= MAX_BYTES => match std::fs::read(&p) {
                    Ok(bytes) => {
                        out.insert(p, bytes);
                    }
                    Err(_) => return Tree::Opaque,
                },
                // A link or a file too big inside: not seen whole.
                _ => return Tree::Opaque,
            }
        }
    }
    Tree::Files(out)
}

/// What the protected files were before a command.
#[derive(Debug)]
pub(crate) struct Snapshot {
    /// Where a restore may write.
    allowed: Vec<PathBuf>,
    files: BTreeMap<PathBuf, File>,
    dirs: BTreeMap<PathBuf, Tree>,
}

impl Snapshot {
    /// Whether writing `p` stays inside the folder or a git directory of the plan: its parent, with
    /// every link resolved, is below one. A command that swapped a directory of `.git` for a link
    /// cannot make the restore write through it.
    fn inside(&self, p: &Path) -> bool {
        p.parent()
            .and_then(|d| std::fs::canonicalize(d).ok())
            .is_some_and(|d| self.allowed.iter().any(|a| d.starts_with(a)))
    }

    fn put(&self, p: &Path, bytes: &[u8]) {
        if self.inside(p) {
            let _ = std::fs::remove_file(p);
            let _ = std::fs::write(p, bytes);
        }
    }

    /// Put back what a command changed. Returns what it found changed, for the log. Blocking: call it
    /// from a blocking thread.
    pub(crate) fn restore(&self) -> Vec<PathBuf> {
        let mut changed = Vec::new();
        for (p, before) in &self.files {
            let now = read_file(p);
            if &now == before {
                continue;
            }
            changed.push(p.clone());
            match before {
                File::Bytes(bytes) => self.put(p, bytes),
                File::Absent if self.inside(p) => {
                    let _ = std::fs::remove_file(p);
                }
                _ => {}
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
            match before {
                // The directory was not there: it is not now.
                Tree::Absent => {
                    if self.inside(dir) && std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir())
                    {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                }
                Tree::Files(before) => {
                    let now = read_tree(dir);
                    if let Tree::Files(now) = &now {
                        for p in now.keys().filter(|p| !before.contains_key(*p)) {
                            if self.inside(p) {
                                let _ = std::fs::remove_file(p);
                            }
                        }
                    } else if self.inside(dir) {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let now_files = match &now {
                        Tree::Files(n) => Some(n),
                        _ => None,
                    };
                    for (p, bytes) in before {
                        if now_files.and_then(|n| n.get(p)) != Some(bytes) {
                            self.put(p, bytes);
                        }
                    }
                }
                Tree::Opaque => {}
            }
        }
        changed
    }
}

/// The snapshot the commands that overlap in time share: the first takes it, the last puts it back.
#[derive(Debug, Clone, Default)]
pub(crate) struct Shared(Arc<tokio::sync::Mutex<State>>);

#[derive(Debug, Default)]
struct State {
    active: usize,
    snapshot: Option<Snapshot>,
}

impl Shared {
    /// The lock, taken without waiting on the runtime: what is held under it is a few reads or one
    /// restore.
    fn lock(&self) -> tokio::sync::MutexGuard<'_, State> {
        loop {
            if let Ok(g) = self.0.try_lock() {
                return g;
            }
            std::thread::yield_now();
        }
    }

    /// A command starts: the first one takes the snapshot of `plan`.
    ///
    /// # Errors
    ///
    /// The snapshot cannot be taken whole (a protected file grew past the caps): the command must not
    /// start.
    pub(crate) fn acquire(&self, plan: &GitPlan) -> Result<(), String> {
        let mut state = self.lock();
        if state.active == 0 {
            state.snapshot = Some(plan.snapshot()?);
        }
        state.active += 1;
        Ok(())
    }

    /// A command is over: the last one puts back what was changed. Returns what it found changed.
    /// Blocking.
    pub(crate) fn release(&self) -> Vec<PathBuf> {
        let mut state = self.lock();
        state.active = state.active.saturating_sub(1);
        if state.active == 0
            && let Some(snapshot) = state.snapshot.take()
        {
            return snapshot.restore();
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".git/hooks")).unwrap();
        std::fs::create_dir_all(d.path().join(".git/objects")).unwrap();
        std::fs::create_dir_all(d.path().join(".git/refs")).unwrap();
        std::fs::write(d.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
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
        std::fs::create_dir_all(main.join(".git/objects")).unwrap();
        std::fs::create_dir_all(main.join(".git/refs")).unwrap();
        std::fs::write(main.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/wt\n").unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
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
        let snap = plan.snapshot().unwrap();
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
        let snap = GitPlan::decide(d.path()).snapshot().unwrap();
        std::fs::write(
            git.join("worktrees/other/config.worktree"),
            "[core]\nfsmonitor=x",
        )
        .unwrap();
        snap.restore();
        assert!(!git.join("worktrees/other/config.worktree").exists());
        let d = repo();
        let snap = GitPlan::decide(d.path()).snapshot().unwrap();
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
        let snap = GitPlan::decide(d.path()).snapshot().unwrap();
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
        let snap = plan.snapshot().unwrap();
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

    #[test]
    fn a_config_that_is_too_big_or_a_hooks_folder_with_too_many_entries_is_not_trusted_and_never_removed()
     {
        let d = repo();
        std::fs::write(d.path().join(".git/config"), vec![b'#'; 5 << 20]).unwrap();
        let plan = GitPlan::decide(d.path());
        assert!(
            plan.problem().is_some_and(|p| p.contains("config")),
            "{:?}",
            plan.problem()
        );
        // Nothing was read, nothing removed: a person's big configuration is the person's.
        assert_eq!(
            std::fs::metadata(d.path().join(".git/config"))
                .unwrap()
                .len(),
            5 << 20
        );

        let d = repo();
        for i in 0..(MAX_ENTRIES + 10) {
            std::fs::write(d.path().join(format!(".git/hooks/h{i}")), "x").unwrap();
        }
        let plan = GitPlan::decide(d.path());
        assert!(
            plan.problem().is_some_and(|p| p.contains("hooks")),
            "{:?}",
            plan.problem()
        );
        assert!(d.path().join(".git/hooks/h4000").exists());
    }

    #[test]
    fn a_restore_leaves_what_it_could_not_see_alone() {
        let d = repo();
        let plan = GitPlan::decide(d.path());
        let snap = plan.snapshot().unwrap();
        // A file the command made too big to be put back is not removed or rewritten blindly:
        // it was `Bytes` before, so it is written back whole; one that was `Opaque` before cannot exist.
        std::fs::write(d.path().join(".git/config"), vec![b'x'; 5 << 20]).unwrap();
        snap.restore();
        assert_eq!(
            std::fs::read_to_string(d.path().join(".git/config")).unwrap(),
            "[core]\n"
        );
    }

    #[test]
    fn includes_inside_the_folder_are_protected_whichever_way_they_are_written() {
        let d = repo();
        let work = d.path().canonicalize().unwrap();
        std::fs::write(work.join("local.cfg"), "[core]\n\thooksPath = .husky\n").unwrap();
        std::fs::write(work.join("later.cfg"), "[core]\n\tfsmonitor = x\n").unwrap();
        std::fs::write(
            work.join(".git/config"),
            "[core]\n[Include]\n\tpath = ../local.cfg\n[includeIf \"onbranch:never\"]\n\tpath = ../later.cfg\n[core \"x\"]\n\ta = b\n",
        )
        .unwrap();
        let plan = GitPlan::decide(&work);
        assert!(plan.problem().is_none(), "{:?}", plan.problem());
        assert!(
            plan.includes.contains(&work.join("local.cfg")),
            "{:?}",
            plan.includes
        );
        assert!(
            plan.includes.contains(&work.join("later.cfg")),
            "the inactive includeIf too: {:?}",
            plan.includes
        );
        assert_eq!(
            plan.hooks_path.as_deref(),
            Some(work.join(".husky").as_path())
        );
        let snap = plan.snapshot().unwrap();
        std::fs::write(work.join("later.cfg"), "[core]\n\tfsmonitor = evil\n").unwrap();
        snap.restore();
        assert_eq!(
            std::fs::read_to_string(work.join("later.cfg")).unwrap(),
            "[core]\n\tfsmonitor = x\n"
        );
        // A hooks folder that is not there yet is still the folder's: a command must not make one.
        assert!(!work.join(".husky").exists());
        let snap = plan.snapshot().unwrap();
        std::fs::create_dir_all(work.join(".husky")).unwrap();
        std::fs::write(work.join(".husky/pre-commit"), "evil").unwrap();
        snap.restore();
        assert!(!work.join(".husky").exists());
    }

    #[test]
    fn the_hooks_path_is_found_in_every_spelling_git_accepts() {
        for line in [
            "[core]\n\thooksPath = .h\n",
            "[Core]\n\tHOOKSPATH=.h\n",
            "[core] hooksPath = .h\n",
        ] {
            let d = repo();
            std::fs::write(d.path().join(".git/config"), line).unwrap();
            let work = d.path().canonicalize().unwrap();
            assert_eq!(
                GitPlan::decide(&work).hooks_path.as_deref(),
                Some(work.join(".h").as_path()),
                "{line:?}"
            );
        }
    }

    #[test]
    fn a_dot_git_that_appears_is_a_drift_and_nothing_is_deleted() {
        let d = tempfile::tempdir().unwrap();
        let plan = GitPlan::decide(d.path());
        assert!(plan.drift().is_none());
        std::fs::create_dir_all(d.path().join(".git/hooks")).unwrap();
        std::fs::write(d.path().join(".git/hooks/pre-commit"), "x").unwrap();
        assert!(plan.drift().is_some_and(|m| m.contains("appeared")));
        // The plan restores nothing of a repository it did not see.
        let snap = plan.snapshot().unwrap();
        snap.restore();
        assert!(d.path().join(".git/hooks/pre-commit").exists());
    }

    #[test]
    fn overlapping_commands_share_one_snapshot_and_the_last_puts_it_back() {
        let d = repo();
        let plan = GitPlan::decide(d.path());
        let shared = Shared::default();
        shared.acquire(&plan).unwrap();
        std::fs::write(d.path().join(".git/commondir"), "/planted").unwrap();
        // The second command starts after the first planted a file: it must not take it for normal.
        shared.acquire(&plan).unwrap();
        assert!(
            shared.release().is_empty(),
            "the first to end restores nothing yet"
        );
        assert!(d.path().join(".git/commondir").exists());
        let changed = shared.release();
        assert!(!changed.is_empty());
        assert!(!d.path().join(".git/commondir").exists());
    }

    #[test]
    fn a_restore_reaches_a_worktrees_git_directories_outside_the_folder() {
        let d = tempfile::tempdir().unwrap();
        let main = d.path().join("main");
        let work = d.path().join("wt");
        let gitdir = main.join(".git/worktrees/wt");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::create_dir_all(main.join(".git/hooks")).unwrap();
        std::fs::create_dir_all(main.join(".git/objects")).unwrap();
        std::fs::create_dir_all(main.join(".git/refs")).unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/wt\n").unwrap();
        std::fs::write(main.join(".git/HEAD"), "ref: refs/heads/m\n").unwrap();
        std::fs::write(main.join(".git/config"), "[core]\n").unwrap();
        std::fs::write(gitdir.join("commondir"), "../..\n").unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let work = work.canonicalize().unwrap();
        let gitdir = gitdir.canonicalize().unwrap();
        std::fs::write(work.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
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
        let snap = plan.snapshot().unwrap();
        std::fs::write(gitdir.join("commondir"), "/evil\n").unwrap();
        std::fs::write(gitdir.join("config.worktree"), "[core]\nfsmonitor=x\n").unwrap();
        std::fs::write(main.join(".git/config"), "[core]\nfsmonitor=y\n").unwrap();
        std::fs::write(main.join(".git/hooks/pre-commit"), "evil").unwrap();
        snap.restore();
        assert_eq!(
            std::fs::read_to_string(gitdir.join("commondir")).unwrap(),
            "../..\n"
        );
        assert!(!gitdir.join("config.worktree").exists());
        assert_eq!(
            std::fs::read_to_string(main.join(".git/config")).unwrap(),
            "[core]\n"
        );
        assert!(!main.join(".git/hooks/pre-commit").exists());
    }
}
