//! [`Shelf`]: one scope of one L1 copy, and every rule about it. No I/O, so the in-process adapter
//! and the folder cannot drift: an adapter loads a shelf, calls it, and stores what it [`Touched`].

use std::collections::{BTreeMap, BTreeSet};

use adam_core::Timestamp;

use crate::copies::next_after;
use crate::validate::{Prepared, prepare_received};
use crate::{
    Attempt, AttemptId, Change, Changes, Cursor, Forgotten, Limits, MemoryError, MemoryResult,
    Observation, Origin, Problem, Scope, Settings,
};

/// The most a [`Change::epoch`](Change) may say: what a JSON number holds exactly. Nobody forgets one
/// thing so often, and one that said more would leave a later forget no number to use.
const MAX_EPOCH: u64 = 1 << 53;

/// One origin's attempts at one problem.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    /// How many times the root cause had been forgotten when it was written.
    pub epoch: u64,
    /// The origin's own count of its writes.
    pub version: u64,
    /// When this copy learned of it: its place in [`Shelf::changes`].
    pub seq: u64,
    pub problem: Problem,
}

/// A tombstone.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gone {
    pub epoch: u64,
    pub seq: u64,
}

/// The root cause, and who wrote the attempts.
pub(crate) type Key = (String, Origin);

/// What an operation changed, in the order to store it. A tombstone comes before the entries it
/// removes: a crash in between then leaves entries that the next load drops, never a forgotten one
/// that comes back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Touched {
    Gone(Forgotten),
    /// Written, or removed when the shelf holds it no more.
    Entry(Key),
}

/// An operation's answer, and what to store before giving it.
pub(crate) struct Done<T> {
    pub answer: T,
    pub touched: Vec<Touched>,
}

impl<T> Done<T> {
    fn unchanged(answer: T) -> Self {
        Self {
            answer,
            touched: Vec::new(),
        }
    }
}

/// One scope's problems and tombstones, of every origin this copy heard of.
///
/// Held throughout: an entry's epoch is its root cause's tombstone's (0 with none). An entry of an
/// older epoch was forgotten, and one of a newer epoch proves a forget this copy had not heard of.
/// An operation that answers an error changed nothing.
pub(crate) struct Shelf {
    own: Origin,
    entries: BTreeMap<Key, Entry>,
    gone: BTreeMap<Forgotten, Gone>,
}

impl Shelf {
    /// The empty shelf of the copy `own`.
    pub fn new(own: Origin) -> Self {
        Self {
            own,
            entries: BTreeMap::new(),
            gone: BTreeMap::new(),
        }
    }

    /// Put back what an adapter stored: the tombstones first.
    pub fn load_gone(&mut self, root_cause: Forgotten, gone: Gone) {
        self.gone.insert(root_cause, gone);
    }

    /// Put back a stored entry, unless it was forgotten: `false` then, and it is to be deleted.
    pub fn load_entry(&mut self, origin: Origin, entry: Entry) -> bool {
        if entry.epoch < self.epoch(&entry.problem.root_cause) {
            return false;
        }
        let key = (entry.problem.root_cause.clone(), origin);
        self.entries.insert(key, entry);
        true
    }

    pub fn own(&self) -> &Origin {
        &self.own
    }

    pub fn entry(&self, key: &Key) -> Option<&Entry> {
        self.entries.get(key)
    }

    pub fn gone(&self, root_cause: &Forgotten) -> Option<Gone> {
        self.gone.get(root_cause).copied()
    }

    pub fn holds_a_problem(&self) -> bool {
        !self.entries.is_empty()
    }

    pub fn record(
        &mut self,
        prepared: Prepared,
        limits: &Limits,
        now: Timestamp,
    ) -> MemoryResult<Done<Problem>> {
        let Prepared {
            root_cause,
            attempt,
        } = prepared;
        let known = self
            .of(&root_cause)
            .any(|(_, entry)| entry.problem.attempts.iter().any(|a| a.id == attempt.id));
        if known {
            // A retried write lands once: the first one is the record.
            return Ok(Done::unchanged(self.view(&root_cause, limits)));
        }
        let key = (root_cause, self.own.clone());
        if !self.entries.contains_key(&key) && self.count(&self.own) >= limits.problems_per_scope {
            return Err(MemoryError::ScopeFull {
                limit: limits.problems_per_scope,
            });
        }
        let (epoch, seq) = (self.epoch(&key.0), self.next_seq(now));
        let entry = self.entries.get(&key);
        let version = next_after(entry.map_or(0, |entry| entry.version), now);
        let mut problem = entry.map_or_else(
            || Problem::new(key.0.clone(), now),
            |entry| entry.problem.clone(),
        );
        problem.push(attempt, limits, now)?;
        self.entries.insert(
            key.clone(),
            Entry {
                epoch,
                version,
                seq,
                problem,
            },
        );
        Ok(Done {
            answer: self.view(&key.0, limits),
            touched: vec![Touched::Entry(key)],
        })
    }

    /// Stamp one of this copy's own attempts. Another copy's is for that copy to stamp.
    pub fn observe(
        &mut self,
        attempt: &AttemptId,
        observation: Observation,
        limits: &Limits,
        now: Timestamp,
    ) -> MemoryResult<Done<Problem>> {
        let seq = self.next_seq(now);
        let found = self
            .entries
            .iter_mut()
            .filter(|((_, origin), _)| *origin == self.own)
            .find_map(|(key, entry)| {
                let mut attempts = entry.problem.attempts.iter();
                let at = attempts.position(|stored| stored.id == *attempt)?;
                Some((key.clone(), entry, at))
            });
        let Some((key, entry, at)) = found else {
            return Err(MemoryError::AttemptNotFound(attempt.to_string()));
        };
        let stored = &mut entry.problem.attempts[at];
        if stored.observed.is_some() {
            return Ok(Done::unchanged(self.view(&key.0, limits)));
        }
        stored.observed = Some(observation);
        stored.observed_at = Some(now);
        entry.problem.updated = now;
        entry.version = next_after(entry.version, now);
        entry.seq = seq;
        Ok(Done {
            answer: self.view(&key.0, limits),
            touched: vec![Touched::Entry(key)],
        })
    }

    /// Every problem, the freshest first: the attempts of all origins together, within the bounds.
    pub fn recall(&self, limits: &Limits) -> Vec<Problem> {
        let causes: BTreeSet<&String> = self.entries.keys().map(|(cause, _)| cause).collect();
        let mut problems: Vec<Problem> = causes
            .into_iter()
            .map(|cause| self.view(cause, limits))
            .collect();
        crate::sort_newest_first(&mut problems);
        problems.truncate(limits.problems_per_scope);
        problems
    }

    /// Drop old attempts, whoever wrote them. A sweep is this copy's own housekeeping: it is no
    /// change to tell, and each copy sweeps itself.
    pub fn sweep(&mut self, before: Timestamp) -> Done<u64> {
        let mut done = Done::unchanged(0);
        self.entries.retain(|key, entry| {
            let attempts = &mut entry.problem.attempts;
            let held = attempts.len();
            attempts.retain(|attempt| attempt.recorded >= before);
            if attempts.len() < held {
                done.answer += (held - attempts.len()) as u64;
                done.touched.push(Touched::Entry(key.clone()));
            }
            !attempts.is_empty()
        });
        done
    }

    /// Forget `root_cause` here and, through the tombstone, in every copy that hears of it. A
    /// problem this copy does not hold may be in another, so its tombstone is left as well.
    pub fn forget(&mut self, root_cause: &str, now: Timestamp) -> Done<bool> {
        let held = self.of(root_cause).next().is_some();
        let epoch = self.epoch(root_cause);
        if !held && epoch > 0 {
            return Done::unchanged(false);
        }
        Done {
            answer: held,
            touched: self.bury(Forgotten::of(root_cause), epoch.saturating_add(1), now),
        }
    }

    /// What this copy learned after `since`, oldest first.
    pub fn changes(&self, since: Option<&Cursor>) -> Changes {
        let after = since
            .filter(|cursor| cursor.copy == self.own)
            .map_or(0, |cursor| cursor.seq);
        let entries = self.entries.iter().map(|((_, origin), entry)| {
            let change = Change::Problem {
                origin: origin.clone(),
                epoch: entry.epoch,
                version: entry.version,
                problem: entry.problem.clone(),
            };
            (entry.seq, change)
        });
        let gone = self.gone.iter().map(|(root_cause, gone)| {
            let change = Change::Forgotten {
                root_cause: root_cause.clone(),
                epoch: gone.epoch,
            };
            (gone.seq, change)
        });
        let mut told: Vec<(u64, Change)> = gone
            .chain(entries)
            .filter(|(seq, _)| *seq > after)
            .collect();
        told.sort_by_key(|(seq, _)| *seq);
        Changes {
            next: Cursor {
                copy: self.own.clone(),
                seq: told.last().map_or(after, |(seq, _)| *seq),
            },
            changes: told.into_iter().map(|(_, change)| change).collect(),
        }
    }

    /// Take a change another copy told, and say whether it changed anything.
    pub fn apply(
        &mut self,
        scope: &Scope,
        change: Change,
        settings: &Settings,
        now: Timestamp,
    ) -> MemoryResult<Done<bool>> {
        match change {
            Change::Forgotten { root_cause, epoch } => {
                if !root_cause.is_digest() {
                    return Err(bad("the forgotten root cause is not a digest"));
                }
                check_epoch(epoch)?;
                if epoch <= self.gone(&root_cause).map_or(0, |gone| gone.epoch) {
                    return Ok(Done::unchanged(false));
                }
                Ok(Done {
                    answer: true,
                    touched: self.bury(root_cause, epoch, now),
                })
            }
            Change::Problem {
                origin,
                epoch,
                version,
                problem,
            } => {
                check_epoch(epoch)?;
                // Only this copy writes its own attempts: whoever says them back is behind.
                if origin == self.own || epoch < self.epoch(&problem.root_cause) {
                    return Ok(Done::unchanged(false));
                }
                let key = (problem.root_cause.clone(), origin);
                let held = self.entries.get(&key);
                if held.is_some_and(|held| (held.epoch, held.version) >= (epoch, version)) {
                    return Ok(Done::unchanged(false));
                }
                let problem = prepare_received(scope, &key.1, problem, settings)?;
                if held.is_none() {
                    self.has_room(&key.1, &settings.limits)?;
                }
                let mut touched = Vec::new();
                if epoch > self.epoch(&key.0) {
                    touched = self.bury(Forgotten::of(&key.0), epoch, now);
                }
                let seq = self.next_seq(now);
                self.entries.insert(
                    key.clone(),
                    Entry {
                        epoch,
                        version,
                        seq,
                        problem,
                    },
                );
                touched.push(Touched::Entry(key));
                Ok(Done {
                    answer: true,
                    touched,
                })
            }
        }
    }

    /// Whether another problem of `origin` fits.
    fn has_room(&self, origin: &Origin, limits: &Limits) -> MemoryResult<()> {
        let held = self.count(origin);
        if held >= limits.problems_per_scope {
            return Err(MemoryError::ScopeFull {
                limit: limits.problems_per_scope,
            });
        }
        let others: BTreeSet<&Origin> = self
            .entries
            .keys()
            .map(|(_, origin)| origin)
            .filter(|origin| **origin != self.own)
            .collect();
        if held == 0 && others.len() >= limits.copies_per_scope {
            return Err(MemoryError::TooManyCopies {
                limit: limits.copies_per_scope,
            });
        }
        Ok(())
    }

    /// Set the tombstone of `root_cause` to `epoch` and drop every entry it covers.
    fn bury(&mut self, root_cause: Forgotten, epoch: u64, now: Timestamp) -> Vec<Touched> {
        let seq = self.next_seq(now);
        let mut touched = vec![Touched::Gone(root_cause.clone())];
        self.entries.retain(|key, entry| {
            let covered = entry.epoch < epoch && Forgotten::of(&key.0) == root_cause;
            if covered {
                touched.push(Touched::Entry(key.clone()));
            }
            !covered
        });
        self.gone.insert(root_cause, Gone { epoch, seq });
        touched
    }

    /// The entries of one root cause, by origin.
    fn of<'a>(&'a self, root_cause: &'a str) -> impl Iterator<Item = (&'a Key, &'a Entry)> {
        self.entries
            .iter()
            .filter(move |((cause, _), _)| cause == root_cause)
    }

    /// The problem as every origin's attempts tell it, oldest first, the newest of them when they
    /// are over the bound. The same entries give the same answer in every copy.
    fn view(&self, root_cause: &str, limits: &Limits) -> Problem {
        let mut attempts: BTreeMap<&AttemptId, &Attempt> = BTreeMap::new();
        let (mut created, mut updated) = (Timestamp::MAX, Timestamp::MIN);
        for (_, entry) in self.of(root_cause) {
            created = created.min(entry.problem.created);
            updated = updated.max(entry.problem.updated);
            for attempt in &entry.problem.attempts {
                // One id is one attempt, so two origins with it were one folder once. An outcome
                // is worth more than none.
                attempts
                    .entry(&attempt.id)
                    .and_modify(|held| {
                        if held.observed.is_none() {
                            *held = attempt;
                        }
                    })
                    .or_insert(attempt);
            }
        }
        let mut attempts: Vec<Attempt> = attempts.into_values().cloned().collect();
        // Stable, and an origin's attempts are in the order they were written only by time.
        attempts.sort_by(|a, b| (a.recorded, &a.id).cmp(&(b.recorded, &b.id)));
        let over = attempts.len().saturating_sub(limits.attempts_per_problem);
        attempts.drain(..over);
        Problem {
            root_cause: root_cause.to_owned(),
            attempts,
            created,
            updated,
        }
    }

    fn epoch(&self, root_cause: &str) -> u64 {
        if self.gone.is_empty() {
            return 0;
        }
        self.gone(&Forgotten::of(root_cause))
            .map_or(0, |gone| gone.epoch)
    }

    fn count(&self, origin: &Origin) -> usize {
        self.entries.keys().filter(|(_, by)| by == origin).count()
    }

    fn next_seq(&self, now: Timestamp) -> u64 {
        let entries = self.entries.values().map(|entry| entry.seq);
        let gone = self.gone.values().map(|gone| gone.seq);
        next_after(entries.chain(gone).max().unwrap_or(0), now)
    }
}

fn check_epoch(epoch: u64) -> MemoryResult<()> {
    if epoch > MAX_EPOCH {
        return Err(bad("the epoch is out of range"));
    }
    Ok(())
}

pub(crate) fn bad(reason: &'static str) -> MemoryError {
    MemoryError::BadChange { reason }
}
