//! What the app's own `git` needs to see in the sandbox besides the folder (ADR 0116, decision 4): the **ignore rules**
//! that apply where the folder is, and nothing more.
//!
//! Without a sandbox a `git ls-files` in a folder finds the repository the folder is in, and honours its ignore rules:
//! every `.gitignore` from the repository's top down to the folder, `.git/info/exclude`, and the person's global
//! excludes file. The sandbox hides all of that (a folder that is a **subfolder** of a repository is the common case:
//! its `.git` is outside it, and the repository's history is not the folder's to read), and a git that cannot find a
//! repository would list the files the rules hide (a `.env`). So for the host's git, and only for it:
//!
//! * the ignore files named above are bound **read-only at their own paths**, each a small file;
//! * a **synthetic, empty repository** (a `HEAD`, two folders, a copy of the repository's `info/exclude`) is given as
//!   `GIT_DIR`, with `GIT_WORK_TREE` the repository's top: git then reads the same ignore rules, and sees no
//!   history, no index, no configuration of the repository. Nothing of the real `.git` is mounted.
//!
//! The listing is the files git shows: with an empty index that is the untracked ones that no rule hides. A file that is
//! tracked **and** matches an ignore rule (added with `-f`) is listed by a git with the real index and not by this one:
//! this one shows less, never more. `status` says everything is untracked.
//!
//! A person's global excludes file (`~/.config/git/ignore`, or `core.excludesFile` of `~/.gitconfig`) is bound the same
//! way for every host git, in a folder with its own `.git` too.

use std::path::{Path, PathBuf};

/// The repository a folder is inside, when the folder has no `.git` of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Enclosing {
    /// The repository's top: the work tree git is told.
    pub(crate) top: PathBuf,
    /// Its `info/exclude`, when it has one.
    pub(crate) exclude: Option<PathBuf>,
    /// The `.gitignore` files from `top` down to the folder's parent, nearest the top first.
    pub(crate) ignores: Vec<PathBuf>,
}

fn is_plain_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// The git directory a `.git` entry stands for: the folder itself, or what a `gitdir: <path>` file names (a linked
/// worktree, a submodule).
fn git_dir_of(dot_git: &Path) -> Option<PathBuf> {
    let meta = std::fs::symlink_metadata(dot_git).ok()?;
    if meta.is_dir() {
        return Some(dot_git.to_path_buf());
    }
    if !meta.file_type().is_file() {
        return None;
    }
    let text = std::fs::read_to_string(dot_git).ok()?;
    let named = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    let path = Path::new(named);
    Some(if path.is_absolute() {
        path.to_path_buf()
    } else {
        dot_git.parent()?.join(path)
    })
}

/// The repository `work` is inside, looked for from its parent up; `None` when `work` has a `.git` of its own (the
/// git plan covers it) or no folder above it has one.
pub(crate) fn enclosing(work: &Path) -> Option<Enclosing> {
    if work.join(".git").symlink_metadata().is_ok() {
        return None;
    }
    let mut ignores_below: Vec<PathBuf> = Vec::new();
    for dir in work.ancestors().skip(1) {
        let dot_git = dir.join(".git");
        if dot_git.symlink_metadata().is_ok() {
            // A `.git` that cannot be read as one (a link, say) still means a repository: its `.gitignore` files
            // are honoured, and its `info/exclude` is the only thing missing.
            let exclude = git_dir_of(&dot_git).and_then(|git_dir| {
                // A linked worktree's rules are in the common directory.
                let common = std::fs::read_to_string(git_dir.join("commondir"))
                    .ok()
                    .map_or_else(|| git_dir.clone(), |c| git_dir.join(c.trim()));
                Some(common.join("info/exclude")).filter(|p| is_plain_file(p))
            });
            let mut ignores: Vec<PathBuf> = ignores_below;
            ignores.push(dir.join(".gitignore"));
            ignores.reverse();
            ignores.retain(|p| is_plain_file(p));
            return Some(Enclosing {
                top: dir.to_path_buf(),
                exclude,
                ignores,
            });
        }
        // Collected from the folder upward; the top's own is added when the top is found.
        ignores_below.push(dir.join(".gitignore"));
    }
    None
}

/// The person's global excludes file, and the path git will look for it at inside the sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GlobalExcludes {
    /// The file itself, links followed: what is bound.
    pub(crate) src: PathBuf,
    /// The path git is told, which is where it looks (`core.excludesFile`, or the default folder under the home).
    pub(crate) named: PathBuf,
    /// Whether the configuration names it, so that git inside is told the path too (it may not see the file that does:
    /// an `[include]`d configuration is not bound).
    pub(crate) configured: bool,
}

/// What `git config --global --includes --path core.excludesFile` says for the person: asked of git itself, outside the
/// folder, from an empty environment with the person's home (and `XDG_CONFIG_HOME` where they have one), so that
/// `~`, `~user`, `$XDG_CONFIG_HOME` and `[include]`d files are git's own business and not parsed here. It reads the
/// person's own global configuration and nothing of any repository. Stopped after five seconds.
fn configured_excludes(home: &Path, xdg: Option<&Path>) -> Option<PathBuf> {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new("git");
    cmd.args([
        "config",
        "--global",
        "--includes",
        "--path",
        "core.excludesFile",
    ])
    .env_clear()
    .env("HOME", home)
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .env("GIT_TERMINAL_PROMPT", "0")
    .env("LC_ALL", "C")
    .current_dir(if home.is_dir() { home } else { Path::new("/") })
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    if let Some(path) = std::env::var_os("PATH") {
        cmd.env("PATH", path);
    }
    if let Some(xdg) = xdg {
        cmd.env("XDG_CONFIG_HOME", xdg);
    }
    let mut child = cmd.spawn().ok()?;
    let began = std::time::Instant::now();
    let status = loop {
        match child.try_wait().ok()? {
            Some(status) => break status,
            None if began.elapsed() > std::time::Duration::from_secs(5) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(2)),
        }
    };
    if !status.success() {
        return None;
    }
    let mut said = String::new();
    child
        .stdout
        .take()?
        .take(4096)
        .read_to_string(&mut said)
        .ok()?;
    let said = said.trim_end_matches('\n');
    (!said.is_empty()).then(|| PathBuf::from(said))
}

/// The person's global excludes file, when there is one that exists: the one `core.excludesFile` names, else the
/// default (`$XDG_CONFIG_HOME/git/ignore`, `~/.config/git/ignore`). A link is followed to the file it names (a dotfile
/// manager's), and what is bound is that file.
///
/// `xdg` is the `XDG_CONFIG_HOME` **of the command** (what the host set on it: git outside would read that one), not
/// of this process. Git inside is given it too, so the default it looks at is under it, and that is where the file is
/// bound.
pub(crate) fn global_excludes(
    home: &Path,
    work: &Path,
    xdg: Option<&Path>,
) -> Option<GlobalExcludes> {
    let xdg = xdg.filter(|p| p.is_absolute());
    let default = xdg
        .map_or_else(|| home.join(".config"), Path::to_path_buf)
        .join("git/ignore");
    let (named, from, configured) = match configured_excludes(home, xdg) {
        // A relative path is relative to where git runs: the folder.
        Some(path) => {
            let path = if path.is_absolute() {
                path
            } else {
                work.join(path)
            };
            (normal(&path), None, true)
        }
        None => (default, None, false),
    };
    let looked_at = from.unwrap_or_else(|| named.clone());
    // `metadata` and `canonicalize` follow links; only a regular file is given to git.
    let src = std::fs::canonicalize(&looked_at).ok()?;
    std::fs::metadata(&src)
        .ok()?
        .is_file()
        .then_some(GlobalExcludes {
            src,
            named,
            configured,
        })
}

/// `path` without `.` and `..` (no file is looked at).
fn normal(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Makes the synthetic repository in `dir`: a git directory with no history and the repository's `info/exclude`.
pub(crate) fn make_repository(dir: &Path, exclude: Option<&Path>) -> std::io::Result<()> {
    std::fs::create_dir_all(dir.join("objects"))?;
    std::fs::create_dir_all(dir.join("refs"))?;
    std::fs::create_dir_all(dir.join("info"))?;
    std::fs::write(dir.join("HEAD"), "ref: refs/heads/main\n")?;
    std::fs::write(
        dir.join("config"),
        "[core]\n\trepositoryformatversion = 0\n\tbare = false\n",
    )?;
    let rules = exclude
        .and_then(|p| std::fs::read(p).ok())
        .unwrap_or_default();
    std::fs::write(dir.join("info/exclude"), rules)?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn a_subfolder_finds_its_repository_and_the_ignore_files_down_to_it() {
        let base = tempfile::tempdir().unwrap();
        let top = base.path().join("repo");
        std::fs::create_dir_all(top.join(".git/info")).unwrap();
        write(&top.join(".git/info/exclude"), "scratch\n");
        write(&top.join(".gitignore"), "*.env\n");
        write(&top.join("mid/.gitignore"), "tmp\n");
        let work = top.join("mid/sub");
        write(&work.join(".gitignore"), "own\n");
        let got = enclosing(&work).unwrap();
        assert_eq!(got.top, top);
        assert_eq!(got.exclude, Some(top.join(".git/info/exclude")));
        // The ones above the folder; its own is inside it and bound with it.
        assert_eq!(
            got.ignores,
            vec![top.join(".gitignore"), top.join("mid/.gitignore")]
        );
    }

    #[test]
    fn a_folder_with_its_own_git_or_none_above_is_not_enclosed() {
        let base = tempfile::tempdir().unwrap();
        let top = base.path().join("repo");
        std::fs::create_dir_all(top.join(".git")).unwrap();
        std::fs::create_dir_all(top.join("own/.git")).unwrap();
        assert!(enclosing(&top.join("own")).is_none());
        let lone = base.path().join("lone/dir");
        std::fs::create_dir_all(&lone).unwrap();
        assert!(enclosing(&lone).is_none());
    }

    #[test]
    fn a_linked_worktrees_rules_are_in_its_common_directory() {
        let base = tempfile::tempdir().unwrap();
        let common = base.path().join("main/.git");
        write(&common.join("info/exclude"), "x\n");
        write(&common.join("worktrees/w/commondir"), "../..\n");
        let wt = base.path().join("w");
        write(
            &wt.join(".git"),
            &format!("gitdir: {}\n", common.join("worktrees/w").display()),
        );
        write(&wt.join(".gitignore"), "*.env\n");
        let work = wt.join("sub");
        std::fs::create_dir_all(&work).unwrap();
        let got = enclosing(&work).unwrap();
        assert_eq!(got.top, wt);
        assert_eq!(
            got.exclude,
            Some(common.join("worktrees/w/../../info/exclude"))
        );
        assert_eq!(got.ignores, vec![wt.join(".gitignore")]);
    }

    #[test]
    fn the_global_excludes_are_asked_of_git_and_a_link_is_followed() {
        let base = tempfile::tempdir().unwrap();
        let home = base.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let work = base.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        // None: no file, nothing named.
        assert!(global_excludes(&home, &work, None).is_none());
        // The default, as a dotfile manager keeps it: a link to a file elsewhere.
        write(&base.path().join("dotfiles/ignore"), "a\n");
        std::fs::create_dir_all(home.join(".config/git")).unwrap();
        std::os::unix::fs::symlink(
            base.path().join("dotfiles/ignore"),
            home.join(".config/git/ignore"),
        )
        .unwrap();
        let got = global_excludes(&home, &work, None).unwrap();
        assert_eq!(
            got.src,
            std::fs::canonicalize(base.path().join("dotfiles/ignore")).unwrap()
        );
        assert_eq!(got.named, home.join(".config/git/ignore"));
        assert!(!got.configured);
        // Named by the configuration in the forms git expands: `~/`, and a file `[include]`d from the config.
        write(&home.join(".gitignore_global"), "b\n");
        write(&home.join(".gitconfig"), "[include]\n\tpath = extra\n");
        write(
            &home.join("extra"),
            "[core]\n\texcludesfile = ~/.gitignore_global\n",
        );
        let got = global_excludes(&home, &work, None).unwrap();
        assert_eq!(got.named, home.join(".gitignore_global"));
        assert!(got.configured);
        // With an `XDG_CONFIG_HOME` on the command, the default is under it, and that is the path git inside is given.
        let clean = tempfile::tempdir().unwrap();
        let (home, xdg) = (clean.path().join("h"), clean.path().join("x"));
        std::fs::create_dir_all(&home).unwrap();
        write(&xdg.join("git/ignore"), "c\n");
        let got = global_excludes(&home, &work, Some(&xdg)).unwrap();
        assert_eq!(got.named, xdg.join("git/ignore"));
        assert!(
            global_excludes(&home, &work, None).is_none(),
            "and not under the home"
        );
        // Named and missing: nothing to give git, which hides nothing either.
        write(
            &home.join("extra"),
            "[core]\n\texcludesfile = /nowhere/at/all\n",
        );
        assert!(global_excludes(&home, &work, None).is_none());
    }

    #[test]
    fn the_synthetic_repository_is_a_git_directory_with_the_rules_and_no_history() {
        let base = tempfile::tempdir().unwrap();
        write(&base.path().join("exclude"), "*.secret\n");
        let repo = base.path().join("synthetic");
        make_repository(&repo, Some(&base.path().join("exclude"))).unwrap();
        for part in ["HEAD", "config", "info/exclude"] {
            assert!(repo.join(part).is_file(), "{part}");
        }
        for part in ["objects", "refs"] {
            assert!(repo.join(part).is_dir(), "{part}");
        }
        assert_eq!(
            std::fs::read_to_string(repo.join("info/exclude")).unwrap(),
            "*.secret\n"
        );
        assert!(!repo.join("index").exists());
    }
}
