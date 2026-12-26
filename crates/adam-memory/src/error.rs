//! What a write or a read can refuse, and what class each refusal carries.

use adam_error::{BoxError, Classify, ErrorClass};
use thiserror::Error;

/// A memory refusal. Callers decide from [`Classify::class`], never from the variant.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum MemoryError {
    /// A text still held the redaction marker after the scrub: a secret, or a marker a caller
    /// copied back. Nothing was stored.
    #[error("{field} still carries the redaction marker after scrubbing")]
    Redacted {
        /// The field that carried it.
        field: &'static str,
    },
    /// A text was longer than its byte bound. Nothing was stored. The length is after scrubbing, or
    /// as given for a key, which is never scrubbed.
    #[error("{field} is {bytes} bytes, over the bound of {limit}")]
    TooManyBytes {
        /// The field that was too long.
        field: &'static str,
        /// Its length after scrubbing, or as given for a key.
        bytes: usize,
        /// The bound.
        limit: usize,
    },
    /// A root cause was longer than its character bound after scrubbing. Nothing was stored.
    #[error("{field} is {chars} characters, over the bound of {limit}")]
    TooManyChars {
        /// The field that was too long.
        field: &'static str,
        /// Its length after scrubbing.
        chars: usize,
        /// The bound.
        limit: usize,
    },
    /// An agent-scoped text named a repository, a path, a URL, a host or an e-mail address. Nothing
    /// was stored.
    #[error("{field} names a {what} in an agent scope")]
    NamesAddress {
        /// The field that named it.
        field: &'static str,
        /// What it named.
        what: &'static str,
    },
    /// A scope component was empty.
    #[error("the scope names an empty {field}")]
    EmptyScope {
        /// The component.
        field: &'static str,
    },
    /// A text a write needs was empty.
    #[error("{field} is empty")]
    EmptyField {
        /// The field.
        field: &'static str,
    },
    /// The scope already held as many problems as it may.
    #[error("the scope holds {limit} problems already")]
    ScopeFull {
        /// The bound.
        limit: usize,
    },
    /// The problem already held as many attempts as it may.
    #[error("the problem holds {limit} attempts already")]
    ProblemFull {
        /// The bound.
        limit: usize,
    },
    /// The audience already held as many lessons as it may.
    #[error("the audience holds {limit} lessons already")]
    AudienceFull {
        /// The bound.
        limit: usize,
    },
    /// The scope already held as many evidence records as it may.
    #[error("the scope holds {limit} evidence records already")]
    EvidenceFull {
        /// The bound.
        limit: usize,
    },
    /// An evidence record carried more last outcomes than it may.
    #[error("an evidence record carries {outcomes} last outcomes, over the bound of {limit}")]
    TooManyOutcomes {
        /// How many it carried.
        outcomes: usize,
        /// The bound.
        limit: usize,
    },
    /// An evidence record's counts or times contradict each other (for example more distinct runs
    /// than observations, or a last observation before the first).
    #[error("inconsistent evidence: {reason}")]
    InconsistentEvidence {
        /// What contradicts what.
        reason: &'static str,
    },
    /// No lesson with this root cause is in the audience.
    #[error("no lesson {0:?} for this audience")]
    LessonNotFound(String),
    /// An attempt or a lesson carried more anchors than it may.
    #[error("an entry carries {anchors} anchors, over the bound of {limit}")]
    TooManyAnchors {
        /// How many it carried.
        anchors: usize,
        /// The bound.
        limit: usize,
    },
    /// A lesson carried more L1 sources than it may.
    #[error("a lesson carries {sources} sources, over the bound of {limit}")]
    TooManySources {
        /// How many it carried.
        sources: usize,
        /// The bound.
        limit: usize,
    },
    /// No problem with this root cause is in the scope.
    #[error("no problem {0:?} in this scope")]
    ProblemNotFound(String),
    /// No problem in the scope holds an attempt with this id.
    #[error("no problem in this scope holds the attempt {0}")]
    AttemptNotFound(String),
    /// The run has no verified person, and this memory is kept per person: it reads and writes
    /// nothing.
    #[error("this run has no verified person, so it has no memory")]
    NoPerson,
    /// The run works in a chat, or a project, that keeps no memory for it.
    #[error("this chat has no memory")]
    NoMemoryHere,
    /// The run may recall and not record: the person switched learning off, or what it learned would be
    /// read by people who may not read its chat.
    #[error("this chat may read the memory and adds nothing to it")]
    ReadOnly,
    /// The place does not exist, or the reader is not in it: the two are never told apart.
    #[error("no such place for this reader")]
    PlaceNotFound,
    /// The reader sees the entry and may not delete it.
    #[error("this reader may not delete the entry")]
    ForgetDenied,
    /// The scope already kept the attempts of as many other copies as it may.
    #[error("the scope keeps the attempts of {limit} other copies already")]
    TooManyCopies {
        /// The bound.
        limit: usize,
    },
    /// Another copy told a change that no copy makes. Nothing was stored.
    #[error("not a change of another copy: {reason}")]
    BadChange {
        /// What is wrong with it.
        reason: &'static str,
    },
    /// A cursor this catalog did not make.
    #[error("the cursor is not one of this catalog's")]
    BadCursor,
    /// A call named more agents than one may.
    #[error("{agents} agents named, over the {limit} one call may name")]
    TooManyAgents {
        /// How many it named.
        agents: usize,
        /// The bound.
        limit: usize,
    },
    /// A file in the memory folder does not parse, or belongs to another scope.
    #[error("corrupt memory file {path}: {reason}")]
    Corrupt {
        /// The file.
        path: String,
        /// What is wrong with it.
        reason: String,
    },
    /// The folder is already open by another process. An agent is a single main process (it may
    /// have subprocesses, never a second main process), so a folder memory is held by one process
    /// at a time. Nothing was opened.
    #[error(
        "the memory folder {path} is already open by another process: an agent is a single \
         process (subprocesses are fine, a second main process is not), so one folder memory \
         belongs to one process; give each process its own folder"
    )]
    Locked {
        /// The folder.
        path: String,
    },
    /// The folder could not be read or written. An adapter chooses the class; a local file system
    /// failure is transient at run time (ADR 0081 decision 12).
    #[error("memory storage failed")]
    Backend {
        /// The file system's own error.
        #[source]
        source: BoxError,
    },
}

impl MemoryError {
    /// A storage failure.
    /// A storage failure, for an adapter: the class is the backend's own, and a run treats it as
    /// transient (ADR 0081 decision 12).
    pub fn backend(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Backend {
            source: Box::new(error),
        }
    }
}

impl Classify for MemoryError {
    fn class(&self) -> ErrorClass {
        match self {
            Self::Redacted { .. }
            | Self::TooManyBytes { .. }
            | Self::TooManyChars { .. }
            | Self::NamesAddress { .. }
            | Self::EmptyScope { .. }
            | Self::EmptyField { .. }
            | Self::TooManyAnchors { .. }
            | Self::TooManySources { .. }
            | Self::TooManyOutcomes { .. }
            | Self::InconsistentEvidence { .. }
            | Self::BadCursor
            | Self::TooManyAgents { .. }
            | Self::BadChange { .. }
            | Self::Locked { .. } => ErrorClass::Invalid,
            Self::ScopeFull { .. }
            | Self::ProblemFull { .. }
            | Self::AudienceFull { .. }
            | Self::EvidenceFull { .. }
            | Self::TooManyCopies { .. }
            | Self::ForgetDenied
            | Self::NoPerson
            | Self::NoMemoryHere
            | Self::ReadOnly => ErrorClass::Rejected,
            Self::ProblemNotFound(_)
            | Self::AttemptNotFound(..)
            | Self::LessonNotFound(_)
            | Self::PlaceNotFound => ErrorClass::NotFound,
            Self::Corrupt { .. } => ErrorClass::Corrupt,
            Self::Backend { .. } => ErrorClass::Transient,
        }
    }
}

/// A result from a memory adapter.
pub type MemoryResult<T> = Result<T, MemoryError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_class_table_is_exhaustive() {
        // Every variant, matched here: a new variant forces a class decision.
        let cases: Vec<(MemoryError, ErrorClass)> = vec![
            (
                MemoryError::Redacted { field: "remedy" },
                ErrorClass::Invalid,
            ),
            (
                MemoryError::TooManyBytes {
                    field: "remedy",
                    bytes: 2,
                    limit: 1,
                },
                ErrorClass::Invalid,
            ),
            (
                MemoryError::TooManyChars {
                    field: "root cause",
                    chars: 2,
                    limit: 1,
                },
                ErrorClass::Invalid,
            ),
            (
                MemoryError::NamesAddress {
                    field: "remedy",
                    what: "path",
                },
                ErrorClass::Invalid,
            ),
            (
                MemoryError::EmptyScope { field: "caller" },
                ErrorClass::Invalid,
            ),
            (
                MemoryError::EmptyField {
                    field: "root cause",
                },
                ErrorClass::Invalid,
            ),
            (MemoryError::ScopeFull { limit: 1 }, ErrorClass::Rejected),
            (MemoryError::ProblemFull { limit: 1 }, ErrorClass::Rejected),
            (MemoryError::AudienceFull { limit: 1 }, ErrorClass::Rejected),
            (MemoryError::EvidenceFull { limit: 1 }, ErrorClass::Rejected),
            (
                MemoryError::TooManyOutcomes {
                    outcomes: 2,
                    limit: 1,
                },
                ErrorClass::Invalid,
            ),
            (
                MemoryError::InconsistentEvidence { reason: "r" },
                ErrorClass::Invalid,
            ),
            (
                MemoryError::TooManyAnchors {
                    anchors: 2,
                    limit: 1,
                },
                ErrorClass::Invalid,
            ),
            (
                MemoryError::TooManySources {
                    sources: 2,
                    limit: 1,
                },
                ErrorClass::Invalid,
            ),
            (
                MemoryError::ProblemNotFound("p".to_owned()),
                ErrorClass::NotFound,
            ),
            (
                MemoryError::AttemptNotFound("a".to_owned()),
                ErrorClass::NotFound,
            ),
            (
                MemoryError::LessonNotFound("l".to_owned()),
                ErrorClass::NotFound,
            ),
            (MemoryError::PlaceNotFound, ErrorClass::NotFound),
            (MemoryError::NoPerson, ErrorClass::Rejected),
            (MemoryError::NoMemoryHere, ErrorClass::Rejected),
            (MemoryError::ReadOnly, ErrorClass::Rejected),
            (MemoryError::ForgetDenied, ErrorClass::Rejected),
            (MemoryError::BadCursor, ErrorClass::Invalid),
            (
                MemoryError::TooManyAgents {
                    agents: 2,
                    limit: 1,
                },
                ErrorClass::Invalid,
            ),
            (MemoryError::BadChange { reason: "r" }, ErrorClass::Invalid),
            (
                MemoryError::TooManyCopies { limit: 1 },
                ErrorClass::Rejected,
            ),
            (
                MemoryError::Corrupt {
                    path: "p".to_owned(),
                    reason: "r".to_owned(),
                },
                ErrorClass::Corrupt,
            ),
            (
                MemoryError::backend(std::io::Error::other("disk")),
                ErrorClass::Transient,
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(error.class(), expected, "{error}");
        }
    }

    #[test]
    fn the_marker_is_the_one_the_framework_uses() {
        assert_eq!(
            crate::REDACTION_MARKER,
            "[redacted: secret removed, do not reuse]"
        );
    }
}
