//! [`FolderSiMemory`]: L1's only adapter, plain JSON files in a directory the deployment gives the
//! agent.

use adam_cell::Cell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use adam_core::Timestamp;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::slug::{digest, name};
use crate::validate::{prepare, prepare_observation};
use crate::{
    AttemptDraft, AttemptId, MemoryError, MemoryResult, Observation, Problem, Scope, Settings,
    SiMemory,
};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// A scope's file: the key it belongs to and the problem it holds.
///
/// The scope is written into every file so a folder that was copied, or a hash that collided, is
/// caught when it is read instead of serving another scope's problem.
#[derive(Debug, Serialize, Deserialize)]
struct StoredProblem {
    scope: Scope,
    problem: Problem,
}

/// L1's only adapter: one directory, one JSON file per problem, a subdirectory per scope.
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
    /// [`MemoryError::Backend`] when the directory or its lock file cannot be created;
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

impl Folder {
    fn scope_dir(&self, scope: &Scope) -> PathBuf {
        self.root
            .join(format!("{}-{}", scope.slug(), digest(&scope.key())))
    }

    fn problem_path(&self, scope: &Scope, root_cause: &str) -> PathBuf {
        self.scope_dir(scope)
            .join(format!("{}.json", name(root_cause, 40)))
    }

    fn read_stored(&self, path: &Path) -> MemoryResult<Option<StoredProblem>> {
        match fs::read_to_string(path) {
            Ok(text) => {
                serde_json::from_str(&text)
                    .map(Some)
                    .map_err(|error| MemoryError::Corrupt {
                        path: path.display().to_string(),
                        reason: error.to_string(),
                    })
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(MemoryError::backend(error)),
        }
    }

    /// Refuses a file whose stored scope is not the one asked for: a copied folder, or a hash that
    /// collided, must not have another scope's problem served, extended or re-stamped.
    fn owned(&self, stored: &StoredProblem, scope: &Scope, path: &Path) -> MemoryResult<()> {
        if stored.scope != *scope {
            return Err(MemoryError::Corrupt {
                path: path.display().to_string(),
                reason: "it belongs to another scope".to_owned(),
            });
        }
        Ok(())
    }

    fn write_stored(&self, path: &Path, stored: &StoredProblem) -> MemoryResult<()> {
        let Some(dir) = path.parent() else {
            return Err(MemoryError::backend(io::Error::other(
                "the problem path has no directory",
            )));
        };
        fs::create_dir_all(dir).map_err(MemoryError::backend)?;
        let bytes = serde_json::to_vec_pretty(stored).map_err(|error| MemoryError::Corrupt {
            path: path.display().to_string(),
            reason: error.to_string(),
        })?;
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

    /// Every problem in `scope`, with the file it came from.
    fn list_stored(&self, scope: &Scope) -> MemoryResult<Vec<(PathBuf, Problem)>> {
        let dir = self.scope_dir(scope);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(MemoryError::backend(error)),
        };
        let mut problems = Vec::new();
        for entry in entries {
            let entry = entry.map_err(MemoryError::backend)?;
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
                continue;
            }
            if let Some(stored) = self.read_stored(&path)? {
                self.owned(&stored, scope, &path)?;
                problems.push((path, stored.problem));
            }
        }
        Ok(problems)
    }

    /// How many problems the scope holds.
    fn count(&self, scope: &Scope) -> MemoryResult<usize> {
        let dir = self.scope_dir(scope);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(MemoryError::backend(error)),
        };
        let mut count = 0;
        for entry in entries {
            let entry = entry.map_err(MemoryError::backend)?;
            if entry
                .path()
                .extension()
                .and_then(|extension| extension.to_str())
                == Some("json")
            {
                count += 1;
            }
        }
        Ok(count)
    }
}

impl Folder {
    fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        scope.validate()?;
        let now = Timestamp::now();
        let prepared = prepare(scope, draft, &self.settings, now)?;
        self.gate.with(|_gate| {
            let path = self.problem_path(scope, &prepared.root_cause);
            let stored = self.read_stored(&path)?;
            if let Some(stored) = &stored {
                self.owned(stored, scope, &path)?;
                if stored.problem.root_cause != prepared.root_cause {
                    return Err(MemoryError::Corrupt {
                        path: path.display().to_string(),
                        reason: "the file holds another root cause".to_owned(),
                    });
                }
                if stored
                    .problem
                    .attempts
                    .iter()
                    .any(|attempt| attempt.id == prepared.attempt.id)
                {
                    return Ok(stored.problem.clone());
                }
            } else if self.count(scope)? >= self.settings.limits.problems_per_scope {
                return Err(MemoryError::ScopeFull {
                    limit: self.settings.limits.problems_per_scope,
                });
            }
            let mut problem = stored.map_or_else(
                || Problem::new(prepared.root_cause.clone(), now),
                |stored| stored.problem,
            );
            problem.push(prepared.attempt, &self.settings.limits, now)?;
            self.write_stored(
                &path,
                &StoredProblem {
                    scope: scope.clone(),
                    problem: problem.clone(),
                },
            )?;
            Ok(problem)
        })
    }

    /// Find the problem in `scope` that holds `attempt`, and stamp it.
    fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        scope.validate()?;
        let now = Timestamp::now();
        let observation = prepare_observation(scope, observation, &self.settings)?;
        self.gate.with(|_gate| {
            let Some((path, mut problem)) = self
                .list_stored(scope)?
                .into_iter()
                .find(|(_, problem)| problem.attempts.iter().any(|stored| stored.id == *attempt))
            else {
                return Err(MemoryError::AttemptNotFound(attempt.to_string()));
            };
            if let Some(stored) = problem
                .attempts
                .iter_mut()
                .find(|stored| stored.id == *attempt)
                .filter(|stored| stored.observed.is_none())
            {
                stored.observed = Some(observation);
                stored.observed_at = Some(now);
                problem.updated = now;
                self.write_stored(
                    &path,
                    &StoredProblem {
                        scope: scope.clone(),
                        problem: problem.clone(),
                    },
                )?;
            }
            Ok(problem)
        })
    }

    fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        scope.validate()?;
        self.gate.with(|_gate| {
            let mut problems: Vec<Problem> = self
                .list_stored(scope)?
                .into_iter()
                .map(|(_, problem)| problem)
                .collect();
            crate::sort_newest_first(&mut problems);
            Ok(problems)
        })
    }

    fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        scope.validate()?;
        self.gate.with(|_gate| {
            let mut removed = 0_u64;
            for (path, mut problem) in self.list_stored(scope)? {
                let kept = problem.attempts.len();
                problem
                    .attempts
                    .retain(|attempt| attempt.recorded >= before);
                let gone = kept - problem.attempts.len();
                if gone == 0 {
                    continue;
                }
                removed += gone as u64;
                if problem.attempts.is_empty() {
                    match fs::remove_file(&path) {
                        Ok(()) => {}
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                        Err(error) => return Err(MemoryError::backend(error)),
                    }
                } else {
                    self.write_stored(
                        &path,
                        &StoredProblem {
                            scope: scope.clone(),
                            problem,
                        },
                    )?;
                }
            }
            Ok(removed)
        })
    }
}

impl Folder {
    /// Delete the problem file of `root_cause`, when the file holds that problem of this scope.
    fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        scope.validate()?;
        self.gate.with(|_gate| {
            let path = self.problem_path(scope, root_cause);
            let Some(stored) = self.read_stored(&path)? else {
                return Ok(false);
            };
            self.owned(&stored, scope, &path)?;
            // The file name is the root cause cut short, so another root cause can share it.
            if stored.problem.root_cause != root_cause {
                return Ok(false);
            }
            match fs::remove_file(&path) {
                Ok(()) => Ok(true),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
                Err(error) => Err(MemoryError::backend(error)),
            }
        })
    }
}

impl Folder {
    /// The scope of every directory, as its first readable file names it. A directory that is not
    /// the scope's own (a copied one) is left out, as its problems are refused.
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
                    .find_map(|path| self.read_stored(&path).ok().flatten())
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
}
