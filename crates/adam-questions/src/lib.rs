//! The question set and its answer of the `questions/v1` A2A extension.
//!
//! The types, the checks of a set and of an answer with their closed error codes, the JSON Schema of the answers of
//! a set, and the test vectors, in one pure crate: serde and `adam-error` only, no I/O and no `tokio`, so it builds
//! for `wasm32-unknown-unknown`, iOS and Android. The contract is
//! <https://github.com/vymalo/another-adam-rs/blob/main/crates/adam-questions/README.md>, which follows
//! `docs/api/questions-v1.md` of the orchestrator's repository.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod answers;
mod check;
mod decimal;
mod error;
pub mod limits;
mod schema;
mod set;

pub use answers::{ANSWER_MEDIA_TYPE, Answer, Answers, Investigate};
pub use check::{FileLookup, validate_answers, validate_answers_with};
pub use error::{AnswerCode, AnswerError, SetCode, SetError};
pub use set::{
    Explore, ExploreMode, FileRef, Kind, Question, QuestionOption, QuestionSet, SET_MEDIA_TYPE,
    Spec,
};
