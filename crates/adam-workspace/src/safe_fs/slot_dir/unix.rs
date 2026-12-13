//! The Unix directory: a descriptor, and the `*at` calls on it (`openat2` where the kernel has it).

use adam_cell::OnceCell;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, RawMode, Stat};
use rustix::io::Errno;

use super::{components_of, not_regular};

/// What names a directory beyond its path: the device and the inode.
pub(super) type Identity = (u64, u64);

/// How [`SlotDir`](super::SlotDir) opens a path below the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Backend {
    /// `openat2` with `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS`: the kernel
    /// refuses a link on the way, in one call (Linux 5.6 or later).
    Kernel,
    /// One component at a time, each opened relative to the one before with `O_NOFOLLOW`: the same
    /// refusals, in more calls, where the kernel has no `openat2`.
    Walk,
}

impl Backend {
    /// The backend this system supports, probed once.
    pub fn detect() -> Self {
        static DETECTED: OnceCell<Backend> = OnceCell::const_new();
        *adam_cell::get_or_init(&DETECTED, || {
            if kernel_has_openat2() {
                Backend::Kernel
            } else {
                Backend::Walk
            }
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn no_links() -> rustix::fs::ResolveFlags {
    use rustix::fs::ResolveFlags;
    ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_MAGICLINKS
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn kernel_has_openat2() -> bool {
    rustix::fs::openat2(
        CWD,
        ".",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        no_links(),
    )
    .is_ok()
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn kernel_has_openat2() -> bool {
    false
}

/// What a name below a slot is, from `fstat` or `lstat`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    mode: RawMode,
    size: u64,
    mtime: i64,
}

impl Meta {
    fn of(stat: &Stat) -> Self {
        Self {
            mode: stat.st_mode,
            size: u64::try_from(stat.st_size).unwrap_or(0),
            #[allow(clippy::useless_conversion)]
            mtime: i64::from(stat.st_mtime),
        }
    }

    fn kind(self) -> FileType {
        FileType::from_raw_mode(self.mode)
    }

    /// A directory.
    pub fn is_dir(self) -> bool {
        self.kind() == FileType::Directory
    }

    /// A regular file.
    pub fn is_file(self) -> bool {
        self.kind() == FileType::RegularFile
    }

    /// A symbolic link (only `lstat` says so: an open file is never one).
    pub fn is_symlink(self) -> bool {
        self.kind() == FileType::Symlink
    }

    /// The size in bytes.
    pub fn size(self) -> u64 {
        self.size
    }

    /// The time of the last modification, in whole seconds since the epoch.
    pub fn mtime_secs(self) -> i64 {
        self.mtime
    }

    /// The permission bits (`0o7777`).
    #[allow(clippy::useless_conversion)]
    pub fn permissions(self) -> u32 {
        u32::from(self.mode & 0o7777)
    }
}

fn is(e: &io::Error, errno: Errno) -> bool {
    e.raw_os_error() == Some(errno.raw_os_error())
}

/// `name` is one plain component: not empty, not `.` or `..`, no `/`.
pub(super) fn single(name: &OsStr) -> io::Result<&OsStr> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name:?} is not the name of one entry of a directory"),
        ));
    }
    Ok(name)
}

/// An open directory. Every name is one plain component of it, and nothing is followed: the
/// operations are the `*at` calls on the descriptor.
#[derive(Debug)]
pub struct Dir {
    fd: OwnedFd,
}

impl Dir {
    /// Another descriptor of the same directory.
    ///
    /// # Errors
    ///
    /// `dup` failing.
    pub fn try_clone(&self) -> io::Result<Dir> {
        Ok(Dir {
            fd: self.fd.try_clone()?,
        })
    }

    /// What `name` is, without following it (`lstat`).
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::NotFound`] when there is nothing of that name; `InvalidInput` when `name` is
    /// not one plain component.
    pub fn lstat(&self, name: &OsStr) -> io::Result<Meta> {
        let stat = rustix::fs::statat(&self.fd, single(name)?, AtFlags::SYMLINK_NOFOLLOW)?;
        Ok(Meta::of(&stat))
    }

    /// The entries of this directory (`.` and `..` left out) with what each is, without following
    /// any, **sorted by the bytes of the name**: the order does not depend on the file system. An
    /// entry that goes away while the directory is read is left out.
    ///
    /// The directory is read through a new open file description of this descriptor, so two
    /// listings at once do not share a position.
    ///
    /// # Errors
    ///
    /// The errors of `openat`, `getdents` and `lstat`.
    pub fn entries(&self) -> io::Result<Vec<(OsString, Meta)>> {
        self.read_entries(usize::MAX).map(|(entries, _)| entries)
    }

    /// Like [`entries`](Self::entries), but stops reading after `max + 1` entries: the first
    /// `max` that the directory yields (sorted by name among themselves, which are not
    /// necessarily the `max` smallest names of the directory) and whether there were more. A
    /// directory of a million names costs `max + 1` `lstat`s, not a million.
    ///
    /// # Errors
    ///
    /// The errors of `openat`, `getdents` and `lstat`.
    pub fn entries_capped(&self, max: usize) -> io::Result<(Vec<(OsString, Meta)>, bool)> {
        self.read_entries(max)
    }

    fn read_entries(&self, max: usize) -> io::Result<(Vec<(OsString, Meta)>, bool)> {
        let fd = rustix::fs::openat(
            &self.fd,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let mut out = Vec::new();
        let mut more = false;
        for entry in rustix::fs::Dir::read_from(&fd)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name == b"." || name == b".." {
                continue;
            }
            if out.len() >= max {
                more = true;
                break;
            }
            let name = OsString::from_vec(name.to_vec());
            match self.lstat(&name) {
                Ok(meta) => out.push((name, meta)),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        out.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        Ok((out, more))
    }

    /// The directory `name` of this one, opened as [`open_dir`](Self::open_dir) does, with the
    /// kernel's refusal of links (`openat2`) when `backend` is [`Backend::Kernel`].
    fn open_dir_using(&self, name: &OsStr, backend: Backend) -> io::Result<Dir> {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if backend == Backend::Kernel {
            let name = single(name)?;
            match rustix::fs::openat2(
                &self.fd,
                name,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
                no_links(),
            ) {
                Err(Errno::NOSYS) => {}
                done => {
                    return done
                        .map(|fd| Dir { fd })
                        .map_err(|e| self.classified(name, e.into()));
                }
            }
        }
        let _ = backend;
        self.open_dir(name)
    }

    /// `err` of opening `name`, with the cause told: `O_NOFOLLOW` with `O_DIRECTORY` says
    /// `ENOTDIR` for a link, and a caller wants to tell a link from a file.
    fn classified(&self, name: &OsStr, err: io::Error) -> io::Error {
        if is(&err, Errno::LOOP) || is(&err, Errno::NOTDIR) {
            return match self.lstat(name) {
                Ok(meta) if meta.is_symlink() => Errno::LOOP.into(),
                Ok(_) => Errno::NOTDIR.into(),
                Err(_) => err,
            };
        }
        err
    }

    /// Open the directory `name` of this one. A link is `ELOOP`, a file `ENOTDIR`.
    ///
    /// # Errors
    ///
    /// The errors of `openat`.
    pub fn open_dir(&self, name: &OsStr) -> io::Result<Dir> {
        let name = single(name)?;
        let fd = rustix::fs::openat(
            &self.fd,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| self.classified(name, e.into()))?;
        Ok(Dir { fd })
    }

    /// `name` with `oflags` (and `O_NOFOLLOW`): a link is `ELOOP`.
    fn open_name(&self, name: &OsStr, oflags: OFlags, mode: Mode) -> io::Result<OwnedFd> {
        let name = single(name)?;
        rustix::fs::openat(
            &self.fd,
            name,
            oflags | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            mode,
        )
        .map_err(|e| self.classified(name, e.into()))
    }

    /// Open the regular file `name` for reading, and what it is. Not through a link, not a pipe
    /// (opened without waiting for a writer, and refused after `fstat`), a device or a directory.
    ///
    /// # Errors
    ///
    /// `InvalidInput` ("not a regular file") for anything but a regular file; the errors of `open`.
    pub fn open_regular(&self, name: &OsStr) -> io::Result<(File, Meta)> {
        let fd = self
            .open_name(
                name,
                OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY,
                Mode::empty(),
            )
            .map_err(|e| {
                if is(&e, Errno::LOOP) || is(&e, Errno::NXIO) {
                    not_regular(Path::new(name))
                } else {
                    e
                }
            })?;
        let file = File::from(fd);
        let meta = Meta::of(&rustix::fs::fstat(&file)?);
        if !meta.is_file() {
            return Err(not_regular(Path::new(name)));
        }
        Ok((file, meta))
    }

    /// Make the file `name`, which must not exist (`O_EXCL`: a link there is not followed, it is
    /// in the way), for writing. Mode `0666` less the umask.
    ///
    /// # Errors
    ///
    /// The errors of `open`; `AlreadyExists` when there is something of that name.
    pub fn create_new(&self, name: &OsStr) -> io::Result<File> {
        self.open_name(
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
            Mode::from_raw_mode(0o666),
        )
        .map(File::from)
    }

    /// Make the directory `name` (mode `0777` less the umask).
    ///
    /// # Errors
    ///
    /// The errors of `mkdirat`.
    pub fn mkdir(&self, name: &OsStr) -> io::Result<()> {
        rustix::fs::mkdirat(&self.fd, single(name)?, Mode::from_raw_mode(0o777))?;
        Ok(())
    }

    /// Make this directory private to its user: mode `0700` (`fchmod` on the descriptor held, so a
    /// link swapped in meanwhile is not followed).
    ///
    /// # Errors
    ///
    /// The errors of `fchmod`.
    pub fn set_private(&self) -> io::Result<()> {
        rustix::fs::fchmod(&self.fd, Mode::from_raw_mode(0o700))?;
        Ok(())
    }

    /// Rename `from` to `to`, both in this directory, replacing what is at `to` (a link is replaced,
    /// not followed).
    ///
    /// # Errors
    ///
    /// The errors of `renameat`.
    pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        rustix::fs::renameat(&self.fd, single(from)?, &self.fd, single(to)?)?;
        Ok(())
    }

    /// Remove the file or the link `name`; a link is removed and not what it leads to.
    ///
    /// # Errors
    ///
    /// The errors of `unlinkat`.
    pub fn unlink(&self, name: &OsStr) -> io::Result<()> {
        rustix::fs::unlinkat(&self.fd, single(name)?, AtFlags::empty())?;
        Ok(())
    }

    /// Remove the empty directory `name` of this one (`unlinkat` with `AT_REMOVEDIR`; a link is not
    /// a directory and is refused).
    ///
    /// # Errors
    ///
    /// The errors of `unlinkat`.
    pub fn rmdir(&self, name: &OsStr) -> io::Result<()> {
        rustix::fs::unlinkat(&self.fd, single(name)?, AtFlags::REMOVEDIR)?;
        Ok(())
    }

    /// Make the directory `name` of this one private to its user (`0700`), without following a link
    /// (a link is refused, not chmodded). For a caller that must read a directory that something made
    /// unreadable.
    ///
    /// Linux has no `fchmodat` that refuses a link (`AT_SYMLINK_NOFOLLOW` is `EOPNOTSUPP` there) and
    /// `fchmod` refuses an `O_PATH` descriptor. So the directory is held by such a descriptor, which
    /// needs no permission on it, and changed through `/proc/self/fd`, which names what the
    /// descriptor holds whatever is renamed into its place meanwhile.
    ///
    /// # Errors
    ///
    /// `ENOTDIR` for a file, `ELOOP` for a link, and the errors of `openat` and `chmod` (no `/proc`
    /// among them).
    pub fn make_private(&self, name: &OsStr) -> io::Result<()> {
        let name = single(name)?;
        let mode = Mode::from_raw_mode(0o700);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            use std::os::fd::AsRawFd as _;
            let held = rustix::fs::openat(
                &self.fd,
                name,
                OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|e| self.classified(name, e.into()))?;
            if !rustix::fs::fstat(&held).is_ok_and(|stat| {
                rustix::fs::FileType::from_raw_mode(stat.st_mode) == rustix::fs::FileType::Directory
            }) {
                return Err(Errno::NOTDIR.into());
            }
            rustix::fs::chmod(format!("/proc/self/fd/{}", held.as_raw_fd()), mode)?;
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        rustix::fs::chmodat(&self.fd, name, mode, AtFlags::SYMLINK_NOFOLLOW)?;
        Ok(())
    }

    /// Make the link `name` to `target`.
    ///
    /// # Errors
    ///
    /// The errors of `symlinkat`.
    pub fn symlink(&self, target: &Path, name: &OsStr) -> io::Result<()> {
        rustix::fs::symlinkat(target, &self.fd, single(name)?)?;
        Ok(())
    }

    /// Where the link `name` points.
    ///
    /// # Errors
    ///
    /// The errors of `readlinkat`.
    pub fn read_link(&self, name: &OsStr) -> io::Result<PathBuf> {
        let target = rustix::fs::readlinkat(&self.fd, single(name)?, Vec::new())?;
        Ok(PathBuf::from(OsString::from_vec(target.into_bytes())))
    }
}

/// The error of making a name that is there.
pub(super) fn exists_error() -> io::Error {
    io::Error::from(Errno::EXIST)
}

/// What a replacement file gets before it is renamed over its target: mode `0644`.
pub(super) fn prepare_replacement(file: &File) -> io::Result<()> {
    rustix::fs::fchmod(file, Mode::from_raw_mode(0o644))?;
    Ok(())
}

/// Whether `e` says that a name is a link.
pub(super) fn is_link(e: &io::Error) -> bool {
    is(e, Errno::LOOP)
}

/// Whether `e` says that a name is not a directory.
pub(super) fn is_not_directory(e: &io::Error) -> bool {
    is(e, Errno::NOTDIR)
}

/// Whether `e` says that there is nothing of that name.
pub(super) fn is_missing(e: &io::Error) -> bool {
    is(e, Errno::NOENT)
}

/// The error of a name that is a file where a directory is needed.
pub(super) fn not_a_directory() -> io::Error {
    io::Error::from(Errno::NOTDIR)
}

/// The device and the inode of a `stat`, whatever their types are here.
#[allow(clippy::unnecessary_cast)]
fn identity(stat: &Stat) -> Identity {
    (stat.st_dev as u64, stat.st_ino as u64)
}

impl Dir {
    /// What this directory is (`fstat` of the descriptor).
    pub(super) fn meta(&self) -> io::Result<Meta> {
        Ok(Meta::of(&rustix::fs::fstat(&self.fd)?))
    }
}

/// The directory `name` of the directory at `parent`, opened without following a link, and what
/// names it. `parent` is followed as it is.
pub(super) fn open_slot(
    parent: &Path,
    name: &OsStr,
    backend: Backend,
    plain: &dyn Fn() -> io::Error,
) -> io::Result<(Dir, Identity)> {
    let above = Dir {
        fd: rustix::fs::openat(
            CWD,
            parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?,
    };
    let held = above.open_dir_using(name, backend).map_err(|e| {
        if is(&e, Errno::LOOP) || is(&e, Errno::NOTDIR) {
            plain()
        } else {
            e
        }
    })?;
    let id = identity(&rustix::fs::fstat(&held.fd)?);
    Ok((held, id))
}

/// Whether `path` still leads to `dir`, which has the identity `id`: the descriptor's inode against
/// `lstat` of the name, which must be a directory and not a link.
pub(super) fn still_here(dir: &Dir, path: &Path, id: Identity) -> bool {
    let Ok(held) = rustix::fs::fstat(&dir.fd) else {
        return false;
    };
    let Ok(named) = rustix::fs::statat(CWD, path, AtFlags::SYMLINK_NOFOLLOW) else {
        return false;
    };
    identity(&held) == id && identity(&named) == id && Meta::of(&named).is_dir()
}

/// Open `rel` below `dir` with `oflags`, refusing a link anywhere on the way (the last component
/// included).
fn open_below(
    dir: &Dir,
    backend: Backend,
    rel: &Path,
    oflags: OFlags,
    mode: Mode,
) -> io::Result<OwnedFd> {
    // Plain components only, whatever the backend: `..` is refused here and not left to the
    // kernel to refuse in its own words.
    let parts = components_of(rel)?;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if backend == Backend::Kernel {
        let path: PathBuf = if parts.is_empty() {
            PathBuf::from(".")
        } else {
            parts.iter().collect()
        };
        match rustix::fs::openat2(
            &dir.fd,
            path.as_path(),
            oflags | OFlags::CLOEXEC,
            mode,
            no_links(),
        ) {
            // A kernel that lost the call since the probe: walk.
            Err(Errno::NOSYS) => {}
            done => return done.map_err(Into::into),
        }
    }
    let _ = backend;
    let Some((last, above)) = parts.split_last() else {
        return Ok(rustix::fs::openat(
            &dir.fd,
            ".",
            oflags | OFlags::CLOEXEC,
            mode,
        )?);
    };
    let mut at = dir.try_clone()?;
    for name in above {
        at = at.open_dir(name)?;
    }
    at.open_name(last, oflags, mode)
}

/// The directory at `rel` below `dir` (`rel` empty: `dir` itself), with no link on the way.
pub(super) fn open_dir_below(dir: &Dir, backend: Backend, rel: &Path) -> io::Result<Dir> {
    Ok(Dir {
        fd: open_below(
            dir,
            backend,
            rel,
            OFlags::RDONLY | OFlags::DIRECTORY,
            Mode::empty(),
        )?,
    })
}

/// Open the regular file `rel` below `dir` for reading. `base` is the path `rel` is below, for the
/// message.
pub(super) fn open_regular_below(
    dir: &Dir,
    backend: Backend,
    rel: &Path,
    base: &Path,
) -> io::Result<(File, Meta)> {
    let fd = open_below(
        dir,
        backend,
        rel,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY,
        Mode::empty(),
    )
    .map_err(|e| {
        if is(&e, Errno::LOOP) || is(&e, Errno::NXIO) {
            not_regular(&base.join(rel))
        } else {
            e
        }
    })?;
    let file = File::from(fd);
    let meta = Meta::of(&rustix::fs::fstat(&file)?);
    if !meta.is_file() {
        return Err(not_regular(&base.join(rel)));
    }
    Ok((file, meta))
}

/// Open `rel` below `dir` for reading, whatever it is, without waiting for a writer.
pub(super) fn open_following_below(
    dir: &Dir,
    backend: Backend,
    rel: &Path,
) -> io::Result<(File, Meta)> {
    let fd = open_below(
        dir,
        backend,
        rel,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY,
        Mode::empty(),
    )?;
    let file = File::from(fd);
    let meta = Meta::of(&rustix::fs::fstat(&file).map_err(io::Error::from)?);
    Ok((file, meta))
}
