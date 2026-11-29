//! What can be wrong with the configuration, all of it at once.
//!
//! No message here carries a value read from the file, a variable or a referenced file: a problem
//! names the key, the variable or the path, and what is wrong with it. That is what lets the
//! loader fail before logging exists (nothing is known to be secret yet) without redacting.

use std::fmt;
use std::path::PathBuf;

use adam_error::{Classify, ErrorClass};

use crate::Kind;

/// Why a `${file:...}` reference could not give a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RefFileReason {
    /// The path is not absolute.
    #[error("the path is not absolute")]
    NotAbsolute,
    /// It cannot be opened or read.
    #[error("it cannot be read")]
    Unreadable,
    /// It is larger than the bound.
    #[error("it is larger than the {} byte limit", crate::MAX_REF_FILE_BYTES)]
    TooLarge,
    /// It is not valid UTF-8.
    #[error("it is not valid UTF-8")]
    NotUtf8,
    /// It is empty once its trailing newlines are removed.
    #[error("it is empty")]
    Empty,
}

/// One thing wrong with the configuration.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Problem {
    /// `--config ""`.
    #[error("--config needs a path")]
    EmptyConfigPath,
    /// A configuration file that was asked for (`--config`, `ADAM_CONFIG`) does not exist.
    #[error("the configuration file {} does not exist", .0.display())]
    MissingFile(PathBuf),
    /// The file cannot be read.
    #[error("the configuration file {} cannot be read", .0.display())]
    UnreadableFile(PathBuf),
    /// The file is larger than the bound.
    #[error("the configuration file {} is larger than {limit} bytes", .path.display())]
    FileTooLarge {
        /// The file.
        path: PathBuf,
        /// The bound.
        limit: usize,
    },
    /// The extension is not `.yaml`, `.yml` or `.json`.
    #[error("the configuration file {} must end in .yaml, .yml or .json", .0.display())]
    BadExtension(PathBuf),
    /// The file is not valid UTF-8.
    #[error("the configuration file {} is not valid UTF-8", .0.display())]
    NotUtf8(PathBuf),
    /// The file is not valid YAML or JSON, or it exceeds a parser bound (aliases, depth, tags).
    #[error("the configuration file {} is not valid YAML or JSON, or exceeds a limit{}", .path.display(), at(.line))]
    Syntax {
        /// The file.
        path: PathBuf,
        /// The 1-based line, when the parser knows it.
        line: Option<usize>,
    },
    /// The document is not a mapping of keys.
    #[error("the configuration file {} must hold a mapping of keys", .0.display())]
    NotAMapping(PathBuf),
    /// A key the table does not have.
    #[error("unknown key `{key}`{}", hint(.closest))]
    UnknownKey {
        /// The dotted path as written.
        key: String,
        /// The closest known key.
        closest: Option<String>,
    },
    /// A key written twice (for example nested and as a dotted name).
    #[error("`{0}` is set twice in the file")]
    DuplicateKey(String),
    /// A value of the wrong kind.
    #[error("`{key}` must be {expected}, found {found}")]
    WrongKind {
        /// The key.
        key: String,
        /// What the table says it is.
        expected: Kind,
        /// What the file has.
        found: &'static str,
    },
    /// A value that is the right kind of text and not a valid value (after a reference).
    #[error("`{key}` must be {expected}")]
    BadValue {
        /// The key.
        key: String,
        /// What the table says it is.
        expected: Kind,
    },
    /// A list element that holds a comma, which the variable form cannot carry.
    #[error("`{0}` has a list element with a comma, which a list cannot carry")]
    ListElementComma(String),
    /// A `${` that is not a valid reference.
    #[error(
        "`{key}` has a malformed `${{` reference at byte {offset} (write `$${{` for a literal)"
    )]
    Malformed {
        /// The key.
        key: String,
        /// The byte offset in the value.
        offset: usize,
    },
    /// `${VAR}` names a variable that is not set, or is blank.
    #[error("`{key}` refers to ${{{name}}}, which is not set")]
    VarUnset {
        /// The key.
        key: String,
        /// The variable.
        name: String,
    },
    /// `${VAR:-default}` in a secret key.
    #[error("`{0}` is a secret: a reference there may not have a default")]
    DefaultInSecret(String),
    /// `${file:...}` that gave nothing.
    #[error("`{key}` refers to the file {}: {reason}", .path.display())]
    ReferenceFile {
        /// The key.
        key: String,
        /// The path in the reference.
        path: PathBuf,
        /// What went wrong.
        reason: RefFileReason,
    },
    /// A secret key written as a literal.
    #[error("`{0}` is a secret: write it as ${{VAR}} or ${{file:/path}}, never as a value")]
    LiteralSecret(String),
}

fn at(line: &Option<usize>) -> String {
    line.map_or_else(String::new, |l| format!(" (line {l})"))
}

fn hint(closest: &Option<String>) -> String {
    closest
        .as_deref()
        .map_or_else(String::new, |k| format!(", did you mean `{k}`?"))
}

impl Classify for Problem {
    fn class(&self) -> ErrorClass {
        // Every one is a mistake in the deployment's files or variables: a restart does not fix it.
        ErrorClass::Invalid
    }
}

/// Every problem found, in the order found. Never empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigErrors {
    problems: Vec<Problem>,
}

impl ConfigErrors {
    pub(crate) fn new(problems: Vec<Problem>) -> Self {
        debug_assert!(!problems.is_empty());
        Self { problems }
    }

    /// The problems, in the order found.
    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }
}

impl fmt::Display for ConfigErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid configuration:")?;
        for p in &self.problems {
            write!(f, "\n  - {p}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ConfigErrors {}

impl Classify for ConfigErrors {
    /// `Invalid`, which the binaries exit with 78 (`EX_CONFIG`).
    fn class(&self) -> ErrorClass {
        ErrorClass::Invalid
    }
}
