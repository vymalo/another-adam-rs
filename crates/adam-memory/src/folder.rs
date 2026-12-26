//! [`FolderSiMemory`]: L1 as plain JSON files in a directory the deployment gives the agent.

use adam_cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use adam_core::Timestamp;
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::shelf::{Done, Entry, Gone, Key, Shelf, Touched};
use crate::slug::{digest, name};
use crate::validate::{prepare, prepare_observation};
use crate::{
    AttemptDraft, AttemptId, Change, Changes, Cursor, Forgotten, MemoryError, MemoryResult,
    Observation, Origin, Problem, Scope, Settings, SiMemory,
};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// A problem's file: the key it belongs to, the attempts of one copy, and where they stand.
///
/// The scope is written into every file so a folder that was copied, or a hash that collided, is
/// caught when it is read instead of serving another scope's problem.
///
/// The stamps have defaults: a file from before the copies has none, and is this copy's first write.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct StoredProblem {
    pub scope: Scope,
    /// The copy that wrote the attempts, when it is another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    #[serde(default)]
    pub epoch: u64,
    #[serde(default = "first")]
    pub version: u64,
    #[serde(default = "first")]
    pub seq: u64,
    pub problem: Problem,
}

fn first() -> u64 {
    1
}

/// A tombstone's file, named after the digest it holds. It is no `.json`, so a build from before
/// the copies does not take it for a problem.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct StoredGone {
    pub scope: Scope,
    pub root_cause: Forgotten,
    pub epoch: u64,
    pub seq: u64,
}

/// What a scope's directory holds.
struct Loaded {
    shelf: Shelf,
    /// The problems' files that cannot be read, with why. The others are still served to an
    /// operation that needs no more.
    damaged: BTreeMap<PathBuf, MemoryError>,
}

impl Loaded {
    /// The shelf, when all of it could be read.
    fn whole(self) -> MemoryResult<Shelf> {
        match self.damaged.into_values().next() {
            Some(error) => Err(error),
            None => Ok(self.shelf),
        }
    }
}

/// L1's only adapter: one directory, one JSON file per problem and copy, a subdirectory per scope.
///
/// The file `<root>/.origin` holds this copy's [`Origin`]. A folder copied for another agent must
/// not take it along.
///
/// A write is a temp file and a rename, so a reader never sees half a problem; a `Mutex` serialises
/// the writers of one instance. The file work is blocking, so every call of the port runs it on a
/// blocking thread (`tokio::task::spawn_blocking`) and a call needs a Tokio runtime to run in
/// (ADR 0093 decision 1). The ADR's topology is one folder per worker (two workers with two
/// folders are two L1s), and **an agent is a single main process** (owner decision, 2026-12-03): `open`
/// takes an exclusive advisory lock on `<root>/.lock` and holds it until the memory is dropped, so a
/// second process opening the folder fails with [`MemoryError::Locked`] (class `Invalid`) instead
/// of racing at the rename, where a scope could exceed its limit. A subprocess of the main process
/// does not open the memory, so it is unaffected.
pub struct FolderSiMemory {
    inner: Arc<Folder>,
}

/// The folder itself, shared with the blocking threads that work on it.
struct Folder {
    root: PathBuf,
    origin: Origin,
    settings: Settings,
    gate: Cell<()>,
    /// Held for the life of the memory: the advisory lock of the directory, released on drop.
    _lock: fs::File,
}

impl FolderSiMemory {
    /// Open the store in `root`, creating the directory (and its parents) when it is missing.
    ///
    /// # Errors
    ///
    /// [`MemoryError::Backend`] when the directory, its lock file or its origin cannot be read or
    /// created;
    /// [`MemoryError::Locked`] when another process (or another memory of this one) holds the
    /// folder.
    pub fn open(root: impl Into<PathBuf>, settings: Settings) -> MemoryResult<Self> {
        let root = root.into();
        fs::create_dir_all(&root).map_err(MemoryError::backend)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join(".lock"))
            .map_err(MemoryError::backend)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                return Err(MemoryError::Locked {
                    path: root.display().to_string(),
                });
            }
            Err(fs::TryLockError::Error(error)) => return Err(MemoryError::backend(error)),
        }
        Ok(Self {
            inner: Arc::new(Folder {
                origin: origin_of(&root)?,
                root,
                settings,
                gate: Cell::new(()),
                _lock: lock,
            }),
        })
    }

    /// The directory it keeps its files in.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    /// The settings it was built with.
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.inner.settings
    }

    /// Run `work` on a blocking thread, so file I/O never holds an executor thread.
    async fn blocking<T, F>(&self, work: F) -> MemoryResult<T>
    where
        T: Send + 'static,
        F: FnOnce(&Folder) -> MemoryResult<T> + Send + 'static,
    {
        let folder = Arc::clone(&self.inner);
        tokio::task::spawn_blocking(move || work(&folder))
            .await
            .map_err(MemoryError::backend)?
    }
}

/// The origin of the folder, made on its first open. Called with the lock held.
fn origin_of(root: &Path) -> MemoryResult<Origin> {
    let path = root.join(".origin");
    match fs::read_to_string(&path) {
        Ok(id) if !id.trim().is_empty() => Ok(Origin::from_stored(&id)),
        Ok(_) => new_origin(&path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => new_origin(&path),
        Err(error) => Err(MemoryError::backend(error)),
    }
}

fn new_origin(path: &Path) -> MemoryResult<Origin> {
    let origin = Origin::random();
    write_whole(path, origin.as_str().as_bytes())?;
    Ok(origin)
}

/// Write a file so that no reader ever sees half of it: a temp file, then a rename.
fn write_whole(path: &Path, bytes: &[u8]) -> MemoryResult<()> {
    let Some(dir) = path.parent() else {
        return Err(MemoryError::backend(io::Error::other(
            "the path has no directory",
        )));
    };
    fs::create_dir_all(dir).map_err(MemoryError::backend)?;
    let temp = dir.join(format!(
        ".{}-{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&temp, bytes).map_err(MemoryError::backend)?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(MemoryError::backend(error));
    }
    Ok(())
}

fn remove(path: &Path) -> MemoryResult<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(MemoryError::backend(error)),
        _ => Ok(()),
    }
}

fn corrupt(path: &Path, reason: impl Into<String>) -> MemoryError {
    MemoryError::Corrupt {
        path: path.display().to_string(),
        reason: reason.into(),
    }
}

/// The file at `path`, `None` when it is not there.
fn read<T: DeserializeOwned>(path: &Path) -> MemoryResult<Option<T>> {
    match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|error| corrupt(path, error.to_string())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(MemoryError::backend(error)),
    }
}

/// Refuses a file whose stored scope is not the one asked for: a copied folder, or a hash that
/// collided, must not have another scope's problem served, extended or re-stamped.
fn owned(stored: &Scope, scope: &Scope, path: &Path) -> MemoryResult<()> {
    if stored == scope {
        Ok(())
    } else {
        Err(corrupt(path, "it belongs to another scope"))
    }
}

impl Folder {
    fn scope_dir(&self, scope: &Scope) -> PathBuf {
        self.root
            .join(format!("{}-{}", scope.slug(), digest(&scope.key())))
    }

    fn entry_path(&self, dir: &Path, (root_cause, origin): &Key) -> PathBuf {
        let stem = name(root_cause, 40);
        dir.join(if *origin == self.origin {
            format!("{stem}.json")
        } else {
            format!("{stem}.{}.json", digest(origin.as_str()))
        })
    }

    /// Everything the scope's directory holds. A file that was forgotten and outlived a crash is
    /// deleted here.
    fn load(&self, scope: &Scope) -> MemoryResult<Loaded> {
        let mut loaded = Loaded {
            shelf: Shelf::new(self.origin.clone()),
            damaged: BTreeMap::new(),
        };
        let dir = self.scope_dir(scope);
        let files = match fs::read_dir(&dir) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(loaded),
            Err(error) => return Err(MemoryError::backend(error)),
        };
        let (mut gone, mut problems) = (Vec::new(), Vec::new());
        for file in files {
            let path = file.map_err(MemoryError::backend)?.path();
            match path.extension().and_then(|extension| extension.to_str()) {
                Some("gone") => gone.push(path),
                Some("json") => problems.push(path),
                _ => {}
            }
        }
        for path in gone {
            // Never worked around: without it, what was forgotten could come back.
            if let Some(stored) = read::<StoredGone>(&path)? {
                owned(&stored.scope, scope, &path)?;
                let gone = Gone {
                    epoch: stored.epoch,
                    seq: stored.seq,
                };
                loaded.shelf.load_gone(stored.root_cause, gone);
            }
        }
        for path in problems {
            let (origin, entry) = match self.read_problem(scope, &dir, &path) {
                Ok(Some(read)) => read,
                Ok(None) => continue,
                Err(error @ MemoryError::Corrupt { .. }) => {
                    loaded.damaged.insert(path, error);
                    continue;
                }
                Err(error) => return Err(error),
            };
            if !loaded.shelf.load_entry(origin, entry) {
                remove(&path)?;
            }
        }
        Ok(loaded)
    }

    fn read_problem(
        &self,
        scope: &Scope,
        dir: &Path,
        path: &Path,
    ) -> MemoryResult<Option<(Origin, Entry)>> {
        let Some(stored) = read::<StoredProblem>(path)? else {
            return Ok(None);
        };
        owned(&stored.scope, scope, path)?;
        let key = (
            stored.problem.root_cause.clone(),
            stored.origin.unwrap_or_else(|| self.origin.clone()),
        );
        if self.entry_path(dir, &key) != path {
            return Err(corrupt(path, "the file holds another root cause"));
        }
        let entry = Entry {
            epoch: stored.epoch,
            version: stored.version,
            seq: stored.seq,
            problem: stored.problem,
        };
        Ok(Some((key.1, entry)))
    }

    /// Store what an operation changed, in its order, then give its answer. A damaged file is
    /// never written over: the operation then answers why.
    fn store<T>(&self, scope: &Scope, loaded: &Loaded, done: Done<T>) -> MemoryResult<T> {
        let dir = self.scope_dir(scope);
        let path_of = |touched: &Touched| match touched {
            Touched::Gone(root_cause) => dir.join(format!("{}.gone", root_cause.as_str())),
            Touched::Entry(key) => self.entry_path(&dir, key),
        };
        for touched in &done.touched {
            let path = path_of(touched);
            if let Some(MemoryError::Corrupt { reason, .. }) = loaded.damaged.get(&path) {
                return Err(corrupt(&path, reason.clone()));
            }
        }
        for touched in &done.touched {
            let path = path_of(touched);
            let bytes = match touched {
                Touched::Gone(root_cause) => loaded.shelf.gone(root_cause).map(|gone| {
                    serde_json::to_vec_pretty(&StoredGone {
                        scope: scope.clone(),
                        root_cause: root_cause.clone(),
                        epoch: gone.epoch,
                        seq: gone.seq,
                    })
                }),
                Touched::Entry(key) => loaded.shelf.entry(key).map(|entry| {
                    serde_json::to_vec_pretty(&StoredProblem {
                        scope: scope.clone(),
                        origin: Some(key.1.clone()).filter(|origin| origin != loaded.shelf.own()),
                        epoch: entry.epoch,
                        version: entry.version,
                        seq: entry.seq,
                        problem: entry.problem.clone(),
                    })
                }),
            };
            match bytes {
                Some(bytes) => {
                    let bytes = bytes.map_err(|error| corrupt(&path, error.to_string()))?;
                    write_whole(&path, &bytes)?;
                }
                None => remove(&path)?,
            }
        }
        Ok(done.answer)
    }
}

impl Folder {
    fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        let now = Timestamp::now();
        let prepared = prepare(scope, draft, &self.settings, now)?;
        self.gate.with(|_gate| {
            let mut loaded = self.load(scope)?;
            let done = loaded.shelf.record(prepared, &self.settings.limits, now)?;
            self.store(scope, &loaded, done)
        })
    }

    /// Find the problem in `scope` that holds `attempt`, and stamp it.
    fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        let now = Timestamp::now();
        let observation = prepare_observation(scope, observation, &self.settings)?;
        self.gate.with(|_gate| {
            let mut loaded = self.load(scope)?;
            let limits = &self.settings.limits;
            match loaded.shelf.observe(attempt, observation, limits, now) {
                Ok(done) => self.store(scope, &loaded, done),
                // The attempt may be in the file that cannot be read.
                Err(error) => Err(loaded.whole().err().unwrap_or(error)),
            }
        })
    }

    fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        scope.validate()?;
        self.gate
            .with(|_gate| Ok(self.load(scope)?.whole()?.recall(&self.settings.limits)))
    }

    fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        scope.validate()?;
        self.gate.with(|_gate| {
            let mut loaded = self.load(scope)?;
            let done = loaded.shelf.sweep(before);
            self.store(scope, &loaded, done)
        })
    }

    fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        scope.validate()?;
        self.gate.with(|_gate| {
            let mut loaded = self.load(scope)?;
            // Its text may be in a file that cannot be read, of any copy: then it is not forgotten.
            let stem = format!("{}.", name(root_cause, 40));
            let of_it = |path: &Path| {
                let file = path.file_name().and_then(|file| file.to_str());
                file.is_some_and(|file| file.starts_with(&stem))
            };
            let damaged = std::mem::take(&mut loaded.damaged).into_iter();
            if let Some((_, error)) = damaged.into_iter().find(|(path, _)| of_it(path)) {
                return Err(error);
            }
            let done = loaded.shelf.forget(root_cause, Timestamp::now());
            self.store(scope, &loaded, done)
        })
    }

    fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        scope.validate()?;
        self.gate
            .with(|_gate| Ok(self.load(scope)?.whole()?.changes(since)))
    }

    fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        scope.validate()?;
        self.gate.with(|_gate| {
            let mut loaded = self.load(scope)?;
            let now = Timestamp::now();
            let done = loaded.shelf.apply(scope, change, &self.settings, now)?;
            self.store(scope, &loaded, done)
        })
    }
}

impl Folder {
    /// The scope of every directory that holds a problem, as its first readable file names it. A
    /// directory that is not the scope's own (a copied one) is left out, as its problems are refused.
    fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        self.gate.with(|_gate| {
            let mut scopes = Vec::new();
            for entry in fs::read_dir(&self.root).map_err(MemoryError::backend)? {
                let dir = entry.map_err(MemoryError::backend)?.path();
                let Ok(files) = fs::read_dir(&dir) else {
                    continue;
                };
                let scope = files
                    .filter_map(|file| file.ok().map(|file| file.path()))
                    .filter(|path| path.extension().is_some_and(|kind| kind == "json"))
                    .find_map(|path| read::<StoredProblem>(&path).ok().flatten())
                    .map(|stored| stored.scope);
                if let Some(scope) = scope.filter(|scope| self.scope_dir(scope) == dir) {
                    scopes.push(scope);
                }
            }
            scopes.sort();
            Ok(scopes)
        })
    }
}

#[async_trait]
impl SiMemory for FolderSiMemory {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        let scope = scope.clone();
        self.blocking(move |folder| folder.record(&scope, draft))
            .await
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        let (scope, attempt) = (scope.clone(), attempt.clone());
        self.blocking(move |folder| folder.observe(&scope, &attempt, observation))
            .await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        let scope = scope.clone();
        self.blocking(move |folder| folder.recall(&scope)).await
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        let scope = scope.clone();
        self.blocking(move |folder| folder.sweep(&scope, before))
            .await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        let (scope, root_cause) = (scope.clone(), root_cause.to_owned());
        self.blocking(move |folder| folder.forget(&scope, &root_cause))
            .await
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        self.blocking(Folder::scopes).await
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        let (scope, since) = (scope.clone(), since.cloned());
        self.blocking(move |folder| folder.changes(&scope, since.as_ref()))
            .await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        let scope = scope.clone();
        self.blocking(move |folder| folder.apply(&scope, change))
            .await
    }
}
