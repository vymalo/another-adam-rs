//! A run's workspace: a directory of slots, each a repository's worktree or a scratch project.
//!
//! The coder used to hold one worktree per run. Its tasks now start in a scratch project when no
//! repository is named, and may take in more than one repository, so a run's workspace is a
//! directory `<root>/workspaces/<run>/` of **slots**:
//!
//! * a **repository slot** is a [`Worktree`] of one repository, on the run's own branch
//!   `agent/<run-short-id>` (every operation of a worktree is as it was);
//! * a **scratch slot** is a local git repository with an empty root commit, which no remote has:
//!   a place to start building before anyone has named a repository. What it holds reaches a
//!   repository by [`copy_into`], and its history stays here.
//!
//! The layout, the locks and the lifecycle are in the [`Workspaces`] documentation and in the
//! crate README; the decision is [ADR 0008](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0008-a-workspace-holds-several-repositories.md).

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{WorkspaceError, WorkspaceResult};
use crate::git::{GitCmd, GitPin};
use crate::repo::{RepoLocation, RepoRef};
use crate::safe_fs::{self, Dir, SlotDir, WalkError};
use crate::workspace::{
    Inner, Meta, SLOT_META_VERSION, ScratchMeta, SlotMeta, Workspaces, admin_name, exists,
    is_generation, names_worktree, new_generation, open_scratch_root, open_worktree_root,
    remove_dir_if_exists, remove_file_if_exists, slot_name,
};
use crate::worktree::{
    ChangedFile, GitIdentity, Worktree, commit_all_in, is_admin_name, parse_porcelain,
};

/// Longest directory name of a scratch slot.
const MAX_SCRATCH_DIR: usize = 64;

/// The workspace of one run: a directory of slots (see [`Workspaces`] for the layout, the locks and
/// the lifecycle). Cheap to clone.
///
/// Made by [`Workspaces::run`]; making it touches nothing. Changing the set of slots (adding
/// one, removing them all) is done by one task or process at a time per run, under the run's lock
/// (see *Concurrency* in the [`Workspaces`] documentation), and every operation that changes a
/// mirror takes the mirror's lock, as a [`Worktree`]'s do.
#[derive(Clone)]
pub struct RunWorkspace {
    ws: Workspaces,
    run: String,
    path: PathBuf,
    /// The conversation of the run, as the caller named it: when it is `Some`, a repository slot
    /// the run prepares records it, and the run adopts a slot an earlier task of the same
    /// conversation left ([`RunWorkspace::add_repository`], ADR 0073). `None` for a caller that
    /// names none: the slot stays with its run, as every slot did before.
    conversation: Option<String>,
}

impl fmt::Debug for RunWorkspace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunWorkspace")
            .field("run", &self.run)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// One place of a [`RunWorkspace`]: its directory name, its path, and what it is.
#[derive(Debug, Clone)]
pub struct Slot {
    dir: String,
    path: PathBuf,
    seq: u32,
    kind: SlotKind,
}

/// What a [`Slot`] is.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum SlotKind {
    /// A worktree of a repository, on the run's own branch.
    Repository(Worktree),
    /// A local project that no remote has yet.
    Scratch(Scratch),
    /// A repository to read beside the one the run works on: a detached checkout with no branch of
    /// its own, never written ([`Slot::writable`]).
    Reference(Worktree),
}

impl Slot {
    /// The slot's directory name in the workspace: a repository's name, lowercased (`<name>-<owner>`
    /// when another repository of the run has the name), or the name a scratch project was given.
    /// What the model says to choose a slot.
    pub fn dir(&self) -> &str {
        &self.dir
    }

    /// The slot's directory: `<root>/workspaces/<run>/<dir>` (`<root>/worktrees/<run>` for the legacy
    /// worktree of a run).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The order the slot joined the run, from 1; the legacy worktree of a run, which is older than
    /// any slot, is 0.
    pub fn seq(&self) -> u32 {
        self.seq
    }

    /// What the slot is.
    pub fn kind(&self) -> &SlotKind {
        &self.kind
    }

    /// The slot's directory, opened where the slot was checked and held from then on: what the
    /// coder's own file operations in the slot are relative to ([`SlotDir`]). A command that
    /// renames the directory and puts a link at its name leads them nowhere. `path` is the name
    /// the directory had then.
    pub fn root(&self) -> &Arc<SlotDir> {
        match &self.kind {
            SlotKind::Repository(wt) | SlotKind::Reference(wt) => wt.root(),
            SlotKind::Scratch(s) => s.root(),
        }
    }

    /// Which making of the slot's directory this is: a token that is new each time the coder makes
    /// the directory (or moves a project into a run's workspace), and the same for as long as it is
    /// the same directory. A run pod mounts a directory, not the name it has, so a pod made for a
    /// slot that was removed and added again under the same name mounts the old one: a caller that
    /// records what a pod mounted records this with the slot's path, and makes the pod again when it
    /// changes. A repository slot's directory is made together with its git directory, so this is
    /// [`Worktree::git_dir_generation`]. `None` for a slot made before it was recorded.
    pub fn generation(&self) -> Option<&str> {
        match &self.kind {
            SlotKind::Repository(wt) | SlotKind::Reference(wt) => wt.git_dir_generation(),
            SlotKind::Scratch(s) => s.generation(),
        }
    }

    /// Whether the run may change what the slot holds. **The one gate every write asks**: a
    /// repository slot and a scratch project are writable, a reference never is. A new
    /// [`SlotKind`] has no default here, so it fails to compile until it says.
    pub fn writable(&self) -> bool {
        match &self.kind {
            SlotKind::Repository(_) | SlotKind::Scratch(_) => true,
            SlotKind::Reference(_) => false,
        }
    }

    /// The worktree, for a repository slot. A reference is not one: it is read through
    /// [`checkout`](Self::checkout) and never written.
    pub fn worktree(&self) -> Option<&Worktree> {
        match &self.kind {
            SlotKind::Repository(wt) => Some(wt),
            SlotKind::Scratch(_) | SlotKind::Reference(_) => None,
        }
    }

    /// The detached checkout, for a reference slot.
    pub fn reference(&self) -> Option<&Worktree> {
        match &self.kind {
            SlotKind::Reference(wt) => Some(wt),
            SlotKind::Repository(_) | SlotKind::Scratch(_) => None,
        }
    }

    /// The checkout of a slot that holds somebody's repository, for reading: a repository's
    /// worktree or a reference's. `None` for a scratch project.
    pub fn checkout(&self) -> Option<&Worktree> {
        match &self.kind {
            SlotKind::Repository(wt) | SlotKind::Reference(wt) => Some(wt),
            SlotKind::Scratch(_) => None,
        }
    }

    /// The scratch project, for a scratch slot.
    pub fn scratch(&self) -> Option<&Scratch> {
        match &self.kind {
            SlotKind::Scratch(s) => Some(s),
            SlotKind::Repository(_) | SlotKind::Reference(_) => None,
        }
    }

    /// Where `git` works for this slot, from the coder's own metadata ([`GitPin`]): a worktree's
    /// directory in its mirror and the mirror, or a scratch project's own `.git`. `None` for a
    /// worktree whose directory in the mirror cannot be told (then no `git` is run on it).
    pub fn git_pin(&self) -> Option<GitPin> {
        match &self.kind {
            SlotKind::Repository(wt) | SlotKind::Reference(wt) => wt.git_pin(),
            SlotKind::Scratch(s) => Some(s.git_pin()),
        }
    }
}

/// A scratch project: a local git repository (branch `main`, an empty root commit) in a slot of a
/// run's workspace. Nothing pushes it anywhere; its files reach a repository through
/// [`copy_into`]. Cheap to clone; clones refer to the same directory.
#[derive(Clone)]
pub struct Scratch {
    ws: Arc<Inner>,
    run: String,
    dir: String,
    path: PathBuf,
    /// The project's directory, opened where the slot was checked and held from then on.
    root: Arc<SlotDir>,
    published_to: Option<String>,
    conversation: Option<String>,
    /// Which making of the directory this is ([`Slot::generation`]).
    generation: Option<String>,
}

impl fmt::Debug for Scratch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scratch")
            .field("run", &self.run)
            .field("dir", &self.dir)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl Scratch {
    /// The project's directory.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The project's directory, held open: what the coder's own file operations in the project
    /// are relative to ([`SlotDir`]).
    pub fn root(&self) -> &Arc<SlotDir> {
        &self.root
    }

    /// The slot's directory name.
    pub fn dir(&self) -> &str {
        &self.dir
    }

    /// Which making of the project's directory this is ([`Slot::generation`]): new each time the
    /// coder makes the directory, or moves the project into a run's workspace
    /// ([`RunWorkspace::adopt_scratch`]), and kept while it is the same directory. `None` for a
    /// project made before it was recorded, until its directory is made again.
    pub fn generation(&self) -> Option<&str> {
        self.generation.as_deref()
    }

    /// The conversation of the run that made the project (see [`RunWorkspace::add_scratch_for`]), as
    /// it was named then; `None` for a project made without one.
    pub fn conversation(&self) -> Option<&str> {
        self.conversation.as_deref()
    }

    /// The repository the project's files were last copied into
    /// ([`set_published_to`](Self::set_published_to)), as its url was written then: `None` for a
    /// project that was never published. As the slot was listed: a later call changes the next
    /// listing, not this value.
    pub fn published_to(&self) -> Option<&str> {
        self.published_to.as_deref()
    }

    /// Record that the project's files were copied into the repository `url` (see [`copy_into`]):
    /// what a caller says to the model that goes on editing the project afterwards, whose changes
    /// no longer reach that repository. Kept in the slot's metadata, so it survives a restart, and
    /// replaced by a later call (a project may be copied into more than one repository). Takes the
    /// run's lock, as every change to the run's slots does.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::NotFound`] when the project is no longer a slot of its run (the workspace
    /// was removed), and I/O failures.
    #[tracing::instrument(skip(self, url), fields(run = %self.run, dir = %self.dir))]
    pub async fn set_published_to(&self, url: &str) -> WorkspaceResult<()> {
        let inner = &self.ws;
        let _run = inner.lock_path(&inner.run_dir(&self.run)).await?;
        let path = inner.slot_meta_path(&self.run, &self.dir);
        let Some(SlotMeta::Scratch(mut meta)) = inner
            .read_slot_metas(&self.run)
            .await?
            .into_iter()
            .find(|m| m.dir() == self.dir && matches!(m, SlotMeta::Scratch(_)))
        else {
            return Err(WorkspaceError::NotFound(format!(
                "{} is not a scratch project of this workspace any more",
                self.dir
            )));
        };
        meta.published_to = Some(url.to_owned());
        inner.write_meta_at(&path, &meta).await?;
        // The value a listing gives is the one in the metadata: a list read before this is stale.
        inner.forget_slots(&self.run);
        Ok(())
    }

    /// `git` in the project, pinned to its own `.git` directory ([`GitPin`]): a `.git` that a
    /// command replaced by a file or a link, to send the coder's `git` into another run's worktree
    /// or a mirror, is refused.
    fn git(&self) -> GitCmd {
        self.ws.git().cwd(&self.path).pinned(self.git_pin())
    }

    /// Where `git` works for this project: its own `.git` directory, for the git directory and the
    /// common directory alike, and its directory for the work tree. A caller that starts `git`
    /// itself applies it ([`GitPin::apply`]) and checks it ([`GitPin::check`]).
    pub fn git_pin(&self) -> GitPin {
        GitPin::own_repository(&self.path, Arc::clone(&self.root)).with_sandbox(self.ws.sandbox())
    }

    /// The files that differ from the last commit: staged, unstaged and untracked ones (each
    /// listed), from `git status --porcelain=v1 -z`. What [`Worktree::status`] says for a
    /// repository's slot.
    ///
    /// # Errors
    ///
    /// A git failure.
    #[tracing::instrument(skip(self), fields(run = %self.run, dir = %self.dir))]
    pub async fn status(&self) -> WorkspaceResult<Vec<ChangedFile>> {
        let out = self
            .git()
            .args(["status", "--porcelain=v1", "-z", "--untracked-files=all"])
            .run()
            .await?;
        Ok(parse_porcelain(&out.stdout))
    }

    /// Stage everything (`git add -A`) and commit as `author`, locally: the sha of the new commit,
    /// or `None` when there was nothing to commit. Hooks and commit signing are off.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] for an unusable identity or an empty message, or a git failure.
    #[tracing::instrument(skip(self, message, author), fields(run = %self.run, dir = %self.dir))]
    pub async fn commit_all(
        &self,
        message: &str,
        author: &GitIdentity,
    ) -> WorkspaceResult<Option<String>> {
        commit_all_in(|| self.git(), message, author, None).await
    }

    /// The files of the project: tracked ones and untracked ones that `.gitignore` does not
    /// exclude, as paths relative to its root, sorted. A file that was deleted and not yet
    /// committed is not listed, and neither is a directory (a nested repository).
    ///
    /// # Errors
    ///
    /// A git failure.
    #[tracing::instrument(skip(self), fields(run = %self.run, dir = %self.dir))]
    pub async fn files(&self) -> WorkspaceResult<Vec<PathBuf>> {
        let listed = self
            .git()
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ])
            .run()
            .await?;
        let named: Vec<PathBuf> = listed
            .stdout
            .split(|b| *b == 0)
            .filter(|name| !name.is_empty())
            .map(|name| PathBuf::from(String::from_utf8_lossy(name).into_owned()))
            .collect();
        // What each name is, without following a link and relative to the directory held: a name
        // behind a link a command put in the project is not a file of it.
        let mut files = self
            .root
            .blocking(move |root| {
                Ok(named
                    .into_iter()
                    .filter(|rel| root.lstat_below(rel).is_ok_and(|meta| !meta.is_dir()))
                    .collect::<Vec<PathBuf>>())
            })
            .await
            .map_err(|e| WorkspaceError::io("cannot look at the project's files", e))?;
        files.sort();
        files.dedup();
        Ok(files)
    }
}

impl RunWorkspace {
    pub(crate) fn new(ws: Workspaces, run: &str) -> Self {
        let path = ws.inner.run_dir(run);
        Self {
            ws,
            run: run.to_owned(),
            path,
            conversation: None,
        }
    }

    /// The same workspace, with the conversation of its run named: what a repository slot the run
    /// prepares records, and what lets it adopt a slot an earlier task of that conversation left
    /// ([`RunWorkspace::add_repository`], ADR 0073). `None` clears it.
    #[must_use]
    pub fn with_conversation(mut self, conversation: Option<&str>) -> Self {
        self.conversation = conversation.map(str::to_owned);
        self
    }

    /// The conversation of the run, as the caller named it ([`with_conversation`](Self::with_conversation)).
    pub fn conversation(&self) -> Option<&str> {
        self.conversation.as_deref()
    }

    /// The workspaces this handle works in: the same mirrors as its slots, for the calls that are
    /// not about a slot (`ls-remote` of a repository the run has not got yet).
    pub fn workspaces(&self) -> Workspaces {
        self.ws.clone()
    }

    /// The run.
    pub fn run(&self) -> &str {
        &self.run
    }

    /// The workspace's directory: `<root>/workspaces/<run>`.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn inner(&self) -> &Arc<Inner> {
        &self.ws.inner
    }

    /// A slot for `meta`, `None` when its directory is gone (a lost volume: adding the repository
    /// again re-attaches the branch).
    async fn slot_of(&self, meta: &SlotMeta) -> WorkspaceResult<Option<Slot>> {
        let inner = self.inner();
        match meta {
            SlotMeta::Repo(m) => {
                let dir = m.dir.clone().unwrap_or_default();
                let path = inner.slot_path(&self.run, &dir);
                // The check and the hold are one step: the directory is opened, not looked at.
                let Some(root) = (if is_slot_name(&dir) {
                    open_worktree_root(&path).await
                } else {
                    None
                }) else {
                    return Ok(None);
                };
                let loc = RepoRef::new(&m.url, &m.base_branch).locate()?;
                let mirror = inner
                    .root()
                    .join(loc.mirror_relative_in(&m.mirror_scope()?)?);
                let meta_path = inner.slot_meta_path(&self.run, &dir);
                let worktree = inner.open_worktree(m, &dir, root, mirror, &meta_path).await;
                Ok(Some(Slot {
                    seq: m.seq.unwrap_or(0),
                    kind: SlotKind::Repository(worktree),
                    dir,
                    path,
                }))
            }
            SlotMeta::Reference(m) => {
                let dir = m.dir.clone().unwrap_or_default();
                let path = inner.slot_path(&self.run, &dir);
                let Some(root) = (if is_slot_name(&dir) {
                    open_worktree_root(&path).await
                } else {
                    None
                }) else {
                    return Ok(None);
                };
                let loc = RepoRef::new(&m.url, &m.base_branch).locate()?;
                let mirror = inner
                    .root()
                    .join(loc.mirror_relative_in(&m.mirror_scope()?)?);
                let meta_path = inner.slot_meta_path(&self.run, &dir);
                let worktree = inner.open_worktree(m, &dir, root, mirror, &meta_path).await;
                Ok(Some(Slot {
                    seq: m.seq.unwrap_or(0),
                    kind: SlotKind::Reference(worktree),
                    dir,
                    path,
                }))
            }
            SlotMeta::Scratch(m) => {
                let path = inner.slot_path(&self.run, &m.dir);
                let Some(root) = (if is_slot_name(&m.dir) {
                    open_scratch_root(&path).await
                } else {
                    None
                }) else {
                    return Ok(None);
                };
                Ok(Some(Slot {
                    dir: m.dir.clone(),
                    seq: m.seq,
                    kind: SlotKind::Scratch(Scratch {
                        ws: Arc::clone(inner),
                        run: self.run.clone(),
                        dir: m.dir.clone(),
                        path: path.clone(),
                        root,
                        published_to: m.published_to.clone(),
                        conversation: m.conversation.clone(),
                        // Its text goes into a line of a pod's annotation: only a token is believed.
                        generation: m.dir_gen.clone().filter(|token| is_generation(token)),
                    }),
                    path,
                }))
            }
        }
    }

    /// The legacy worktree of the run as a slot (number 0), if it is there.
    async fn legacy_slot(&self) -> WorkspaceResult<Option<Slot>> {
        let inner = self.inner();
        let Some(meta) = inner.read_meta(&self.run).await? else {
            return Ok(None);
        };
        let loc = RepoRef::new(&meta.url, &meta.base_branch).locate()?;
        let path = inner.legacy_target(&self.run, &loc).path;
        let Some(root) = open_worktree_root(&path).await else {
            return Ok(None);
        };
        let dir = slot_name(&loc.name);
        let mirror = inner
            .root()
            .join(loc.mirror_relative_in(&meta.mirror_scope()?)?);
        let meta_path = inner.meta_path(&self.run);
        let worktree = inner
            .open_worktree(&meta, &dir, root, mirror, &meta_path)
            .await;
        Ok(Some(Slot {
            seq: 0,
            kind: SlotKind::Repository(worktree),
            dir,
            path,
        }))
    }

    /// Whether removing the workspace would lose work: a repository slot with uncommitted changes
    /// or commits that were never pushed ([`Worktree::has_unpushed_work`]), or a scratch project,
    /// which no remote has and which is kept whatever it holds.
    ///
    /// # Errors
    ///
    /// As [`slots`](Self::slots) and [`Worktree::has_unpushed_work`]; read an error as "unknown".
    pub async fn holds_unpushed_work(&self) -> WorkspaceResult<bool> {
        for slot in self.slots().await? {
            let held = match slot.kind() {
                SlotKind::Repository(wt) => wt.has_unpushed_work().await?,
                SlotKind::Reference(_) => false,
                SlotKind::Scratch(_) => true,
            };
            if held {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// [`remove`](Self::remove) unless the workspace holds unpushed work
    /// ([`holds_unpushed_work`](Self::holds_unpushed_work)): `true` when it was removed, `false`
    /// when it was kept. The cleanup the disk budget uses, which never trades a person's work for
    /// space. The check and the removal are two steps: call it for a finished run, not one that
    /// is still writing.
    ///
    /// # Errors
    ///
    /// When the check fails nothing is removed.
    pub async fn remove_if_pushed(&self) -> WorkspaceResult<bool> {
        if self.holds_unpushed_work().await? {
            return Ok(false);
        }
        self.remove().await?;
        Ok(true)
    }

    /// The slots of the workspace that are there: the run's legacy worktree first (it is named
    /// after its repository), then the others sorted by directory name. A slot whose directory is
    /// gone is not listed.
    ///
    /// The list is kept for the process until the metadata moves: a tool call asks for it on every
    /// call, and it changes through this type's own methods
    /// ([`add_repository`](Self::add_repository), [`add_scratch`](Self::add_scratch),
    /// [`remove`](Self::remove), ...) or through another process on the same root (the `shared`
    /// placement). A stamp of the metadata (`Inner::slots_stamp`) is taken on every call
    /// and a listing whose stamp moved is read again, and so is every listing when no stamp can be
    /// taken (Windows, fail closed); so is one whose slot directory a command of the run moved, and
    /// one whose worktree's git directory it rewrote.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Corrupt`] for unreadable metadata, I/O errors.
    #[tracing::instrument(skip(self), fields(run = %self.run))]
    pub async fn slots(&self) -> WorkspaceResult<Vec<Slot>> {
        let inner = self.inner();
        let stamp = inner.slots_stamp(&self.run).await;
        if let Some(stamp) = &stamp
            && let Some(cached) = inner.cached_slots(&self.run, stamp)
            && let Some(slots) = self.rechecked(&cached).await
        {
            return Ok(slots);
        }
        let epoch = inner.slots_epoch();
        let mut slots = Vec::new();
        slots.extend(self.legacy_slot().await?);
        for meta in inner.read_slot_metas(&self.run).await? {
            slots.extend(self.slot_of(&meta).await?);
        }
        if let Some(stamp) = stamp {
            inner.cache_slots(&self.run, epoch, stamp, &slots);
        }
        Ok(slots)
    }

    /// The cached slots, with the two things a command of the run can change under them checked
    /// again: the slot's directory must still be the one the coder opened ([`Slot::root`]), and a
    /// worktree's git directory must still name it (`Inner::admin_is_gone`).
    ///
    /// `None` when a listing must be made: a slot's directory was moved away or replaced, or a
    /// worktree's git directory was never told or no longer names it. A listing made now resolves
    /// the git directory through the mirror (`admin_by_backpointer`), which knows the names from
    /// before they carried the run; a legacy name is found there but **not recorded** (only a
    /// `<run>+` name is), so a run whose worktree has one lists again on every call. Stripping the
    /// git directory from the cached slot instead would leave it without git for the life of the
    /// process.
    async fn rechecked(&self, slots: &[Slot]) -> Option<Vec<Slot>> {
        let inner = self.inner();
        let mut checked = Vec::with_capacity(slots.len());
        for slot in slots {
            if !slot.root().is_still_here() {
                return None;
            }
            match slot.kind() {
                SlotKind::Repository(wt) | SlotKind::Reference(wt) => {
                    // A worktree whose git directory was never told: list again.
                    wt.git_dir()?;
                    if inner.admin_is_gone(wt).await {
                        return None;
                    }
                }
                SlotKind::Scratch(_) => {}
            }
            checked.push(slot.clone());
        }
        Some(checked)
    }

    /// Forget the slots this process listed for the run: one was added, removed or changed.
    fn forget_slots(&self) {
        self.inner().forget_slots(&self.run);
    }

    /// [`slots`](Self::slots) in the order they joined the run (the legacy worktree, then by
    /// [`Slot::seq`]). The first of them is the workspace's "first repository" for anything that
    /// has to pick one.
    ///
    /// # Errors
    ///
    /// As [`slots`](Self::slots).
    pub async fn slots_in_join_order(&self) -> WorkspaceResult<Vec<Slot>> {
        let mut slots = self.slots().await?;
        slots.sort_by(|a, b| a.seq.cmp(&b.seq).then_with(|| a.dir.cmp(&b.dir)));
        Ok(slots)
    }

    /// The slot called `dir`, if there is one.
    ///
    /// # Errors
    ///
    /// As [`slots`](Self::slots).
    pub async fn slot(&self, dir: &str) -> WorkspaceResult<Option<Slot>> {
        Ok(self.slots().await?.into_iter().find(|s| s.dir == dir))
    }

    /// The repository slot of `repo`, if the run has one. Two spellings of one repository (with
    /// or without `.git`, `file://` or a path) are the same repository.
    ///
    /// # Errors
    ///
    /// As [`slots`](Self::slots); [`WorkspaceError::Invalid`] for a url that cannot be read.
    pub async fn slot_for(&self, repo: &RepoRef) -> WorkspaceResult<Option<Slot>> {
        let wanted = self
            .inner()
            .root()
            .join(repo.locate()?.mirror_relative_in(&self.ws.scope)?);
        // A reference is not the run's repository: it is found by its name. A slot in the mirror of
        // another scope is not this handle's slot (a legacy slot in the shared mirror, for a person).
        Ok(self.slots().await?.into_iter().find(|slot| {
            slot.worktree()
                .is_some_and(|wt| wt.mirror() == wanted.as_path())
        }))
    }

    /// Add the repository `repo` to the workspace: a worktree on a new branch
    /// `agent/<run-short-id>` from `origin/<base_branch>` (see [`Workspaces::prepare`], which
    /// does it), in the slot named after the repository. **Idempotent per repository**: a
    /// repository the run already has returns its slot, whatever the base branch or spelling of
    /// the second request, and a slot whose directory was lost is made again, on the same branch.
    ///
    /// The slot is called the repository's name, lowercased; if another repository of the run has
    /// that name, `<name>-<owner>`.
    ///
    /// # Errors
    ///
    /// As [`Workspaces::prepare`] (a refused repository costs no process and no credential).
    #[tracing::instrument(skip(self, repo), fields(run = %self.run, repo = %repo.url))]
    pub async fn add_repository(&self, repo: &RepoRef) -> WorkspaceResult<Slot> {
        self.add(repo, None).await
    }

    /// [`add_repository`](Self::add_repository) for a worktree that **continues** a branch pushed
    /// before, as [`Workspaces::prepare_continuing`] does.
    ///
    /// # Errors
    ///
    /// As [`Workspaces::prepare_continuing`]; and [`WorkspaceError::Conflict`] when the run already
    /// has this repository on another branch.
    #[tracing::instrument(skip(self, repo), fields(run = %self.run, repo = %repo.url, existing = %existing))]
    pub async fn add_repository_continuing(
        &self,
        repo: &RepoRef,
        existing: &str,
    ) -> WorkspaceResult<Slot> {
        self.add(repo, Some(existing)).await
    }

    async fn add(&self, repo: &RepoRef, existing: Option<&str>) -> WorkspaceResult<Slot> {
        let inner = self.inner();
        // A refused repository costs no process, no lock and no credential.
        let loc = self.ws.check_repo(repo)?;
        // Take over the slot an earlier task of the conversation left, before this run's lock: a
        // move holds both runs' locks in the order of their paths, this run's being one of them
        // (see [`take_repository_from`](Self::take_repository_from)). The store keeps one open run
        // per conversation, and the locks -- not a second guard -- are what keeps two runs off one
        // slot: whichever gets both first moves it, and the other then finds it gone or its own.
        if let Some(conversation) = self.conversation.as_deref() {
            self.adopt_repository(conversation, &loc).await?;
        }
        let _run = inner.lock_path(&self.path).await?;
        let metas = inner.read_slot_metas(&self.run).await?;
        let legacy = inner.read_meta(&self.run).await?;
        let wanted = loc.mirror_relative_in(&self.ws.scope)?;
        let same = |m: &Meta| same_repository(m, &wanted);

        // The repository the run already has: its own spelling, so the worktree finds its meta.
        if let Some(meta) = legacy.as_ref().filter(|m| same(m)) {
            let known = RepoRef::new(&meta.url, repo.base_branch.clone());
            let target = inner.legacy_target(&self.run, &loc);
            let wt = self
                .ws
                .prepare_at(
                    &known,
                    &self.run,
                    existing,
                    self.conversation.as_deref(),
                    &target,
                )
                .await?;
            return Ok(repository_slot(wt, 0));
        }
        if let Some(meta) = metas.iter().find_map(|m| match m {
            SlotMeta::Repo(m) if same(m) => Some(m),
            _ => None,
        }) {
            let known = RepoRef::new(&meta.url, repo.base_branch.clone());
            let dir = meta.dir.clone().unwrap_or_default();
            let seq = meta.seq.unwrap_or(0);
            let target = inner.slot_target(&self.run, &dir, seq);
            let wt = self
                .ws
                .prepare_at(
                    &known,
                    &self.run,
                    existing,
                    self.conversation.as_deref(),
                    &target,
                )
                .await?;
            return Ok(repository_slot(wt, seq));
        }

        // A new one: its directory and its place in the order.
        let taken = self.taken_names(&metas, legacy.as_ref()).await?;
        let dir = pick_slot_dir(&loc.name, &loc.owner, &taken);
        let seq = metas.iter().map(SlotMeta::seq).max().unwrap_or(0) + 1;
        let target = inner.slot_target(&self.run, &dir, seq);
        let wt = self
            .ws
            .prepare_at(
                repo,
                &self.run,
                existing,
                self.conversation.as_deref(),
                &target,
            )
            .await?;
        Ok(repository_slot(wt, seq))
    }

    /// Add the repository `repo` as a **reference** called `name`: a detached checkout of
    /// `origin/<base_branch>`, with no branch of its own, which the run reads and never writes
    /// ([`Slot::writable`], [`Worktree::is_reference`]). Nothing is pushed from it, and a commit, a
    /// push, a publication and a copy into it are refused by the worktree itself. As
    /// [`add_reference_at`](Self::add_reference_at) with no commit.
    ///
    /// # Errors
    ///
    /// As [`add_reference_at`](Self::add_reference_at).
    pub async fn add_reference(&self, repo: &RepoRef, name: &str) -> WorkspaceResult<Slot> {
        self.add_reference_at(repo, name, None).await
    }

    /// [`add_reference`](Self::add_reference), made at `commit` (a full commit id) when the
    /// reference has to be made again: its directory was lost, and the caller recorded the commit
    /// it was first read at ([`Worktree::head_commit`]). The branch is not read then, and a commit
    /// that is no longer in the repository is an error: the reference is never moved to another.
    ///
    /// **Idempotent**: a reference the run already has under `name` for the same repository is
    /// returned as it is (it is not moved to a newer commit), and one whose directory was lost is
    /// made again. `name` is `^[a-z0-9][a-z0-9._-]{0,63}$` and does not end with `.git`.
    ///
    /// The mirror is fetched like any repository's ([`Workspaces::prepare`]), so the policy of the
    /// workspaces applies as it does to a repository.
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] for a bad `name`, or a repository the policy refuses;
    /// [`WorkspaceError::Conflict`] when `name` is in use by another slot, or `repo` is a
    /// repository the run works on (read it in its own slot); [`WorkspaceError::NotFound`] when the
    /// remote, the branch or `commit` is not there; as [`Workspaces::prepare`] otherwise.
    #[tracing::instrument(skip(self, repo), fields(run = %self.run, repo = %repo.url, name))]
    pub async fn add_reference_at(
        &self,
        repo: &RepoRef,
        name: &str,
        commit: Option<&str>,
    ) -> WorkspaceResult<Slot> {
        validate_scratch_dir(name)?;
        // A refused repository costs no process, no lock and no credential.
        let loc = self.ws.check_repo(repo)?;
        let inner = self.inner();
        let _run = inner.lock_path(&self.path).await?;
        let metas = inner.read_slot_metas(&self.run).await?;
        let legacy = inner.read_meta(&self.run).await?;
        let wanted = loc.mirror_relative_in(&self.ws.scope)?;
        let same = |m: &Meta| same_repository(m, &wanted);
        if legacy.as_ref().is_some_and(same)
            || metas
                .iter()
                .any(|m| matches!(m, SlotMeta::Repo(m) if same(m)))
        {
            return Err(WorkspaceError::Conflict(format!(
                "{} is a repository this run works on: read it in its own slot",
                repo.url
            )));
        }
        let known = metas.iter().find(|m| m.dir() == name);
        // The spelling of the url the reference was made with: its metadata finds it again.
        let mut spelled = repo.clone();
        let (target, seq) = match known {
            Some(SlotMeta::Reference(m)) if same(m) => {
                let seq = m.seq.unwrap_or(0);
                spelled = RepoRef::new(&m.url, repo.base_branch.clone());
                (inner.reference_target(&self.run, name, seq, commit), seq)
            }
            Some(_) => {
                return Err(WorkspaceError::Conflict(format!(
                    "{name} is already in use in this workspace"
                )));
            }
            None => {
                if self
                    .taken_names(&metas, legacy.as_ref())
                    .await?
                    .contains(name)
                {
                    return Err(WorkspaceError::Conflict(format!(
                        "{name} is already in use in this workspace"
                    )));
                }
                let seq = metas.iter().map(SlotMeta::seq).max().unwrap_or(0) + 1;
                (inner.reference_target(&self.run, name, seq, commit), seq)
            }
        };
        let wt = self
            .ws
            .prepare_at(&spelled, &self.run, None, None, &target)
            .await?;
        Ok(Slot {
            dir: wt.dir().to_owned(),
            path: wt.path().to_path_buf(),
            seq,
            kind: SlotKind::Reference(wt),
        })
    }

    /// Every directory name that is in use: slots, the legacy worktree's name, and anything
    /// that is in the workspace's directory.
    async fn taken_names(
        &self,
        metas: &[SlotMeta],
        legacy: Option<&Meta>,
    ) -> WorkspaceResult<HashSet<String>> {
        let mut taken: HashSet<String> = metas.iter().map(|m| m.dir().to_owned()).collect();
        if let Some(legacy) = legacy
            && let Ok(loc) = RepoRef::new(&legacy.url, &legacy.base_branch).locate()
        {
            taken.insert(slot_name(&loc.name));
        }
        if let Ok(mut entries) = tokio::fs::read_dir(&self.path).await {
            while let Ok(Some(entry)) = entries.next_entry().await {
                taken.insert(entry.file_name().to_string_lossy().into_owned());
            }
        }
        Ok(taken)
    }

    /// Add a scratch project called `dir`: a local git repository (branch `main`) with an empty
    /// root commit by `identity`. **Idempotent**: a scratch project that is already there is
    /// returned. `dir` is `^[a-z0-9][a-z0-9._-]{0,63}$` and does not end with `.git`. The project
    /// has no conversation: it stays with this run ([`add_scratch_for`](Self::add_scratch_for)).
    ///
    /// # Errors
    ///
    /// [`WorkspaceError::Invalid`] for a bad `dir` or identity; [`WorkspaceError::Conflict`] when
    /// a repository slot is already called `dir`; git and I/O failures.
    pub async fn add_scratch(&self, dir: &str, identity: &GitIdentity) -> WorkspaceResult<Slot> {
        self.add_scratch_for(dir, identity, None).await
    }

    /// [`add_scratch`](Self::add_scratch) for a run of `conversation`: the project remembers it, so
    /// that a later run of the same conversation takes the project over
    /// ([`adopt_scratch`](Self::adopt_scratch)) instead of finding nothing. A project that is
    /// already there without a conversation is given this one.
    ///
    /// # Errors
    ///
    /// As [`add_scratch`](Self::add_scratch).
    #[tracing::instrument(skip(self, identity), fields(run = %self.run))]
    pub async fn add_scratch_for(
        &self,
        dir: &str,
        identity: &GitIdentity,
        conversation: Option<&str>,
    ) -> WorkspaceResult<Slot> {
        validate_scratch_dir(dir)?;
        identity.validate()?;
        let inner = self.inner();
        let _run = inner.lock_path(&self.path).await?;
        let metas = inner.read_slot_metas(&self.run).await?;
        let legacy = inner.read_meta(&self.run).await?;
        let meta_path = inner.slot_meta_path(&self.run, dir);
        let known = metas.iter().find(|m| m.dir() == dir);
        let (mut meta, fresh) = match known {
            Some(SlotMeta::Repo(_) | SlotMeta::Reference(_)) => {
                return Err(WorkspaceError::Conflict(format!(
                    "a repository of this workspace is already called {dir}"
                )));
            }
            Some(SlotMeta::Scratch(m)) => {
                let mut meta = m.clone();
                if meta.conversation.is_none()
                    && let Some(conversation) = conversation
                {
                    meta.conversation = Some(conversation.to_owned());
                    inner.write_meta_at(&meta_path, &meta).await?;
                }
                (meta, false)
            }
            None => {
                if self
                    .taken_names(&metas, legacy.as_ref())
                    .await?
                    .contains(dir)
                {
                    return Err(WorkspaceError::Conflict(format!(
                        "{dir} is already in use in this workspace"
                    )));
                }
                let meta = ScratchMeta {
                    version: SLOT_META_VERSION,
                    run: self.run.clone(),
                    dir: dir.to_owned(),
                    seq: metas.iter().map(SlotMeta::seq).max().unwrap_or(0) + 1,
                    kind: "scratch".to_owned(),
                    published_to: None,
                    conversation: conversation.map(str::to_owned),
                    dir_gen: Some(new_generation()),
                };
                inner.write_meta_at(&meta_path, &meta).await?;
                (meta, true)
            }
        };
        let path = inner.slot_path(&self.run, dir);
        let scratch = Scratch::create(
            inner, &self.run, &path, &mut meta, &meta_path, fresh, identity,
        )
        .await?;
        self.forget_slots();
        Ok(Slot {
            dir: dir.to_owned(),
            path,
            seq: meta.seq,
            kind: SlotKind::Scratch(scratch),
        })
    }

    /// Take over the scratch projects that other runs' workspaces hold for `conversation`: each is
    /// **moved** (its directory renamed, its metadata rewritten for this run) into this workspace,
    /// so a conversation's tasks go on with the files the earlier tasks made. A project whose name
    /// this workspace already has stays where it is. Returns the names taken, in the order they
    /// were found.
    ///
    /// The two runs' locks are held, in the order of their paths, while a project moves; no other
    /// operation holds more than one run's lock, so two calls cannot wait for each other. A run
    /// whose metadata cannot be read is skipped. Idempotent: a second call finds nothing to take.
    ///
    /// # Errors
    ///
    /// I/O failures (what was moved before stays moved).
    #[tracing::instrument(skip(self), fields(run = %self.run))]
    pub async fn adopt_scratch(&self, conversation: &str) -> WorkspaceResult<Vec<String>> {
        let inner = self.inner();
        let mut taken = Vec::new();
        for run in self.ws.runs().await? {
            if run == self.run {
                continue;
            }
            // A look without the lock: most runs hold nothing of this conversation.
            let holds = match inner.read_slot_metas(&run).await {
                Ok(metas) => metas.iter().any(|m| {
                    matches!(m, SlotMeta::Scratch(s) if s.conversation.as_deref() == Some(conversation))
                }),
                Err(_) => false,
            };
            if holds {
                taken.extend(self.take_scratch_from(&run, conversation).await?);
            }
        }
        Ok(taken)
    }

    /// Move the scratch projects of `conversation` from the workspace of `from` into this one.
    async fn take_scratch_from(
        &self,
        from: &str,
        conversation: &str,
    ) -> WorkspaceResult<Vec<String>> {
        let inner = self.inner();
        let from_dir = inner.run_dir(from);
        let (first, second) = if from_dir < self.path {
            (&from_dir, &self.path)
        } else {
            (&self.path, &from_dir)
        };
        let _first = inner.lock_path(first).await?;
        let _second = inner.lock_path(second).await?;
        // Projects may move: neither run's list outlives this call, whatever it does.
        inner.forget_slots(from);
        self.forget_slots();
        let theirs = inner.read_slot_metas(from).await?;
        let mine = inner.read_slot_metas(&self.run).await?;
        let legacy = inner.read_meta(&self.run).await?;
        let mut names = self.taken_names(&mine, legacy.as_ref()).await?;
        let mut seq = mine.iter().map(SlotMeta::seq).max().unwrap_or(0);
        let mut moved = Vec::new();
        for meta in theirs {
            let SlotMeta::Scratch(m) = meta else {
                continue;
            };
            if m.conversation.as_deref() != Some(conversation) || names.contains(&m.dir) {
                continue;
            }
            let source = inner.slot_path(from, &m.dir);
            if !exists(&source.join(".git")).await? {
                continue;
            }
            seq += 1;
            // The project is a directory at a path of its own in this workspace, which no pod of
            // this run has mounted: another token than the one it had.
            let new_meta = ScratchMeta {
                run: self.run.clone(),
                seq,
                dir_gen: Some(new_generation()),
                ..m.clone()
            };
            let new_meta_path = inner.slot_meta_path(&self.run, &m.dir);
            inner.write_meta_at(&new_meta_path, &new_meta).await?;
            let renamed = async {
                tokio::fs::create_dir_all(&self.path).await?;
                tokio::fs::rename(&source, inner.slot_path(&self.run, &m.dir)).await
            }
            .await;
            if let Err(e) = renamed {
                remove_file_if_exists(&new_meta_path).await?;
                return Err(WorkspaceError::io("cannot move a scratch project", e));
            }
            remove_file_if_exists(&inner.slot_meta_path(from, &m.dir)).await?;
            names.insert(m.dir.clone());
            moved.push(m.dir);
        }
        if !moved.is_empty() {
            inner.forget_slots(from);
            self.forget_slots();
        }
        Ok(moved)
    }

    /// Take over the repository slot that another run of `conversation` holds for `loc`, if there
    /// is one: the worktree (its branch and the files it did not commit) and its directory in the
    /// mirror become this run's, at the slot name the earlier run gave it. Returns whether a slot
    /// was moved.
    ///
    /// The look is without any lock; the move is made under both runs' locks, in the order of
    /// their paths, and then the mirror's (the run-then-mirror order every other operation uses),
    /// so two runs cannot both move one slot. The store keeps one open run per conversation; the
    /// locks are what keeps a second off the slot, not another guard.
    async fn adopt_repository(
        &self,
        conversation: &str,
        loc: &RepoLocation,
    ) -> WorkspaceResult<bool> {
        let inner = self.inner();
        let wanted = loc.mirror_relative_in(&self.ws.scope)?;
        for run in self.ws.runs().await? {
            if run == self.run {
                continue;
            }
            // A look without the lock: most runs hold nothing of this conversation.
            let holds = match inner.read_slot_metas(&run).await {
                Ok(metas) => metas.iter().any(|m| {
                    matches!(m, SlotMeta::Repo(r)
                        if r.conversation.as_deref() == Some(conversation)
                            && same_repository(r, &wanted))
                }),
                Err(_) => false,
            };
            if holds
                && self
                    .take_repository_from(&run, conversation, &wanted)
                    .await?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Move the slot of `conversation` for the repository mirrored at `wanted` from `from`'s
    /// workspace into this one: the directory is moved with `git worktree move` (the worktree's
    /// `.git` and the mirror's `gitdir` are repointed together), its directory in the mirror is
    /// renamed to carry this run, and the metadata is rewritten for this run with a new
    /// generation. An adopted slot keeps the line of work it had and gets a branch of this run's
    /// own, as a `prepare_continuing` does: the commits go to the local branch and only `publish`
    /// (after the checks gate) moves the published one. Returns whether a slot was moved; a slot
    /// whose name this run already has, whose mirror directory cannot be told, or whose move fails
    /// stays where it is.
    async fn take_repository_from(
        &self,
        from: &str,
        conversation: &str,
        wanted: &Path,
    ) -> WorkspaceResult<bool> {
        let inner = self.inner();
        let from_dir = inner.run_dir(from);
        let (first, second) = if from_dir < self.path {
            (&from_dir, &self.path)
        } else {
            (&self.path, &from_dir)
        };
        let _first = inner.lock_path(first).await?;
        let _second = inner.lock_path(second).await?;
        // Slots may move: neither run's list outlives this call, whatever it does.
        inner.forget_slots(from);
        self.forget_slots();
        let theirs = inner.read_slot_metas(from).await?;
        let Some(meta) = theirs.iter().find_map(|m| match m {
            SlotMeta::Repo(r)
                if r.conversation.as_deref() == Some(conversation)
                    && same_repository(r, wanted) =>
            {
                Some(r)
            }
            _ => None,
        }) else {
            return Ok(false);
        };
        let dir = meta.dir.clone().unwrap_or_default();
        // A slot this run already has stays where it is (the earlier run keeps its own).
        let mine = inner.read_slot_metas(&self.run).await?;
        let legacy = inner.read_meta(&self.run).await?;
        let same = |m: &Meta| same_repository(m, wanted);
        if mine.iter().any(|m| m.dir() == dir)
            || legacy.as_ref().is_some_and(&same)
            || mine.iter().any(|m| match m {
                SlotMeta::Repo(r) | SlotMeta::Reference(r) => same(r),
                SlotMeta::Scratch(_) => false,
            })
        {
            return Ok(false);
        }
        let Some(admin) = meta.admin.as_deref().filter(|name| is_admin_name(name)) else {
            // Metadata from before the mirror directory was recorded: it cannot be moved reliably.
            return Ok(false);
        };
        let source = inner.slot_path(from, &dir);
        let target = inner.slot_path(&self.run, &dir);
        if !exists(&source.join(".git")).await? || exists(&target).await? {
            return Ok(false);
        }
        let repo = RepoRef::new(&meta.url, &meta.base_branch);
        let mirror = inner
            .root()
            .join(repo.locate()?.mirror_relative_in(&meta.mirror_scope()?)?);
        if !exists(&mirror.join("HEAD")).await? || !names_worktree(&mirror, admin, &source).await {
            return Ok(false);
        }
        let new_admin = admin_name(&self.run, &dir);
        if exists(&mirror.join("worktrees").join(&new_admin)).await? {
            return Ok(false);
        }
        let seq = mine.iter().map(SlotMeta::seq).max().unwrap_or(0) + 1;
        // The line of work the slot carries on: what a pull request is from. The run gets a
        // branch of its own for its commits, so a red-checked change never reaches that line
        // before `publish` (the checks gate) — as `prepare_continuing` does for a pushed branch.
        let published = meta
            .remote_branch
            .clone()
            .unwrap_or_else(|| meta.branch.clone());
        let local = inner.pick_branch(&mirror, &self.run).await?;
        let new_meta = Meta {
            run: self.run.clone(),
            dir: Some(dir.clone()),
            seq: Some(seq),
            conversation: Some(conversation.to_owned()),
            branch: local.clone(),
            remote_branch: Some(published),
            admin: Some(new_admin.clone()),
            admin_gen: Some(new_generation()),
            ..meta.clone()
        };
        {
            let _mirror = inner.lock_mirror(&mirror).await?;
            if let Some(parent) = target.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| WorkspaceError::io("cannot make the run's workspace", e))?;
            }
            let moved = inner
                .mirror_git(&mirror)
                .args(["worktree", "move"])
                .arg(&source)
                .arg(&target)
                .run_status()
                .await?;
            if !moved.success {
                // The worktree stays where it was; this run makes a slot of its own.
                tracing::warn!(run = %self.run, from = %from, dir = %dir, "cannot move a repository slot into this run's workspace");
                return Ok(false);
            }
            let admin_from = mirror.join("worktrees").join(admin);
            let admin_to = mirror.join("worktrees").join(&new_admin);
            let renamed = tokio::fs::rename(&admin_from, &admin_to).await;
            if let Err(e) = renamed {
                // Put the worktree back: a half-moved slot is worse than none.
                let _ = inner
                    .mirror_git(&mirror)
                    .args(["worktree", "move"])
                    .arg(&target)
                    .arg(&source)
                    .run_status()
                    .await;
                return Err(WorkspaceError::io(
                    "cannot move a slot's git directory in the mirror",
                    e,
                ));
            }
            let pointer = format!("gitdir: {}\n", admin_to.display());
            if let Err(e) = safe_fs::replace_file(&target.join(".git"), pointer.as_bytes()).await {
                let _ = tokio::fs::rename(&admin_to, &admin_from).await;
                let _ = inner
                    .mirror_git(&mirror)
                    .args(["worktree", "move"])
                    .arg(&target)
                    .arg(&source)
                    .run_status()
                    .await;
                return Err(WorkspaceError::io(
                    "cannot repoint a moved slot's .git file",
                    e,
                ));
            }
            // The run's own branch, from where the slot stands: a switch keeps the files the
            // earlier task did not commit, and the published line is moved only by `publish`
            // (after the checks gate), as for a continued branch.
            let switched = inner
                .git()
                .cwd(&target)
                .args(["switch", "--quiet", "-c", &local])
                .run_status()
                .await?;
            if !switched.success {
                let _ = tokio::fs::rename(&admin_to, &admin_from).await;
                let _ = safe_fs::replace_file(
                    &target.join(".git"),
                    format!("gitdir: {}\n", admin_from.display()).as_bytes(),
                )
                .await;
                let _ = inner
                    .mirror_git(&mirror)
                    .args(["worktree", "move"])
                    .arg(&target)
                    .arg(&source)
                    .run_status()
                    .await;
                return Err(WorkspaceError::Corrupt(format!(
                    "cannot check out branch {local} in the adopted slot: it stays with {from}"
                )));
            }
            inner
                .mirror_git(&mirror)
                .args(["config", &format!("branch.{local}.adam-run"), &self.run])
                .run()
                .await?;
        }
        // This run's record goes first, the earlier one second: a crash in between leaves a slot
        // this run lists, never an orphan that neither does.
        inner
            .write_meta_at(&inner.slot_meta_path(&self.run, &dir), &new_meta)
            .await?;
        remove_file_if_exists(&inner.slot_meta_path(from, &dir)).await?;
        inner.forget_slots(from);
        self.forget_slots();
        Ok(true)
    }

    /// Delete the whole workspace: every slot (a worktree with its uncommitted changes, a scratch
    /// project), the legacy worktree of the run, the metadata and the directory, under the
    /// mirrors' locks. **Idempotent.** The run's `agent/*` branches stay in their mirrors: they
    /// are the only copy of any unpushed commit.
    ///
    /// # Errors
    ///
    /// I/O or git failures.
    #[tracing::instrument(skip(self), fields(run = %self.run))]
    pub async fn remove(&self) -> WorkspaceResult<()> {
        self.remove_slots(false).await.map(drop)
    }

    /// [`remove`](Self::remove) except for the scratch projects that have a conversation
    /// ([`add_scratch_for`](Self::add_scratch_for)): the worktrees, the legacy worktree, the projects
    /// without one and their metadata go; those projects (their directories and metadata) and the
    /// workspace that holds them stay, for a later run of the conversation to take over
    /// ([`adopt_scratch`](Self::adopt_scratch)). Returns how many projects stay; with none, this is
    /// `remove`. Metadata that cannot be read is no reason to keep anything: the workspace is
    /// removed whole, as `remove` does. **Idempotent.**
    ///
    /// What a caller uses for a finished run whose scratch projects a later run of the same
    /// conversation should take over ([`adopt_scratch`](Self::adopt_scratch)). The coder's janitor
    /// does not: it keeps a workspace that holds unpushed work whole
    /// ([`remove_if_pushed`](Self::remove_if_pushed), ADR 0065 decision 7).
    ///
    /// # Errors
    ///
    /// I/O or git failures.
    #[tracing::instrument(skip(self), fields(run = %self.run))]
    pub async fn remove_keeping_scratch(&self) -> WorkspaceResult<usize> {
        self.remove_slots(true).await
    }

    async fn remove_slots(&self, keep_scratch: bool) -> WorkspaceResult<usize> {
        let inner = self.inner();
        let _run = inner.lock_path(&self.path).await?;
        // Whatever this call does, the list of slots it read before is not to be believed.
        self.forget_slots();
        let mut kept = 0;
        match inner.read_slot_metas(&self.run).await {
            Ok(metas) => {
                for meta in &metas {
                    match meta {
                        SlotMeta::Repo(m) | SlotMeta::Reference(m) => {
                            let dir = m.dir.clone().unwrap_or_default();
                            let path = inner.slot_path(&self.run, &dir);
                            match RepoRef::new(&m.url, &m.base_branch).locate() {
                                Ok(loc) => {
                                    let mirror = inner
                                        .root()
                                        .join(loc.mirror_relative_in(&m.mirror_scope()?)?);
                                    inner
                                        .remove_worktree_dir(
                                            &path,
                                            &mirror,
                                            &self.path,
                                            Some((&self.run, &dir)),
                                        )
                                        .await?;
                                }
                                Err(_) => remove_dir_if_exists(&path).await?,
                            }
                        }
                        // Only a project with a conversation can be taken over by a later run.
                        SlotMeta::Scratch(m) if keep_scratch && m.conversation.is_some() => {
                            kept += 1;
                            continue;
                        }
                        SlotMeta::Scratch(m) => {
                            remove_dir_if_exists(&inner.slot_path(&self.run, &m.dir)).await?;
                        }
                    }
                    remove_file_if_exists(&inner.slot_meta_path(&self.run, meta.dir())).await?;
                }
            }
            // Metadata that cannot be read is no reason to keep the files, and the run's directories
            // are found in the mirrors by their names, which carry the run.
            Err(WorkspaceError::Corrupt(why)) => {
                tracing::warn!(run = %self.run, %why, "removing a workspace whose metadata cannot be read");
                remove_dir_if_exists(&self.path).await?;
                inner.forget_run_admins(&self.run).await?;
            }
            Err(e) => return Err(e),
        }
        inner.remove_legacy(&self.run).await?;
        if kept > 0 {
            self.forget_slots();
            return Ok(kept);
        }
        remove_dir_if_exists(&inner.slot_meta_dir(&self.run)).await?;
        remove_dir_if_exists(&self.path).await?;
        // The run is over: its lock goes with it.
        let _ = tokio::fs::remove_file(crate::workspace::lock_file_of(&self.path)).await;
        inner.forget_lock(&self.path);
        self.forget_slots();
        Ok(0)
    }
}

/// Whether the repository a slot's metadata names is the one mirrored at `wanted`, a path that
/// holds the scope too (a slot's url, whatever its spelling and base branch; a slot of another
/// person's mirror, or of the shared one, is never the same).
fn same_repository(meta: &Meta, wanted: &Path) -> bool {
    RepoRef::new(&meta.url, "HEAD")
        .locate()
        .and_then(|loc| loc.mirror_relative_in(&meta.mirror_scope()?))
        .is_ok_and(|path| path.as_path() == wanted)
}

/// The slot of a worktree that was just made or found.
fn repository_slot(wt: Worktree, seq: u32) -> Slot {
    Slot {
        dir: wt.dir().to_owned(),
        path: wt.path().to_path_buf(),
        seq,
        kind: SlotKind::Repository(wt),
    }
}

/// `dir` is one plain component: the name of a direct child of a run's workspace.
fn is_slot_name(dir: &str) -> bool {
    let mut parts = Path::new(dir).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(name)), None) if name == std::ffi::OsStr::new(dir)
    )
}

/// The directory name of a new repository slot: the repository's name; if that is taken,
/// `<name>-<owner>`; if that is too, a number is added.
fn pick_slot_dir(name: &str, owner: &str, taken: &HashSet<String>) -> String {
    let base = slot_name(name);
    if !taken.contains(&base) {
        return base;
    }
    let with_owner = format!("{base}-{}", slot_name(owner));
    if !taken.contains(&with_owner) {
        return with_owner;
    }
    (2u32..)
        .map(|n| format!("{with_owner}-{n}"))
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or(with_owner)
}

/// `dir` is a name a scratch project may have: `^[a-z0-9][a-z0-9._-]{0,63}$`, not ending `.git`.
fn validate_scratch_dir(dir: &str) -> WorkspaceResult<()> {
    let ok = !dir.is_empty()
        && dir.len() <= MAX_SCRATCH_DIR
        && dir
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && dir
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
        && !dir.ends_with(".git");
    if ok {
        Ok(())
    } else {
        Err(WorkspaceError::Invalid(format!(
            "{dir:?} is not a name for a scratch project: lowercase letters, digits, `.`, `_` and \
             `-`, starting with a letter or a digit, at most {MAX_SCRATCH_DIR} characters, not \
             ending in .git"
        )))
    }
}

/// What is at `path`, without following a link; `None` when there is nothing.
async fn lstat_if_exists(path: &Path) -> WorkspaceResult<Option<std::fs::Metadata>> {
    match tokio::fs::symlink_metadata(path).await {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(WorkspaceError::io(
            format!("cannot stat {}", path.display()),
            e,
        )),
    }
}

impl Scratch {
    /// Make the project's repository if it is not there, open its directory and give it its root
    /// commit if it has none: what a crash in the middle leaves is finished by the next call.
    ///
    /// The project's directory is in the run's workspace, which the run's commands write: a link
    /// there (to another run's project, to a mirror) would have `create_dir_all` and `git init`
    /// make a repository where the link leads. So the directory and its `.git` are looked at
    /// without following a link first (`lstat`), and nothing is made through one. The directory
    /// is then opened as a plain directory and held ([`SlotDir`]).
    ///
    /// A project that `meta` already knew (`!fresh`) and whose repository is made again is another
    /// directory than the one a pod may have mounted: it gets a new generation, written before the
    /// directory is made so that a crash in between cannot leave the old token on the new directory.
    async fn create(
        inner: &Arc<Inner>,
        run: &str,
        path: &Path,
        meta: &mut ScratchMeta,
        meta_path: &Path,
        fresh: bool,
        author: &GitIdentity,
    ) -> WorkspaceResult<Self> {
        let dir = meta.dir.clone();
        let refuse = |what: &Path, is: &str| {
            WorkspaceError::Corrupt(format!(
                "{} is {is}, not a directory of its own: the scratch project {dir} cannot be used; remove the run first",
                what.display(),
            ))
        };
        match lstat_if_exists(path).await? {
            Some(found) if !found.is_dir() => return Err(refuse(path, "a link or a file")),
            _ => {}
        }
        let dot_git = path.join(".git");
        match lstat_if_exists(&dot_git).await? {
            Some(found) if !found.is_dir() => return Err(refuse(&dot_git, "a link or a file")),
            Some(_) => {}
            None => {
                if !fresh {
                    meta.dir_gen = Some(new_generation());
                    inner.write_meta_at(meta_path, meta).await?;
                }
                tokio::fs::create_dir_all(path)
                    .await
                    .map_err(|e| WorkspaceError::io("cannot create the scratch directory", e))?;
                // `--template=`: none of the system's sample hooks.
                inner
                    .git()
                    .args(["init", "--quiet", "--initial-branch=main", "--template="])
                    .arg(path)
                    .run()
                    .await?;
                // A link put there while the repository was being made: the repository is where
                // the link leads, and the project is not usable.
                if !safe_fs::is_plain_path(&inner.run_dir(run), path).await {
                    return Err(refuse(path, "a link"));
                }
            }
        }
        let Some(root) = open_scratch_root(path).await else {
            return Err(refuse(path, "a link or a file"));
        };
        let scratch = Self {
            ws: Arc::clone(inner),
            run: run.to_owned(),
            dir: dir.clone(),
            path: path.to_owned(),
            root,
            published_to: meta.published_to.clone(),
            conversation: meta.conversation.clone(),
            generation: meta.dir_gen.clone().filter(|token| is_generation(token)),
        };
        scratch.ensure_root_commit(author).await?;
        Ok(scratch)
    }

    async fn ensure_root_commit(&self, author: &GitIdentity) -> WorkspaceResult<()> {
        let has_commit = self
            .git()
            .args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
            .run_status()
            .await?
            .success;
        if !has_commit {
            self.git()
                .config("user.name", &author.name)
                .config("user.email", &author.email)
                .args([
                    "commit",
                    "--quiet",
                    "--allow-empty",
                    "-m",
                    "Start of the scratch project",
                ])
                .run()
                .await?;
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------ copy_into

/// A file [`copy_into`] did not copy, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collision {
    /// The file, relative to the scratch project's root.
    pub path: PathBuf,
    /// What is in the way.
    pub reason: String,
}

/// What [`copy_into`] did. **All or nothing**: when `collisions` is not empty, nothing was
/// copied.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CopyReport {
    /// The files written: new ones, and (with `overwrite`) the ones that differed. Relative to
    /// the scratch project's root, sorted.
    pub copied: Vec<PathBuf>,
    /// The files that were already there with the same content, left alone.
    pub unchanged: Vec<PathBuf>,
    /// The files that stopped the copy.
    pub collisions: Vec<Collision>,
}

/// What to do with one file.
enum Step {
    Copy(Source),
    Unchanged,
    /// There is a file or a link of another content: it is replaced when `overwrite` is on.
    Differs(String, Source),
    /// Never, whatever `overwrite` says.
    Refuse(String),
}

/// What the plan saw at the project's file, and what is written: a file is opened again for the
/// copy and must still be a regular file; a link is written as the plan read it.
enum Source {
    File,
    Link(PathBuf),
}

/// Copy the files of the scratch project `from` into the worktree `to`, under the directory `path`
/// of it (`.` or empty for its root): what turns a scratch project into the change a pull request
/// carries.
///
/// * Regular files are copied with their mode (the executable bit stays), each written next to its
///   place and renamed over it. A symbolic link is copied only if its target is relative and stays
///   inside the project; any other is a collision.
/// * A file that is already there with the same content is `unchanged`. One that differs is a
///   collision, unless `overwrite`, which replaces it. A directory, a symbolic link, or
///   anything behind a symbolic link of the repository is in the way whatever `overwrite` says.
/// * Nothing is written inside `.git`, and `path` may not name it.
/// * **All or nothing**: if any file collides, nothing is copied and the report lists every
///   collision. Files that are only `unchanged` do not stop it.
///
/// # Errors
///
/// [`WorkspaceError::Invalid`] for a `path` that is absolute, goes up with `..` or names `.git`;
/// a git failure listing the project's files; I/O errors while copying.
#[tracing::instrument(skip(from, to), fields(from = %from.dir, to = %to.path().display()))]
pub async fn copy_into(
    from: &Scratch,
    to: &Worktree,
    path: &str,
    overwrite: bool,
) -> WorkspaceResult<CopyReport> {
    if to.is_reference() {
        return Err(WorkspaceError::Invalid(format!(
            "{} is a reference: it is read and never changed, so nothing is copied into it",
            to.dir()
        )));
    }
    let base = destination_base(path)?;
    let files = from.files().await?;
    // Both directories as they are held: the plan and the writes are relative to them, whatever
    // happens to the names meanwhile.
    let (source, dest) = (Arc::clone(&from.root), Arc::clone(to.root()));
    tokio::task::spawn_blocking(move || copy_files(&source, &dest, &base, &files, overwrite))
        .await
        .map_err(|e| WorkspaceError::io("the copy task failed", io::Error::other(e)))?
}

/// The directory of the worktree the files go under, as a relative path (empty for the root).
fn destination_base(path: &str) -> WorkspaceResult<PathBuf> {
    let invalid = |why: &str| WorkspaceError::Invalid(format!("path {path:?} {why}"));
    let mut base = PathBuf::new();
    for component in Path::new(path.trim()).components() {
        match component {
            Component::Normal(name) if name.to_string_lossy().eq_ignore_ascii_case(".git") => {
                return Err(invalid("is inside .git"));
            }
            Component::Normal(name) => base.push(name),
            Component::CurDir => {}
            Component::ParentDir => return Err(invalid("goes up with `..`")),
            Component::RootDir | Component::Prefix(_) => {
                return Err(invalid("is absolute: give a directory of the repository"));
            }
        }
    }
    Ok(base)
}

/// Whether the relative link `target` of the file `rel` stays inside the project, by its text.
fn link_stays_inside(rel: &Path, target: &Path) -> bool {
    let mut at: Vec<&std::ffi::OsStr> =
        rel.parent().map(|p| p.iter().collect()).unwrap_or_default();
    for component in target.components() {
        match component {
            Component::Normal(name) => at.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                if at.pop().is_none() {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    !at.iter()
        .any(|name| name.to_string_lossy().eq_ignore_ascii_case(".git"))
}

/// Whether the project's file `rel` and the repository's file `name` of `dir` have the same bytes.
fn same_content(source: &SlotDir, rel: &Path, dir: &Dir, name: &OsStr) -> io::Result<bool> {
    use std::io::Read as _;
    let ((mut a, ma), (mut b, mb)) = (source.open_regular_below(rel)?, dir.open_regular(name)?);
    if ma.size() != mb.size() {
        return Ok(false);
    }
    let (mut x, mut y) = (Vec::new(), Vec::new());
    a.read_to_end(&mut x)?;
    b.read_to_end(&mut y)?;
    Ok(x == y)
}

/// What to do with `rel` (a file of the project `source`) in the worktree `dest` under `base`.
fn plan_one(source: &SlotDir, dest: &SlotDir, base: &Path, rel: &Path) -> io::Result<Step> {
    if rel.components().any(
        |c| matches!(c, Component::Normal(n) if n.to_string_lossy().eq_ignore_ascii_case(".git")),
    ) {
        return Ok(Step::Refuse("nothing is copied into .git".to_owned()));
    }
    let from_meta = source.lstat_below(rel)?;
    let name = rel
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a file with no name"))?;
    // Anything on the way that is a symbolic link or a file leads somewhere the copy must not.
    // `at` is the directory of the repository the file goes in; `None` once a directory on the
    // way is not there: what is below it is new.
    let mut at = Some(dest.try_clone()?);
    let mut shown = PathBuf::new();
    let parent = base.join(rel.parent().unwrap_or(Path::new("")));
    for component in parent.components() {
        let Component::Normal(part) = component else {
            continue;
        };
        shown.push(part);
        let Some(dir) = at.as_ref() else { break };
        match dir.lstat(part) {
            Ok(meta) if meta.is_symlink() => {
                return Ok(Step::Refuse(format!(
                    "the repository has a symbolic link at {}: nothing is written through it",
                    shown.display()
                )));
            }
            Ok(meta) if !meta.is_dir() => {
                return Ok(Step::Refuse(format!(
                    "the repository has a file at {}, where a directory is needed",
                    shown.display()
                )));
            }
            Ok(_) => {
                let next = dir.open_dir(part)?;
                at = Some(next);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => at = None,
            Err(e) => return Err(e),
        }
    }
    let existing = match &at {
        Some(dir) => match dir.lstat(name) {
            Ok(meta) => Some(meta),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        },
        None => None,
    };
    if from_meta.is_symlink() {
        let target = source.read_link_below(rel)?;
        if !link_stays_inside(rel, &target) {
            return Ok(Step::Refuse(format!(
                "the symbolic link points to {}, which is absolute or outside the project",
                target.display()
            )));
        }
        let (Some(meta), Some(dir)) = (existing, &at) else {
            return Ok(Step::Copy(Source::Link(target)));
        };
        return Ok(if meta.is_symlink() {
            if dir.read_link(name)? == target {
                Step::Unchanged
            } else {
                Step::Differs(
                    "the repository has a symbolic link here with another target".to_owned(),
                    Source::Link(target),
                )
            }
        } else if meta.is_dir() {
            Step::Refuse("the repository has a directory here".to_owned())
        } else {
            Step::Differs(
                "the repository has a file here".to_owned(),
                Source::Link(target),
            )
        });
    }
    if !from_meta.is_file() {
        return Ok(Step::Refuse("it is not a regular file".to_owned()));
    }
    let (Some(meta), Some(dir)) = (existing, &at) else {
        return Ok(Step::Copy(Source::File));
    };
    Ok(if meta.is_dir() {
        Step::Refuse("the repository has a directory here".to_owned())
    } else if meta.is_symlink() {
        Step::Refuse("the repository has a symbolic link here".to_owned())
    } else if !meta.is_file() {
        Step::Refuse("the repository has something here that is not a regular file".to_owned())
    } else if same_content(source, rel, dir, name)? {
        Step::Unchanged
    } else {
        Step::Differs(
            "the repository has a file here with other content".to_owned(),
            Source::File,
        )
    })
}

/// The error of a step of a copy. `Unsupported` is the platform's own answer (on Windows, a symbolic link
/// is not read), so it is a class of its own and not an internal error.
fn copy_error(what: &str, e: io::Error) -> WorkspaceError {
    if e.kind() == io::ErrorKind::Unsupported {
        WorkspaceError::Unsupported(format!("{what}: {e}"))
    } else {
        WorkspaceError::io(what.to_owned(), e)
    }
}

/// Give the copy the permission bits of the original: all of them, the executable bit with them.
#[cfg(unix)]
fn copy_permissions(to: &std::fs::File, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    to.set_permissions(std::fs::Permissions::from_mode(mode))
}

/// Give the copy what Windows has of the permission bits: the read-only attribute. The slot directory shows no
/// write bit for a read-only file, and no other bit means anything on Windows.
#[cfg(windows)]
fn copy_permissions(to: &std::fs::File, mode: u32) -> io::Result<()> {
    if mode & 0o222 != 0 {
        return Ok(());
    }
    let mut permissions = to.metadata()?.permissions();
    permissions.set_readonly(true);
    to.set_permissions(permissions)
}

fn copy_files(
    source: &SlotDir,
    dest: &SlotDir,
    base: &Path,
    files: &[PathBuf],
    overwrite: bool,
) -> WorkspaceResult<CopyReport> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut report = CopyReport::default();
    let mut to_write: Vec<(&PathBuf, Source)> = Vec::new();
    for rel in files {
        match plan_one(source, dest, base, rel)
            .map_err(|e| copy_error("cannot look at a file to copy", e))?
        {
            Step::Copy(how) => to_write.push((rel, how)),
            Step::Unchanged => report.unchanged.push(rel.clone()),
            Step::Differs(_, how) if overwrite => to_write.push((rel, how)),
            Step::Differs(reason, _) | Step::Refuse(reason) => report.collisions.push(Collision {
                path: rel.clone(),
                reason,
            }),
        }
    }
    if !report.collisions.is_empty() {
        return Ok(report);
    }
    safe_fs::race::checkpoint(source.path(), "copy-source");
    safe_fs::race::checkpoint(dest.path(), "copy-dest");
    for (rel, how) in to_write {
        let Some(name) = rel.file_name() else {
            continue;
        };
        let parent = base.join(rel.parent().unwrap_or(Path::new("")));
        // Made one directory at a time, relative to the worktree's directory: nothing on the way
        // may be a link (the plan said so, and a command may have made one since).
        let dir = dest.walk(&parent, true).map_err(|e| {
            copy_error(
                "cannot create a directory of the repository",
                match e {
                    WalkError::Io(e) => e,
                    other => io::Error::other(other.to_string()),
                },
            )
        })?;
        let tmp = OsString::from(format!(
            ".adam-copy-{}-{}.tmp",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let made = (|| -> io::Result<()> {
            match &how {
                Source::Link(target) => dir.symlink(target, &tmp)?,
                Source::File => {
                    // Opened without following a link, and it must still be a regular file.
                    let (mut from, meta) = source.open_regular_below(rel)?;
                    let mut to = dir.create_new(&tmp)?;
                    io::copy(&mut from, &mut to)?;
                    // The permission bits stay: the executable bit with them.
                    copy_permissions(&to, meta.permissions())?;
                }
            }
            dir.rename(&tmp, name)
        })();
        if let Err(e) = made {
            let _ = dir.unlink(&tmp);
            return Err(copy_error("cannot copy a file", e));
        }
        report.copied.push(rel.clone());
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_directory_is_the_name_then_the_name_and_the_owner_then_a_number() {
        let mut taken = HashSet::new();
        assert_eq!(pick_slot_dir("Lib", "acme", &taken), "lib");
        taken.insert("lib".to_owned());
        assert_eq!(pick_slot_dir("Lib", "Acme", &taken), "lib-acme");
        taken.insert("lib-acme".to_owned());
        assert_eq!(pick_slot_dir("lib", "acme", &taken), "lib-acme-2");
        taken.insert("lib-acme-2".to_owned());
        assert_eq!(pick_slot_dir("lib", "acme", &taken), "lib-acme-3");
    }

    #[test]
    fn a_scratch_name_is_a_plain_one() {
        for ok in ["scratch", "fib", "a", "x1.y_z-w", &"a".repeat(64)] {
            assert!(validate_scratch_dir(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "Fib",
            ".hidden",
            "-x",
            "_x",
            "a b",
            "a/b",
            "x.git",
            "..",
            &"a".repeat(65),
        ] {
            assert!(validate_scratch_dir(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_link_stays_inside_when_its_text_does() {
        let inside = |rel: &str, target: &str| link_stays_inside(Path::new(rel), Path::new(target));
        assert!(inside("a/link", "b.txt"));
        assert!(inside("a/link", "../b.txt"));
        assert!(inside("a/b/link", "../../c/d"));
        assert!(!inside("a/link", "../../b.txt"));
        assert!(!inside("link", "../x"));
        assert!(!inside("link", "/etc/passwd"));
        assert!(!inside("a/link", "../.git/config"));
    }

    #[test]
    fn a_destination_may_not_leave_the_repository_or_name_git() {
        assert_eq!(destination_base("").unwrap(), PathBuf::new());
        assert_eq!(destination_base(".").unwrap(), PathBuf::new());
        assert_eq!(
            destination_base("apps/fib").unwrap(),
            PathBuf::from("apps/fib")
        );
        assert_eq!(
            destination_base("./apps//fib/").unwrap(),
            PathBuf::from("apps/fib")
        );
        for bad in ["..", "a/../..", "/etc", ".git", "a/.GIT/b"] {
            assert!(destination_base(bad).is_err(), "{bad}");
        }
    }

    /// A tool call lists the slots on every call (`ToolEnv::slot_to_read`, and `sole_owner` a
    /// second time), and listing them reads every slot's metadata and opens its directory. The
    /// list is kept for the process and forgotten when this type changes it.
    #[tokio::test]
    async fn a_turn_that_lists_the_slots_ten_times_reads_their_metadata_once() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = crate::Workspaces::new(
            tmp.path().join("root"),
            Arc::new(crate::StaticToken::new("t")),
        );
        let run = ws.run("run-listed-1").unwrap();
        let me = GitIdentity::new("Adam", "adam@example.com");
        run.add_scratch("fib", &me).await.unwrap();

        let reads = ws.inner.slot_reads();
        for _ in 0..10 {
            assert_eq!(run.slots().await.unwrap().len(), 1);
        }
        assert_eq!(
            ws.inner.slot_reads() - reads,
            1,
            "ten calls read the metadata once"
        );

        // A project added through the workspace forgets the list: the next listing sees it.
        run.add_scratch("notes", &me).await.unwrap();
        let added = ws.inner.slot_reads();
        assert_eq!(run.slots().await.unwrap().len(), 2);
        assert_eq!(ws.inner.slot_reads() - added, 1, "and reads it again");

        // A project that records where it was published changes what a listing says.
        let fib = run.slot("fib").await.unwrap().unwrap();
        fib.scratch()
            .unwrap()
            .set_published_to("http://git.example/fib.git")
            .await
            .unwrap();
        assert_eq!(
            run.slot("fib")
                .await
                .unwrap()
                .unwrap()
                .scratch()
                .unwrap()
                .published_to(),
            Some("http://git.example/fib.git")
        );

        // A removed workspace forgets the list: nothing is listed afterwards.
        run.remove().await.unwrap();
        assert!(
            run.slots().await.unwrap().is_empty(),
            "a removed workspace lists nothing"
        );
    }
}
