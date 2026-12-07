//! What the model and the coder's checks read of an answer: the summary of a set's answer.
//!
//! ```text
//! The person answered your questions (ask-c1):
//! - venue "Which venue?"
//!   chose ilomba "Ilomba Lodge"
//!   note "Half the team asked for the beach."
//! - day "Which day?"
//!   value "2026-11-20"
//! - notes "Anything else?"
//!   skipped
//! ```
//!
//! Prompts and labels are the model's own words, and everything the person typed (`other`, `value`,
//! `note`) is a JSON string after its keyword, so it cannot start a line of its own or pass for an
//! option. Whole-set "Not now" is one sentence under the head.

use adam_a2a_runtime::ANSWER_HEAD;
use adam_questions::{Answers, Kind, QuestionSet};
use serde_json::Value;

fn quoted(text: &str) -> String {
    Value::String(text.to_owned()).to_string()
}

/// The first line of the summary of the answer to the set `ask_id`.
pub(crate) fn head(ask_id: &str) -> String {
    format!("{ANSWER_HEAD} ({ask_id}):")
}

/// "Not now": the person skipped the whole set.
pub(crate) fn skipped(set: &QuestionSet) -> String {
    format!(
        "{}\nThey chose Not now: they skipped all of the questions. Carry on without their answers.",
        head(&set.ask_id)
    )
}

/// The answers, a question at a time in the set's order; a question with no entry is skipped.
pub(crate) fn answered(set: &QuestionSet, answers: &Answers) -> String {
    let mut lines = vec![head(&set.ask_id)];
    for question in &set.questions {
        lines.push(format!("- {} {}", question.id, quoted(&question.prompt)));
        let Some(entry) = answers.answers.iter().find(|a| a.id == question.id) else {
            lines.push("  skipped".to_owned());
            continue;
        };
        if entry.skipped == Some(true) {
            lines.push("  skipped".to_owned());
            continue;
        }
        for choice in entry.choices.iter().flatten() {
            let label = question
                .options()
                .iter()
                .find(|o| &o.id == choice)
                .map_or("", |o| o.label.as_str());
            lines.push(format!("  chose {choice} {}", quoted(label)));
        }
        if let Some(other) = &entry.other {
            lines.push(format!("  other {}", quoted(other)));
        }
        if let Some(value) = &entry.value {
            lines.push(format!("  value {}", quoted(value)));
        }
        for file in entry.files.iter().flatten() {
            lines.push(format!("  file {file}"));
        }
        if let Some(note) = &entry.description {
            lines.push(format!("  note {}", quoted(note)));
        }
        if question.spec.kind() == Kind::Multiple
            && entry.choices.as_deref().is_none_or(<[_]>::is_empty)
            && entry.other.is_none()
        {
            lines.push("  chose nothing".to_owned());
        }
    }
    lines.join("\n")
}

/// A question of an answer summary: its id and prompt, and the lines under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryEntry {
    /// The question's id.
    pub id: String,
    /// The lines under it, each as written (`chose yes "Yes"`, `other "..."`, `skipped`).
    pub items: Vec<String>,
}

/// The entries of the answer summary in `text`, when its first line is the head of the answer to the
/// set `ask_id`; `None` for any other text (words, or an answer to another set).
#[must_use]
pub fn entries_of(text: &str, ask_id: &str) -> Option<Vec<SummaryEntry>> {
    let mut lines = text.trim().lines();
    if lines.next()?.trim_end() != head(ask_id) {
        return None;
    }
    Some(entries_after(lines))
}

/// The entries under the head of an answer summary of any set.
#[must_use]
pub fn entries_any(text: &str) -> Option<Vec<SummaryEntry>> {
    let mut lines = text.trim().lines();
    adam_a2a_runtime::answered_set(lines.next()?)?;
    Some(entries_after(lines))
}

fn entries_after<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<SummaryEntry> {
    let mut entries: Vec<SummaryEntry> = Vec::new();
    for line in lines {
        if let Some(rest) = line.strip_prefix("- ") {
            let id = rest.split(' ').next().unwrap_or_default();
            entries.push(SummaryEntry {
                id: id.to_owned(),
                items: Vec::new(),
            });
        } else if let Some(item) = line.strip_prefix("  ") {
            if let Some(last) = entries.last_mut() {
                last.items.push(item.trim_end().to_owned());
            }
        } else {
            break;
        }
    }
    entries
}

/// The id of the option the entry `chose`, when it chose exactly one and nothing else.
#[must_use]
pub fn only_choice(entry: &SummaryEntry) -> Option<&str> {
    match entry.items.as_slice() {
        [one] => one.strip_prefix("chose ")?.split(' ').next(),
        _ => None,
    }
}
