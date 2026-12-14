//! Mirrors and per-run worktrees.

use adam_cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::credentials::DynGitCredentials;
use crate::disk::{DiskBudget, Sweep};
use crate::error::{WorkspaceError, WorkspaceResult};
use crate::git::{Auth, GitCmd, GitOutput, GitSandbox};
use crate::mirror_config;
use crate::person::{MirrorScope, PersonLabel};
use crate::repo::{RepoLocation, RepoRef, fnv1a};
use crate::run_workspace::{RunWorkspace, Slot};
use crate::safe_fs::{self, SlotDir};
use crate::worktree::{GitIdentity, Worktree};

mod mirror_sweep;
pub use mirror_sweep::MirrorSweep;

pub(crate) const REMOTE_TRACKING_PREFIX: &str = "refs/remotes/origin/";
/// The namespace of the branches worktrees are checked out on, and the only one that can be
/// continued ([`Workspaces::prepare_continuing`]).
const AGENT_BRANCH_PREFIX: &str = "agent/";
/// How many of the remote's branches the error about a missing branch names.
const MAX_BRANCHES_LISTED: usize = 30;
/// The metadata of the legacy layout: one worktree per run.
const META_VERSION: u32 = 1;
/// The metadata of a slot of a [`RunWorkspace`].
pub(crate) const SLOT_META_VERSION: u32 = 2;
/// The metadata of a reference slot. Higher than a repository slot's, so that a binary that does
/// not know references refuses it (its version check fails) instead of reading it as a repository
/// slot that can be written.
pub(crate) const REFERENCE_META_VERSION: u32 = 3;
const MAX_RUN_ID: usize = 128;
/// The empty tree of git (`git hash-object -t tree /dev/null`): what the first commit of an empty
/// repository points at.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Owns the workspace root: shared mirrors under `<root>/git/`, a workspace per run under
/// `<root>/workspaces/` (a directory of slots, each a repository's worktree or a scratch project:
/// see [`RunWorkspace`]), and small per-run metadata under `<root>/meta/` so a workspace can be
/// found again after a restart.
///
/// # Layout
///
/// ```text
/// <root>/git/<host>/<owner>/<repo>.git   bare mirror, shared by every run (deployments that do not verify people)
/// <root>/git/p-<label>/<host>/<owner>/<repo>.git   bare mirror of one person (`PERSON_MODE` on; see `PersonLabel`)
/// <root>/workspaces/<run>/<dir>/         a slot: a worktree on agent/<run-short-id>, or a scratch project
/// <root>/workspaces/<run>.lock           the run's lock, beside its directory (see Concurrency)
/// <root>/meta/<run>/<dir>.json           the slot's metadata (version 2; no secrets)
/// <root>/worktrees/<run>                 legacy: the run's one working tree (see below)
/// <root>/meta/<run>.json                 legacy: repo url, base branch, branch (no secrets)
/// ```
///
/// A run's workspace is [`Workspaces::run`]. The **legacy** layout, one worktree per run, is what
/// [`Workspaces::prepare`] and [`Workspaces::prepare_continuing`] still make (single-repository
/// helpers, and what a workspace made before slots existed holds): a [`RunWorkspace`] reads it as a
/// slot named after the repository and removes it with the rest, but never makes one.
///
/// # The mirror
///
/// The mirror is a *bare repository with a remote-tracking refspec*
/// (`git init --bare` + `remote.origin.fetch = +refs/heads/*:refs/remotes/origin/*`),
/// not a `git clone --mirror`. A `--mirror` clone maps remote heads onto
/// `refs/heads/*`, and `fetch --prune` would then reset or delete the local
/// `agent/*` branches that worktrees are checked out on. With this layout the
/// remote's branches live under `refs/remotes/origin/*` (so `origin/<base>`
/// resolves), and agent branches live under `refs/heads/agent/*`, untouched
/// by fetches.
///
/// # Concurrency
///
/// A per-mirror async lock serialises `fetch` and worktree add/remove (and the
/// few mirror-config writes) within this process. Under it, an exclusive
/// advisory file lock on `<mirror>.lock` (`std::fs::File::lock`, `flock(2)` on
/// Linux) serialises them across processes, so several workers can share one
/// root (the `shared` workspace placement) without git's own lock files making
/// one of them fail with "could not lock". The lock file sits next to the
/// mirror directory, never inside it, and the lock goes away with the file
/// handle, so a crashed process frees it. Both locks are held for the same
/// stretch: the async one first, then the file lock (taken on a blocking
/// thread), released in the opposite order.
///
/// The same pair of locks, on `<root>/workspaces/<run>.lock`, makes **one run's workspace** change
/// by one at a time: adding a slot (which picks its directory and its place in the order slots
/// joined), and removing the workspace. The run's lock is taken before the mirror's, never the
/// other way round, and never while holding another run's, except by
/// [`RunWorkspace::adopt_scratch`] and the repository half of adoption
/// ([`RunWorkspace::add_repository`]), which hold two runs' locks in the order of their paths while
/// a slot moves from one run to the other. The repository half then takes the mirror's, still
/// after every run's lock: it is the same run-then-mirror order as everywhere else, so the pair of
/// runs cannot wait on a mirror that waits on a run.
///
/// A root used by one process pays for one uncontended `flock` per operation.
/// The volume must honour file locks. *Unverified* for NFS and for Longhorn RWX:
/// test two workers against one repository before relying on it. A volume that
/// refuses the lock makes `prepare`, `remove` and `push` fail with
/// [`WorkspaceError::Io`] instead of running unlocked.
///
/// # Lifecycle
///
/// [`RunWorkspace::remove`] (and [`Workspaces::remove`], which does it) deletes the worktrees,
/// the scratch projects and the metadata, but deliberately keeps the
/// local `agent/*` branches: they are the only copy of any unpushed commits. A branch
/// stays owned by its run (`branch.<b>.adam-run` in the mirror's
/// config), so preparing the same run again re-attaches it. [`RunWorkspace::remove_keeping_scratch`]
/// leaves the scratch projects of a conversation behind, for a later run of it to take over.
///
/// Background `gc` is disabled for every command; nothing here needs it, and a
/// concurrent repack must not race with worktree operations.
#[derive(Clone)]
pub struct Workspaces {
    pub(crate) inner: Arc<Inner>,
    /// Whose mirrors this handle makes and opens ([`MirrorScope`]).
    pub(crate) scope: MirrorScope,
}

pub(crate) struct Inner {
    root: PathBuf,
    pub(crate) creds: DynGitCredentials,
    policy: Policy,
    /// Where the commands that carry no credential run, when the deployment has a git sandbox.
    sandbox: Option<GitSandbox>,
    /// What the root may hold, checked before anything new is made on disk.
    disk: Option<DiskBudget>,
    locks: Cell<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
    /// The slots of each run as this process last listed them (see [`SlotCache`]).
    slots: Cell<SlotCache>,
    /// How many times the slot metadata of a run was read from disk, for the test that proves the
    /// cache is hit.
    #[cfg(test)]
    slot_reads: AtomicU64,
}

/// The slots of each run as this process last listed them.
///
/// A tool call lists a run's slots on every call (`ToolEnv::slot_to_read`), and listing them
/// opens every slot's directory and reads its metadata; the set changes through
/// [`RunWorkspace`]'s own methods in this process, which call `Inner::forget_slots`, and through
/// another process on the same root (the `shared` placement), which the stamp of the metadata
/// sees. `epoch` makes a listing that was read while a change was being written not overwrite the
/// newer one.
#[derive(Default)]
struct SlotCache {
    epoch: u64,
    by_run: HashMap<String, CachedSlots>,
}

/// The slots of one run as they were listed, and what the metadata looked like then.
struct CachedSlots {
    stamp: SlotStamp,
    slots: Vec<Slot>,
}

/// What a run's metadata looked like when its slots were listed: the slot files in the directory
/// (`<root>/meta/<run>`) and the legacy file beside it (`<root>/meta/<run>.json`).
///
/// `Inner::write_meta_at` writes a temporary file and renames it into place, so an add, a removal
/// or an update changes the metadata, in this process or in another one on the same root. A
/// listing whose stamp differs is read again. What the stamp is made of differs by platform (see
/// [`DirStamp`]).
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SlotStamp {
    slots: DirStamp,
    legacy: Option<Stamp>,
}

/// The slot files of a run. On Unix, the directory's own [`Stamp`]: a change of an entry moves its
/// mtime, and an add or a removal through a rename also its inode.
#[cfg(unix)]
type DirStamp = Option<Stamp>;

/// The slot files of a run. On Windows, one [`Stamp`] for **each entry**, by name, and not the
/// directory's own. The directory's last-write time comes from the system clock, which ticks about
/// every 15.6 ms (a rename away and a rename back inside one tick leave the same time), and the
/// directory's file id never changes, so two different listings could have the same stamp: the
/// cause of a stale listing in `a_metadata_file_moved_behind_the_handle_is_read_again`. A name that
/// is gone, or one that is new, always differs.
#[cfg(windows)]
type DirStamp = Vec<(std::ffi::OsString, Stamp)>;

/// A path's modification time and the identity of what it names: the inode on Unix.
#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    mtime: Option<std::time::SystemTime>,
    id: u64,
}

/// A file's length, modification time and file id (a link is followed, as `stat` does).
#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    len: u64,
    mtime: Option<std::time::SystemTime>,
    id: adam_beneath_root::FileId,
}

impl SlotStamp {
    /// The stamp of the metadata of a run. Unix always vouches for it (a path that cannot be read
    /// stamps as missing, as before).
    #[cfg(unix)]
    fn of(slots: &Path, legacy: &Path) -> Option<Self> {
        Some(Self {
            slots: Stamp::of(slots),
            legacy: Stamp::of(legacy),
        })
    }

    /// The stamp of the metadata of a run, or `None` when it cannot vouch for it: a name it cannot
    /// read or give a file id (a volume without file ids, an entry that went while it looked, a
    /// refused access). The listing is then read and not kept, so it fails closed.
    #[cfg(windows)]
    fn of(slots: &Path, legacy: &Path) -> Option<Self> {
        Some(Self {
            slots: Stamp::of_entries(slots)?,
            legacy: match Stamp::of(legacy) {
                Ok(stamp) => Some(stamp),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(_) => return None,
            },
        })
    }
}

#[cfg(unix)]
impl Stamp {
    /// The stamp of `path` (a link is followed), or `None` when it cannot be read.
    fn of(path: &Path) -> Option<Self> {
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::metadata(path).ok()?;
        Some(Self {
            mtime: meta.modified().ok(),
            id: meta.ino(),
        })
    }
}

#[cfg(windows)]
impl Stamp {
    /// The stamp of the file at `path` (a link is followed).
    ///
    /// # Errors
    ///
    /// When the file cannot be read, or its volume gives no file id.
    fn of(path: &Path) -> io::Result<Self> {
        let meta = std::fs::metadata(path)?;
        Ok(Self {
            len: meta.len(),
            mtime: meta.modified().ok(),
            id: adam_beneath_root::file_id_at(path)?,
        })
    }

    /// The stamp of every entry of the directory `dir`, by name. A directory that is not there has
    /// none. `None` when one cannot be stamped: the directory could not be listed, or an entry
    /// went or could not be read between the listing and its stamp.
    fn of_entries(dir: &Path) -> Option<Vec<(std::ffi::OsString, Self)>> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(Vec::new()),
            Err(_) => return None,
        };
        let mut stamps = Vec::new();
        for entry in entries {
            let entry = entry.ok()?;
            stamps.push((entry.file_name(), Self::of(&entry.path()).ok()?));
        }
        stamps.sort_by(|a, b| a.0.cmp(&b.0));
        Some(stamps)
    }
}

/// Held while a mirror is being changed: the in-process lock, then the file lock. Fields drop
/// in order, so the file lock is released first.
#[must_use = "the mirror is only locked while the guard is alive"]
pub(crate) struct MirrorGuard {
    _file: std::fs::File,
    _local: tokio::sync::OwnedMutexGuard<()>,
}

/// Which repositories a [`Workspaces`] accepts. The default accepts
/// everything (the library predates the policy); see
/// [`Workspaces::allow_hosts`].
#[derive(Clone, Debug)]
struct Policy {
    /// `None`: any host. `Some`: only these (`host` or `host:port`).
    hosts: Option<Vec<String>>,
    /// Filesystem remotes and plain `http` (dev and test setups).
    allow_local: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            hosts: None,
            allow_local: true,
        }
    }
}

impl Policy {
    fn check(&self, loc: &RepoLocation) -> WorkspaceResult<()> {
        if loc.is_local() {
            return if self.allow_local {
                Ok(())
            } else {
                Err(WorkspaceError::Invalid(
                    "local repository paths and file:// URLs are not allowed".to_owned(),
                ))
            };
        }
        if !loc.is_secure() && !self.allow_local {
            return Err(WorkspaceError::Invalid(
                "repositories must be reached over https, not plain http".to_owned(),
            ));
        }
        match &self.hosts {
            Some(hosts) if !hosts.iter().any(|h| loc.matches_host(h)) => {
                Err(WorkspaceError::Invalid(format!(
                    "repository host {} is not allowed; allowed hosts: {}",
                    loc.host.replace('_', ":"),
                    if hosts.is_empty() {
                        "(none)".to_owned()
                    } else {
                        hosts.join(", ")
                    }
                )))
            }
            _ => Ok(()),
        }
    }
}

impl fmt::Debug for Workspaces {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Workspaces")
            .field("root", &self.inner.root)
            .finish_non_exhaustive()
    }
}

/// Persisted next to (not inside) the worktree; contains no credentials. Version 1 is the legacy
/// worktree of a run (`<root>/meta/<run>.json`); version 2 is a slot of a [`RunWorkspace`]
/// (`<root>/meta/<run>/<dir>.json`) and adds its `dir`, its `seq` and `kind: "repo"`.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Meta {
    pub(crate) version: u32,
    pub(crate) run: String,
    pub(crate) url: String,
    pub(crate) base_branch: String,
    /// The local branch the worktree has checked out (`agent/<run-short-id>`).
    pub(crate) branch: String,
    /// The conversation of the run that made the slot, as the caller named it: what lets a later
    /// run of the same conversation take the slot over, with its branch and its files, instead of
    /// making another worktree ([`RunWorkspace::add_repository`]). Absent for a slot made without
    /// one (and in metadata written before it existed): such a slot stays with its run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) conversation: Option<String>,
    /// The pushed branch this run continues, if it does: the name its commits are published
    /// under. Absent for a run on a branch of its own (and in metadata written before it existed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) remote_branch: Option<String>,
    /// Version 2: the slot's directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dir: Option<String>,
    /// Version 2: the order slots joined the run, from 1 (the legacy worktree is 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) seq: Option<u32>,
    /// Version 2: `"repo"`, or `"reference"` for a read-only slot (a detached checkout with no
    /// branch of its own: `branch` is then empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) kind: Option<String>,
    /// The name of the worktree's directory in the mirror's `worktrees/`, which is its git
    /// directory (`<mirror>/worktrees/<admin>`). The coder records it when it makes the worktree
    /// and pins every `git` it runs on the slot to it ([`GitPin`](crate::GitPin)): the slot's `.git`
    /// file says the same, but a run's commands can write that file, and a name read from it could
    /// be another run's directory. Absent from metadata written before it existed, which is then
    /// resolved from the mirror (see `Inner::admin_by_backpointer`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) admin: Option<String>,
    /// A token that is new each time the coder makes the directory `admin` names (the name is the
    /// same when a slot is removed and added again, the directory is not). A run pod's mounts
    /// follow a directory and not its name, so what a pod mounted of the directory is told apart
    /// from what is there now by this ([`Worktree::git_dir_generation`]). Absent from metadata
    /// written before it existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) admin_gen: Option<String>,
    /// The person whose mirror holds the slot's worktree: the directory name of their
    /// [`PersonLabel`], `p-` and 43 characters (never the pseudonym). Absent when the slot is in
    /// the shared mirror: every slot made before mirrors for each person, and every slot of a
    /// deployment that does not verify people. It is the record of where the worktree is; a
    /// handle of another person does not open the slot, whatever the repository's address says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) person: Option<String>,
}

impl Meta {
    /// The scope of the mirror the slot's worktree is in.
    pub(crate) fn mirror_scope(&self) -> WorkspaceResult<MirrorScope> {
        MirrorScope::from_meta(self.person.as_deref())
    }
}

/// The metadata of a scratch slot (version 2).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct ScratchMeta {
    pub(crate) version: u32,
    pub(crate) run: String,
    pub(crate) dir: String,
    pub(crate) seq: u32,
    /// `"scratch"`.
    pub(crate) kind: String,
    /// The repository whose slot the project's files were last copied into (its url as the
    /// caller wrote it, never a credential). Absent for a project that was never published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) published_to: Option<String>,
    /// The conversation of the run that made the project, as the caller named it: what lets a later
    /// run of the same conversation take the project over ([`RunWorkspace::adopt_scratch`]). Absent
    /// for a project made without one (and in metadata written before it existed): such a project
    /// stays with its run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) conversation: Option<String>,
    /// A token that is new each time the coder makes the project's directory, or moves it into a
    /// run's workspace (the same for a worktree is [`Meta::admin_gen`]). A run pod mounts a
    /// directory and not its name, so what a pod mounted of a slot is told apart from what is
    /// there now by this ([`Slot::generation`](crate::Slot::generation)). Absent from metadata
    /// written before it existed, and then absent until the directory is made again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) dir_gen: Option<String>,
}

/// What one metadata file of a slot says.
#[derive(Clone)]
pub(crate) enum SlotMeta {
    Repo(Meta),
    /// A reference: a [`Meta`] of kind `"reference"`.
    Reference(Meta),
    Scratch(ScratchMeta),
}

/// The `kind` of a reference slot's metadata.
pub(crate) const REFERENCE_KIND: &str = "reference";

impl SlotMeta {
    pub(crate) fn dir(&self) -> &str {
        match self {
            Self::Repo(m) | Self::Reference(m) => m.dir.as_deref().unwrap_or_default(),
            Self::Scratch(m) => &m.dir,
        }
    }

    pub(crate) fn seq(&self) -> u32 {
        match self {
            Self::Repo(m) | Self::Reference(m) => m.seq.unwrap_or(0),
            Self::Scratch(m) => m.seq,
        }
    }
}

/// One metadata file of a slot, as it is written: the fields of a [`Meta`] and a [`ScratchMeta`]
/// together, so that a file is parsed **once** and then told apart by its `kind`. A field added to
/// either type is added here too, and the compiler says so where the variant is built
/// ([`SlotFile::into_meta`]).
#[derive(Deserialize)]
struct SlotFile {
    version: u32,
    run: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    base_branch: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    remote_branch: Option<String>,
    #[serde(default)]
    dir: Option<String>,
    #[serde(default)]
    seq: Option<u32>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    admin: Option<String>,
    #[serde(default)]
    admin_gen: Option<String>,
    #[serde(default)]
    person: Option<String>,
    #[serde(default)]
    published_to: Option<String>,
    #[serde(default)]
    conversation: Option<String>,
    #[serde(default)]
    dir_gen: Option<String>,
}

impl SlotFile {
    /// What the file says: a scratch project (`kind: "scratch"`), a reference (`kind:
    /// "reference"`), or a repository slot (any other kind, including the files written before
    /// `kind` existed). The reason is what the file lacks for the shape its `kind` names.
    fn into_meta(self) -> Result<SlotMeta, String> {
        if self.kind.as_deref() == Some("scratch") {
            return Ok(SlotMeta::Scratch(ScratchMeta {
                version: self.version,
                run: self.run,
                dir: self.dir.ok_or("a scratch project has no directory")?,
                seq: self
                    .seq
                    .ok_or("a scratch project has no place in the order")?,
                kind: "scratch".to_owned(),
                published_to: self.published_to,
                conversation: self.conversation,
                dir_gen: self.dir_gen,
            }));
        }
        let meta = Meta {
            version: self.version,
            run: self.run,
            url: self.url.ok_or("a repository slot has no url")?,
            base_branch: self
                .base_branch
                .ok_or("a repository slot has no base branch")?,
            branch: self.branch.ok_or("a repository slot has no branch")?,
            conversation: self.conversation,
            remote_branch: self.remote_branch,
            dir: self.dir,
            seq: self.seq,
            kind: self.kind,
            admin: self.admin,
            admin_gen: self.admin_gen,
            person: self.person,
        };
        Ok(if meta.kind.as_deref() == Some(REFERENCE_KIND) {
            SlotMeta::Reference(meta)
        } else {
            SlotMeta::Repo(meta)
        })
    }
}

/// Where a worktree is made, and the metadata file that records it.
#[derive(Clone)]
pub(crate) struct Target {
    /// The worktree directory.
    pub(crate) path: PathBuf,
    /// The metadata file.
    pub(crate) meta_path: PathBuf,
    /// The slot's directory name.
    pub(crate) dir: String,
    /// `Some` for a slot of a [`RunWorkspace`] (metadata version 2): its place in the order slots
    /// joined. `None` for the legacy worktree of a run.
    pub(crate) seq: Option<u32>,
    /// A reference: checked out detached, with no branch of its own and nothing to push.
    pub(crate) reference: bool,
    /// For a reference: the commit to check out instead of the branch's tip (the one it was first
    /// read at).
    pub(crate) pin: Option<String>,
}

impl Target {
    /// The version of the metadata this target's file has.
    fn meta_version(&self) -> u32 {
        if self.reference {
            REFERENCE_META_VERSION
        } else if self.seq.is_some() {
            SLOT_META_VERSION
        } else {
            META_VERSION
        }
    }
}

impl Workspaces {
    /// Use `root` (created on demand) for mirrors and worktrees.
    ///
    /// `root` must be on persistent storage: uncommitted work in a worktree
    /// under `/tmp` did not survive restarts in earlier systems.
    pub fn new(root: PathBuf, creds: DynGitCredentials) -> Self {
        let root = std::path::absolute(&root).unwrap_or(root);
        Self {
            inner: Arc::new(Inner {
                root,
                creds,
                policy: Policy::default(),
                sandbox: None,
                disk: None,
                locks: Cell::new(HashMap::new()),
                slots: Cell::default(),
                #[cfg(test)]
                slot_reads: AtomicU64::new(0),
            }),
            scope: MirrorScope::Shared,
        }
    }

    /// Keep a mirror for each person (ADR 0041, the amendment on decision 3): a handle with no
    /// person ([`for_person`](Self::for_person) with `None`) makes and opens **no** mirror
    /// ([`WorkspaceError::NoPerson`]), instead of using the shared one. Call it when the
    /// deployment verifies people (`PERSON_MODE` is not `off`), right after [`Workspaces::new`].
    /// What was made before stays where it is: see [`RunWorkspace`] on slots of another scope.
    #[must_use]
    pub fn with_person_mirrors(self) -> Self {
        Self {
            inner: self.inner,
            scope: MirrorScope::NoPerson,
        }
    }

    /// Whether the deployment keeps a mirror for each person ([`with_person_mirrors`](Self::with_person_mirrors)).
    pub fn keeps_person_mirrors(&self) -> bool {
        !matches!(self.scope, MirrorScope::Shared)
    }

    /// The same workspaces, for `person`: its new slots and mirrors are the person's, at
    /// `git/p-<label>/...`. With `None`, the handle is the one of **no person**, which makes and
    /// opens no mirror (fail closed). Call it on the deployment's handle, once for each message.
    ///
    /// A deployment that does not keep a mirror for each person
    /// ([`with_person_mirrors`](Self::with_person_mirrors) was not called) has people nowhere: the
    /// shared handle comes back whatever `person` says, so a pseudonym that arrives in a place it
    /// should not (the mode is `off`) chooses nothing.
    #[must_use]
    pub fn for_person(&self, person: Option<&PersonLabel>) -> Self {
        let scope = match (&self.scope, person) {
            (MirrorScope::Shared, _) => MirrorScope::Shared,
            (_, Some(label)) => MirrorScope::Person(label.clone()),
            (_, None) => MirrorScope::NoPerson,
        };
        Self {
            inner: Arc::clone(&self.inner),
            scope,
        }
    }

    /// The accounts the credentials are confined to, if they are
    /// ([`GitCredentials::acts_for`](crate::GitCredentials::acts_for)): `None` for a token.
    ///
    /// # Errors
    ///
    /// Whatever the credentials report when they are asked.
    pub async fn acts_for(&self) -> WorkspaceResult<Option<Vec<String>>> {
        self.inner.creds.acts_for().await
    }

    /// Accept only repositories on these hosts. An entry is a host name (any
    /// port) or `host:port`, compared case-insensitively; the list replaces an
    /// earlier one, and an empty list accepts nothing.
    ///
    /// **Call this whenever the repository URL comes from somebody else** (a
    /// model, a user, a webhook). The URL decides where `git` connects, and
    /// that is where the credentials are sent; without an allowlist, any host
    /// a caller names receives the token. A refused repository is
    /// [`WorkspaceError::Invalid`], reported before any process is spawned or
    /// any credential is requested. Pair it with a
    /// [`ScopedToken`](crate::ScopedToken) for defence in depth.
    ///
    /// Configure the value right after [`Workspaces::new`]; the per-mirror
    /// locks of an earlier handle are not shared with the returned one.
    #[must_use]
    pub fn allow_hosts<I, S>(self, hosts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let hosts = hosts
            .into_iter()
            .map(|h| h.as_ref().trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();
        self.with_policy(|p| p.hosts = Some(hosts))
    }

    /// Whether filesystem remotes (an absolute path or a `file://` URL) and
    /// plain `http://` remotes are accepted. Default: `true`, for
    /// backwards compatibility; production setups that take URLs from others
    /// pass `false`. Local remotes never receive credentials.
    ///
    /// Configure the value right after [`Workspaces::new`], like
    /// [`Workspaces::allow_hosts`].
    #[must_use]
    pub fn allow_local(self, allow: bool) -> Self {
        self.with_policy(|p| p.allow_local = allow)
    }

    fn with_policy(self, change: impl FnOnce(&mut Policy)) -> Self {
        let mut policy = self.inner.policy.clone();
        change(&mut policy);
        Self {
            inner: Arc::new(Inner {
                root: self.inner.root.clone(),
                creds: self.inner.creds.clone(),
                policy,
                sandbox: self.inner.sandbox.clone(),
                disk: self.inner.disk.clone(),
                locks: Cell::new(HashMap::new()),
                slots: Cell::default(),
                #[cfg(test)]
                slot_reads: AtomicU64::new(0),
            }),
            scope: self.scope,
        }
    }

    /// Run the `git` commands that carry no credential (`status`, `add`, `diff`, `commit` and its
    /// plumbing, `worktree`, `config`, ...) in the **git sandbox** whose server listens on `socket`
    /// (`adam-git-sandbox`), instead of in this process's container. The commands that talk to a
    /// remote (`fetch`, `push`, `ls-remote`) and everything that carries a token stay here, on the
    /// bare mirror, after its configuration has been put back to what the workspace writes
    /// (`mirror_config`).
    ///
    /// Why: `git` runs what a repository's configuration names (a `filter.*.clean`), and a
    /// repository can be one a run wrote (a scratch project, an embedded repository in a worktree).
    /// In the sandbox, that program runs where no secret is readable. **The sandbox's container must
    /// mount the work volume at the same path as this one**, and a sandbox that cannot be reached
    /// makes those commands fail: they are never run here instead.
    ///
    /// Without this call (the default) every command runs here, as it always did, and a repository's
    /// configuration can run a program next to the coder's secrets.
    ///
    /// Configure the value right after [`Workspaces::new`], like
    /// [`Workspaces::allow_hosts`].
    #[must_use]
    pub fn with_git_sandbox(self, socket: impl Into<PathBuf>) -> Self {
        let sandbox = GitSandbox::new(socket, &self.inner.root);
        Self {
            inner: Arc::new(Inner {
                root: self.inner.root.clone(),
                creds: self.inner.creds.clone(),
                policy: self.inner.policy.clone(),
                sandbox: Some(sandbox),
                disk: self.inner.disk.clone(),
                locks: Cell::new(HashMap::new()),
                slots: Cell::default(),
                #[cfg(test)]
                slot_reads: AtomicU64::new(0),
            }),
            scope: self.scope,
        }
    }

    /// Refuse to make a new mirror or worktree when the root is over `disk`, or when the disk has
    /// less than the budget's reserve free: [`WorkspaceError::DiskFull`], class `Rejected`, before
    /// any process is spawned or any credential is requested. A worktree that already exists is
    /// found again whatever the budget says, so a run that has its workspace is never cut off from it.
    ///
    /// Configure the value right after [`Workspaces::new`], like
    /// [`Workspaces::allow_hosts`].
    #[must_use]
    pub fn with_disk_budget(self, disk: DiskBudget) -> Self {
        Self {
            inner: Arc::new(Inner {
                root: self.inner.root.clone(),
                creds: self.inner.creds.clone(),
                policy: self.inner.policy.clone(),
                sandbox: self.inner.sandbox.clone(),
                disk: Some(disk),
                locks: Cell::new(HashMap::new()),
                slots: Cell::default(),
                #[cfg(test)]
                slot_reads: AtomicU64::new(0),
            }),
            scope: self.scope,
        }
    }

    /// Remove the workspaces of the finished `runs` that hold no unpushed work, and keep the others
    /// ([`RunWorkspace::remove_if_pushed`]): what frees disk when the budget is full. A run that
    /// cannot be checked (a git failure, unreadable metadata) is kept: when in doubt the work stays.
    pub async fn sweep_finished(&self, runs: &[String]) -> Sweep {
        let mut sweep = Sweep::default();
        for run in runs {
            let removed = match self.run(run) {
                Ok(workspace) => workspace.remove_if_pushed().await,
                Err(e) => Err(e),
            };
            match removed {
                Ok(true) => sweep.removed.push(run.clone()),
                Ok(false) => sweep.kept.push(run.clone()),
                Err(e) => {
                    tracing::warn!(run = %run, error = %e, "kept a workspace that could not be checked");
                    sweep.kept.push(run.clone());
                }
            }
        }
        sweep
    }

    /// The git sandbox the commands that carry no credential run in, if the deployment has one
    /// ([`with_git_sandbox`](Self::with_git_sandbox)).
    pub fn git_sandbox(&self) -> Option<&GitSandbox> {
        self.inner.sandbox.as_ref()
    }

    /// The workspace root.
    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    /// Whether the policy ([`allow_hosts`](Self::allow_hosts), [`allow_local`](Self::allow_local))
    /// accepts `repo`: the check every operation that takes a repository makes first, for a caller
    /// that wants to refuse (or to ask a person about) a repository before anything else happens.
    /// Nothing is spawned, requested or written.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] when the repository's address cannot be read or its host or kind
    /// is not allowed, with the reason.
    pub fn check_repository(&self, repo: &RepoRef) -> WorkspaceResult<()> {
        self.check_repo(repo).map(|_| ())
    }

    /// `repo`'s location, once the policy has accepted it: a refused repository is an error
    /// before any process is spawned or any credential is requested.
    pub(crate) fn check_repo(&self, repo: &RepoRef) -> WorkspaceResult<RepoLocation> {
        let loc = repo.locate()?;
        self.inner.policy.check(&loc)?;
        Ok(loc)
    }

    /// The **single-repository helper**: the run's one worktree, in the legacy layout. For a
    /// workspace of several repositories and scratch projects use [`Workspaces::run`].
    ///
    /// Mirror at `<root>/git/<host>/<owner>/<repo>.git` (created or fetched),
    /// worktree at `<root>/worktrees/<run>`, on a new branch
    /// `agent/<run-short-id>` from `origin/<base_branch>`.
    ///
    /// Idempotent for the same run: if its worktree already exists (also after
    /// a process restart) it is returned as is, without fetching, and any
    /// uncommitted changes in it are untouched. If the worktree directory was
    /// lost but the run's branch survives in the mirror, the branch is
    /// re-attached, keeping its commits.
    ///
    /// `<run-short-id>` is the first 8 characters of `run` (restricted to
    /// `[A-Za-z0-9_-]`). If another run already owns that branch name (UUIDv7
    /// ids created within about a minute of each other share their first 8
    /// characters), the id is extended in steps of 4 characters until the name
    /// is free; the choice is recorded, so it is stable for the run.
    ///
    /// # Errors
    ///
    /// * [`WorkspaceError::Invalid`]: bad `run` (must be 1-128 characters of
    ///   `[A-Za-z0-9._-]`, not starting with `.`), bad url or base branch.
    /// * [`WorkspaceError::NotFound`]: the remote or `origin/<base_branch>`
    ///   does not exist.
    /// * [`WorkspaceError::Conflict`]: `run` is already bound to another repo.
    /// * [`WorkspaceError::Corrupt`]: the worktree path exists but is not a
    ///   worktree of this mirror; call [`Workspaces::remove`].
    /// * network and auth failures from `git fetch` (see
    ///   [`Classify::is_retryable`](adam_error::Classify::is_retryable)).
    #[tracing::instrument(skip(self, repo), fields(repo = %repo.url, run = %run))]
    pub async fn prepare(&self, repo: &RepoRef, run: &str) -> WorkspaceResult<Worktree> {
        self.prepare_on(repo, run, None).await
    }

    /// Like [`prepare`](Self::prepare), but the worktree **continues a branch that was pushed
    /// before** (by an earlier run, say): it starts from `origin/<existing>` instead of
    /// `origin/<base_branch>`. [`Worktree::push`] publishes its commits to the run's own branch,
    /// and only [`Worktree::publish`] moves `existing` to them (a pull request from `existing` is
    /// updated by that, when the caller decides the work may be published there).
    /// [`Worktree::branch`] is `existing`.
    ///
    /// The run still has a local branch of its own (`agent/<run-short-id>`), which is what is
    /// checked out and pushed, so the worktree never collides with the one of the run that pushed
    /// `existing`, and `publish` stays a fast-forward (never forced): if `existing` has moved on
    /// the remote in a way that is not a fast-forward of this run's work, `publish` refuses
    /// ([`WorkspaceError::Conflict`]) and `existing` is untouched.
    ///
    /// `existing` must be one of this crate's own branches, `agent/<...>`, so that a caller that
    /// takes the name from somebody else can never publish onto `main` or onto a person's branch,
    /// and it must exist on the remote (it is whatever the fetch found).
    ///
    /// Idempotent like `prepare`; a run that is already bound to a different branch (or to a
    /// branch of its own) is a [`WorkspaceError::Conflict`].
    ///
    /// # Errors
    ///
    /// As [`prepare`](Self::prepare), and: [`WorkspaceError::Invalid`] when `existing` is not an
    /// `agent/*` branch name or is the base branch, [`WorkspaceError::NotFound`] when it does not
    /// exist on the remote, [`WorkspaceError::Conflict`] as above.
    #[tracing::instrument(skip(self, repo), fields(repo = %repo.url, run = %run, existing = %existing))]
    pub async fn prepare_continuing(
        &self,
        repo: &RepoRef,
        run: &str,
        existing: &str,
    ) -> WorkspaceResult<Worktree> {
        self.prepare_on(repo, run, Some(existing)).await
    }

    async fn prepare_on(
        &self,
        repo: &RepoRef,
        run: &str,
        existing: Option<&str>,
    ) -> WorkspaceResult<Worktree> {
        validate_run(run)?;
        let loc = repo.locate()?;
        let target = self.inner.legacy_target(run, &loc);
        self.prepare_at(repo, run, existing, None, &target).await
    }

    /// Make (or find again) the worktree of `repo` for `run` at `target`: what [`prepare`] does
    /// for the legacy worktree and a [`RunWorkspace`] does for a slot.
    ///
    /// [`prepare`]: Self::prepare
    pub(crate) async fn prepare_at(
        &self,
        repo: &RepoRef,
        run: &str,
        existing: Option<&str>,
        conversation: Option<&str>,
        target: &Target,
    ) -> WorkspaceResult<Worktree> {
        validate_run(run)?;
        // The URL is checked before anything else runs: a refused repository
        // costs no process, no request and no credential.
        let loc = repo.locate()?;
        self.inner.policy.check(&loc)?;
        self.inner.validate_base(&repo.base_branch).await?;
        if let Some(existing) = existing {
            self.inner
                .validate_continued(existing, &repo.base_branch)
                .await?;
        }
        // The mirror is the handle's person's, and a slot that exists is opened only by a handle of
        // the scope it was made in: it is looked at **before** the mirror's directories are made,
        // so that a refusal leaves the disk as it was.
        let mirror = self.inner.root.join(loc.mirror_relative_in(&self.scope)?);
        if let Some(recorded) = self
            .inner
            .read_meta_at(&target.meta_path, run, target.meta_version())
            .await?
        {
            check_same_scope(&recorded, &self.scope)?;
        }
        let path = &target.path;

        // **Before the lock**, because taking it makes the mirror's directories (`<root>/git/...`):
        // a refusal must leave the disk as it was, and those are what a refused clone used to leave
        // behind (ADR 0065 decision 7). A run that already has its worktree is not new work and is
        // found again below whatever the budget says, so it is not measured here; this is a look
        // without the lock, and the worktree is only made if the locked read below finds none.
        if let Some(disk) = &self.inner.disk
            && !(exists(&target.meta_path).await? && exists(path).await?)
        {
            disk.admit(&self.inner.root).await?;
        }

        let _guard = self.inner.lock_mirror(&mirror).await?;

        let mut meta = self
            .inner
            .read_meta_at(&target.meta_path, run, target.meta_version())
            .await?;
        if let Some(m) = &meta {
            check_same_scope(m, &self.scope)?;
            if m.url != repo.url {
                return Err(WorkspaceError::Conflict(format!(
                    "run {run} is already bound to {}, not {}",
                    m.url, repo.url
                )));
            }
            // Asking again for what the run has is fine; asking for another branch is not. A
            // plain `prepare` of a run that continues a branch just finds its worktree.
            if let Some(existing) = existing
                && m.remote_branch.as_deref() != Some(existing)
            {
                return Err(WorkspaceError::Conflict(match &m.remote_branch {
                    Some(bound) => format!("run {run} already continues {bound}, not {existing}"),
                    None => format!(
                        "run {run} already has a branch of its own ({}) and cannot continue {existing}",
                        m.branch
                    ),
                }));
            }
        }
        // A slot records the conversation of the run that prepares it: it is what lets a later
        // task of the same conversation adopt it ([`RunWorkspace::add_repository`]) instead of
        // making another worktree and branch. A slot found again is recorded too -- metadata
        // written before the field existed, and a slot a caller prepared without naming one.
        if let Some(m) = meta.as_mut()
            && !target.reference
            && m.conversation.is_none()
            && let Some(conversation) = conversation
        {
            m.conversation = Some(conversation.to_owned());
            self.inner.write_meta_at(&target.meta_path, m).await?;
        }
        if let Some(m) = &meta
            && let Some(root) = self.inner.valid_worktree(path, &mirror).await
        {
            return Ok(self
                .inner
                .open_worktree(m, &target.dir, root, mirror, &target.meta_path)
                .await);
        }
        if exists(path).await? {
            return Err(WorkspaceError::Corrupt(format!(
                "{} exists but is not a worktree of {}; remove the run first",
                path.display(),
                mirror.display()
            )));
        }

        // The budget was spent above: nothing has been made yet, and the run's own worktree was
        // never measured.
        self.inner.ensure_mirror(repo, &loc, &mirror).await?;
        let auth = self.inner.authorize(repo, &loc).await?;
        // The URL and the refspec are named, not read from the remote called `origin`: what
        // carries the credentials does not depend on the mirror's config, and the mirror's config
        // has been checked right before.
        let url = loc.remote_url(&repo.url);
        self.inner
            .run_network(&mirror, url, auth, |git| {
                git.args(["fetch", "--prune", "--quiet"])
                    .arg(url)
                    .arg(format!("+refs/heads/*:{REMOTE_TRACKING_PREFIX}*"))
            })
            .await?;

        let base_ref = format!("{REMOTE_TRACKING_PREFIX}{}", repo.base_branch);
        // A reference made again starts from the commit it was first read at, whatever the branch
        // is at now: when that commit is gone, it is not moved to another.
        if let Some(pin) = &target.pin {
            if !is_commit_id(pin) || !self.inner.has_commit(&mirror, pin).await? {
                return Err(WorkspaceError::NotFound(format!(
                    "the commit {} that {} was first read at is no longer in {}: nothing was moved to \
                     another commit",
                    pin.chars().take(12).collect::<String>(),
                    target.dir,
                    repo.url
                )));
            }
        } else if !self.inner.has_commit(&mirror, &base_ref).await? {
            return Err(WorkspaceError::NotFound(format!(
                "branch {} does not exist on {}. {}",
                repo.base_branch,
                repo.url,
                self.inner.branches_said(&mirror).await
            )));
        }
        // What the worktree starts from: the pinned commit, the base, or the branch it continues.
        let start_ref = match existing {
            Some(existing) => {
                let continued = format!("{REMOTE_TRACKING_PREFIX}{existing}");
                if !self.inner.has_commit(&mirror, &continued).await? {
                    return Err(WorkspaceError::NotFound(format!(
                        "branch {existing} does not exist on {}: it was never pushed there",
                        repo.url
                    )));
                }
                continued
            }
            None => target.pin.clone().unwrap_or(base_ref),
        };

        let (meta, fresh) = match meta {
            Some(m) => (m, false),
            None => {
                // A reference has no branch: it is a detached checkout that nothing can commit to.
                let branch = if target.reference {
                    String::new()
                } else {
                    self.inner.pick_branch(&mirror, run).await?
                };
                (
                    Meta {
                        version: target.meta_version(),
                        run: run.to_owned(),
                        url: repo.url.clone(),
                        base_branch: repo.base_branch.clone(),
                        branch,
                        conversation: conversation.map(str::to_owned),
                        remote_branch: existing.map(str::to_owned),
                        dir: target.seq.map(|_| target.dir.clone()),
                        seq: target.seq,
                        kind: target.seq.map(|_| {
                            if target.reference {
                                REFERENCE_KIND.to_owned()
                            } else {
                                "repo".to_owned()
                            }
                        }),
                        admin: None,
                        admin_gen: None,
                        person: self.scope.to_meta()?,
                    },
                    true,
                )
            }
        };

        // Record ownership and intent before touching the worktree, so a crash
        // in between is repaired by the next `prepare` instead of leaking.
        if !target.reference {
            self.inner
                .mirror_git(&mirror)
                .args(["config", &format!("branch.{}.adam-run", meta.branch), run])
                .run()
                .await?;
        }
        self.inner.write_meta_at(&target.meta_path, &meta).await?;

        let added = self
            .inner
            .add_worktree(&mirror, path, &meta, &start_ref, &target.dir)
            .await;
        let admin = match added {
            Ok(admin) => admin,
            Err(e) => {
                if fresh {
                    let _ = tokio::fs::remove_file(&target.meta_path).await;
                }
                return Err(e);
            }
        };
        // The worktree's git directory, from the mirror's own listing and not from the `.git`
        // file: recorded now, while no command of the run has had a chance to write anything.
        let mut meta = meta;
        meta.admin = Some(admin);
        meta.admin_gen = Some(new_generation());
        self.inner.write_meta_at(&target.meta_path, &meta).await?;
        // The directory `git worktree add` made, opened as a plain directory and held.
        let root = SlotDir::open_async(path).await.map_err(|e| {
            WorkspaceError::Corrupt(format!(
                "the worktree {} cannot be opened as a directory of its own: {e}",
                path.display()
            ))
        })?;
        let worktree = self
            .inner
            .worktree(&meta, &target.dir, Arc::new(root), mirror);
        // The slots of the run were listed before this one was made (or found again).
        self.inner.forget_slots(run);
        Ok(worktree)
    }

    /// The default branch of the repository at `repo_url`: what the remote's `HEAD` points at
    /// (`git ls-remote --symref origin HEAD`), for a caller that was not told which branch to
    /// start from. Nothing is checked out, and the mirror is created on first use like
    /// [`prepare`](Self::prepare) does.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] for a url the policy refuses,
    /// [`WorkspaceError::NoDefaultBranch`] when the remote has no `HEAD` that names a branch (an
    /// empty repository), and the network and auth failures of `git ls-remote`.
    #[tracing::instrument(skip(self))]
    pub async fn default_branch(&self, repo_url: &str) -> WorkspaceResult<String> {
        // Only the url matters here; the base branch is what the caller is asking for.
        let repo = RepoRef::new(repo_url, "HEAD");
        let loc = repo.locate()?;
        self.inner.policy.check(&loc)?;
        let mirror = self.inner.root.join(loc.mirror_relative_in(&self.scope)?);
        let _guard = self.inner.lock_mirror(&mirror).await?;
        self.inner.ensure_mirror(&repo, &loc, &mirror).await?;
        let auth = self.inner.authorize(&repo, &loc).await?;
        let url = loc.remote_url(&repo.url);
        let out = self
            .inner
            .run_network(&mirror, url, auth, |git| {
                git.args(["ls-remote", "--symref"]).arg(url).arg("HEAD")
            })
            .await?;
        parse_symref_head(&out.stdout_text())
            .ok_or_else(|| WorkspaceError::NoDefaultBranch(repo_url.to_owned()))
    }

    /// The legacy worktree of `run` (the one [`prepare`](Self::prepare) makes), if it exists on
    /// disk: how a restarted process finds its way back to a run's workspace. A single-repository
    /// helper: the slots of a [`RunWorkspace`] are [`RunWorkspace::slots`].
    ///
    /// Returns `Ok(None)` when the run was never prepared, was removed, or its
    /// directory is gone (call [`Workspaces::prepare`] to recreate it).
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] for a bad run id, [`WorkspaceError::Corrupt`]
    /// for unreadable metadata.
    #[tracing::instrument(skip(self))]
    pub async fn open_existing(&self, run: &str) -> WorkspaceResult<Option<Worktree>> {
        validate_run(run)?;
        self.inner.open_legacy(run).await
    }

    /// Delete everything of the run's workspace: every slot (a worktree with its uncommitted
    /// changes, a scratch project), the legacy worktree and the metadata, and prune the mirrors'
    /// bookkeeping. Idempotent. The run's `agent/*` branches are kept; see the type documentation.
    /// This is [`RunWorkspace::remove`].
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] for a bad run id, I/O or git failures.
    #[tracing::instrument(skip(self))]
    pub async fn remove(&self, run: &str) -> WorkspaceResult<()> {
        self.run(run)?.remove().await
    }

    /// The workspace of `run`: a directory of slots, each a repository's worktree or a scratch
    /// project. Nothing is created or read until a method of the [`RunWorkspace`] is called.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] for a bad run id (1-128 characters of `[A-Za-z0-9._-]`, not
    /// starting with `.`).
    pub fn run(&self, run: &str) -> WorkspaceResult<RunWorkspace> {
        validate_run(run)?;
        Ok(RunWorkspace::new(self.clone(), run))
    }

    /// The runs that have a workspace on disk, in either layout (slots, or the legacy worktree),
    /// sorted: what a sweep of finished runs walks. A run whose workspace is partly gone is
    /// listed too, so that [`RunWorkspace::remove`] can finish the job.
    ///
    /// # Errors
    ///
    /// I/O errors listing the root.
    pub async fn runs(&self) -> WorkspaceResult<Vec<String>> {
        let mut runs = std::collections::BTreeSet::new();
        let root = &self.inner.root;
        // A directory per run in each of these, and the legacy `<run>.json` files in `meta/`.
        for (dir, files) in [("workspaces", false), ("meta", true), ("worktrees", false)] {
            let mut entries = match tokio::fs::read_dir(root.join(dir)).await {
                Ok(entries) => entries,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(WorkspaceError::io(format!("cannot list {dir}"), e)),
            };
            while let Some(entry) = entries
                .next_entry()
                .await
                .map_err(|e| WorkspaceError::io(format!("cannot list {dir}"), e))?
            {
                let Ok(kind) = entry.file_type().await else {
                    continue;
                };
                let name = entry.file_name().to_string_lossy().into_owned();
                let name = if kind.is_dir() {
                    name
                } else if files && kind.is_file() {
                    match name.strip_suffix(".json") {
                        Some(run) => run.to_owned(),
                        None => continue,
                    }
                } else {
                    continue;
                };
                if validate_run(&name).is_ok() {
                    runs.insert(name);
                }
            }
        }
        Ok(runs.into_iter().collect())
    }

    /// The `git ls-remote` of the repository at `repo_url`: what the remote advertises, one `<sha>
    /// <ref>` line each. Nothing is checked out; the mirror is created on first use like
    /// [`default_branch`](Self::default_branch) does.
    async fn remote_refs(&self, repo: &RepoRef) -> WorkspaceResult<Vec<String>> {
        let loc = repo.locate()?;
        self.inner.policy.check(&loc)?;
        let mirror = self.inner.root.join(loc.mirror_relative_in(&self.scope)?);
        let _guard = self.inner.lock_mirror(&mirror).await?;
        self.inner.ensure_mirror(repo, &loc, &mirror).await?;
        let auth = self.inner.authorize(repo, &loc).await?;
        let url = loc.remote_url(&repo.url);
        let out = self
            .inner
            .run_network(&mirror, url, auth, |git| git.arg("ls-remote").arg(url))
            .await?;
        Ok(out.stdout_text().lines().map(str::to_owned).collect())
    }

    /// Whether the remote at `repo_url` has no refs at all (`git ls-remote` prints nothing): a
    /// repository that was just created is empty, and has no branch to start a worktree from.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] for a url the policy refuses, [`WorkspaceError::NotFound`] when
    /// the repository does not exist, and the network and auth failures of `git ls-remote`.
    #[tracing::instrument(skip(self))]
    pub async fn remote_is_empty(&self, repo_url: &str) -> WorkspaceResult<bool> {
        Ok(self
            .remote_refs(&RepoRef::new(repo_url, "HEAD"))
            .await?
            .is_empty())
    }

    /// Give an **empty** remote its first commit: a commit of the empty tree (message `Initial
    /// commit`, by `identity`), pushed as `repo.base_branch`, never forced. It is the only
    /// thing this crate pushes outside `agent/*`, and it lets a worktree start from the base of
    /// a repository that had none. Returns the commit's sha.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Conflict`] when the remote has any ref (it is not empty, or somebody
    /// pushed meanwhile): nothing is pushed. [`WorkspaceError::Invalid`] for a url the policy
    /// refuses, a bad base branch or identity. The network and auth failures of `git`.
    #[tracing::instrument(skip(self, repo, identity), fields(repo = %repo.url))]
    pub async fn initialize_empty(
        &self,
        repo: &RepoRef,
        identity: &GitIdentity,
    ) -> WorkspaceResult<String> {
        identity.validate()?;
        let loc = repo.locate()?;
        self.inner.policy.check(&loc)?;
        self.inner.validate_base(&repo.base_branch).await?;
        let mirror = self.inner.root.join(loc.mirror_relative_in(&self.scope)?);
        let _guard = self.inner.lock_mirror(&mirror).await?;
        self.inner.ensure_mirror(repo, &loc, &mirror).await?;
        let url = loc.remote_url(&repo.url);
        let auth = self.inner.authorize(repo, &loc).await?;
        let refs = self
            .inner
            .run_network(&mirror, url, auth, |git| git.arg("ls-remote").arg(url))
            .await?
            .stdout_text();
        if !refs.is_empty() {
            return Err(WorkspaceError::Conflict(format!(
                "{} is not empty: it has refs, so it is not given a first commit",
                repo.url
            )));
        }
        // `mktree` of nothing writes the empty tree into the mirror, so the commit can point at it.
        let tree = self
            .inner
            .mirror_git(&mirror)
            .arg("mktree")
            .run()
            .await?
            .stdout_text();
        if tree != EMPTY_TREE {
            return Err(WorkspaceError::Corrupt(format!(
                "git made the tree {tree} from nothing, not the empty tree"
            )));
        }
        let sha = self
            .inner
            .mirror_git(&mirror)
            .env("GIT_AUTHOR_NAME", &identity.name)
            .env("GIT_AUTHOR_EMAIL", &identity.email)
            .env("GIT_COMMITTER_NAME", &identity.name)
            .env("GIT_COMMITTER_EMAIL", &identity.email)
            .args(["commit-tree", EMPTY_TREE, "-m", "Initial commit"])
            .run()
            .await?
            .stdout_text();
        let auth = self.inner.authorize(repo, &loc).await?;
        let pushed = self
            .inner
            .run_network(&mirror, url, auth, |git| {
                git.args(["push", "--quiet"])
                    .arg(url)
                    .arg(format!("{sha}:refs/heads/{}", repo.base_branch))
            })
            .await;
        match pushed {
            Ok(_) => {}
            // Somebody gave it a ref between the listing and the push: it is not empty any more.
            Err(WorkspaceError::Invalid(message))
                if message.contains("rejected")
                    || message.contains("non-fast-forward")
                    || message.contains("fetch first")
                    || message.contains("already exists") =>
            {
                return Err(WorkspaceError::Conflict(format!(
                    "{} was given a ref while its first commit was being pushed: nothing was overwritten",
                    repo.url
                )));
            }
            Err(e) => return Err(e),
        }
        // As `git push origin` would have: the next worktree starts from `origin/<base>`.
        let noted = self
            .inner
            .mirror_git(&mirror)
            .args(["update-ref", "--no-deref"])
            .arg(format!("{REMOTE_TRACKING_PREFIX}{}", repo.base_branch))
            .arg(&sha)
            .run()
            .await;
        if let Err(e) = noted {
            tracing::warn!(error = %e, "cannot record the first commit in the mirror");
        }
        Ok(sha)
    }

    /// Wait until the remote at `repo_url` answers `git ls-remote` (a repository that was just
    /// created may take a moment to be visible), for at most `within`: the first success returns.
    /// A repository that is not found yet, a network failure and a rate limit are tried again,
    /// with a backoff from 250 ms to 2 s; anything else (a refused URL, bad credentials) fails at
    /// once.
    ///
    /// # Errors
    ///
    /// The last error of `git ls-remote` when `within` has passed.
    #[tracing::instrument(skip(self))]
    pub async fn wait_reachable(&self, repo_url: &str, within: Duration) -> WorkspaceResult<()> {
        let repo = RepoRef::new(repo_url, "HEAD");
        let deadline = tokio::time::Instant::now() + within;
        let mut delay = Duration::from_millis(250);
        loop {
            let e = match self.remote_refs(&repo).await {
                Ok(_) => return Ok(()),
                Err(e) => e,
            };
            let again = matches!(
                e,
                WorkspaceError::NotFound(_)
                    | WorkspaceError::Transient { .. }
                    | WorkspaceError::RateLimited { .. }
            );
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if !again || left.is_zero() {
                return Err(e);
            }
            // The last wait ends at the deadline, and the try that follows is the last one.
            tokio::time::sleep(delay.min(left)).await;
            delay = (delay * 2).min(Duration::from_secs(2));
        }
    }
}

/// Refuse a slot that was made in another mirror scope than the handle's: its worktree is in a
/// mirror this handle must not open (a legacy slot in the shared mirror, or another person's). The
/// text names neither person.
pub(crate) fn check_same_scope(meta: &Meta, scope: &MirrorScope) -> WorkspaceResult<()> {
    if &meta.mirror_scope()? == scope {
        Ok(())
    } else {
        Err(WorkspaceError::Conflict(
            "this workspace's worktree is in a git mirror of another scope than the one this run works in".to_owned(),
        ))
    }
}

/// The names in `<mirror>/worktrees/`: the git directories of the mirror's linked worktrees. A
/// mirror with none lists none.
async fn list_admin_dirs(mirror: &Path) -> WorkspaceResult<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    let mut entries = match tokio::fs::read_dir(mirror.join("worktrees")).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(names),
        Err(e) => return Err(WorkspaceError::io("cannot list the mirror's worktrees", e)),
    };
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| WorkspaceError::io("cannot list the mirror's worktrees", e))?
    {
        if let Some(name) = entry.file_name().to_str() {
            names.insert(name.to_owned());
        }
    }
    Ok(names)
}

/// Whether `<mirror>/worktrees/<name>/gitdir`, which git writes, names the `.git` file of the slot
/// at `slot` (as written, or as the same file by another path). The file is in a directory a run's
/// commands write: it is read as a regular file and not through a link ([`safe_fs`]).
pub(crate) async fn names_worktree(mirror: &Path, name: &str, slot: &Path) -> bool {
    let Ok(text) = safe_fs::read_regular_text(
        &mirror.join("worktrees").join(name).join("gitdir"),
        safe_fs::MAX_SMALL_FILE,
    )
    .await
    else {
        return false;
    };
    let Some(named) = text.lines().next().map(str::trim).filter(|l| !l.is_empty()) else {
        return false;
    };
    let (named, wanted) = (Path::new(named), slot.join(".git"));
    if named == wanted {
        return true;
    }
    match (
        tokio::fs::canonicalize(named).await,
        tokio::fs::canonicalize(&wanted).await,
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// What every directory of a mirror's `worktrees/` that a run's worktree has starts with: the run
/// and `+`. A `+` is in no run id and in no slot name, so no run's directories can begin with
/// another run's prefix, and a name that has none is from before names carried the run.
pub(crate) fn admin_prefix(run: &str) -> String {
    format!("{run}+")
}

/// The name of a worktree's directory in the mirror's `worktrees/`: `<run>+<slot>`. Unique to the
/// run for as long as the run has the slot, and never a name another run's worktree could be given.
pub(crate) fn admin_name(run: &str, dir: &str) -> String {
    format!("{run}+{dir}")
}

/// A token that is not the one of any directory the coder made before ([`Meta::admin_gen`]): the
/// time in nanoseconds and a count, in hex.
pub(crate) fn new_generation() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    format!("{nanos:x}-{:x}", COUNT.fetch_add(1, Ordering::Relaxed))
}

/// Whether `token` can be a [`new_generation`]: lowercase hex and a dash, short. The token goes into
/// a line of a pod's annotation, so what is read back is held to what is written.
pub(crate) fn is_generation(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 64
        && token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
}

/// Whether `text` is a full commit id: 40 (SHA-1) or 64 (SHA-256) lowercase hex digits, which git
/// reads as nothing else.
pub(crate) fn is_commit_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The branch in the first line of `git ls-remote --symref origin HEAD`:
/// `ref: refs/heads/<branch>\tHEAD`.
fn parse_symref_head(output: &str) -> Option<String> {
    output
        .lines()
        .find_map(|line| line.strip_prefix("ref: refs/heads/"))
        .and_then(|rest| rest.split_whitespace().next())
        .filter(|b| !b.is_empty())
        .map(str::to_owned)
}

/// The `(key, value)` entries of the configuration file at `path`, as git lists them
/// (`git config --file <path> --no-includes --list -z`, in this container: it reads one file and runs
/// no program). git runs in the file's own directory, a private one: it looks at its working
/// directory even with `--file`, and the process's may be one it cannot read.
async fn list_config(path: &Path) -> WorkspaceResult<Vec<(String, String)>> {
    let listed = in_own_dir(GitCmd::new().in_coder(), path)
        .args(["config", "--file"])
        .arg(path)
        .args(["--no-includes", "--list", "-z"])
        .run()
        .await?;
    Ok(mirror_config::parse_list(&listed.stdout))
}

/// `cmd` run in the directory of the file at `path`, and not discovering a repository above it.
fn in_own_dir(cmd: GitCmd, path: &Path) -> GitCmd {
    match path.parent() {
        Some(dir) => cmd.cwd(dir).ceiling(dir),
        None => cmd,
    }
}

impl Inner {
    /// The workspace root.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The slots of `run` as this process last listed them, if it did and its metadata is still
    /// what it was then.
    pub(crate) fn cached_slots(&self, run: &str, stamp: &SlotStamp) -> Option<Vec<Slot>> {
        self.slots.with(|cache| {
            cache
                .by_run
                .get(run)
                .filter(|cached| &cached.stamp == stamp)
                .map(|cached| cached.slots.clone())
        })
    }

    /// What the metadata of `run`'s slots looks like now: [`SlotStamp`], or `None` when it cannot
    /// be stamped (the listing is then read and not kept).
    pub(crate) async fn slots_stamp(&self, run: &str) -> Option<SlotStamp> {
        let (slots, legacy) = (self.slot_meta_dir(run), self.meta_path(run));
        tokio::task::spawn_blocking(move || SlotStamp::of(&slots, &legacy))
            .await
            .ok()
            .flatten()
    }

    /// The token a listing of the slots must still be current to be kept: [`Self::cache_slots`].
    pub(crate) fn slots_epoch(&self) -> u64 {
        self.slots.with(|state| state.epoch)
    }

    /// Keep the listing of `run`'s slots read at `epoch`, unless the slots changed meanwhile.
    pub(crate) fn cache_slots(&self, run: &str, epoch: u64, stamp: SlotStamp, slots: &[Slot]) {
        self.slots.with(|cache| {
            if cache.epoch == epoch {
                cache.by_run.insert(
                    run.to_owned(),
                    CachedSlots {
                        stamp,
                        slots: slots.to_vec(),
                    },
                );
            }
        })
    }

    /// Forget the slots listed for `run`: they changed, or its workspace is going.
    pub(crate) fn forget_slots(&self, run: &str) {
        self.slots.with(|cache| {
            cache.epoch += 1;
            cache.by_run.remove(run);
        })
    }

    /// How many times the slot metadata was read from disk (a test proves the cache is hit).
    #[cfg(test)]
    pub(crate) fn slot_reads(&self) -> u64 {
        self.slot_reads.load(Ordering::Relaxed)
    }

    /// The legacy worktree of `run`.
    fn worktree_path(&self, run: &str) -> PathBuf {
        self.root.join("worktrees").join(run)
    }

    /// The metadata of the legacy worktree of `run`.
    pub(crate) fn meta_path(&self, run: &str) -> PathBuf {
        self.root.join("meta").join(format!("{run}.json"))
    }

    /// The directory of `run`'s workspace: `<root>/workspaces/<run>`.
    pub(crate) fn run_dir(&self, run: &str) -> PathBuf {
        self.root.join("workspaces").join(run)
    }

    /// The directory of a slot: `<root>/workspaces/<run>/<dir>`.
    pub(crate) fn slot_path(&self, run: &str, dir: &str) -> PathBuf {
        self.run_dir(run).join(dir)
    }

    /// The directory of the metadata of `run`'s slots: `<root>/meta/<run>`.
    pub(crate) fn slot_meta_dir(&self, run: &str) -> PathBuf {
        self.root.join("meta").join(run)
    }

    /// The metadata file of a slot: `<root>/meta/<run>/<dir>.json`.
    pub(crate) fn slot_meta_path(&self, run: &str, dir: &str) -> PathBuf {
        self.slot_meta_dir(run).join(format!("{dir}.json"))
    }

    /// The target of the legacy worktree of `run` for the repository at `loc`.
    pub(crate) fn legacy_target(&self, run: &str, loc: &RepoLocation) -> Target {
        Target {
            path: self.worktree_path(run),
            meta_path: self.meta_path(run),
            dir: slot_name(&loc.name),
            seq: None,
            reference: false,
            pin: None,
        }
    }

    /// The target of the slot `dir` of `run`, which joined as number `seq`.
    pub(crate) fn slot_target(&self, run: &str, dir: &str, seq: u32) -> Target {
        Target {
            path: self.slot_path(run, dir),
            meta_path: self.slot_meta_path(run, dir),
            dir: dir.to_owned(),
            seq: Some(seq),
            reference: false,
            pin: None,
        }
    }

    /// The target of the reference `dir` of `run`, which joined as number `seq`, at the commit
    /// `pin` when it was first read there.
    pub(crate) fn reference_target(
        &self,
        run: &str,
        dir: &str,
        seq: u32,
        pin: Option<&str>,
    ) -> Target {
        Target {
            reference: true,
            pin: pin.map(str::to_owned),
            ..self.slot_target(run, dir, seq)
        }
    }

    /// The legacy worktree of `run` as a [`Worktree`], if it is there.
    pub(crate) async fn open_legacy(
        self: &Arc<Self>,
        run: &str,
    ) -> WorkspaceResult<Option<Worktree>> {
        let Some(meta) = self.read_meta(run).await? else {
            return Ok(None);
        };
        let loc = RepoRef::new(&meta.url, &meta.base_branch).locate()?;
        let mirror = self
            .root
            .join(loc.mirror_relative_in(&meta.mirror_scope()?)?);
        let path = self.worktree_path(run);
        match self.valid_worktree(&path, &mirror).await {
            Some(root) => Ok(Some(
                self.open_worktree(
                    &meta,
                    &slot_name(&loc.name),
                    root,
                    mirror,
                    &self.meta_path(run),
                )
                .await,
            )),
            None => Ok(None),
        }
    }

    /// Lock `mirror` against this process's other tasks and against other processes on the same
    /// root. See the *Concurrency* section of [`Workspaces`].
    pub(crate) async fn lock_mirror(&self, mirror: &Path) -> WorkspaceResult<MirrorGuard> {
        self.lock_path(mirror).await
    }

    /// The lock of `target`, a directory (a mirror, a run's workspace): the in-process lock, then
    /// an exclusive lock on the file `<target>.lock` beside it.
    pub(crate) async fn lock_path(&self, mirror: &Path) -> WorkspaceResult<MirrorGuard> {
        let local = self.lock_for(mirror).lock_owned().await;
        let path = mirror_lock_path(mirror);
        let file = tokio::task::spawn_blocking(move || -> io::Result<std::fs::File> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&path)?;
            file.lock()?;
            // Every operation on a mirror stamps its lock file: the age of the stamp is how long the
            // mirror has been idle (`sweep_idle_mirrors`). A failed stamp only makes it look older.
            let _ = file.set_modified(std::time::SystemTime::now());
            Ok(file)
        })
        .await
        .map_err(|e| WorkspaceError::io("the mirror lock task failed", io::Error::other(e)))?
        .map_err(|e| {
            WorkspaceError::io(
                "cannot lock the mirror (does the volume support file locks?)",
                e,
            )
        })?;
        Ok(MirrorGuard {
            _file: file,
            _local: local,
        })
    }

    /// Forget the in-process lock of `target`, for a directory that is gone for good (a removed
    /// run's workspace): the locks of runs would otherwise be kept as long as the process lives.
    /// Whoever holds the lock keeps it.
    pub(crate) fn forget_lock(&self, target: &Path) {
        self.locks.with(|state| state.remove(target));
    }

    fn lock_for(&self, mirror: &Path) -> Arc<tokio::sync::Mutex<()>> {
        // The std mutex is never held across an await.
        self.locks
            .with(|locks| locks.entry(mirror.to_owned()).or_default().clone())
    }

    /// A command that is confined to the workspace root. It runs in the git sandbox if there is one
    /// and it is a command that may ([`GitCmd::route`]).
    pub(crate) fn git(&self) -> GitCmd {
        GitCmd::new()
            .ceiling(&self.root)
            .sandbox(self.sandbox.clone())
    }

    /// The git sandbox of the deployment, if it has one.
    pub(crate) fn sandbox(&self) -> Option<GitSandbox> {
        self.sandbox.clone()
    }

    /// Where the copy of an index is made: a directory of the work volume when git runs in the
    /// sandbox (which does not see this container's `/tmp`), else the process's temporary directory.
    pub(crate) fn private_dir(&self) -> Option<PathBuf> {
        self.sandbox.as_ref().map(|s| s.private_dir().to_owned())
    }

    /// A command on the bare mirror, addressed explicitly so that a damaged
    /// mirror can never make git operate on an enclosing repository.
    pub(crate) fn mirror_git(&self, mirror: &Path) -> GitCmd {
        self.git().git_dir(mirror)
    }

    /// The credentials for talking to `repo`'s remote, after the policy said
    /// the remote is acceptable. The only place a token is requested: nothing
    /// is asked of [`GitCredentials`](crate::GitCredentials) for a refused
    /// host, and filesystem remotes need (and get) none.
    pub(crate) async fn authorize(
        &self,
        repo: &RepoRef,
        loc: &RepoLocation,
    ) -> WorkspaceResult<Option<Auth>> {
        self.policy.check(loc)?;
        let Some(scope) = loc.http_scope() else {
            return Ok(None);
        };
        let token = self.creds.token_for(repo).await?;
        Ok(Some(Auth::new(token, Some(scope))))
    }

    pub(crate) fn worktree(
        self: &Arc<Self>,
        meta: &Meta,
        dir: &str,
        root: Arc<SlotDir>,
        mirror: PathBuf,
    ) -> Worktree {
        Worktree::new(Arc::clone(self), meta, dir.to_owned(), root, mirror)
    }

    /// The remote's branches as the last fetch saw them (`origin/*` of the mirror), sorted, the
    /// symbolic `HEAD` left out.
    async fn remote_branches(&self, mirror: &Path) -> WorkspaceResult<Vec<String>> {
        let out = self
            .mirror_git(mirror)
            .args([
                "for-each-ref",
                "--format=%(refname)",
                REMOTE_TRACKING_PREFIX,
            ])
            .run()
            .await?;
        Ok(out
            .stdout_text()
            .lines()
            .filter_map(|r| r.strip_prefix(REMOTE_TRACKING_PREFIX))
            .filter(|b| *b != "HEAD")
            .map(str::to_owned)
            .collect())
    }

    /// A sentence that lists the remote's branches (the first [`MAX_BRANCHES_LISTED`]), for the
    /// error about a branch that is not there, so that a caller can pick one or ask.
    async fn branches_said(&self, mirror: &Path) -> String {
        match self.remote_branches(mirror).await {
            Ok(branches) if branches.is_empty() => {
                "The repository has no branches (is it empty?).".to_owned()
            }
            Ok(branches) => {
                let more = branches.len().saturating_sub(MAX_BRANCHES_LISTED);
                let mut said = format!(
                    "Its branches: {}",
                    branches
                        .iter()
                        .take(MAX_BRANCHES_LISTED)
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                if more > 0 {
                    said.push_str(&format!(" (and {more} more)"));
                }
                said.push('.');
                said
            }
            Err(_) => String::new(),
        }
    }

    /// `rev` names a commit in `mirror`.
    async fn has_commit(&self, mirror: &Path, rev: &str) -> WorkspaceResult<bool> {
        Ok(self
            .mirror_git(mirror)
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(format!("{rev}^{{commit}}"))
            .run_status()
            .await?
            .success)
    }

    /// `existing` may be continued: one of this crate's own `agent/*` branches, well formed, and
    /// not the base.
    async fn validate_continued(&self, existing: &str, base: &str) -> WorkspaceResult<()> {
        let own = existing
            .strip_prefix(AGENT_BRANCH_PREFIX)
            .is_some_and(|rest| !rest.is_empty());
        let well_formed = own
            && existing != base
            && self
                .git()
                .args(["check-ref-format"])
                .arg(format!("refs/heads/{existing}"))
                .run_status()
                .await?
                .success;
        if well_formed {
            Ok(())
        } else {
            Err(WorkspaceError::Invalid(format!(
                "{existing:?} is not a branch that can be continued: only branches named \
                 {AGENT_BRANCH_PREFIX}<...> that an agent pushed are"
            )))
        }
    }

    async fn validate_base(&self, base: &str) -> WorkspaceResult<()> {
        let ok = !base.is_empty()
            && !base.starts_with('-')
            && self
                .git()
                .args(["check-ref-format"])
                .arg(format!("refs/heads/{base}"))
                .run_status()
                .await?
                .success;
        if ok {
            Ok(())
        } else {
            Err(WorkspaceError::Invalid(format!(
                "{base:?} is not a valid branch name"
            )))
        }
    }

    /// Create the bare mirror if it is not there, and give it the two remote keys the workspace
    /// writes (`remote.origin.url`, the URL git is given for this repository, and
    /// `remote.origin.fetch`). **Nothing of a mirror that exists is rewritten**: what is in its
    /// configuration is put back by [`repair_mirror`](Self::repair_mirror) right before each command that
    /// carries a token.
    ///
    /// The three commands that make the mirror run in this container and not in the git sandbox: a
    /// mirror that has just been made holds no repository code that could be a program, and its first
    /// configuration is the coder's own.
    async fn ensure_mirror(
        &self,
        repo: &RepoRef,
        loc: &RepoLocation,
        mirror: &Path,
    ) -> WorkspaceResult<()> {
        if exists(&mirror.join("HEAD")).await? {
            return Ok(());
        }
        if let Some(parent) = mirror.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| WorkspaceError::io("cannot create mirror directory", e))?;
        }
        self.git()
            .in_coder()
            .args(["init", "--bare", "--quiet"])
            .arg(mirror)
            .run()
            .await?;
        let config = |key: &str, value: &str| {
            self.mirror_git(mirror)
                .in_coder()
                .arg("config")
                .args([key, value])
                .run()
        };
        // For http(s), the URL rebuilt from the parsed parts: git connects to
        // exactly the host the policy approved, however the raw string parses.
        let url = loc.canonical_http_url().unwrap_or(&repo.url);
        config("remote.origin.url", url).await?;
        config("remote.origin.fetch", &mirror_config::fetch_refspec()).await?;
        Ok(())
    }

    /// Put the mirror's configuration back to what the workspace writes, and refuse what git itself
    /// never makes. See `mirror_config` for the list of keys, for how the file is rebuilt and why it
    /// is put back and not refused: a harmless key a person's command left in the shared file must
    /// not stop the repository. `expected_url` is what `remote.origin.url` must say.
    ///
    /// * Every key of `config` that is not the workspace's is removed, and `remote.origin.url` and
    ///   `remote.origin.fetch` are reset to what they must be. The new file is built from the entries
    ///   that stay in a private directory (git is run on that new, empty file and never on the hostile
    ///   one) and replaces `config` atomically; a configuration that is already right is not written. One
    ///   warning names the keys removed and reset, never a value.
    /// * A `config` that is not a regular file, is over the size limit or that git cannot parse, a `HEAD`
    ///   or `packed-refs` that is not a regular file, and a `commondir` are refused.
    ///
    /// Call it **under the mirror lock, as near as possible to every command that carries a token**
    /// ([`run_network`](Self::run_network) does): the git sandbox can write the mirror, so the guard is
    /// at the credentialed call and not at whoever wrote the key.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Corrupt`] naming the mirror and what is wrong (a file, never a value), for what is
    /// refused; I/O errors when the configuration cannot be put back.
    pub(crate) async fn repair_mirror(
        &self,
        mirror: &Path,
        expected_url: &str,
    ) -> WorkspaceResult<()> {
        let refuse = |why: String| {
            tracing::error!(
                mirror = %mirror.display(),
                %why,
                "a mirror is refused: a file of it is not one git makes"
            );
            WorkspaceError::Corrupt(format!(
                "the mirror {} is not used: {why}. No credential is sent through it; look at it and put it right by hand",
                mirror.display()
            ))
        };
        mirror_config::check_files(mirror).await.map_err(refuse)?;
        let config = mirror.join("config");
        let bytes = safe_fs::read_regular_file(&config, mirror_config::MAX_CONFIG)
            .await
            .map_err(|e| refuse(format!("its config cannot be read as a regular file ({e})")))?;
        // git parses a private copy of the bytes that were read, so what is judged is what was read.
        // `--no-includes`: nothing the file names is read, and parsing runs no program.
        let io_error = |what: &'static str| move |e| WorkspaceError::io(what, e);
        let dir = tempfile::tempdir().map_err(io_error(
            "cannot make a directory to check the mirror's configuration in",
        ))?;
        let found = dir.path().join("found");
        tokio::fs::write(&found, &bytes)
            .await
            .map_err(io_error("cannot copy the mirror's configuration"))?;
        let listed = list_config(&found).await.map_err(|e| {
            refuse(format!(
                "git cannot read its configuration ({})",
                adam_error::report(&e)
            ))
        })?;
        let repair = mirror_config::repair(&listed, expected_url);
        if !repair.changes_something() {
            return Ok(());
        }

        // A new file, from the entries that stay, made by git on an empty file of ours; then read
        // back, to be sure it says what was decided.
        let built = dir.path().join("config");
        for (key, value) in &repair.entries {
            in_own_dir(GitCmd::new().in_coder(), &built)
                .args(["config", "--file"])
                .arg(&built)
                .args(["--add", "--"])
                .arg(key)
                .arg(value)
                .run()
                .await?;
        }
        let rebuilt = list_config(&built).await?;
        if rebuilt != repair.entries {
            return Err(WorkspaceError::Corrupt(format!(
                "the configuration of the mirror {} could not be rebuilt as decided",
                mirror.display()
            )));
        }
        let built_bytes = tokio::fs::read(&built)
            .await
            .map_err(io_error("cannot read the rebuilt configuration"))?;
        // A new regular file next to `config`, renamed over it: nothing is written through whatever
        // was there.
        safe_fs::replace_file(&config, &built_bytes)
            .await
            .map_err(io_error("cannot put the mirror's configuration back"))?;
        tracing::warn!(
            mirror = %mirror.display(),
            removed = %repair.removed.join(", "),
            reset = %repair.reset.join(", "),
            "the configuration of a mirror was put back to what the workspace writes: these keys \
             were removed or reset"
        );
        Ok(())
    }

    /// Run a command that talks to a remote on the bare mirror, in this container: the mirror's
    /// configuration is [put back](Self::repair_mirror) first, and the command is built by `build` on a `git` that
    /// addresses the mirror explicitly. The only place a command that carries `auth` is made for a
    /// mirror, so that none can be started without the check.
    pub(crate) async fn run_network(
        &self,
        mirror: &Path,
        expected_url: &str,
        auth: Option<Auth>,
        build: impl FnOnce(GitCmd) -> GitCmd,
    ) -> WorkspaceResult<GitOutput> {
        self.repair_mirror(mirror, expected_url).await?;
        build(self.mirror_git(mirror).in_coder())
            .maybe_auth(auth)
            .run()
            .await
    }

    /// First free `agent/<short>` name for `run` (see [`Workspaces::prepare`]).
    pub(crate) async fn pick_branch(&self, mirror: &Path, run: &str) -> WorkspaceResult<String> {
        let filtered: String = run
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .collect();
        let mut candidates = Vec::new();
        let mut len = 8;
        while len < filtered.len() {
            candidates.push(format!("agent/{}", &filtered[..len]));
            len += 4;
        }
        candidates.push(format!("agent/{}", &filtered[..filtered.len().min(len)]));
        // Reachable only when distinct valid ids filter to the same string.
        candidates.push(format!(
            "agent/{filtered}-{:08x}",
            fnv1a(run.as_bytes()) as u32
        ));
        candidates.dedup();

        for candidate in candidates {
            if self.branch_is_available(mirror, &candidate, run).await? {
                return Ok(candidate);
            }
        }
        Err(WorkspaceError::Conflict(format!(
            "no free agent/* branch name for run {run}"
        )))
    }

    /// Free, or already owned by `run`.
    async fn branch_is_available(
        &self,
        mirror: &Path,
        branch: &str,
        run: &str,
    ) -> WorkspaceResult<bool> {
        let owner = self
            .mirror_git(mirror)
            .args(["config", "--get"])
            .arg(format!("branch.{branch}.adam-run"))
            .run_status()
            .await?;
        if owner.success {
            return Ok(owner.stdout_text() == run);
        }
        for prefix in ["refs/heads/", REMOTE_TRACKING_PREFIX] {
            let taken = self
                .mirror_git(mirror)
                .args(["show-ref", "--verify", "--quiet"])
                .arg(format!("{prefix}{branch}"))
                .run_status()
                .await?
                .success;
            if taken {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Add the worktree at `path` and say which directory of the mirror's `worktrees/` is its git
    /// directory.
    ///
    /// The directory is called `<run>+<dir>` ([`admin_name`]), not what git would call it (the last
    /// component of `path`, which two runs share, so that the name of one run's directory could be
    /// handed to another when the first was pruned). Git names it after the path it is given, so
    /// the worktree is made in `<root>/staging/<run>+<dir>`, where no run can reach, and moved to
    /// `path` (`git worktree move` keeps the name).
    ///
    /// Nothing is pruned: what an earlier try left of this slot (its directory in the mirror, or one
    /// of the unprefixed names git used to give it that names `path`) is removed, and no other
    /// run's directory is touched, whatever it names. The mirror is locked by the caller, and a run's
    /// commands cannot write `worktrees/` itself.
    async fn add_worktree(
        &self,
        mirror: &Path,
        path: &Path,
        meta: &Meta,
        start_ref: &str,
        dir: &str,
    ) -> WorkspaceResult<String> {
        if meta.kind.as_deref() == Some(REFERENCE_KIND) {
            // Detached at the base: no branch is made, so nothing in the mirror is the reference's.
            return self
                .add_linked(
                    mirror,
                    &meta.run,
                    &admin_name(&meta.run, dir),
                    path,
                    |cmd, staging| cmd.arg("--detach").arg(staging).arg(start_ref),
                )
                .await;
        }
        let branch_ref = format!("refs/heads/{}", meta.branch);
        let branch_exists = self
            .mirror_git(mirror)
            .args(["show-ref", "--verify", "--quiet"])
            .arg(&branch_ref)
            .run_status()
            .await?
            .success;
        self.add_linked(
            mirror,
            &meta.run,
            &admin_name(&meta.run, dir),
            path,
            |cmd, staging| {
                if branch_exists {
                    // Re-attach the run's surviving branch, keeping its commits.
                    cmd.arg(staging).arg(&meta.branch)
                } else {
                    cmd.args(["--no-track", "-b", &meta.branch])
                        .arg(staging)
                        .arg(start_ref)
                }
            },
        )
        .await
    }

    /// Make a linked worktree of `mirror` at `path` whose directory in the mirror is called `name`
    /// (which carries `run`), and return that name: `add` completes `git worktree add --quiet` with
    /// the arguments after the options, given the path git is to make it at. See
    /// [`add_worktree`](Self::add_worktree).
    pub(crate) async fn add_linked(
        &self,
        mirror: &Path,
        run: &str,
        name: &str,
        path: &Path,
        add: impl FnOnce(GitCmd, &Path) -> GitCmd,
    ) -> WorkspaceResult<String> {
        self.forget_stale_admin(mirror, name, path).await?;
        let staging = self.staging_path(name);
        remove_dir_if_exists(&staging).await?;
        if let Some(parent) = staging.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| WorkspaceError::io("cannot make the staging directory", e))?;
        }
        let before = list_admin_dirs(mirror).await?;
        add(
            self.mirror_git(mirror).args(["worktree", "add", "--quiet"]),
            &staging,
        )
        .run()
        .await?;

        let made = self.own_admin_dir(mirror, &before, &staging, run).await;
        let moved = match &made {
            Ok(_) => self.move_into_place(mirror, run, &staging, path).await,
            Err(_) => Ok(()),
        };
        let admin = match (made, moved) {
            (Ok(admin), Ok(())) => admin,
            (made, moved) => {
                // What was made is undone, at the path it was made at and by its name.
                let _ = self
                    .mirror_git(mirror)
                    .args(["worktree", "remove", "--force"])
                    .arg(&staging)
                    .run_status()
                    .await;
                let _ = remove_dir_if_exists(&staging).await;
                if let Ok(admin) = &made {
                    let _ = remove_dir_if_exists(&mirror.join("worktrees").join(admin)).await;
                }
                return Err(made.err().or_else(|| moved.err()).unwrap_or_else(|| {
                    WorkspaceError::Corrupt("the worktree could not be made".to_owned())
                }));
            }
        };
        if let Err(e) = self
            .settle_placed(mirror, run, &admin, &staging, path)
            .await
        {
            self.undo_placed(mirror, run, &admin, &staging, path).await;
            return Err(e);
        }
        Ok(admin)
    }

    /// Whether the worktree that `git worktree move` put at `path` is there and is the new one: the
    /// way to it is still plain directories (the parent of `path` is the run's to write, and a link
    /// put there after it was looked at would have had the tree moved to where the link leads), and
    /// its git directory `admin` names it. A directory that appeared at `path` in the meantime has
    /// git move the tree **into** it, and then `admin` names `path/<name>`.
    async fn settle_placed(
        &self,
        mirror: &Path,
        run: &str,
        admin: &str,
        staging: &Path,
        path: &Path,
    ) -> WorkspaceResult<()> {
        if !safe_fs::is_plain_path(&self.plain_below(run, path), path).await {
            return Err(WorkspaceError::Corrupt(format!(
                "a link appeared on the way to {} while its worktree was being made; the worktree was not kept (remove the run first)",
                path.display()
            )));
        }
        if !names_worktree(mirror, admin, path).await {
            return Err(WorkspaceError::Corrupt(format!(
                "the git directory {admin} of the new worktree {} does not name it: something appeared at {} while the worktree was being made ({} is where git put it); remove the run first",
                path.display(),
                path.display(),
                path.join(staging.file_name().unwrap_or_default()).display()
            )));
        }
        Ok(())
    }

    /// Undo what [`settle_placed`](Self::settle_placed) refused: the directory `admin` in the
    /// mirror, and the tree wherever git put it, if the way to it is plain: `path/<name>`, which is
    /// where git moves a tree to when a directory is at `path`. A tree behind a link is left (a
    /// removal would follow the link to wherever the run points it by now), and so is the directory
    /// that appeared at `path`, which is not the coder's.
    async fn undo_placed(
        &self,
        mirror: &Path,
        run: &str,
        admin: &str,
        staging: &Path,
        path: &Path,
    ) {
        let _ = remove_dir_if_exists(&mirror.join("worktrees").join(admin)).await;
        let _ = remove_dir_if_exists(staging).await;
        let inside = path.join(staging.file_name().unwrap_or_default());
        if safe_fs::is_plain_path(&self.plain_below(run, path), &inside).await {
            let _ = remove_dir_if_exists(&inside).await;
        }
    }

    /// The directory the way to `path` is checked from: the run's workspace for a slot or a base
    /// checkout, `<root>/worktrees` for the legacy worktree of a run.
    fn plain_below(&self, run: &str, path: &Path) -> PathBuf {
        let run_dir = self.run_dir(run);
        if path.starts_with(&run_dir) {
            run_dir
        } else {
            self.root.join("worktrees")
        }
    }

    /// The directory git just made for the worktree at `staging`: the one entry that was not there
    /// before whose `gitdir` file names it, and that is called after `run`.
    async fn own_admin_dir(
        &self,
        mirror: &Path,
        before: &BTreeSet<String>,
        staging: &Path,
        run: &str,
    ) -> WorkspaceResult<String> {
        let mut added = Vec::new();
        for name in list_admin_dirs(mirror).await?.difference(before) {
            if names_worktree(mirror, name, staging).await {
                added.push(name.clone());
            }
        }
        match <[String; 1]>::try_from(added) {
            Ok([admin]) if admin.starts_with(&admin_prefix(run)) => Ok(admin),
            Ok([admin]) => Err(WorkspaceError::Corrupt(format!(
                "git called the directory of the new worktree {admin}, which does not carry the run {run}"
            ))),
            Err(_) => Err(WorkspaceError::Corrupt(format!(
                "cannot tell which directory of {}/worktrees is the git directory of the new worktree {}",
                mirror.display(),
                staging.display()
            ))),
        }
    }

    /// `git worktree move staging path`: the parent of `path` is made first, and `path` is not there
    /// (git would move the worktree **into** a directory that is).
    async fn move_into_place(
        &self,
        mirror: &Path,
        run: &str,
        staging: &Path,
        path: &Path,
    ) -> WorkspaceResult<()> {
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| WorkspaceError::io(format!("cannot make {}", parent.display()), e))?;
            if !safe_fs::is_plain_path(&self.plain_below(run, path), parent).await {
                return Err(WorkspaceError::Corrupt(format!(
                    "{} is not a plain directory (a link is on the way to it); remove the run first",
                    parent.display()
                )));
            }
        }
        if tokio::fs::symlink_metadata(path).await.is_ok() {
            return Err(WorkspaceError::Corrupt(format!(
                "{} appeared while its worktree was being made; remove the run first",
                path.display()
            )));
        }
        self.mirror_git(mirror)
            .args(["worktree", "move"])
            .arg(staging)
            .arg(path)
            .run()
            .await
            .map(drop)
    }

    /// Where a worktree is made before it is moved to its slot: `<root>/staging/<name>`, which no
    /// pod mounts.
    fn staging_path(&self, name: &str) -> PathBuf {
        self.root.join("staging").join(name)
    }

    /// Remove what an earlier try at `slot` left in the mirror's `worktrees/`: the directory called
    /// `name`, and a directory that carries no run (git's own name, from before names did) whose
    /// `gitdir` names `slot`. Another run's directory is not touched, whatever its `gitdir` says: a
    /// run's commands write its own, and "stale" is not for a run to say.
    async fn forget_stale_admin(
        &self,
        mirror: &Path,
        name: &str,
        slot: &Path,
    ) -> WorkspaceResult<()> {
        remove_dir_if_exists(&mirror.join("worktrees").join(name)).await?;
        for other in list_admin_dirs(mirror).await? {
            if !other.contains('+') && names_worktree(mirror, &other, slot).await {
                remove_dir_if_exists(&mirror.join("worktrees").join(&other)).await?;
            }
        }
        Ok(())
    }

    /// The worktree whose git directory is not recorded (metadata written before it was): its
    /// directory in the mirror is the **one** `worktrees/*/gitdir` that names this slot's `.git`,
    /// among the directories that are not another run's (those that carry no run, and those that
    /// carry `run`). None when there is none or more than one, and then no git directory is mounted
    /// into a run pod and the coder's own `git` refuses the slot. Another run's directory cannot be
    /// taken for this one: it carries its run, and what a run's commands can rewrite (its own
    /// `gitdir`) can only add a second candidate, which makes the answer none.
    pub(crate) async fn admin_by_backpointer(
        &self,
        mirror: &Path,
        run: &str,
        slot: &Path,
    ) -> Option<String> {
        let prefix = admin_prefix(run);
        let mut found = None;
        for name in list_admin_dirs(mirror).await.ok()? {
            if name.contains('+') && !name.starts_with(&prefix) {
                continue;
            }
            if names_worktree(mirror, &name, slot).await {
                if found.is_some() {
                    return None;
                }
                found = Some(name);
            }
        }
        found
    }

    /// Whether the recorded directory `name` is still `run`'s worktree directory for the slot at
    /// `slot`: it carries the run, it is a directory of its own (not a link, not a file) and its
    /// `gitdir` names the slot. A name that was pruned, and then given to another run, fails the
    /// first or the last.
    async fn admin_is_current(&self, mirror: &Path, run: &str, name: &str, slot: &Path) -> bool {
        crate::worktree::is_admin_name(name)
            && name.starts_with(&admin_prefix(run))
            && safe_fs::is_real_directory(&mirror.join("worktrees").join(name)).await
            && names_worktree(mirror, name, slot).await
    }

    /// Whether the git directory recorded for `wt` no longer names it: the directory is gone, it
    /// is not this run's, or the mirror's `gitdir` was rewritten (a run without a container works
    /// in the coder's own environment, where the mirror is writable). A listing made now would
    /// record no git directory, and git is not run on the slot.
    pub(crate) async fn admin_is_gone(&self, wt: &Worktree) -> bool {
        match wt.git_dir() {
            Some(admin) => {
                let name = admin
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                !self
                    .admin_is_current(wt.mirror(), wt.run(), name, wt.path())
                    .await
            }
            None => false,
        }
    }

    /// The worktree `meta` describes, at `path`: with the git directory it records if that is
    /// still this run's ([`admin_is_current`](Self::admin_is_current)), or, for metadata that
    /// predates the record, the one the mirror says (`admin_by_backpointer`; not recorded again:
    /// it is told each time). A worktree whose git directory cannot be told has none and git
    /// refuses it ([`Worktree::git_dir`]).
    pub(crate) async fn open_worktree(
        self: &Arc<Self>,
        meta: &Meta,
        dir: &str,
        root: Arc<SlotDir>,
        mirror: PathBuf,
        meta_path: &Path,
    ) -> Worktree {
        let path = root.path().to_path_buf();
        let recorded = meta
            .admin
            .as_deref()
            .filter(|name| name.starts_with(&admin_prefix(&meta.run)));
        let (admin, generation) = match recorded {
            Some(name) if self.admin_is_current(&mirror, &meta.run, name, &path).await => {
                (Some(name.to_owned()), meta.admin_gen.clone())
            }
            Some(name) => {
                tracing::warn!(
                    slot = %path.display(),
                    admin = name,
                    "the recorded git directory of this worktree is gone or is not its own; \
                     git is not run on it and no git directory is mounted into its pod"
                );
                (None, None)
            }
            None => {
                let found = self.admin_by_backpointer(&mirror, &meta.run, &path).await;
                let mut generation = None;
                match &found {
                    // One of the run's own, from before it was recorded: recorded, so that the
                    // mirror is not searched again. A name from before names carried the run is
                    // told each time and never recorded: the record is what vouches for a name.
                    Some(name) if name.starts_with(&admin_prefix(&meta.run)) => {
                        let mut recorded = meta.clone();
                        recorded.admin = Some(name.clone());
                        recorded.admin_gen = Some(new_generation());
                        generation.clone_from(&recorded.admin_gen);
                        if let Err(e) = self.write_meta_at(meta_path, &recorded).await {
                            tracing::warn!(error = %e, "cannot record the worktree's git directory");
                        }
                    }
                    Some(_) => {}
                    None => tracing::warn!(
                        slot = %path.display(),
                        "cannot tell which directory of the mirror is this worktree's git directory; \
                         git is not run on it and no git directory is mounted into its pod"
                    ),
                }
                (found, generation)
            }
        };
        let mut told = meta.clone();
        told.admin = admin;
        told.admin_gen = generation;
        self.worktree(&told, dir, root, mirror)
    }

    /// `path` is a checked-out worktree whose git dir belongs to `mirror`: a plain directory (not a
    /// link a run put in its place) with a `.git` file. The directory, opened and held: the check
    /// and the hold are one step.
    async fn valid_worktree(&self, path: &Path, mirror: &Path) -> Option<Arc<SlotDir>> {
        let root = open_worktree_root(path).await?;
        let out = self
            .git()
            .cwd(path)
            .args(["rev-parse", "--is-inside-work-tree", "--git-common-dir"])
            .run_status()
            .await;
        let Ok(out) = out else { return None };
        if !out.success {
            return None;
        }
        let text = out.stdout_text();
        let mut lines = text.lines();
        if lines.next() != Some("true") {
            return None;
        }
        let common = path.join(lines.next()?);
        match (
            tokio::fs::canonicalize(&common).await,
            tokio::fs::canonicalize(mirror).await,
        ) {
            (Ok(a), Ok(b)) if a == b => Some(root),
            _ => None,
        }
    }

    /// The metadata of the legacy worktree of `run`.
    pub(crate) async fn read_meta(&self, run: &str) -> WorkspaceResult<Option<Meta>> {
        self.read_meta_at(&self.meta_path(run), run, META_VERSION)
            .await
    }

    /// The repository metadata in `path`, which must be of `version` (1 the legacy file, 2 a slot's,
    /// 3 a reference's), for `run`.
    pub(crate) async fn read_meta_at(
        &self,
        path: &Path,
        run: &str,
        version: u32,
    ) -> WorkspaceResult<Option<Meta>> {
        let Some(bytes) = read_if_exists(path).await? else {
            return Ok(None);
        };
        let meta: Meta = serde_json::from_slice(&bytes).map_err(|e| {
            WorkspaceError::Corrupt(format!("{} is not valid metadata: {e}", path.display()))
        })?;
        if meta.version != version || meta.run != run {
            return Err(WorkspaceError::Corrupt(format!(
                "{} has unexpected version or run",
                path.display()
            )));
        }
        Ok(Some(meta))
    }

    /// The metadata of every slot of `run`, by directory name.
    pub(crate) async fn read_slot_metas(&self, run: &str) -> WorkspaceResult<Vec<SlotMeta>> {
        #[cfg(test)]
        self.slot_reads.fetch_add(1, Ordering::Relaxed);
        let dir = self.slot_meta_dir(run);
        let mut entries = match tokio::fs::read_dir(&dir).await {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(WorkspaceError::io("cannot list the slots", e)),
        };
        let mut metas = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|e| WorkspaceError::io("cannot list the slots", e))?
        {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(bytes) = read_if_exists(&path).await? else {
                continue;
            };
            let corrupt = |why: String| {
                WorkspaceError::Corrupt(format!("{} is not valid metadata: {why}", path.display()))
            };
            let meta = serde_json::from_slice::<SlotFile>(&bytes)
                .map_err(|e| corrupt(e.to_string()))?
                .into_meta()
                .map_err(corrupt)?;
            let (version, expected, run_of, dir_of) = match &meta {
                SlotMeta::Repo(m) => (
                    m.version,
                    SLOT_META_VERSION,
                    m.run.as_str(),
                    m.dir.as_deref().unwrap_or(""),
                ),
                SlotMeta::Reference(m) => (
                    m.version,
                    REFERENCE_META_VERSION,
                    m.run.as_str(),
                    m.dir.as_deref().unwrap_or(""),
                ),
                SlotMeta::Scratch(m) => {
                    (m.version, SLOT_META_VERSION, m.run.as_str(), m.dir.as_str())
                }
            };
            let stem = path.file_stem().and_then(|n| n.to_str()).unwrap_or("");
            if version != expected || run_of != run || dir_of != stem {
                return Err(WorkspaceError::Corrupt(format!(
                    "{} has unexpected version, run or directory",
                    path.display()
                )));
            }
            metas.push(meta);
        }
        metas.sort_by(|a, b| a.dir().cmp(b.dir()));
        Ok(metas)
    }

    /// Write-then-rename, so a crash never leaves half a file.
    pub(crate) async fn write_meta_at(
        &self,
        path: &Path,
        meta: &impl Serialize,
    ) -> WorkspaceResult<()> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(|e| WorkspaceError::io("cannot create metadata directory", e))?;
        }
        let tmp = path.with_extension(format!(
            "tmp-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let bytes = serde_json::to_vec_pretty(meta)
            .map_err(|e| WorkspaceError::Corrupt(format!("cannot serialise metadata: {e}")))?;
        tokio::fs::write(&tmp, bytes)
            .await
            .map_err(|e| WorkspaceError::io("cannot write run metadata", e))?;
        tokio::fs::rename(&tmp, path)
            .await
            .map_err(|e| WorkspaceError::io("cannot install run metadata", e))
    }

    /// Remove a worktree (or what is left of one) at `path` of the repository mirrored at
    /// `mirror`, and its directory in the mirror's `worktrees/`. Idempotent.
    ///
    /// `owner` is the run and the slot the worktree is: its directory in the mirror is removed by
    /// its name, whatever git could find, and nothing else of the mirror is: no `git worktree
    /// prune`, which judges every run's directory by what its `gitdir` says.
    ///
    /// `path` is a directory of the run's workspace, which the run's commands can replace by a link
    /// to another run's worktree. `git worktree remove` resolves a link and would delete **that**
    /// worktree, so git is asked only about a path that is a plain directory all the way down from
    /// `below`; otherwise only what is at `path` is removed (a link is removed, not followed).
    pub(crate) async fn remove_worktree_dir(
        &self,
        path: &Path,
        mirror: &Path,
        below: &Path,
        owner: Option<(&str, &str)>,
    ) -> WorkspaceResult<()> {
        let _guard = self.lock_mirror(mirror).await?;
        let have_mirror = exists(&mirror.join("HEAD")).await?;
        if have_mirror && safe_fs::is_plain_path(below, path).await {
            // Failure is fine (e.g. not registered any more); the directory is
            // removed below regardless.
            let _ = self
                .mirror_git(mirror)
                .args(["worktree", "remove", "--force"])
                .arg(path)
                .run_status()
                .await?;
        }
        remove_dir_if_exists(path).await?;
        if let Some((run, dir)) = owner {
            if have_mirror {
                remove_dir_if_exists(&mirror.join("worktrees").join(admin_name(run, dir))).await?;
            }
            // What a try that died between making the worktree and moving it left.
            remove_dir_if_exists(&self.staging_path(&admin_name(run, dir))).await?;
        }
        Ok(())
    }

    /// Every mirror under the root, as plain directories: `<root>/git/<host>/<owner>/<name>.git`, and
    /// the person's `<root>/git/p-<label>/<host>/<owner>/<name>.git`.
    async fn mirrors(&self) -> Vec<PathBuf> {
        async fn subdirs(dir: &Path) -> Vec<PathBuf> {
            let mut found = Vec::new();
            if let Ok(mut entries) = tokio::fs::read_dir(dir).await {
                while let Ok(Some(entry)) = entries.next_entry().await {
                    if entry.file_type().await.is_ok_and(|kind| kind.is_dir()) {
                        found.push(entry.path());
                    }
                }
            }
            found
        }
        async fn below(start: Vec<PathBuf>, levels: usize) -> Vec<PathBuf> {
            let mut level = start;
            for _ in 0..levels {
                let mut next = Vec::new();
                for dir in &level {
                    next.extend(subdirs(dir).await);
                }
                level = next;
            }
            level
        }
        let git = self.root.join("git");
        let mut found = below(vec![git.clone()], 3).await;
        // A directory of a person is told by its name (`p-` and 43 characters); a host is never
        // named so ([`RepoLocation`] refuses it).
        let people: Vec<PathBuf> = subdirs(&git)
            .await
            .into_iter()
            .filter(|dir| {
                dir.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| PersonLabel::parse_dir(name).is_some())
            })
            .collect();
        found.extend(below(people, 3).await);
        found
            .into_iter()
            .filter(|dir| dir.extension().is_some_and(|ext| ext == "git"))
            .collect()
    }

    /// Remove every directory called after `run` (`<run>+...`) from the `worktrees/` of every
    /// mirror: what a workspace whose metadata cannot be read leaves, since the metadata is what
    /// says which mirrors it was in. Nothing that does not carry the run is touched.
    pub(crate) async fn forget_run_admins(&self, run: &str) -> WorkspaceResult<()> {
        let prefix = admin_prefix(run);
        if let Ok(mut staged) = tokio::fs::read_dir(self.root.join("staging")).await {
            while let Ok(Some(entry)) = staged.next_entry().await {
                if entry.file_name().to_string_lossy().starts_with(&prefix) {
                    remove_dir_if_exists(&entry.path()).await?;
                }
            }
        }
        for mirror in self.mirrors().await {
            let names: Vec<String> = list_admin_dirs(&mirror)
                .await?
                .into_iter()
                .filter(|name| name.starts_with(&prefix))
                .collect();
            if names.is_empty() {
                continue;
            }
            let _guard = self.lock_mirror(&mirror).await?;
            for name in names {
                remove_dir_if_exists(&mirror.join("worktrees").join(name)).await?;
            }
        }
        Ok(())
    }

    /// Remove the legacy worktree of `run` and its metadata. Idempotent.
    pub(crate) async fn remove_legacy(&self, run: &str) -> WorkspaceResult<()> {
        let path = self.worktree_path(run);
        let Some(meta) = self.read_meta(run).await? else {
            // Never prepared, or a crash left a bare directory: nothing to
            // unregister, just make sure the directory is gone.
            return remove_dir_if_exists(&path).await;
        };
        let loc = RepoRef::new(&meta.url, &meta.base_branch).locate()?;
        let mirror = self
            .root
            .join(loc.mirror_relative_in(&meta.mirror_scope()?)?);
        let below = self.root.join("worktrees");
        self.remove_worktree_dir(&path, &mirror, &below, Some((run, &slot_name(&loc.name))))
            .await?;
        remove_file_if_exists(&self.meta_path(run)).await
    }
}

/// Run ids become directory and branch names, so they are restricted.
/// `<mirror>.lock`, a sibling of the mirror directory (`.../repo.git` -> `.../repo.git.lock`).
/// A mirror is always named `<name>.git`, so no other mirror can have this name.
fn mirror_lock_path(mirror: &Path) -> PathBuf {
    lock_file_of(mirror)
}

/// `<target>.lock`, the file the lock of the directory `target` is taken on.
pub(crate) fn lock_file_of(mirror: &Path) -> PathBuf {
    let mut name = mirror.as_os_str().to_owned();
    name.push(".lock");
    PathBuf::from(name)
}

pub(crate) fn validate_run(run: &str) -> WorkspaceResult<()> {
    let ok = !run.is_empty()
        && run.len() <= MAX_RUN_ID
        && !run.starts_with('.')
        && run
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if ok {
        Ok(())
    } else {
        Err(WorkspaceError::Invalid(format!(
            "run id {run:?} must be 1-{MAX_RUN_ID} characters of [A-Za-z0-9._-] and not start with '.'"
        )))
    }
}

/// Open `path` as the directory of a repository slot: a directory itself (not a link a run put in
/// its place) with the `.git` file of a worktree. `None` for anything else. The directory is held:
/// the check and the hold are one step ([`SlotDir`]).
pub(crate) async fn open_worktree_root(path: &Path) -> Option<Arc<SlotDir>> {
    open_slot_root(path, |meta| meta.is_file()).await
}

/// Open `path` as the directory of a scratch slot: a directory itself with a `.git` directory.
pub(crate) async fn open_scratch_root(path: &Path) -> Option<Arc<SlotDir>> {
    open_slot_root(path, safe_fs::Meta::is_dir).await
}

async fn open_slot_root(path: &Path, git_is: fn(safe_fs::Meta) -> bool) -> Option<Arc<SlotDir>> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let root = SlotDir::open(&path).ok()?;
        let git = root.lstat(std::ffi::OsStr::new(".git")).ok()?;
        git_is(git).then(|| Arc::new(root))
    })
    .await
    .ok()
    .flatten()
}

/// A directory name for a repository called `name` in a run's workspace: lowercased, only
/// `[a-z0-9._-]`, no leading `.`, `-` or `_`, at most 40 characters, `repo` if nothing is left.
pub(crate) fn slot_name(name: &str) -> String {
    let lowered: String = name
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = lowered.trim_start_matches(['.', '-', '_']);
    let cut: String = trimmed.chars().take(40).collect();
    if cut.is_empty() {
        "repo".to_owned()
    } else {
        cut
    }
}

/// The bytes of the file at `path`, `None` when there is no such file.
async fn read_if_exists(path: &Path) -> WorkspaceResult<Option<Vec<u8>>> {
    match tokio::fs::read(path).await {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(WorkspaceError::io("cannot read run metadata", e)),
    }
}

pub(crate) async fn remove_file_if_exists(path: &Path) -> WorkspaceResult<()> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(WorkspaceError::io("cannot remove run metadata", e)),
    }
}

pub(crate) async fn exists(path: &Path) -> WorkspaceResult<bool> {
    tokio::fs::try_exists(path)
        .await
        .map_err(|e| WorkspaceError::io(format!("cannot stat {}", path.display()), e))
}

pub(crate) async fn remove_dir_if_exists(path: &Path) -> WorkspaceResult<()> {
    match tokio::fs::remove_dir_all(path).await {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(WorkspaceError::io(
            format!("cannot remove {}", path.display()),
            e,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_stamp_is_equal_for_one_path_and_differs_for_two_directories_and_is_none_when_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        assert!(Stamp::of(&a).unwrap() == Stamp::of(&a).unwrap());
        // Two directories are two objects, so the identity differs even when the time is the same.
        assert!(Stamp::of(&a).unwrap() != Stamp::of(&b).unwrap());
        assert!(Stamp::of(&tmp.path().join("missing")).is_none());
    }

    /// The stamp of the slot files in `dir` and no legacy file.
    fn stamp_of(dir: &Path) -> Option<SlotStamp> {
        SlotStamp::of(dir, &dir.with_extension("json"))
    }

    #[test]
    fn a_slot_stamp_is_equal_while_nothing_changes_and_a_missing_directory_has_one() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        // A directory that is not there lists no slot, as an empty one does.
        assert!(stamp_of(&dir).unwrap() == stamp_of(&dir).unwrap());
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("a.json"), "{}").unwrap();
        std::fs::write(dir.join("b.json"), "{}").unwrap();
        assert!(stamp_of(&dir).unwrap() == stamp_of(&dir).unwrap());
    }

    /// The race behind `a_metadata_file_moved_behind_the_handle_is_read_again` failing on
    /// `windows-latest`: a file renamed away and back in a loop, with nothing between the renames.
    /// Every state must stamp differently from the one before it, however close the renames are in
    /// time (the directory's own last-write time does not tell, it is the same inside a clock tick).
    #[cfg(windows)]
    #[test]
    fn a_slot_stamp_tells_every_rename_apart_however_close_they_are() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("run");
        std::fs::create_dir(&dir).unwrap();
        let (here, away) = (dir.join("a.json"), dir.join("a.away"));
        std::fs::write(&here, "{}").unwrap();
        let empty = stamp_of(&dir.join("none")).unwrap();
        let mut last = stamp_of(&dir).unwrap();
        assert!(last != empty, "an add");
        for round in 0..500 {
            std::fs::rename(&here, &away).unwrap();
            let gone = stamp_of(&dir).unwrap();
            assert!(gone != last, "round {round}: a rename away");
            std::fs::rename(&away, &here).unwrap();
            let back = stamp_of(&dir).unwrap();
            assert!(back != gone, "round {round}: a rename back");
            last = back;
        }
        std::fs::remove_file(&here).unwrap();
        assert!(stamp_of(&dir).unwrap() != last, "a removal");
    }

    #[test]
    fn run_ids_are_validated() {
        for ok in ["018f3a2b-7c1d-7000-8000-000000000001", "run_1.a-b", "a"] {
            assert!(validate_run(ok).is_ok(), "{ok}");
        }
        for bad in ["", ".hidden", "..", "a/b", "a b", "a\nb", &"x".repeat(129)] {
            assert!(validate_run(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_default_branch_is_read_from_the_symref_line() {
        assert_eq!(
            parse_symref_head("ref: refs/heads/master\tHEAD\n0123abcd\tHEAD").as_deref(),
            Some("master")
        );
        assert_eq!(
            parse_symref_head("ref: refs/heads/feature/x\tHEAD").as_deref(),
            Some("feature/x")
        );
        // An empty repository, or a detached HEAD, has no symref line.
        assert_eq!(parse_symref_head(""), None);
        assert_eq!(parse_symref_head("0123abcd\tHEAD"), None);
    }
}

/// What `add_linked` does after `git worktree move`: it looks at where the tree went, and undoes
/// it when that is not where it was meant to go. The moment between its last look at the destination
/// and the move is the run's to use, so these make the states it can leave by hand.
#[cfg(test)]
mod placement_tests {
    use std::process::Command;
    use std::sync::Arc;

    use super::*;
    use crate::StaticToken;

    const RUN: &str = "placement-run-1";

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_AUTHOR_NAME", "Seed")
            .env("GIT_AUTHOR_EMAIL", "seed@example.com")
            .env("GIT_COMMITTER_NAME", "Seed")
            .env("GIT_COMMITTER_EMAIL", "seed@example.com")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    struct Fx {
        _tmp: tempfile::TempDir,
        ws: Workspaces,
        mirror: PathBuf,
        run_dir: PathBuf,
    }

    /// A mirror with a commit, and the run's directory.
    async fn fx() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("acme/app.git");
        let seed = tmp.path().join("seed");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::create_dir_all(&seed).unwrap();
        git(
            &remote,
            &["init", "--bare", "--quiet", "--initial-branch=main"],
        );
        git(&seed, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(seed.join("README.md"), "hello\n").unwrap();
        git(&seed, &["add", "-A"]);
        git(&seed, &["commit", "--quiet", "-m", "seed"]);
        git(
            &seed,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&seed, &["push", "--quiet", "origin", "main"]);
        let ws = Workspaces::new(tmp.path().join("root"), Arc::new(StaticToken::new("t")));
        let slot = ws
            .run(RUN)
            .unwrap()
            .add_repository(&RepoRef::new(remote.to_str().unwrap(), "main"))
            .await
            .unwrap();
        let mirror = slot.worktree().unwrap().mirror().to_owned();
        let run_dir = ws.inner.run_dir(RUN);
        Fx {
            _tmp: tmp,
            ws,
            mirror,
            run_dir,
        }
    }

    impl Fx {
        /// What `add_linked` has done up to the move: a worktree at `staging`, called `name` in the
        /// mirror.
        fn staged(&self, name: &str) -> PathBuf {
            let staging = self.ws.inner.staging_path(name);
            std::fs::create_dir_all(staging.parent().unwrap()).unwrap();
            git(
                &self.mirror,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "--detach",
                    staging.to_str().unwrap(),
                    "refs/remotes/origin/main",
                ],
            );
            staging
        }

        fn admin(&self, name: &str) -> PathBuf {
            self.mirror.join("worktrees").join(name)
        }
    }

    #[tokio::test]
    async fn a_directory_that_appeared_at_the_destination_has_the_tree_and_its_directory_cleaned_up()
     {
        let fx = fx().await;
        let name = admin_name(RUN, "race");
        let staging = fx.staged(&name);
        let path = fx.run_dir.join("race");

        // The run makes the directory after the coder looked and before git moved the tree.
        std::fs::create_dir(&path).unwrap();
        git(
            &fx.mirror,
            &[
                "worktree",
                "move",
                staging.to_str().unwrap(),
                path.to_str().unwrap(),
            ],
        );
        let landed = path.join(&name);
        assert!(
            landed.join(".git").is_file(),
            "git moved the tree into the directory"
        );

        let inner = &fx.ws.inner;
        let error = inner
            .settle_placed(&fx.mirror, RUN, &name, &staging, &path)
            .await
            .unwrap_err();
        assert!(matches!(error, WorkspaceError::Corrupt(_)), "{error}");
        assert!(error.to_string().contains("does not name it"), "{error}");
        assert!(
            error.to_string().contains(&landed.display().to_string()),
            "said where: {error}"
        );

        inner
            .undo_placed(&fx.mirror, RUN, &name, &staging, &path)
            .await;
        assert!(!landed.exists(), "the tree is gone");
        assert!(
            !fx.admin(&name).exists(),
            "and so is its directory in the mirror"
        );
        assert!(!staging.exists());
        assert!(
            path.is_dir(),
            "the directory that appeared is not the coder's to remove"
        );
        assert!(
            !git(&fx.mirror, &["worktree", "list", "--porcelain"]).contains(&name),
            "git forgot it"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tree_that_went_where_a_link_leads_is_not_kept_and_the_link_is_not_followed() {
        let fx = fx().await;
        let name = admin_name(RUN, "base");
        let staging = fx.staged(&name);
        // `.adam-base` was a directory when it was looked at; it is a link when git moves the tree.
        let elsewhere = fx._tmp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, fx.run_dir.join(".adam-base")).unwrap();
        let path = fx.run_dir.join(".adam-base").join("base");
        git(
            &fx.mirror,
            &[
                "worktree",
                "move",
                staging.to_str().unwrap(),
                path.to_str().unwrap(),
            ],
        );
        assert!(
            elsewhere.join("base/.git").is_file(),
            "it landed where the link leads"
        );

        let inner = &fx.ws.inner;
        let error = inner
            .settle_placed(&fx.mirror, RUN, &name, &staging, &path)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("a link appeared"), "{error}");
        inner
            .undo_placed(&fx.mirror, RUN, &name, &staging, &path)
            .await;
        assert!(!fx.admin(&name).exists(), "the mirror forgot it");
        assert!(
            elsewhere.join("base").is_dir(),
            "what is behind a link is left, not removed through it"
        );
    }

    #[tokio::test]
    async fn a_destination_that_is_there_before_the_move_leaves_nothing_behind_and_is_reported() {
        let fx = fx().await;
        let name = admin_name(RUN, "taken");
        let path = fx.run_dir.join("taken");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("theirs.txt"), "theirs\n").unwrap();

        let error = fx
            .ws
            .inner
            .add_linked(&fx.mirror, RUN, &name, &path, |cmd, staging| {
                cmd.arg("--detach")
                    .arg(staging)
                    .arg("refs/remotes/origin/main")
            })
            .await
            .unwrap_err();
        assert!(matches!(error, WorkspaceError::Corrupt(_)), "{error}");
        assert!(
            error
                .to_string()
                .contains("appeared while its worktree was being made"),
            "{error}"
        );
        assert!(!fx.admin(&name).exists());
        assert!(!fx.ws.inner.staging_path(&name).exists());
        assert_eq!(
            std::fs::read_to_string(path.join("theirs.txt")).unwrap(),
            "theirs\n",
            "what is there is left as it was"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_parent_that_is_a_link_is_refused_before_the_move() {
        let fx = fx().await;
        let name = admin_name(RUN, "linked");
        let elsewhere = fx._tmp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, fx.run_dir.join(".adam-base")).unwrap();
        let path = fx.run_dir.join(".adam-base").join("linked");

        let error = fx
            .ws
            .inner
            .add_linked(&fx.mirror, RUN, &name, &path, |cmd, staging| {
                cmd.arg("--detach")
                    .arg(staging)
                    .arg("refs/remotes/origin/main")
            })
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("a link is on the way"),
            "{error}"
        );
        assert!(
            std::fs::read_dir(&elsewhere).unwrap().next().is_none(),
            "nothing went through it"
        );
        assert!(!fx.admin(&name).exists());
        assert!(!fx.ws.inner.staging_path(&name).exists());
    }
}
