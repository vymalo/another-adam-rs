//! What two copies of one L1 tell each other: [`Change`], [`Cursor`] and [`pull`] (ADR 0107, slice
//! M5).
//!
//! A person has several devices, and each keeps an L1 folder of its own. The copies of one scope
//! converge when each reads the other's [`changes`](crate::SiMemory::changes) and
//! [`apply`](crate::SiMemory::apply)s them, straight or through a copy in between:
//!
//! * Every copy has an [`Origin`]. It writes its own attempts and nobody else's, so two copies never
//!   edit one entry and there is nothing to merge by hand. What a run recalls is all of them
//!   together.
//! * A forget is a **tombstone**: it goes to every copy, also for a problem the forgetting copy never
//!   held, and what it covers is dropped at once. It keeps a digest, never the text.
//! * No rule reads a clock to decide who wins, so a device with a wrong clock loses nothing.
//!
//! **The scope never travels.** A change names no scope: who carries it knows whose memory it is from
//! the session it verified, and gives that scope to `apply`. A carrier that believed a scope the
//! other side sent would let one person write into another's memory.

use std::fmt;

use adam_core::{RunId, Timestamp};
use adam_error::{Classify as _, ErrorClass};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::{MemoryResult, Problem, Scope, SiMemory};

/// One copy of an L1, as the other copies know it: an id made by chance when the copy was, which
/// names no device and no person.
///
/// A folder keeps its own beside its problems. A folder that is copied by hand must not take that
/// file along: two copies with one origin overwrite each other's attempts elsewhere.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Origin(String);

impl Origin {
    /// A new one, unlike any other.
    #[must_use]
    pub(crate) fn random() -> Self {
        Self(RunId::new().to_string())
    }

    pub(crate) fn from_stored(id: &str) -> Self {
        Self(id.trim().to_owned())
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// How far a reader got in one copy's changes of one scope. Give it back to
/// [`changes`](crate::SiMemory::changes) to hear only what is new.
///
/// Another copy, or this one after it lost its folder, does not know it and tells everything again,
/// which is safe: applying a change twice changes nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub(crate) copy: Origin,
    pub(crate) seq: u64,
}

/// The digest of a forgotten root cause: what a tombstone keeps in place of the text.
///
/// It hides the text from who reads the file, not from who can guess it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Forgotten(String);

impl Forgotten {
    /// The digest of `root_cause`.
    #[must_use]
    pub fn of(root_cause: &str) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"adam-memory:forgotten\0");
        hash.update(root_cause.as_bytes());
        Self(
            hash.finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        )
    }

    /// The digest as text: 64 lower-case hexadecimal digits.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether it is a digest at all: one that came from elsewhere becomes a file name.
    pub(crate) fn is_digest(&self) -> bool {
        self.0.len() == 64
            && self
                .0
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }
}

/// One thing a copy tells another. A closed set: a new kind must fail to compile everywhere.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    /// What `origin` holds of one problem, whole. It replaces what the reader held from `origin`.
    Problem {
        /// The copy that wrote the attempts.
        origin: Origin,
        /// How many times the root cause had been forgotten when they were written.
        epoch: u64,
        /// Grows with each write of `origin` to this problem.
        version: u64,
        /// The attempts of `origin`, and no other copy's.
        problem: Problem,
    },
    /// A root cause was forgotten: every attempt written before is gone, from every copy.
    Forgotten {
        /// Which one.
        root_cause: Forgotten,
        /// How many times it has been forgotten, this time included.
        epoch: u64,
    },
}

/// What a copy answers to [`changes`](crate::SiMemory::changes).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    /// The changes, oldest first.
    pub changes: Vec<Change>,
    /// What to ask with next time, once all of them are applied.
    pub next: Cursor,
}

/// What a [`pull`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Pulled {
    /// What to pull with next time.
    pub next: Cursor,
    /// Changes that changed something.
    pub applied: usize,
    /// Changes the receiving copy did not take: a secret in the text, or no room. Another
    /// deployment's scrubber or limits can differ, and one such change must not stop the others. It
    /// comes again when its problem changes, or on a pull with no cursor.
    pub refused: usize,
}

/// Bring what `from` learned of `scope` since `since` to `to`. Pull both ways and the two agree.
///
/// Both copies are in this process. A carrier between two machines does the same with the changes in
/// a message, and each side then names the scope itself (see the module's note).
///
/// # Errors
///
/// A failure of either copy. Changes already applied stay, and pulling again from `since` is safe.
pub async fn pull(
    from: &dyn SiMemory,
    to: &dyn SiMemory,
    scope: &Scope,
    since: Option<&Cursor>,
) -> MemoryResult<Pulled> {
    let Changes { changes, next } = from.changes(scope, since).await?;
    let (mut applied, mut refused) = (0, 0);
    for change in changes {
        match to.apply(scope, change).await {
            Ok(true) => applied += 1,
            Ok(false) => {}
            Err(error) => match error.class() {
                ErrorClass::Invalid | ErrorClass::Rejected => refused += 1,
                _ => return Err(error),
            },
        }
    }
    Ok(Pulled {
        next,
        applied,
        refused,
    })
}

/// A number after `last` that also grows with the clock, so a copy that lost its latest writes (a
/// folder restored from a backup) does not use their numbers again.
pub(crate) fn next_after(last: u64, now: Timestamp) -> u64 {
    let micros = u64::try_from(now.as_microsecond()).unwrap_or(0);
    last.saturating_add(1).max(micros)
}
