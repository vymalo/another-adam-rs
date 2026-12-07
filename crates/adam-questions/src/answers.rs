//! The answer of a set (section 6 of the contract).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The media type of the data part that holds an answer.
pub const ANSWER_MEDIA_TYPE: &str = "application/vnd.vymalo.questions-answer+json";

/// The answer to a set: answered, Not now, or sent back to dig deeper.
///
/// A member the contract does not define is kept in `unknown`, so that a check answers it with a code instead of the
/// parser dropping it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answers {
    /// The set this answers.
    pub ask_id: String,
    /// `true`: Not now. No other member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<bool>,
    /// The person pressed Dig deeper on an option whose explore is `investigate`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub investigate: Option<Investigate>,
    /// One entry a question, in any order. With `investigate`, the drafts so far, which may be incomplete.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Answer>,
    /// Members of no meaning here.
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub unknown: Map<String, Value>,
}

/// The option the person pressed Dig deeper on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Investigate {
    /// A question of the set.
    pub question: String,
    /// An option of that question, whose explore is `investigate`.
    pub option: String,
}

/// The answer to one question.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    /// A question of the set, once.
    pub id: String,
    /// `single`, `multiple`: option ids of that question, each once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<String>>,
    /// `single`, `multiple`: the Other text, 1 to 2,000 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
    /// `text`, `number`, `date`: a string, as the kind says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// `file`: file ids of the thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    /// `true`: the question is left unanswered. No other member but `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<bool>,
    /// The person's note on why they answered so: plain text, 1 to 2,000 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// `single`, `multiple`: the child sessions the person started from this question's spikes, by id. The contract
    /// does not give the member's shape; ids are *unverified*.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explored: Option<Vec<String>>,
    /// Members of no meaning here.
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub unknown: Map<String, Value>,
}

impl Answer {
    /// The names of the members present, `id` aside.
    pub(crate) fn members(&self) -> Vec<&'static str> {
        [
            ("choices", self.choices.is_some()),
            ("other", self.other.is_some()),
            ("value", self.value.is_some()),
            ("files", self.files.is_some()),
            ("description", self.description.is_some()),
            ("explored", self.explored.is_some()),
        ]
        .into_iter()
        .filter_map(|(n, there)| there.then_some(n))
        .collect()
    }
}
