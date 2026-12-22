//! The Windows directory: a handle, and the calls relative to it (`adam-beneath-root`, which holds
//! the `unsafe`: this crate has none).
//!
//! Every name is one plain component, opened with `NtCreateFile` relative to the held handle and
//! without following a reparse point. A symlink, a junction or a mount point is refused at any
//! component, the last included; `..`, a drive (`C:x`), an alternate data stream (`x:s`) and a device
//! name (`NUL`) never reach the system. Where Unix says `ELOOP`, this says `is_link`.
//!
//! What differs from Unix, on purpose:
//!
//! * **Links are not followed.** [`Dir::read_link`] and [`Dir::symlink`] are `Unsupported`, so
//!   [`SlotDir::open_following`](super::SlotDir::open_following) refuses a link that stays inside the
//!   slot, where Unix follows it. Making a symlink needs a privilege Windows does not give by default.
//! * **An ACL, not mode bits.** [`Dir::set_private`] and [`Dir::make_private`] give the directory a
//!   protected ACL with one entry, all access for the user of the process, inherited by what is made in
//!   it (`adam_owner_pipe::make_directory_private`, which holds the `unsafe`). Nothing is inherited from
//!   the parent, so another user, the system and the administrators lose the access the parent gave.
//!   An administrator can still take ownership. The ACL is set on the handle held, not on a path.
//! * [`Meta::permissions`] is `0o666`, `0o777` for a directory, less the write bits of a read-only
//!   file.
//! * A listing is sorted by the UTF-16 units of the name, not by bytes.
//! * A file is replaced and removed with POSIX semantics (`FileRenameInfoEx`,
//!   `FileDispositionInfoEx`), which needs an NTFS volume. Every handle is opened with
//!   `FILE_SHARE_DELETE`, so an open file does not stop either.
//! * [`SlotDir::is_still_here`](super::SlotDir::is_still_here) compares file ids
//!   (`GetFileInformationByHandleEx`), and says `false` on a volume that has none.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use adam_beneath_root::{
    Dir as Held, FileId, FileMode, OpenError, attributes_of, check_component, file_id,
};

use super::{components_of, not_regular};

const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_READ_ATTRIBUTES: u32 = 0x80;
const FILE_SHARE_ALL: u32 = 0x7;
/// `ERROR_DIRECTORY`: what `STATUS_NOT_A_DIRECTORY` is as a Win32 error.
const ERROR_DIRECTORY: i32 = 267;
/// 100 ns ticks between 1601-01-01 and 1970-01-01.
const EPOCH_GAP_SECS: i64 = 11_644_473_600;

/// What names a directory beyond its path: the volume's id of it.
pub(super) type Identity = FileId;

/// How [`SlotDir`](super::SlotDir) opens a path below the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Backend {
    /// One component at a time, each opened relative to the handle of the one before
    /// (`NtCreateFile` with a `RootDirectory`), without following a reparse point.
    Handle,
}

impl Backend {
    /// The backend this system supports: the only one.
    pub fn detect() -> Self {
        Backend::Handle
    }
}

/// What a name below a slot is, from an open handle or a listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    attributes: u32,
    size: u64,
    mtime: i64,
}

impl Meta {
    /// From the attributes, the size and a `FILETIME` of the last write.
    fn new(attributes: u32, size: u64, filetime: u64) -> Self {
        let secs = i64::try_from(filetime / 10_000_000).unwrap_or(i64::MAX);
        Self {
            attributes,
            size,
            mtime: secs.saturating_sub(EPOCH_GAP_SECS),
        }
    }

    fn of(file: &File) -> io::Result<Self> {
        let meta = file.metadata()?;
        Ok(Self::new(
            meta.file_attributes(),
            meta.file_size(),
            meta.last_write_time(),
        ))
    }

    fn reparse(self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    /// A directory (not a link to one).
    pub fn is_dir(self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0 && !self.reparse()
    }

    /// A regular file (not a link).
    pub fn is_file(self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY == 0 && !self.reparse()
    }

    /// A link: any reparse point, a symlink, a junction or a mount point. It is never followed.
    pub fn is_symlink(self) -> bool {
        self.reparse()
    }

    /// The size in bytes.
    pub fn size(self) -> u64 {
        self.size
    }

    /// The time of the last modification, in whole seconds since the epoch.
    pub fn mtime_secs(self) -> i64 {
        self.mtime
    }

    /// The permission bits as Unix would show them: `0o666` (`0o777` for a directory), without the
    /// write bits for a read-only file. Windows has no others.
    pub fn permissions(self) -> u32 {
        let all = if self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            0o777
        } else {
            0o666
        };
        if self.attributes & FILE_ATTRIBUTE_READONLY != 0 {
            all & !0o222
        } else {
            all
        }
    }
}

/// The marks an [`io::Error`] carries for what Unix says with an errno.
#[derive(Debug)]
enum Mark {
    Link,
    NotDirectory,
}

impl fmt::Display for Mark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Mark::Link => "the name is a link (a symlink, a junction or another reparse point)",
            Mark::NotDirectory => "the name is not a directory",
        })
    }
}

impl std::error::Error for Mark {}

fn marked(mark: Mark) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, mark)
}

fn has_mark(e: &io::Error, wanted: &Mark) -> bool {
    e.get_ref()
        .and_then(|inner| inner.downcast_ref::<Mark>())
        .is_some_and(|mark| std::mem::discriminant(mark) == std::mem::discriminant(wanted))
}

/// The error of a name that is a file where a directory is needed.
pub(super) fn not_a_directory() -> io::Error {
    marked(Mark::NotDirectory)
}

/// Whether `e` says that a name is a link.
pub(super) fn is_link(e: &io::Error) -> bool {
    has_mark(e, &Mark::Link)
}

/// Whether `e` says that a name is not a directory.
pub(super) fn is_not_directory(e: &io::Error) -> bool {
    has_mark(e, &Mark::NotDirectory) || e.raw_os_error() == Some(ERROR_DIRECTORY)
}

/// Whether `e` says that there is nothing of that name.
pub(super) fn is_missing(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound
}

/// The error of making a name that is there.
pub(super) fn exists_error() -> io::Error {
    io::Error::from(io::ErrorKind::AlreadyExists)
}

/// What a replacement file gets before it is renamed over its target: nothing, there is no mode.
#[allow(clippy::unnecessary_wraps)]
pub(super) fn prepare_replacement(_file: &File) -> io::Result<()> {
    Ok(())
}

/// A name that is one plain component (see [`check_component`]).
pub(super) fn single(name: &OsStr) -> io::Result<&OsStr> {
    check_component(name).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{name:?} is not the name of one entry of a directory ({e})"),
        )
    })?;
    Ok(name)
}

/// `e` as the `io::Error` a caller of this module matches on.
fn io_error(e: OpenError) -> io::Error {
    match e {
        OpenError::ReparsePoint => marked(Mark::Link),
        OpenError::NotDirectory => marked(Mark::NotDirectory),
        OpenError::System(e) => e,
        OpenError::Component(e) => io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not the name of one entry of a directory ({e})"),
        ),
        other => io::Error::new(io::ErrorKind::InvalidInput, other.to_string()),
    }
}

fn unsupported(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{what} is not supported on Windows"),
    )
}

/// An open directory. Every name is one plain component of it, and nothing is followed: the
/// operations are the calls relative to its handle.
#[derive(Debug)]
pub struct Dir {
    held: Held,
}

impl Dir {
    /// Another handle of the same directory.
    ///
    /// # Errors
    ///
    /// `DuplicateHandle` failing.
    pub fn try_clone(&self) -> io::Result<Dir> {
        Ok(Dir {
            held: self.held.try_clone()?,
        })
    }

    /// What `name` is, without following it.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::NotFound`] when there is nothing of that name; `InvalidInput` when `name` is
    /// not one plain component.
    pub fn lstat(&self, name: &OsStr) -> io::Result<Meta> {
        let file = self.held.open_entry(name, false).map_err(io_error)?;
        Meta::of(&file)
    }

    /// The entries of this directory (`.` and `..` left out) with what each is, without following
    /// any, **sorted by the UTF-16 units of the name**: the order does not depend on the file
    /// system.
    ///
    /// The directory is read through a new handle of it, so two listings at once do not share a
    /// position.
    ///
    /// # Errors
    ///
    /// The errors of reopening and reading the directory.
    pub fn entries(&self) -> io::Result<Vec<(OsString, Meta)>> {
        self.read_entries(usize::MAX).map(|(entries, _)| entries)
    }

    /// Like [`entries`](Self::entries), but stops reading after `max + 1` entries: the first `max`
    /// that the directory yields (sorted by name among themselves, which are not necessarily the
    /// `max` smallest names of the directory) and whether there were more.
    ///
    /// # Errors
    ///
    /// The errors of reopening and reading the directory.
    pub fn entries_capped(&self, max: usize) -> io::Result<(Vec<(OsString, Meta)>, bool)> {
        self.read_entries(max)
    }

    fn read_entries(&self, max: usize) -> io::Result<(Vec<(OsString, Meta)>, bool)> {
        let (listed, more) = self.held.read_dir(max)?;
        let mut out: Vec<(OsString, Meta)> = listed
            .into_iter()
            .map(|e| {
                let meta = Meta::new(e.attributes, e.size, e.modified);
                (e.name, meta)
            })
            .collect();
        out.sort_by(|a, b| a.0.encode_wide().cmp(b.0.encode_wide()));
        Ok((out, more))
    }

    /// `err` of opening `name` as a directory, with the cause told: a link where a file is wanted is
    /// `NotADirectory` to the system, and a caller wants to tell a link from a file.
    fn classified(&self, name: &OsStr, err: io::Error) -> io::Error {
        if is_not_directory(&err) {
            return match self.lstat(name) {
                Ok(meta) if meta.is_symlink() => marked(Mark::Link),
                Ok(_) => marked(Mark::NotDirectory),
                Err(_) => err,
            };
        }
        err
    }

    /// Open the directory `name` of this one. A link is refused (`is_link`), a file is not a
    /// directory (`is_not_directory`).
    ///
    /// # Errors
    ///
    /// The errors of the open.
    pub fn open_dir(&self, name: &OsStr) -> io::Result<Dir> {
        match self.held.open_child(name) {
            Ok(held) => Ok(Dir { held }),
            Err(e) => Err(self.classified(name, io_error(e))),
        }
    }

    /// Open the regular file `name` for reading, and what it is. Not through a link, and not a
    /// directory.
    ///
    /// # Errors
    ///
    /// `InvalidInput` ("not a regular file") for anything but a regular file; the errors of the open.
    pub fn open_regular(&self, name: &OsStr) -> io::Result<(File, Meta)> {
        match self.held.open_file(name, FileMode::Read) {
            Ok(file) => {
                let meta = Meta::of(&file)?;
                if !meta.is_file() {
                    return Err(not_regular(Path::new(name)));
                }
                Ok((file, meta))
            }
            Err(OpenError::ReparsePoint | OpenError::NotFile) => Err(not_regular(Path::new(name))),
            Err(e) => Err(io_error(e)),
        }
    }

    /// Make the file `name`, which must not exist (a link there is not followed, it is in the way),
    /// for writing.
    ///
    /// # Errors
    ///
    /// The errors of the open; `AlreadyExists` when there is something of that name.
    pub fn create_new(&self, name: &OsStr) -> io::Result<File> {
        self.held
            .open_file(name, FileMode::CreateNew)
            .map_err(io_error)
    }

    /// Make the directory `name`.
    ///
    /// # Errors
    ///
    /// The errors of the create; `AlreadyExists` when there is something of that name.
    pub fn mkdir(&self, name: &OsStr) -> io::Result<()> {
        self.held.create_dir(name).map_err(io_error)
    }

    /// Make this directory private to its user: a protected ACL with one entry for the user of the
    /// process, inherited by what is made in it (the equal of mode `0700`).
    ///
    /// # Errors
    ///
    /// The error of the ACL call; `PermissionDenied` when this process may not change the ACL.
    pub fn set_private(&self) -> io::Result<()> {
        adam_owner_pipe::make_directory_private(self.held.as_file())
    }

    /// Rename `from` to `to`, both in this directory, replacing what is at `to` (a link is replaced,
    /// not followed). An open file at `to` is replaced too.
    ///
    /// # Errors
    ///
    /// The errors of the rename.
    pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        self.held.rename(from, to).map_err(io_error)
    }

    /// Remove the file or the link `name`; a link is removed and not what it leads to.
    ///
    /// # Errors
    ///
    /// The errors of the delete.
    pub fn unlink(&self, name: &OsStr) -> io::Result<()> {
        self.held.remove_file(name).map_err(io_error)
    }

    /// Remove the empty directory `name` of this one (a link is not a directory and is refused).
    ///
    /// # Errors
    ///
    /// The errors of the delete.
    pub fn rmdir(&self, name: &OsStr) -> io::Result<()> {
        self.held.remove_dir(name).map_err(io_error)
    }

    /// Make the directory `name` of this one private to its user, as [`set_private`](Self::set_private),
    /// without following a link: `name` is opened as a directory of this one first, and a link or a
    /// file is refused.
    ///
    /// # Errors
    ///
    /// A link (`is_link`), a file (`is_not_directory`), and the errors of
    /// [`set_private`](Self::set_private).
    pub fn make_private(&self, name: &OsStr) -> io::Result<()> {
        self.open_dir(name)?.set_private()
    }

    /// Making a link needs a privilege Windows does not give by default: `Unsupported`.
    ///
    /// # Errors
    ///
    /// Always `Unsupported`.
    pub fn symlink(&self, _target: &Path, _name: &OsStr) -> io::Result<()> {
        Err(unsupported("making a symbolic link"))
    }

    /// Links are not followed on Windows: `Unsupported`.
    ///
    /// # Errors
    ///
    /// Always `Unsupported`.
    pub fn read_link(&self, _name: &OsStr) -> io::Result<PathBuf> {
        Err(unsupported("reading a symbolic link"))
    }

    /// What this directory is.
    pub(super) fn meta(&self) -> io::Result<Meta> {
        Meta::of(self.held.as_file())
    }
}

/// Open the directory `name` of the directory at `parent`, without following a link, and what
/// names it. `parent` is followed as it is.
///
/// The directories are opened for adding names to them; where the system refuses that (a read-only
/// directory), they are opened for reading and listing only, and a change in them fails when it is
/// made.
pub(super) fn open_slot(
    parent: &Path,
    name: &OsStr,
    backend: Backend,
    plain: &dyn Fn() -> io::Error,
) -> io::Result<(Dir, Identity)> {
    let Backend::Handle = backend;
    let attempt = |writable: bool| -> io::Result<Held> {
        let above = if writable {
            Held::open_root_writable(parent)?
        } else {
            Held::open_root(parent)?
        };
        above.open_child(name).map_err(|e| match e {
            OpenError::ReparsePoint | OpenError::NotDirectory | OpenError::Component(_) => plain(),
            e => {
                let e = io_error(e);
                if is_not_directory(&e) { plain() } else { e }
            }
        })
    };
    let held = match attempt(true) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => attempt(false)?,
        other => other?,
    };
    let id = file_id(held.as_file())?;
    Ok((Dir { held }, id))
}

/// Whether `path` still leads to `dir`, which has the identity `id`: the handle's file id against
/// that of the name, opened without following a link, which must be a directory.
pub(super) fn still_here(dir: &Dir, path: &Path, id: Identity) -> bool {
    let Ok(held) = file_id(dir.held.as_file()) else {
        return false;
    };
    let Ok(named) = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    else {
        return false;
    };
    let Ok(attributes) = attributes_of(&named) else {
        return false;
    };
    let is_plain_dir = attributes & FILE_ATTRIBUTE_DIRECTORY != 0
        && attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0;
    is_plain_dir && held == id && file_id(&named).is_ok_and(|named| named == id)
}

/// The directory at `rel` below `dir` (`rel` empty: `dir` itself), walked one component at a time
/// with no link on the way.
fn walk(dir: &Dir, parts: &[&OsStr]) -> io::Result<Dir> {
    let mut at = dir.try_clone()?;
    for name in parts {
        at = at.open_dir(name)?;
    }
    Ok(at)
}

/// The directory at `rel` below `dir`, with no link on the way.
pub(super) fn open_dir_below(dir: &Dir, backend: Backend, rel: &Path) -> io::Result<Dir> {
    let Backend::Handle = backend;
    walk(dir, &components_of(rel)?)
}

/// Open the regular file `rel` below `dir` for reading. `base` is the path `rel` is below, for the
/// message.
pub(super) fn open_regular_below(
    dir: &Dir,
    backend: Backend,
    rel: &Path,
    base: &Path,
) -> io::Result<(File, Meta)> {
    let Backend::Handle = backend;
    let parts = components_of(rel)?;
    let Some((last, above)) = parts.split_last() else {
        return Err(not_regular(&base.join(rel)));
    };
    let at = walk(dir, above)?;
    match at.held.open_file(last, FileMode::Read) {
        Ok(file) => {
            let meta = Meta::of(&file)?;
            if !meta.is_file() {
                return Err(not_regular(&base.join(rel)));
            }
            Ok((file, meta))
        }
        Err(OpenError::ReparsePoint | OpenError::NotFile) => Err(not_regular(&base.join(rel))),
        Err(e) => Err(io_error(e)),
    }
}

/// Open `rel` below `dir` for reading, whatever it is: a link is refused (`is_link`), and a
/// directory is opened (its metadata says what it is).
pub(super) fn open_following_below(
    dir: &Dir,
    backend: Backend,
    rel: &Path,
) -> io::Result<(File, Meta)> {
    let Backend::Handle = backend;
    let parts = components_of(rel)?;
    let Some((last, above)) = parts.split_last() else {
        let file = dir.held.as_file().try_clone()?;
        let meta = Meta::of(&file)?;
        return Ok((file, meta));
    };
    let at = walk(dir, above)?;
    let file = at.held.open_entry(last, true).map_err(io_error)?;
    let meta = Meta::of(&file)?;
    if meta.is_symlink() {
        return Err(marked(Mark::Link));
    }
    Ok((file, meta))
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::process::Command;

    use super::super::SlotDir;
    use super::*;

    /// A junction `link` to `target`, made with `mklink /J` (it needs no privilege). `cmd` reads a
    /// `/` in an argument as a switch, so the paths are given with `\` only.
    fn junction(target: &Path, link: &Path) {
        let backslashed = |p: &Path| p.to_string_lossy().replace('/', "\\");
        let done = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(backslashed(link))
            .arg(backslashed(target))
            .output()
            .expect("cmd runs");
        assert!(
            done.status.success(),
            "mklink /J: {} {}",
            String::from_utf8_lossy(&done.stdout),
            String::from_utf8_lossy(&done.stderr)
        );
    }

    /// A slot with `a.txt` and `sub\b.txt`, and next to it `outside\secret`.
    fn volume() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().expect("a temp dir");
        let slot = tmp.path().join("slot");
        std::fs::create_dir_all(slot.join("sub")).expect("directories");
        std::fs::write(slot.join("a.txt"), "a\n").expect("a file");
        std::fs::write(slot.join("sub").join("b.txt"), "b\n").expect("a file");
        std::fs::create_dir_all(tmp.path().join("outside")).expect("directories");
        std::fs::write(tmp.path().join("outside").join("secret"), "s3cr3t\n").expect("a file");
        tmp
    }

    fn open(tmp: &tempfile::TempDir) -> SlotDir {
        SlotDir::open(&tmp.path().join("slot")).expect("the slot opens")
    }

    #[test]
    fn a_directory_is_made_private_and_stays_usable_by_its_user() {
        let tmp = volume();
        let slot = open(&tmp);
        let held = slot.dir_below(Path::new("")).expect("the slot");
        held.make_private(OsStr::new("sub"))
            .expect("sub is private");
        // The user keeps reading, listing and writing there.
        assert_eq!(
            slot.read_regular_text_below(Path::new("sub/b.txt"), 64)
                .expect("read"),
            "b\n"
        );
        slot.replace_file_below(Path::new("sub/new.txt"), b"new\n")
            .expect("written");
        held.set_private().expect("the slot is private");
        assert_eq!(
            slot.read_regular_text_below(Path::new("a.txt"), 64)
                .expect("read"),
            "a\n"
        );
    }

    #[test]
    fn a_link_or_a_file_is_not_made_private() {
        let tmp = volume();
        let slot = open(&tmp);
        junction(
            &tmp.path().join("outside"),
            &tmp.path().join("slot").join("link"),
        );
        let held = slot.dir_below(Path::new("")).expect("the slot");
        assert!(held.make_private(OsStr::new("link")).is_err(), "a junction");
        assert!(held.make_private(OsStr::new("a.txt")).is_err(), "a file");
    }

    #[test]
    fn a_slot_is_a_directory_itself_and_not_a_link_or_a_file() {
        let tmp = volume();
        let slot = tmp.path().join("slot");
        assert!(SlotDir::open(&slot).is_ok());
        junction(&slot, &tmp.path().join("link"));
        for refused in [tmp.path().join("link"), slot.join("a.txt")] {
            let e = SlotDir::open(&refused).unwrap_err();
            assert!(e.to_string().contains("not a plain directory"), "{e}");
        }
        let missing = SlotDir::open(&tmp.path().join("missing")).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_plain_file_round_trips_beneath_the_slot() {
        let tmp = volume();
        let slot = open(&tmp);
        assert_eq!(
            slot.read_regular_text_below(Path::new("sub\\b.txt"), 64)
                .expect("read"),
            "b\n"
        );
        slot.replace_file_below(Path::new("sub/new.txt"), b"new\n")
            .expect("written");
        assert_eq!(
            slot.read_regular_text_below(Path::new("sub/new.txt"), 64)
                .expect("read back"),
            "new\n"
        );
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("slot/sub/new.txt")).expect("by path"),
            "new\n"
        );
        let mut file = slot
            .dir_below(Path::new("sub"))
            .expect("sub")
            .create_new(OsStr::new("c.txt"))
            .expect("made");
        file.write_all(b"c\n").expect("written");
        drop(file);
        let (mut file, meta) = slot
            .open_regular_below(Path::new("sub/c.txt"))
            .expect("opened");
        let mut text = String::new();
        file.read_to_string(&mut text).expect("read");
        assert_eq!(
            (text.as_str(), meta.is_file(), meta.size()),
            ("c\n", true, 2)
        );
    }

    #[test]
    fn create_new_refuses_a_name_that_is_there_and_a_link_is_in_the_way() {
        let tmp = volume();
        let slot = open(&tmp);
        let refused = slot.create_new(OsStr::new("a.txt")).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        junction(
            &tmp.path().join("outside"),
            &tmp.path().join("slot").join("link"),
        );
        let refused = slot.create_new(OsStr::new("link")).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("outside").join("secret")).expect("untouched"),
            "s3cr3t\n"
        );
        assert_eq!(
            slot.read_regular_text_below(Path::new("a.txt"), 64)
                .expect("read"),
            "a\n"
        );
    }

    #[test]
    fn a_junction_or_a_symlink_is_refused_at_the_end_and_on_the_way() {
        let tmp = volume();
        let slot_path = tmp.path().join("slot");
        junction(&tmp.path().join("outside"), &slot_path.join("hop"));
        std::os::windows::fs::symlink_file(
            tmp.path().join("outside").join("secret"),
            slot_path.join("alias"),
        )
        .expect("a symlink is made (needs the symlink privilege)");
        let slot = open(&tmp);
        // On the way: `hop` leads to a directory that holds `secret`.
        let refused = slot
            .open_regular_below(Path::new("hop/secret"))
            .unwrap_err();
        assert!(is_link(&refused), "{refused}");
        assert!(matches!(
            slot.walk(Path::new("hop"), false),
            Err(super::super::WalkError::Link(0))
        ));
        assert!(slot.dir_below(Path::new("hop")).is_err());
        // At the end.
        let refused = slot.open_regular_below(Path::new("alias")).unwrap_err();
        assert!(
            refused.to_string().contains("not a regular file"),
            "{refused}"
        );
        assert!(slot.lstat(OsStr::new("alias")).expect("lstat").is_symlink());
        assert!(slot.lstat(OsStr::new("hop")).expect("lstat").is_symlink());
        // Following is not done at all on Windows: a link is refused.
        let refused = slot
            .open_following(Path::new("sub"), &|_| false)
            .expect("a directory is opened");
        assert!(refused.1.is_dir());
        assert!(slot.open_following(Path::new("alias"), &|_| false).is_err());
    }

    /// Unix follows such a link on a read. Windows does not (see the module docs): a junction, a
    /// directory symlink and a file symlink that all point inside the slot are refused.
    #[test]
    fn a_link_that_points_inside_the_slot_is_refused_too() {
        use std::os::windows::fs::{symlink_dir, symlink_file};

        let tmp = volume();
        let slot_path = tmp.path().join("slot");
        junction(&slot_path.join("sub"), &slot_path.join("junction"));
        symlink_dir("sub", slot_path.join("dir"))
            .expect("a symlink is made (needs the symlink privilege)");
        symlink_file("a.txt", slot_path.join("file"))
            .expect("a symlink is made (needs the symlink privilege)");
        // The links are good ones: by path, outside the slot's rules, each leads to its target.
        for (rel, text) in [
            ("junction/b.txt", "b\n"),
            ("dir/b.txt", "b\n"),
            ("file", "a\n"),
        ] {
            assert_eq!(
                std::fs::read_to_string(slot_path.join(rel)).expect(rel),
                text
            );
        }
        let slot = open(&tmp);
        for dir in ["junction", "dir"] {
            let below = Path::new(dir).join("b.txt");
            let refused = slot.open_regular_below(&below).unwrap_err();
            assert!(is_link(&refused), "{dir}: {refused}");
            assert!(
                matches!(
                    slot.walk(Path::new(dir), false),
                    Err(super::super::WalkError::Link(0))
                ),
                "{dir}"
            );
            assert!(slot.open_following(&below, &|_| false).is_err(), "{dir}");
        }
        assert!(slot.open_regular_below(Path::new("file")).is_err());
        assert!(slot.open_following(Path::new("file"), &|_| false).is_err());
        // The targets are read by their own names.
        assert_eq!(
            slot.read_regular_text_below(Path::new("sub/b.txt"), 64)
                .expect("read"),
            "b\n"
        );
    }

    #[test]
    fn a_dot_dot_a_drive_a_stream_and_a_device_never_leave_the_slot() {
        let tmp = volume();
        let slot = open(&tmp);
        for rel in [
            "..\\outside\\secret",
            "sub\\..\\..\\outside\\secret",
            "../outside/secret",
            "C:secret",
            "a.txt:stream",
            "nul",
        ] {
            assert!(
                slot.open_regular_below(Path::new(rel)).is_err(),
                "{rel:?} was opened"
            );
        }
        for name in ["..", "C:evil", "a.txt:s", "nul", "sub\\b.txt"] {
            assert!(
                slot.create_new(OsStr::new(name)).is_err(),
                "{name:?} was made"
            );
            assert!(slot.open_regular(OsStr::new(name)).is_err(), "{name:?}");
        }
        assert!(!tmp.path().join("outside").join("nul").exists());
    }

    #[test]
    fn a_file_replaces_one_that_is_open_and_the_old_handle_still_reads() {
        let tmp = volume();
        let slot = open(&tmp);
        let (mut held, _) = slot.open_regular_below(Path::new("a.txt")).expect("open");
        slot.replace_file_below(Path::new("a.txt"), b"replaced\n")
            .expect("replaced while open");
        assert_eq!(
            slot.read_regular_text_below(Path::new("a.txt"), 64)
                .expect("read"),
            "replaced\n"
        );
        let mut old = String::new();
        held.read_to_string(&mut old).expect("the old handle reads");
        assert_eq!(old, "a\n");
        // Nothing is left of the temporary file.
        let names: Vec<_> = slot
            .entries()
            .expect("listed")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, ["a.txt", "sub"]);
    }

    #[test]
    fn a_name_swapped_for_a_junction_is_no_longer_the_slot_that_was_opened() {
        let tmp = volume();
        let path = tmp.path().join("slot");
        let slot = open(&tmp);
        assert!(slot.is_still_here());
        std::fs::rename(&path, tmp.path().join("slot.away")).expect("the slot is moved");
        junction(&tmp.path().join("outside"), &path);
        assert!(!slot.is_still_here(), "a junction at the name");
        // What is done in the slot is done in the directory that was opened, not in the junction.
        slot.replace_file_below(Path::new("sub/new.txt"), b"new\n")
            .expect("written");
        assert!(!tmp.path().join("outside").join("new.txt").exists());
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("slot.away/sub/new.txt")).expect("moved"),
            "new\n"
        );
    }

    #[test]
    fn a_listing_says_what_each_entry_is_and_sorts_by_name() {
        let tmp = volume();
        junction(
            &tmp.path().join("outside"),
            &tmp.path().join("slot").join("link"),
        );
        let slot = open(&tmp);
        let listed = slot.entries().expect("listed");
        let names: Vec<_> = listed.iter().map(|(n, _)| n.to_string_lossy()).collect();
        assert_eq!(names, ["a.txt", "link", "sub"]);
        assert!(listed[0].1.is_file() && listed[0].1.size() == 2);
        assert!(listed[1].1.is_symlink() && !listed[1].1.is_dir());
        assert!(listed[2].1.is_dir());
        let (some, more) = slot.entries_capped(1).expect("listed");
        assert_eq!((some.len(), more), (1, true));
    }
}
