//! The question set: the types and the checks of its own limits (sections 3 and 4 of the contract).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::decimal::{Decimal, is_day, is_media_pattern};
use crate::error::{SetCode, SetError};
use crate::limits::*;

/// The media type of the data part that holds a set.
pub const SET_MEDIA_TYPE: &str = "application/vnd.vymalo.questions+json";

/// What an agent asks at one pause: one to eight questions with one `askId`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct QuestionSet {
    /// `1`.
    pub v: u32,
    /// The agent's id for the set; unique in the task.
    pub ask_id: String,
    /// Plain text, one line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Markdown shown before the first question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intro: Option<String>,
    /// One to eight questions.
    pub questions: Vec<Question>,
}

/// The closed list of kinds. A new kind must fail to compile wherever a kind is matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    /// The person picks one option, or writes Other.
    Single,
    /// The person picks several options, and may write Other.
    Multiple,
    /// The person writes.
    Text,
    /// The person types a number.
    Number,
    /// The person picks a day.
    Date,
    /// The person attaches files.
    File,
}

impl Kind {
    /// The kind as the contract writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Multiple => "multiple",
            Self::Text => "text",
            Self::Number => "number",
            Self::Date => "date",
            Self::File => "file",
        }
    }
}

/// A question: the members every kind has, and the kind's own.
///
/// It deserialises from the contract's flat object and refuses a member the kind does not define.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawQuestion")]
pub struct Question {
    /// 1 to 64 characters of letters, digits and `- _ . :`.
    pub id: String,
    /// Plain text, one line, 1 to 200 characters.
    pub prompt: String,
    /// Markdown shown under the prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// `true` by default; a required question cannot be skipped.
    #[serde(skip_serializing_if = "is_true")]
    pub required: bool,
    /// The kind and its members.
    #[serde(flatten)]
    pub spec: Spec,
}

fn is_true(b: &bool) -> bool {
    *b
}

/// The kind of a question with the members only it has.
///
/// `min` and `max` of `Multiple` are whole numbers; of `Number` and `Date` they are strings (a decimal, a day), so a
/// data part keeps a number exact.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Spec {
    /// Pick one option, or write Other.
    Single {
        /// 2 to 20 options.
        options: Vec<QuestionOption>,
    },
    /// Pick several options, and may write Other.
    Multiple {
        /// 2 to 20 options.
        options: Vec<QuestionOption>,
        /// The fewest choices: 1 for a required question, 0 for an optional one, when absent.
        #[serde(skip_serializing_if = "Option::is_none")]
        min: Option<u32>,
        /// The most choices, Other counted: the number of options plus one, when absent.
        #[serde(skip_serializing_if = "Option::is_none")]
        max: Option<u32>,
    },
    /// Write.
    Text {
        /// A client may offer several lines.
        #[serde(skip_serializing_if = "is_false")]
        multiline: bool,
        /// 1 to 2,000; 2,000 when absent.
        #[serde(skip_serializing_if = "Option::is_none")]
        max_length: Option<u32>,
    },
    /// Type a number.
    Number {
        /// A decimal string.
        #[serde(skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        /// A decimal string.
        #[serde(skip_serializing_if = "Option::is_none")]
        max: Option<String>,
        /// A positive decimal string; steps count from `min`, or from 0.
        #[serde(skip_serializing_if = "Option::is_none")]
        step: Option<String>,
        /// 1 to 16 characters.
        #[serde(skip_serializing_if = "Option::is_none")]
        unit: Option<String>,
    },
    /// Pick a day.
    Date {
        /// `YYYY-MM-DD`.
        #[serde(skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        /// `YYYY-MM-DD`.
        #[serde(skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
    /// Attach files.
    File {
        /// 1 to 8 media types, such as `image/*`.
        media_types: Vec<String>,
        /// 1 to 4; 1 when absent.
        #[serde(skip_serializing_if = "Option::is_none")]
        max_files: Option<u32>,
    },
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Spec {
    /// The kind.
    pub const fn kind(&self) -> Kind {
        match self {
            Self::Single { .. } => Kind::Single,
            Self::Multiple { .. } => Kind::Multiple,
            Self::Text { .. } => Kind::Text,
            Self::Number { .. } => Kind::Number,
            Self::Date { .. } => Kind::Date,
            Self::File { .. } => Kind::File,
        }
    }
}

impl Question {
    /// The options of a `single` or `multiple` question; none for the other kinds.
    pub fn options(&self) -> &[QuestionOption] {
        match &self.spec {
            Spec::Single { options } | Spec::Multiple { options, .. } => options,
            Spec::Text { .. } | Spec::Number { .. } | Spec::Date { .. } | Spec::File { .. } => &[],
        }
    }

    /// The fewest and the most choices of a `multiple` question, with the contract's defaults applied.
    pub fn multiple_bounds(&self) -> Option<(usize, usize)> {
        match &self.spec {
            Spec::Multiple { options, min, max } => {
                let min = min.map_or(usize::from(self.required), |m| m as usize);
                let max = max.map_or(options.len() + 1, |m| m as usize);
                Some((min, max))
            }
            _ => None,
        }
    }
}

/// A proposed answer of a `single` or `multiple` question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct QuestionOption {
    /// Unique in its question.
    pub id: String,
    /// Plain text, one line, 1 to 120 characters.
    pub label: String,
    /// Plain text, at most 300 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// A few lines of code the option stands for, as they are: plain text of 1 byte to 2 KiB, with no control
    /// character but a tab and a line end. An agent sends it only to a client that said it reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// A client should choose it at first. At most one option of a `single` question.
    #[serde(default, skip_serializing_if = "is_false")]
    pub recommended: bool,
    /// 1 to 4 file references.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<FileRef>>,
    /// A helper on the option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explore: Option<Explore>,
}

/// A file reference of `file-refs/v1`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileRef {
    /// `file-<thread>-<sha256>`; it must name a file of the same thread.
    pub file_id: String,
    /// The type the server read from the bytes.
    pub media_type: String,
    /// Bytes. A data part carries it as a float (`2048.0`), so a whole float is read as the integer.
    #[serde(deserialize_with = "whole_number")]
    pub size: u64,
    /// The name the person gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
}

fn whole_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    let n = serde_json::Number::deserialize(d)?;
    if let Some(u) = n.as_u64() {
        return Ok(u);
    }
    match n.as_f64() {
        // 2^53: the largest range in which a double holds every whole number.
        Some(f) if f >= 0.0 && f.fract() == 0.0 && f <= 9_007_199_254_740_992.0 => Ok(f as u64),
        _ => Err(serde::de::Error::custom(
            "size is not a whole, non-negative number",
        )),
    }
}

/// A helper on an option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Explore {
    /// What the helper does and when it starts.
    pub mode: ExploreMode,
    /// A helper in the card's `child-sessions/v1` `agents`.
    pub agent: String,
    /// Plain text, 1 to 2 KiB: what the helper does.
    pub brief: String,
}

/// The closed list of explore modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExploreMode {
    /// The person starts it with Preview, before choosing.
    Spike,
    /// The agent starts it after the answer that chose the option.
    Implement,
    /// The agent starts it when the person presses Dig deeper.
    Investigate,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawQuestion {
    id: String,
    prompt: String,
    #[serde(default)]
    description: Option<String>,
    kind: Kind,
    #[serde(default = "yes")]
    required: bool,
    #[serde(default)]
    options: Option<Vec<QuestionOption>>,
    #[serde(default)]
    min: Option<Value>,
    #[serde(default)]
    max: Option<Value>,
    #[serde(default)]
    step: Option<String>,
    #[serde(default)]
    unit: Option<String>,
    #[serde(default)]
    multiline: Option<bool>,
    #[serde(default)]
    max_length: Option<u32>,
    #[serde(default)]
    media_types: Option<Vec<String>>,
    #[serde(default)]
    max_files: Option<u32>,
}

fn yes() -> bool {
    true
}

impl TryFrom<RawQuestion> for Question {
    type Error = String;

    fn try_from(raw: RawQuestion) -> Result<Self, String> {
        let kind = raw.kind;
        let present = [
            ("options", raw.options.is_some()),
            ("min", raw.min.is_some()),
            ("max", raw.max.is_some()),
            ("step", raw.step.is_some()),
            ("unit", raw.unit.is_some()),
            ("multiline", raw.multiline.is_some()),
            ("maxLength", raw.max_length.is_some()),
            ("mediaTypes", raw.media_types.is_some()),
            ("maxFiles", raw.max_files.is_some()),
        ];
        let allowed: &[&str] = match kind {
            Kind::Single => &["options"],
            Kind::Multiple => &["options", "min", "max"],
            Kind::Text => &["multiline", "maxLength"],
            Kind::Number => &["min", "max", "step", "unit"],
            Kind::Date => &["min", "max"],
            Kind::File => &["mediaTypes", "maxFiles"],
        };
        for (name, there) in present {
            if there && !allowed.contains(&name) {
                return Err(format!(
                    "question `{}`: `{name}` is not a member of kind `{}`",
                    raw.id,
                    kind.as_str()
                ));
            }
        }
        let id = raw.id.clone();
        let whole = |name: &str, v: Option<Value>| -> Result<Option<u32>, String> {
            v.map(|v| {
                v.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| format!("question `{id}`: `{name}` is not a whole number"))
            })
            .transpose()
        };
        let text = |name: &str, v: Option<Value>| -> Result<Option<String>, String> {
            v.map(|v| match v {
                Value::String(s) => Ok(s),
                _ => Err(format!("question `{id}`: `{name}` is not a string")),
            })
            .transpose()
        };
        let spec = match kind {
            Kind::Single => Spec::Single {
                options: raw.options.unwrap_or_default(),
            },
            Kind::Multiple => Spec::Multiple {
                options: raw.options.unwrap_or_default(),
                min: whole("min", raw.min)?,
                max: whole("max", raw.max)?,
            },
            Kind::Text => Spec::Text {
                multiline: raw.multiline.unwrap_or(false),
                max_length: raw.max_length,
            },
            Kind::Number => Spec::Number {
                min: text("min", raw.min)?,
                max: text("max", raw.max)?,
                step: raw.step,
                unit: raw.unit,
            },
            Kind::Date => Spec::Date {
                min: text("min", raw.min)?,
                max: text("max", raw.max)?,
            },
            Kind::File => Spec::File {
                media_types: raw.media_types.unwrap_or_default(),
                max_files: raw.max_files,
            },
        };
        Ok(Self {
            id: raw.id,
            prompt: raw.prompt,
            description: raw.description,
            required: raw.required,
            spec,
        })
    }
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

fn one_line(s: &str) -> bool {
    !s.contains(['\n', '\r'])
}

fn is_code(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= MAX_CODE_BYTES
        && !s
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
}

fn is_id(s: &str) -> bool {
    (1..=MAX_ID_CHARS).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
}

impl QuestionSet {
    /// The question with this id.
    pub fn question(&self, id: &str) -> Option<&Question> {
        self.questions.iter().find(|q| q.id == id)
    }

    /// Checks the set against its own limits: every row of section 3 and the set's rows of section 4.
    ///
    /// It cannot know the thread's files; [`check_attachments`](Self::check_attachments) does.
    pub fn validate(&self) -> Result<(), SetError> {
        let err = |code, q: Option<&str>, detail: &str| Err(SetError::new(code, q, detail));
        if self.v != VERSION {
            return err(SetCode::UnsupportedVersion, None, "`v` must be 1");
        }
        if serde_json::to_vec(self).map_or(true, |j| j.len() > MAX_SET_BYTES) {
            return err(SetCode::TooLarge, None, "the set is over 64 KiB as JSON");
        }
        if !is_id(&self.ask_id) {
            return err(
                SetCode::BadAskId,
                None,
                "`askId` is 1 to 64 characters of letters, digits and - _ . :",
            );
        }
        if let Some(t) = &self.title
            && (t.is_empty() || chars(t) > MAX_TITLE_CHARS || !one_line(t))
        {
            return err(
                SetCode::BadTitle,
                None,
                "`title` is one line of 1 to 80 characters",
            );
        }
        if self
            .intro
            .as_ref()
            .is_some_and(|i| i.len() > MAX_MARKDOWN_BYTES)
        {
            return err(SetCode::IntroTooLong, None, "`intro` is at most 2 KiB");
        }
        if self.questions.is_empty() || self.questions.len() > MAX_QUESTIONS {
            return err(SetCode::QuestionCount, None, "a set holds 1 to 8 questions");
        }
        let mut ids = HashSet::new();
        let (mut attachments, mut explores) = (0, 0);
        for q in &self.questions {
            if !is_id(&q.id) {
                return err(
                    SetCode::BadQuestionId,
                    Some(&q.id),
                    "a question `id` is 1 to 64 characters of letters, digits and - _ . :",
                );
            }
            if !ids.insert(q.id.as_str()) {
                return err(
                    SetCode::DuplicateQuestion,
                    Some(&q.id),
                    "two questions share this `id`",
                );
            }
            check_question(q, &mut attachments, &mut explores)?;
        }
        if attachments > MAX_ATTACHMENTS_PER_SET {
            return err(
                SetCode::TooManyAttachments,
                None,
                "a set holds at most 16 attachments",
            );
        }
        if explores > MAX_EXPLORES_PER_SET {
            return err(
                SetCode::TooManyExplores,
                None,
                "a set holds at most 3 explores",
            );
        }
        Ok(())
    }

    /// Checks that every attachment names a file of the thread. `thread_files` says whether a file id is one.
    pub fn check_attachments(&self, thread_files: impl Fn(&str) -> bool) -> Result<(), SetError> {
        for q in &self.questions {
            for o in q.options() {
                for a in o.attachments.iter().flatten() {
                    if !thread_files(&a.file_id) {
                        return Err(SetError::new(
                            SetCode::AttachmentNotInThread,
                            Some(&q.id),
                            "an attachment names a file that is not in this thread",
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

fn check_question(
    q: &Question,
    attachments: &mut usize,
    explores: &mut usize,
) -> Result<(), SetError> {
    let id = Some(q.id.as_str());
    let err = |code, detail: &str| Err(SetError::new(code, id, detail));
    if q.prompt.is_empty() || chars(&q.prompt) > MAX_PROMPT_CHARS || !one_line(&q.prompt) {
        return err(
            SetCode::BadPrompt,
            "`prompt` is one line of 1 to 200 characters",
        );
    }
    if q.description
        .as_ref()
        .is_some_and(|d| d.len() > MAX_MARKDOWN_BYTES)
    {
        return err(
            SetCode::DescriptionTooLong,
            "`description` is at most 2 KiB",
        );
    }
    match &q.spec {
        Spec::Single { options } => check_options(q, options, true, attachments, explores)?,
        Spec::Multiple { options, .. } => {
            check_options(q, options, false, attachments, explores)?;
            let (lo, hi) = q.multiple_bounds().unwrap_or((0, 0));
            if hi < 1 || lo > hi {
                return err(
                    SetCode::BadBounds,
                    "`min` and `max` need 0 <= min <= max and max >= 1",
                );
            }
        }
        Spec::Text { max_length, .. } => {
            if max_length.is_some_and(|n| n == 0 || n as usize > MAX_TEXT_CHARS) {
                return err(SetCode::BadParam, "`maxLength` is 1 to 2,000");
            }
        }
        Spec::Number {
            min,
            max,
            step,
            unit,
        } => {
            let parse = |name: &str, v: &Option<String>| match v.as_deref().map(Decimal::parse) {
                None => Ok(None),
                Some(Some(d)) => Ok(Some(d)),
                Some(None) => Err(SetError::new(
                    SetCode::BadBounds,
                    id,
                    format!("`{name}` is not a decimal string"),
                )),
            };
            let (lo, hi, st) = (parse("min", min)?, parse("max", max)?, parse("step", step)?);
            if let (Some(lo), Some(hi)) = (&lo, &hi)
                && lo.cmp(hi).is_gt()
            {
                return err(SetCode::BadBounds, "`min` is above `max`");
            }
            if st.is_some_and(|s| !s.is_positive()) {
                return err(SetCode::BadBounds, "`step` is not above 0");
            }
            if unit
                .as_ref()
                .is_some_and(|u| u.is_empty() || chars(u) > MAX_UNIT_CHARS)
            {
                return err(SetCode::BadParam, "`unit` is 1 to 16 characters");
            }
        }
        Spec::Date { min, max } => {
            for (name, v) in [("min", min), ("max", max)] {
                if v.as_deref().is_some_and(|d| !is_day(d)) {
                    return Err(SetError::new(
                        SetCode::BadBounds,
                        id,
                        format!("`{name}` is not a day in YYYY-MM-DD"),
                    ));
                }
            }
            if let (Some(lo), Some(hi)) = (min, max)
                && lo > hi
            {
                return err(SetCode::BadBounds, "`min` is after `max`");
            }
        }
        Spec::File {
            media_types,
            max_files,
        } => {
            if media_types.is_empty()
                || media_types.len() > MAX_MEDIA_TYPES
                || !media_types.iter().all(|m| is_media_pattern(m))
            {
                return err(
                    SetCode::BadParam,
                    "`mediaTypes` holds 1 to 8 types such as image/png or image/*",
                );
            }
            if max_files.is_some_and(|n| n == 0 || n as usize > MAX_FILES) {
                return err(SetCode::BadParam, "`maxFiles` is 1 to 4");
            }
        }
    }
    Ok(())
}

fn check_options(
    q: &Question,
    options: &[QuestionOption],
    single: bool,
    attachments: &mut usize,
    explores: &mut usize,
) -> Result<(), SetError> {
    let id = Some(q.id.as_str());
    let err = |code, detail: &str| Err(SetError::new(code, id, detail));
    if !(MIN_OPTIONS..=MAX_OPTIONS).contains(&options.len()) {
        return err(SetCode::OptionCount, "a question holds 2 to 20 options");
    }
    let mut ids = HashSet::new();
    for o in options {
        if !is_id(&o.id) {
            return err(
                SetCode::BadOptionId,
                "an option `id` is 1 to 64 characters of letters, digits and - _ . :",
            );
        }
        if !ids.insert(o.id.as_str()) {
            return err(
                SetCode::DuplicateOption,
                "two options of this question share an `id`",
            );
        }
        if o.label.is_empty() || chars(&o.label) > MAX_LABEL_CHARS || !one_line(&o.label) {
            return err(
                SetCode::BadLabel,
                "an option `label` is one line of 1 to 120 characters",
            );
        }
        if o.description
            .as_ref()
            .is_some_and(|d| chars(d) > MAX_OPTION_DESCRIPTION_CHARS)
        {
            return err(
                SetCode::OptionDescriptionTooLong,
                "an option `description` is at most 300 characters",
            );
        }
        if o.code.as_ref().is_some_and(|c| !is_code(c)) {
            return err(
                SetCode::BadCode,
                "an option's `code` is 1 byte to 2 KiB of text with no control character but tab and line end",
            );
        }
        if let Some(list) = &o.attachments {
            if list.is_empty() {
                return err(
                    SetCode::BadAttachment,
                    "`attachments` holds 1 to 4 file references",
                );
            }
            if list.len() > MAX_ATTACHMENTS_PER_OPTION {
                return err(
                    SetCode::TooManyAttachments,
                    "an option holds at most 4 attachments",
                );
            }
            if list
                .iter()
                .any(|a| a.file_id.is_empty() || !a.media_type.contains('/'))
            {
                return err(
                    SetCode::BadAttachment,
                    "an attachment needs a `fileId` and a `mediaType`",
                );
            }
            *attachments += list.len();
        }
        if let Some(e) = &o.explore {
            if e.agent.is_empty() || e.brief.is_empty() || e.brief.len() > MAX_BRIEF_BYTES {
                return err(
                    SetCode::BadExplore,
                    "an explore needs an `agent` and a `brief` of 1 byte to 2 KiB",
                );
            }
            *explores += 1;
        }
    }
    if single && options.iter().filter(|o| o.recommended).count() > 1 {
        return err(
            SetCode::ManyRecommended,
            "at most one option of a `single` question is recommended",
        );
    }
    Ok(())
}
