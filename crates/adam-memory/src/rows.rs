//! [`RowSiMemory`]: an L1 kept as the rows of a database the agent already owns.
//!
//! For an agent whose disk does not outlive it, such as one that several replicas serve or that is
//! stopped between two messages. The rules are the folder's own, [`Shelf`]'s: a database's adapter
//! brings [`ShelfRows`] alone, which reads and writes documents it does not look into.

use adam_core::Timestamp;
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::OnceCell;

use crate::folder::{StoredGone, StoredProblem};
use crate::shelf::{Done, Entry, Gone, Key, Shelf, Touched};
use crate::slug::digest;
use crate::validate::{prepare, prepare_observation};
use crate::{
    AttemptDraft, AttemptId, Change, Changes, Cursor, MemoryError, MemoryResult, Observation,
    Origin, Problem, Scope, Settings, SiMemory,
};

/// The name of a tombstone's row starts with it; every other row of a scope is a problem.
const GONE: &str = "gone:";
const PROBLEM: &str = "problem:";

/// One row of a scope: a name, unique in it, and a document.
#[derive(Clone, Debug, PartialEq)]
pub struct ShelfRow {
    /// Its name.
    pub name: String,
    /// What it holds. It is the memory's own, and a database does not look into it.
    pub doc: Value,
}

/// What an operation writes.
#[derive(Clone, Debug, PartialEq)]
pub enum RowWrite {
    /// Put the row, over the one of the same name.
    Put(ShelfRow),
    /// Remove the row of this name, if there is one.
    Remove(String),
}

/// What [`ShelfRows::change`] runs between its read and its writes. It does no I/O.
pub type RowWork<'a> = dyn FnMut(Vec<ShelfRow>) -> MemoryResult<Vec<RowWrite>> + Send + 'a;

/// The rows of an L1 in one database: what a database's adapter implements for [`RowSiMemory`].
///
/// `scope` is a key without a person's name in clear, and never empty.
#[async_trait]
pub trait ShelfRows: Send + Sync + 'static {
    /// Keep `candidate` as the id of this L1 unless it has one, and answer the one it has. Two
    /// processes that ask at once are told the same.
    async fn origin(&self, candidate: &str) -> MemoryResult<String>;

    /// Every row of `scope`, as of one moment.
    async fn read(&self, scope: &str) -> MemoryResult<Vec<ShelfRow>>;

    /// Give `work` every row of `scope` and store what it answers: all of it or, when `work` or the
    /// database fails, none. Two changes of one scope never overlap, whichever process makes them.
    async fn change(&self, scope: &str, work: &mut RowWork<'_>) -> MemoryResult<()>;

    /// One problem row of every scope that has any.
    async fn one_of_each(&self, starts_with: &str) -> MemoryResult<Vec<ShelfRow>>;
}

/// An L1 over the rows of `R`. Every process that opens the same rows shares one copy with one
/// [`Origin`], so replicas do not count as several devices.
pub struct RowSiMemory<R> {
    rows: R,
    settings: Settings,
    origin: OnceCell<Origin>,
}

impl<R: ShelfRows> RowSiMemory<R> {
    /// An L1 over `rows`, with `settings`' scrub and bounds. It opens nothing.
    #[must_use]
    pub fn new(rows: R, settings: Settings) -> Self {
        Self {
            rows,
            settings,
            origin: OnceCell::new(),
        }
    }

    async fn origin(&self) -> MemoryResult<&Origin> {
        self.origin
            .get_or_try_init(|| async {
                let id = self.rows.origin(Origin::random().as_str()).await?;
                Ok(Origin::from_stored(&id))
            })
            .await
    }

    async fn read<T>(
        &self,
        scope: &Scope,
        work: impl FnOnce(&Shelf) -> T + Send,
    ) -> MemoryResult<T> {
        scope.validate()?;
        let own = self.origin().await?;
        let rows = self.rows.read(&key_of(scope)).await?;
        Ok(work(&load(own, scope, rows)?.0))
    }

    /// Run `work` on the shelf of `scope`, and store what it touched before giving its answer.
    async fn on<T: Send>(
        &self,
        scope: &Scope,
        work: impl FnOnce(&mut Shelf) -> MemoryResult<Done<T>> + Send,
    ) -> MemoryResult<T> {
        scope.validate()?;
        let own = self.origin().await?;
        let mut work = Some(work);
        let mut answer = None;
        self.rows
            .change(&key_of(scope), &mut |rows| {
                let work = work
                    .take()
                    .ok_or_else(|| corrupt("the rows ran one change twice"))?;
                let (mut shelf, forgotten) = load(own, scope, rows)?;
                let done = work(&mut shelf)?;
                let mut writes: Vec<RowWrite> =
                    forgotten.into_iter().map(RowWrite::Remove).collect();
                for touched in &done.touched {
                    writes.push(write_of(&shelf, scope, touched)?);
                }
                answer = Some(done.answer);
                Ok(writes)
            })
            .await?;
        answer.ok_or_else(|| corrupt("the rows ran no change"))
    }
}

/// A scope's rows are filed under the digest of its key, which would name the person.
fn key_of(scope: &Scope) -> String {
    format!("{}-{}", scope.slug(), digest(&scope.key()))
}

fn corrupt(reason: impl Into<String>) -> MemoryError {
    MemoryError::Corrupt {
        path: "si_memory".to_owned(),
        reason: reason.into(),
    }
}

fn read_doc<T: DeserializeOwned>(row: ShelfRow) -> MemoryResult<T> {
    serde_json::from_value(row.doc).map_err(|error| corrupt(format!("{}: {error}", row.name)))
}

fn entry_name((root_cause, origin): &Key) -> String {
    format!(
        "{PROBLEM}{}:{}",
        digest(origin.as_str()),
        digest(root_cause)
    )
}

/// The shelf of `scope`, and the names of the problems it no longer holds because they were
/// forgotten. A row that is not the scope's own is refused, as a copied folder's file is.
fn load(own: &Origin, scope: &Scope, rows: Vec<ShelfRow>) -> MemoryResult<(Shelf, Vec<String>)> {
    let mut shelf = Shelf::new(own.clone());
    let (gone, problems): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|row| row.name.starts_with(GONE));
    for row in gone {
        let stored: StoredGone = read_doc(row)?;
        owned(&stored.scope, scope)?;
        let gone = Gone {
            epoch: stored.epoch,
            seq: stored.seq,
        };
        shelf.load_gone(stored.root_cause, gone);
    }
    let mut forgotten = Vec::new();
    for row in problems {
        let name = row.name.clone();
        let stored: StoredProblem = read_doc(row)?;
        owned(&stored.scope, scope)?;
        let origin = stored.origin.unwrap_or_else(|| own.clone());
        if entry_name(&(stored.problem.root_cause.clone(), origin.clone())) != name {
            return Err(corrupt(format!("{name}: the row holds another root cause")));
        }
        let entry = Entry {
            epoch: stored.epoch,
            version: stored.version,
            seq: stored.seq,
            problem: stored.problem,
        };
        if !shelf.load_entry(origin, entry) {
            forgotten.push(name);
        }
    }
    Ok((shelf, forgotten))
}

fn owned(stored: &Scope, scope: &Scope) -> MemoryResult<()> {
    if stored == scope {
        Ok(())
    } else {
        Err(corrupt("a row belongs to another scope"))
    }
}

fn write_of(shelf: &Shelf, scope: &Scope, touched: &Touched) -> MemoryResult<RowWrite> {
    let (name, doc) = match touched {
        Touched::Gone(root_cause) => (
            format!("{GONE}{}", root_cause.as_str()),
            shelf.gone(root_cause).map(|gone| {
                serde_json::to_value(StoredGone {
                    scope: scope.clone(),
                    root_cause: root_cause.clone(),
                    epoch: gone.epoch,
                    seq: gone.seq,
                })
            }),
        ),
        Touched::Entry(key) => (
            entry_name(key),
            shelf.entry(key).map(|entry| {
                serde_json::to_value(StoredProblem {
                    scope: scope.clone(),
                    origin: Some(key.1.clone()),
                    epoch: entry.epoch,
                    version: entry.version,
                    seq: entry.seq,
                    problem: entry.problem.clone(),
                })
            }),
        ),
    };
    match doc.transpose() {
        Ok(Some(doc)) => Ok(RowWrite::Put(ShelfRow { name, doc })),
        Ok(None) => Ok(RowWrite::Remove(name)),
        Err(error) => Err(corrupt(format!("{name}: {error}"))),
    }
}

#[async_trait]
impl<R: ShelfRows> SiMemory for RowSiMemory<R> {
    async fn record(&self, scope: &Scope, draft: AttemptDraft) -> MemoryResult<Problem> {
        let now = Timestamp::now();
        let prepared = prepare(scope, draft, &self.settings, now)?;
        let limits = &self.settings.limits;
        self.on(scope, |shelf| shelf.record(prepared, limits, now))
            .await
    }

    async fn observe(
        &self,
        scope: &Scope,
        attempt: &AttemptId,
        observation: Observation,
    ) -> MemoryResult<Problem> {
        let now = Timestamp::now();
        let observation = prepare_observation(scope, observation, &self.settings)?;
        let limits = &self.settings.limits;
        self.on(scope, |shelf| {
            shelf.observe(attempt, observation, limits, now)
        })
        .await
    }

    async fn recall(&self, scope: &Scope) -> MemoryResult<Vec<Problem>> {
        self.read(scope, |shelf| shelf.recall(&self.settings.limits))
            .await
    }

    async fn sweep(&self, scope: &Scope, before: Timestamp) -> MemoryResult<u64> {
        self.on(scope, |shelf| Ok(shelf.sweep(before))).await
    }

    async fn forget(&self, scope: &Scope, root_cause: &str) -> MemoryResult<bool> {
        let now = Timestamp::now();
        self.on(scope, |shelf| Ok(shelf.forget(root_cause, now)))
            .await
    }

    async fn scopes(&self) -> MemoryResult<Vec<Scope>> {
        let rows = self.rows.one_of_each(PROBLEM).await?;
        let mut scopes: Vec<Scope> = rows
            .into_iter()
            .filter_map(|row| read_doc::<StoredProblem>(row).ok())
            .map(|stored| stored.scope)
            .collect();
        scopes.sort();
        Ok(scopes)
    }

    async fn changes(&self, scope: &Scope, since: Option<&Cursor>) -> MemoryResult<Changes> {
        self.read(scope, |shelf| shelf.changes(since)).await
    }

    async fn apply(&self, scope: &Scope, change: Change) -> MemoryResult<bool> {
        let now = Timestamp::now();
        self.on(scope, |shelf| {
            shelf.apply(scope, change, &self.settings, now)
        })
        .await
    }
}
