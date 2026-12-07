//! The checks of an answer against its set (section 7 of the contract).

use std::collections::HashSet;

use crate::answers::{Answer, Answers, Investigate};
use crate::decimal::{Decimal, is_day, media_type_matches};
use crate::error::{AnswerCode, AnswerError};
use crate::limits::*;
use crate::set::{ExploreMode, Question, QuestionSet, Spec};

/// What the thread knows of a file id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileLookup {
    /// A file of another thread, or of no file.
    NotInThread,
    /// A file of this thread whose media type the caller does not give: the `mediaTypes` check is skipped.
    InThread,
    /// A file of this thread, with its media type.
    InThreadAs(String),
}

/// Checks an answer against its set. `thread_files` says whether a file id is a file of the thread.
///
/// The answer holds file ids only, so this cannot see a file's media type: `wrong_type` needs
/// [`validate_answers_with`]. The set is taken as already checked with [`QuestionSet::validate`].
pub fn validate_answers(
    set: &QuestionSet,
    answers: &Answers,
    thread_files: impl Fn(&str) -> bool,
) -> Result<(), AnswerError> {
    validate_answers_with(set, answers, |id| {
        if thread_files(id) {
            FileLookup::InThread
        } else {
            FileLookup::NotInThread
        }
    })
}

/// [`validate_answers`] with the media type of each file, so that `wrong_type` is checked too.
pub fn validate_answers_with(
    set: &QuestionSet,
    answers: &Answers,
    lookup: impl Fn(&str) -> FileLookup,
) -> Result<(), AnswerError> {
    let err = |code, q: Option<&str>, detail: &str| Err(AnswerError::new(code, q, detail));
    if answers.ask_id != set.ask_id {
        return err(
            AnswerCode::NotPending,
            None,
            "this is not the set the thread waits on",
        );
    }
    if serde_json::to_vec(answers).map_or(true, |j| j.len() > MAX_ANSWER_BYTES) {
        return err(AnswerCode::TooLarge, None, "the answer is over 16 KiB");
    }
    if let Some(name) = answers.unknown.keys().next() {
        return Err(AnswerError::new(
            AnswerCode::NotOffered,
            None,
            format!("`{name}` is not a member of an answer"),
        ));
    }
    if answers.skipped == Some(true) {
        if answers.investigate.is_some() || !answers.answers.is_empty() {
            return err(
                AnswerCode::NotOffered,
                None,
                "Not now has no `investigate` and no `answers`",
            );
        }
        return Ok(());
    }
    let draft = match &answers.investigate {
        Some(inv) => {
            check_investigate(set, inv)?;
            true
        }
        None => false,
    };
    let mut seen = HashSet::new();
    for entry in &answers.answers {
        let Some(q) = set.question(&entry.id) else {
            return Err(AnswerError::new(
                AnswerCode::UnknownQuestion,
                Some(&entry.id),
                "the set holds no question with this id",
            ));
        };
        if !seen.insert(entry.id.as_str()) {
            return err(
                AnswerCode::UnknownQuestion,
                Some(&entry.id),
                "this question has two entries",
            );
        }
        check_entry(q, entry, &lookup)?;
    }
    if !draft
        && let Some(q) = set
            .questions
            .iter()
            .find(|q| q.required && !seen.contains(q.id.as_str()))
    {
        return err(
            AnswerCode::MissingRequired,
            Some(&q.id),
            "this question needs an answer",
        );
    }
    Ok(())
}

fn check_investigate(set: &QuestionSet, inv: &Investigate) -> Result<(), AnswerError> {
    let Some(q) = set.question(&inv.question) else {
        return Err(AnswerError::new(
            AnswerCode::UnknownQuestion,
            Some(&inv.question),
            "the set holds no question with this id",
        ));
    };
    let digs = q.options().iter().any(|o| {
        o.id == inv.option
            && o.explore
                .as_ref()
                .is_some_and(|e| e.mode == ExploreMode::Investigate)
    });
    if digs {
        Ok(())
    } else {
        Err(AnswerError::new(
            AnswerCode::NotOffered,
            Some(&q.id),
            "this option has no investigate helper",
        ))
    }
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

fn check_entry(
    q: &Question,
    e: &Answer,
    lookup: &impl Fn(&str) -> FileLookup,
) -> Result<(), AnswerError> {
    let id = Some(q.id.as_str());
    let err = |code, detail: &str| Err(AnswerError::new(code, id, detail));
    if let Some(name) = e.unknown.keys().next() {
        return Err(AnswerError::new(
            AnswerCode::NotOffered,
            id,
            format!("`{name}` is not a member of an entry"),
        ));
    }
    let members = e.members();
    if e.skipped == Some(true) {
        if !members.is_empty() {
            return err(
                AnswerCode::NotOffered,
                "a skipped entry holds only its `id`",
            );
        }
        if q.required {
            return err(AnswerCode::CannotSkip, "this question cannot be skipped");
        }
        return Ok(());
    }
    let allowed: &[&str] = match &q.spec {
        Spec::Single { .. } | Spec::Multiple { .. } => {
            &["choices", "other", "description", "explored"]
        }
        Spec::Text { .. } | Spec::Number { .. } | Spec::Date { .. } => &["value", "description"],
        Spec::File { .. } => &["files", "description"],
    };
    if let Some(m) = members.iter().find(|m| !allowed.contains(m)) {
        return Err(AnswerError::new(
            AnswerCode::NotOffered,
            id,
            format!(
                "`{m}` is not a member of an answer to a `{}` question",
                q.spec.kind().as_str()
            ),
        ));
    }
    if let Some(d) = &e.description {
        if chars(d) > MAX_NOTE_CHARS {
            return err(
                AnswerCode::DescriptionTooLong,
                "the note is over 2,000 characters",
            );
        }
        if d.is_empty() {
            return err(AnswerCode::NotOffered, "the note is empty");
        }
    }
    match &q.spec {
        Spec::Single { .. } => check_choices(q, e, 1, 1),
        Spec::Multiple { .. } => {
            let (min, max) = q.multiple_bounds().unwrap_or((0, 0));
            check_choices(q, e, min, max)
        }
        Spec::Text { max_length, .. } => {
            let Some(v) = present(q, e.value.as_deref())? else {
                return Ok(());
            };
            if chars(v) > max_length.map_or(MAX_TEXT_CHARS, |n| n as usize) {
                return Err(AnswerError::new(
                    AnswerCode::TextTooLong,
                    id,
                    "the text is longer than the question allows",
                ));
            }
            Ok(())
        }
        Spec::Number { min, max, step, .. } => {
            let Some(v) = present(q, e.value.as_deref())? else {
                return Ok(());
            };
            let Some(n) = Decimal::parse(v) else {
                return err(AnswerCode::NotANumber, "this is not a number");
            };
            let bound = |b: &Option<String>| b.as_deref().and_then(Decimal::parse);
            let (lo, hi, st) = (bound(min), bound(max), bound(step));
            if let Some(lo) = &lo
                && n.cmp(lo).is_lt()
            {
                return Err(AnswerError::new(
                    AnswerCode::BelowMin,
                    id,
                    format!("Below the least, {}", min.as_deref().unwrap_or("")),
                ));
            }
            if let Some(hi) = &hi
                && n.cmp(hi).is_gt()
            {
                return Err(AnswerError::new(
                    AnswerCode::AboveMax,
                    id,
                    format!("Above the most, {}", max.as_deref().unwrap_or("")),
                ));
            }
            if let Some(st) = &st {
                let zero = Decimal::parse("0");
                let from = lo.as_ref().or(zero.as_ref());
                if let Some(from) = from
                    && !n.is_on_step(from, st)
                {
                    return Err(AnswerError::new(
                        AnswerCode::OffStep,
                        id,
                        format!(
                            "Not a whole number of steps of {} from {}",
                            step.as_deref().unwrap_or(""),
                            min.as_deref().unwrap_or("0")
                        ),
                    ));
                }
            }
            Ok(())
        }
        Spec::Date { min, max } => {
            let Some(v) = present(q, e.value.as_deref())? else {
                return Ok(());
            };
            if !is_day(v) {
                return err(AnswerCode::NotADate, "this is not a day in YYYY-MM-DD");
            }
            if min.as_deref().is_some_and(|m| v < m) {
                return Err(AnswerError::new(
                    AnswerCode::BelowMin,
                    id,
                    format!("Before the first day, {}", min.as_deref().unwrap_or("")),
                ));
            }
            if max.as_deref().is_some_and(|m| v > m) {
                return Err(AnswerError::new(
                    AnswerCode::AboveMax,
                    id,
                    format!("After the last day, {}", max.as_deref().unwrap_or("")),
                ));
            }
            Ok(())
        }
        Spec::File {
            media_types,
            max_files,
        } => {
            let files = e.files.as_deref().unwrap_or(&[]);
            if files.is_empty() {
                return if q.required {
                    err(AnswerCode::MissingRequired, "this question needs a file")
                } else {
                    Ok(())
                };
            }
            if files.len() > max_files.map_or(1, |n| n as usize) {
                return err(
                    AnswerCode::TooManyFiles,
                    "more files than the question takes",
                );
            }
            let mut seen = HashSet::new();
            for f in files {
                if !seen.insert(f.as_str()) {
                    return err(AnswerCode::NotOffered, "a file is named twice");
                }
                match lookup(f) {
                    FileLookup::NotInThread => {
                        return err(
                            AnswerCode::FileNotInThread,
                            "this file is not in the thread",
                        );
                    }
                    FileLookup::InThread => {}
                    FileLookup::InThreadAs(t) => {
                        if !media_types.iter().any(|p| media_type_matches(p, &t)) {
                            return err(
                                AnswerCode::WrongType,
                                "the question does not take this type of file",
                            );
                        }
                    }
                }
            }
            Ok(())
        }
    }
}

/// The value of a `text`, `number` or `date` entry: `None` when the question is optional and holds none.
fn present<'a>(q: &Question, v: Option<&'a str>) -> Result<Option<&'a str>, AnswerError> {
    match v {
        Some(s) if !s.is_empty() => Ok(Some(s)),
        _ if q.required => Err(AnswerError::new(
            AnswerCode::MissingRequired,
            Some(&q.id),
            "this question needs an answer",
        )),
        _ => Ok(None),
    }
}

fn check_choices(q: &Question, e: &Answer, min: usize, max: usize) -> Result<(), AnswerError> {
    let id = Some(q.id.as_str());
    let err = |code, detail: &str| Err(AnswerError::new(code, id, detail));
    let choices = e.choices.as_deref().unwrap_or(&[]);
    let mut seen = HashSet::new();
    for c in choices {
        if !q.options().iter().any(|o| &o.id == c) {
            return Err(AnswerError::new(
                AnswerCode::NotOffered,
                id,
                format!("`{c}` is not an option of this question"),
            ));
        }
        if !seen.insert(c.as_str()) {
            return Err(AnswerError::new(
                AnswerCode::NotOffered,
                id,
                format!("`{c}` is chosen twice"),
            ));
        }
    }
    if let Some(o) = &e.other {
        if o.is_empty() {
            return err(AnswerCode::NotOffered, "the Other text is empty");
        }
        if chars(o) > MAX_TEXT_CHARS {
            return err(
                AnswerCode::TextTooLong,
                "the Other text is over 2,000 characters",
            );
        }
    }
    if e.explored.iter().flatten().any(String::is_empty) {
        return err(AnswerCode::NotOffered, "an explored session id is empty");
    }
    let count = choices.len() + usize::from(e.other.is_some());
    if count < min {
        return err(AnswerCode::TooFew, "too few choices");
    }
    if count > max {
        return err(AnswerCode::TooMany, "too many choices");
    }
    Ok(())
}
