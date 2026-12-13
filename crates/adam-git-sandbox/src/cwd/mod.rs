//! The directory a command runs in.
//!
//! The server runs git in a directory of the work volume and nowhere else. [`Root`] holds the
//! volume's directory, opened once, and resolves a requested directory **from it, one component at
//! a time, refusing a link at any of them**: a slot or a mirror that a run replaced by a link to
//! somewhere else is not a place git is run. The check is made right before the command starts;
//! git is given the name and not the descriptor, so a swap in the moment between is not seen. What
//! that buys a run is a place in the sandbox, which holds nothing secret.
//!
//! One implementation per platform (ADR 0114, slice 4), and this module has only what they share:
//!
//! | Target | Holds the directory as | Opens a component with | Refuses |
//! |---|---|---|---|
//! | Unix | a descriptor | `openat` and `O_NOFOLLOW` | a symlink |
//! | Windows | a handle (`adam-beneath-root`) | `NtCreateFile` relative to it, without following | every reparse point: a symlink, a junction, a mount point |
//!
//! On Windows a component is also refused by name when it holds a separator, a drive or stream
//! colon, a wildcard, a device name or a trailing dot or space. Such a path is [`CwdError::Outside`].

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix::{Held, is_plain_name, open_child, open_root};
#[cfg(windows)]
use windows::{Held, is_plain_name, open_child, open_root};

use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// Why a directory is not one the server runs git in.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CwdError {
    /// The path is not absolute, or is not below the root, or has a `.` or `..` after it.
    #[error("{0} is not a directory below the root")]
    Outside(PathBuf),
    /// A component is a link, a file, or not there.
    #[error("{0} is not a plain directory (it is missing, a file or a link)")]
    NotPlain(PathBuf),
}

/// The work volume, as the server runs git in it.
#[derive(Debug, Clone)]
pub struct Root {
    path: PathBuf,
    dir: Arc<Held>,
}

impl Root {
    /// Open `path`, an absolute path of an existing directory (links in it are followed: it is
    /// the operator's).
    ///
    /// # Errors
    ///
    /// When `path` is not absolute or cannot be opened as a directory.
    pub fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the root must be an absolute path",
            ));
        }
        let dir = open_root(path)?;
        Ok(Self {
            path: normalized(path),
            dir: Arc::new(dir),
        })
    }

    /// The root, as it was given.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `cwd` if it is the root or a plain directory below it; the check opens each component from
    /// the root without following a link.
    ///
    /// # Errors
    ///
    /// [`CwdError`] saying which of the two it is.
    pub fn resolve(&self, cwd: &Path) -> Result<PathBuf, CwdError> {
        let outside = || CwdError::Outside(cwd.to_owned());
        let relative = cwd.strip_prefix(&self.path).map_err(|_| outside())?;
        let mut parts = Vec::new();
        for component in relative.components() {
            match component {
                Component::Normal(part) if is_plain_name(part) => parts.push(part),
                Component::CurDir => {}
                _ => return Err(outside()),
            }
        }
        let mut current: Option<Held> = None;
        for part in &parts {
            let from: &Held = current.as_ref().unwrap_or(&*self.dir);
            let next = open_child(from, part).map_err(|_| CwdError::NotPlain(cwd.to_owned()))?;
            current = Some(next);
        }
        Ok(parts.iter().fold(self.path.clone(), |p, part| p.join(part)))
    }
}

/// `path` without a trailing slash or `.` components (it is compared by components).
fn normalized(path: &Path) -> PathBuf {
    path.components().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link to the directory `target`, at `link`: a symlink on Unix; on Windows a symlink as well
    /// (it needs the symlink privilege, which a runner has), and the junction test below does not.
    fn link_dir(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(target, link).unwrap();
    }

    /// Absolute paths that are not below the work volume, in the form of the platform.
    #[cfg(unix)]
    const ABSOLUTE_ELSEWHERE: &[&str] = &["/", "/etc"];
    #[cfg(windows)]
    const ABSOLUTE_ELSEWHERE: &[&str] = &[
        r"C:\",
        r"C:\Windows",
        // A drive-relative path, a path of the current drive, and a share.
        r"C:work",
        r"\work",
        r"\\server\share\work",
    ];

    fn volume() -> (tempfile::TempDir, Root) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("work");
        std::fs::create_dir_all(root.join("workspaces").join("run").join("slot")).unwrap();
        std::fs::write(root.join("file"), "x").unwrap();
        let root = Root::open(&root).unwrap();
        (tmp, root)
    }

    #[test]
    fn the_root_and_what_is_plainly_below_it_are_accepted() {
        let (_tmp, root) = volume();
        let base = root.path().to_owned();
        assert_eq!(root.resolve(&base).unwrap(), base);
        let slot = base.join("workspaces").join("run").join("slot");
        assert_eq!(root.resolve(&slot).unwrap(), slot);
        // A `.` and a trailing separator are the same place.
        let mut dotted = base
            .join("workspaces")
            .join(".")
            .join("run")
            .into_os_string();
        dotted.push(std::path::MAIN_SEPARATOR_STR);
        assert_eq!(
            root.resolve(Path::new(&dotted)).unwrap(),
            base.join("workspaces").join("run")
        );
    }

    #[test]
    fn a_place_outside_the_root_is_refused() {
        let (tmp, root) = volume();
        let base = root.path().to_owned();
        let sep = std::path::MAIN_SEPARATOR;
        let mut outsides: Vec<PathBuf> = ABSOLUTE_ELSEWHERE.iter().map(PathBuf::from).collect();
        outsides.extend([
            tmp.path().to_owned(),
            PathBuf::from(format!("{}{sep}..{sep}etc", base.display())),
            PathBuf::from(format!("{}{sep}workspaces{sep}..{sep}..", base.display())),
            PathBuf::from("work"),
            PathBuf::from(format!("workspaces{sep}run")),
            // A sibling that shares the root's name as a prefix.
            PathBuf::from(format!("{}-other", base.display())),
        ]);
        for outside in outsides {
            assert!(
                matches!(root.resolve(&outside), Err(CwdError::Outside(_))),
                "{}",
                outside.display()
            );
        }
    }

    #[test]
    fn a_link_at_the_end_or_on_the_way_is_refused() {
        let (tmp, root) = volume();
        let base = root.path().to_owned();
        let run = base.join("workspaces").join("run");
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(elsewhere.join("inside")).unwrap();
        link_dir(&elsewhere, &run.join("link"));
        link_dir(&run.join("slot"), &base.join("alias"));

        for linked in [
            run.join("link"),
            run.join("link").join("inside"),
            base.join("alias"),
            base.join("alias").join("."),
        ] {
            assert!(
                matches!(root.resolve(&linked), Err(CwdError::NotPlain(_))),
                "{}",
                linked.display()
            );
        }
    }

    #[test]
    fn a_file_and_a_missing_place_are_not_directories() {
        let (_tmp, root) = volume();
        let base = root.path().to_owned();
        for not in [
            base.join("file"),
            base.join("workspaces").join("missing"),
            base.join("file").join("x"),
        ] {
            assert!(
                matches!(root.resolve(&not), Err(CwdError::NotPlain(_))),
                "{}",
                not.display()
            );
        }
    }

    #[test]
    fn a_root_that_is_not_a_directory_or_not_absolute_cannot_be_opened() {
        let (tmp, _root) = volume();
        assert!(Root::open(&tmp.path().join("work").join("file")).is_err());
        assert!(Root::open(&tmp.path().join("missing")).is_err());
        assert!(Root::open(Path::new("work")).is_err());
    }

    /// Names that Windows reads another way than the open does: a drive, a stream, a device, a
    /// trailing dot. They are refused as outside, before any open.
    #[cfg(windows)]
    #[test]
    fn a_name_that_windows_reads_as_something_else_is_refused() {
        let (_tmp, root) = volume();
        let base = root.path().display().to_string();
        for name in [
            r"C:evil",
            r"workspaces\run:stream",
            r"workspaces\run::$DATA",
            r"workspaces\NUL",
            r"workspaces\con.txt",
            r"workspaces\run.",
            r"workspaces\run ",
            r"workspaces\r*",
        ] {
            let path = PathBuf::from(format!("{base}\\{name}"));
            assert!(
                matches!(root.resolve(&path), Err(CwdError::Outside(_))),
                "{}",
                path.display()
            );
        }
    }

    /// A junction needs no privilege, and Windows resolves it like a link: it is refused at the end
    /// and on the way, and a name that was a directory and became a junction is refused.
    #[cfg(windows)]
    #[test]
    fn a_junction_at_the_end_or_on_the_way_is_refused() {
        fn junction(target: &Path, link: &Path) {
            let out = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stdout)
            );
        }
        let (tmp, root) = volume();
        let base = root.path().to_owned();
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(elsewhere.join("inside")).unwrap();
        junction(&elsewhere, &base.join("junction"));
        for linked in [base.join("junction"), base.join("junction").join("inside")] {
            assert!(
                matches!(root.resolve(&linked), Err(CwdError::NotPlain(_))),
                "{}",
                linked.display()
            );
        }

        let slot = base.join("workspaces").join("run").join("slot");
        assert_eq!(root.resolve(&slot).unwrap(), slot);
        std::fs::remove_dir_all(base.join("workspaces").join("run").join("slot")).unwrap();
        junction(&elsewhere, &slot);
        assert!(matches!(root.resolve(&slot), Err(CwdError::NotPlain(_))));
    }
}
