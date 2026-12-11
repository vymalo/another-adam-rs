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

/// The person's global excludes files that exist: `$HOME/.config/git/ignore` and what `core.excludesFile` names in
/// `~/.gitconfig` or `~/.config/git/config`.
pub(crate) fn global_excludes(home: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = vec![home.join(".config/git/ignore")];
    for config in [home.join(".gitconfig"), home.join(".config/git/config")] {
        let Ok(text) = std::fs::read_to_string(config) else {
            continue;
        };
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if !key.trim().eq_ignore_ascii_case("excludesfile") {
                continue;
            }
            let value = value.trim().trim_matches('"');
            let path = match value.strip_prefix("~/") {
                Some(rest) => home.join(rest),
                None => PathBuf::from(value),
            };
            if path.is_absolute() {
                found.push(path);
            }
        }
    }
    found.retain(|p| is_plain_file(p));
    found.dedup();
    found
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
    fn the_global_excludes_are_the_default_file_and_what_the_config_names() {
        let home = tempfile::tempdir().unwrap();
        write(&home.path().join(".config/git/ignore"), "a\n");
        write(&home.path().join(".gitignore_global"), "b\n");
        write(
            &home.path().join(".gitconfig"),
            "[user]\n\tname = t\n[core]\n\texcludesfile = ~/.gitignore_global\n",
        );
        let got = global_excludes(home.path());
        assert_eq!(
            got,
            vec![
                home.path().join(".config/git/ignore"),
                home.path().join(".gitignore_global")
            ]
        );
        // A file that is not there is not named.
        write(
            &home.path().join(".gitconfig"),
            "[core]\n\texcludesfile = /nowhere/at/all\n",
        );
        assert_eq!(
            global_excludes(home.path()),
            vec![home.path().join(".config/git/ignore")]
        );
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
