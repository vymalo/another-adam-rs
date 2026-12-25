//! The closed error codes of the checks, each with its question and a sentence for the person.

use std::fmt;

use adam_error::{Classify, ErrorClass};
use serde::{Deserialize, Serialize};

/// The code of a refused answer: the closed list of section 7 of the contract. A new code must fail to compile in
/// [`AnswerCode::class`] and [`AnswerCode::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnswerCode {
    /// `askId` is not the set the thread waits on.
    NotPending,
    /// The answer is over 16 KiB as JSON.
    TooLarge,
    /// An entry names a question the set does not hold, or names one twice.
    UnknownQuestion,
    /// A required question has no entry.
    MissingRequired,
    /// A required question is skipped.
    CannotSkip,
    /// Fewer choices than `min`, or a `single` with neither a choice nor Other.
    TooFew,
    /// More choices than `max`, or a `single` with two.
    TooMany,
    /// A choice that is not an option of its question, or a member the kind does not take.
    NotOffered,
    /// Other, or a `text` value, over its limit.
    TextTooLong,
    /// An entry's `description` over 2,000 characters.
    DescriptionTooLong,
    /// A `number` value that is not a decimal string.
    NotANumber,
    /// A number or a day before `min`.
    BelowMin,
    /// A number or a day after `max`.
    AboveMax,
    /// A number that is not `min` plus a whole number of `step`s.
    OffStep,
    /// A `date` value that is not a real day in `YYYY-MM-DD`.
    NotADate,
    /// A file whose media type `mediaTypes` does not allow.
    WrongType,
    /// A file id of another thread, or of no file.
    FileNotInThread,
    /// More files than `maxFiles`.
    TooManyFiles,
}

impl AnswerCode {
    /// Every code, in the order of the contract's table.
    pub const ALL: [Self; 18] = [
        Self::NotPending,
        Self::TooLarge,
        Self::UnknownQuestion,
        Self::MissingRequired,
        Self::CannotSkip,
        Self::TooFew,
        Self::TooMany,
        Self::NotOffered,
        Self::TextTooLong,
        Self::DescriptionTooLong,
        Self::NotANumber,
        Self::BelowMin,
        Self::AboveMax,
        Self::OffStep,
        Self::NotADate,
        Self::WrongType,
        Self::FileNotInThread,
        Self::TooManyFiles,
    ];

    /// The code as the contract writes it (`not_a_number`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotPending => "not_pending",
            Self::TooLarge => "too_large",
            Self::UnknownQuestion => "unknown_question",
            Self::MissingRequired => "missing_required",
            Self::CannotSkip => "cannot_skip",
            Self::TooFew => "too_few",
            Self::TooMany => "too_many",
            Self::NotOffered => "not_offered",
            Self::TextTooLong => "text_too_long",
            Self::DescriptionTooLong => "description_too_long",
            Self::NotANumber => "not_a_number",
            Self::BelowMin => "below_min",
            Self::AboveMax => "above_max",
            Self::OffStep => "off_step",
            Self::NotADate => "not_a_date",
            Self::WrongType => "wrong_type",
            Self::FileNotInThread => "file_not_in_thread",
            Self::TooManyFiles => "too_many_files",
        }
    }

    /// What to do about it: the person's input is wrong (`Invalid`), except an answer to a set that is no longer
    /// pending, which the thread's state forbids (`Rejected`).
    pub const fn class(self) -> ErrorClass {
        match self {
            Self::NotPending => ErrorClass::Rejected,
            Self::TooLarge
            | Self::UnknownQuestion
            | Self::MissingRequired
            | Self::CannotSkip
            | Self::TooFew
            | Self::TooMany
            | Self::NotOffered
            | Self::TextTooLong
            | Self::DescriptionTooLong
            | Self::NotANumber
            | Self::BelowMin
            | Self::AboveMax
            | Self::OffStep
            | Self::NotADate
            | Self::WrongType
            | Self::FileNotInThread
            | Self::TooManyFiles => ErrorClass::Invalid,
        }
    }
}

impl fmt::Display for AnswerCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A refused answer. It serialises to the body of the orchestrator's 422: `{code, question?, detail}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnswerError {
    /// What rule was broken.
    pub code: AnswerCode,
    /// The question it concerns, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    /// A sentence for the person.
    pub detail: String,
}

impl AnswerError {
    pub(crate) fn new(code: AnswerCode, question: Option<&str>, detail: impl Into<String>) -> Self {
        Self {
            code,
            question: question.map(str::to_owned),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for AnswerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.question {
            Some(q) => write!(f, "{} ({q}): {}", self.code, self.detail),
            None => write!(f, "{}: {}", self.code, self.detail),
        }
    }
}

impl std::error::Error for AnswerError {}

impl Classify for AnswerError {
    fn class(&self) -> ErrorClass {
        self.code.class()
    }
}

/// The code of a set that breaks its own limits. The contract lists no codes for a set (the orchestrator records a
/// warning and shows the text part); these are this crate's, closed the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetCode {
    /// `v` is not 1.
    UnsupportedVersion,
    /// The set is over 64 KiB as JSON.
    TooLarge,
    /// `askId` is not 1 to 64 characters of letters, digits and `- _ . :`.
    BadAskId,
    /// `title` is empty, over 80 characters, or on more than one line.
    BadTitle,
    /// `intro` is over 2 KiB.
    IntroTooLong,
    /// The set holds no question, or more than 8.
    QuestionCount,
    /// A question `id` is not 1 to 64 characters of letters, digits and `- _ . :`.
    BadQuestionId,
    /// Two questions share an `id`.
    DuplicateQuestion,
    /// A `prompt` is empty, over 200 characters, or on more than one line.
    BadPrompt,
    /// A question's `description` is over 2 KiB.
    DescriptionTooLong,
    /// A `single` or `multiple` question holds fewer than 2 options or more than 20.
    OptionCount,
    /// An option `id` is not 1 to 64 characters of letters, digits and `- _ . :`.
    BadOptionId,
    /// Two options of a question share an `id`.
    DuplicateOption,
    /// An option `label` is empty, over 120 characters, or on more than one line.
    BadLabel,
    /// An option `description` is over 300 characters.
    OptionDescriptionTooLong,
    /// An option's `code` is empty, over 2 KiB, or holds a control character.
    BadCode,
    /// A `single` question has more than one recommended option.
    ManyRecommended,
    /// More than 4 attachments on an option, or 16 in the set.
    TooManyAttachments,
    /// An attachment is not a file reference, or the list is empty.
    BadAttachment,
    /// An attachment names a file that is not in the thread.
    AttachmentNotInThread,
    /// More than 3 explores in the set.
    TooManyExplores,
    /// An explore with no agent, or a `brief` that is empty or over 2 KiB.
    BadExplore,
    /// `min`, `max` or `step` is not valid for the kind, or `min` is above `max`.
    BadBounds,
    /// A kind's other member (`unit`, `maxLength`, `mediaTypes`, `maxFiles`) is out of its range.
    BadParam,
}

impl SetCode {
    /// Every code.
    pub const ALL: [Self; 24] = [
        Self::UnsupportedVersion,
        Self::TooLarge,
        Self::BadAskId,
        Self::BadTitle,
        Self::IntroTooLong,
        Self::QuestionCount,
        Self::BadQuestionId,
        Self::DuplicateQuestion,
        Self::BadPrompt,
        Self::DescriptionTooLong,
        Self::OptionCount,
        Self::BadOptionId,
        Self::DuplicateOption,
        Self::BadLabel,
        Self::OptionDescriptionTooLong,
        Self::BadCode,
        Self::ManyRecommended,
        Self::TooManyAttachments,
        Self::BadAttachment,
        Self::AttachmentNotInThread,
        Self::TooManyExplores,
        Self::BadExplore,
        Self::BadBounds,
        Self::BadParam,
    ];

    /// The code in `snake_case`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnsupportedVersion => "unsupported_version",
            Self::TooLarge => "too_large",
            Self::BadAskId => "bad_ask_id",
            Self::BadTitle => "bad_title",
            Self::IntroTooLong => "intro_too_long",
            Self::QuestionCount => "question_count",
            Self::BadQuestionId => "bad_question_id",
            Self::DuplicateQuestion => "duplicate_question",
            Self::BadPrompt => "bad_prompt",
            Self::DescriptionTooLong => "description_too_long",
            Self::OptionCount => "option_count",
            Self::BadOptionId => "bad_option_id",
            Self::DuplicateOption => "duplicate_option",
            Self::BadLabel => "bad_label",
            Self::OptionDescriptionTooLong => "option_description_too_long",
            Self::BadCode => "bad_code",
            Self::ManyRecommended => "many_recommended",
            Self::TooManyAttachments => "too_many_attachments",
            Self::BadAttachment => "bad_attachment",
            Self::AttachmentNotInThread => "attachment_not_in_thread",
            Self::TooManyExplores => "too_many_explores",
            Self::BadExplore => "bad_explore",
            Self::BadBounds => "bad_bounds",
            Self::BadParam => "bad_param",
        }
    }

    /// What to do about it: the agent's set is wrong and the same set never passes (`Invalid`).
    pub const fn class(self) -> ErrorClass {
        match self {
            Self::UnsupportedVersion
            | Self::TooLarge
            | Self::BadAskId
            | Self::BadTitle
            | Self::IntroTooLong
            | Self::QuestionCount
            | Self::BadQuestionId
            | Self::DuplicateQuestion
            | Self::BadPrompt
            | Self::DescriptionTooLong
            | Self::OptionCount
            | Self::BadOptionId
            | Self::DuplicateOption
            | Self::BadLabel
            | Self::OptionDescriptionTooLong
            | Self::BadCode
            | Self::ManyRecommended
            | Self::TooManyAttachments
            | Self::BadAttachment
            | Self::AttachmentNotInThread
            | Self::TooManyExplores
            | Self::BadExplore
            | Self::BadBounds
            | Self::BadParam => ErrorClass::Invalid,
        }
    }
}

impl fmt::Display for SetCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A set that breaks its own limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetError {
    /// What rule was broken.
    pub code: SetCode,
    /// The question it concerns, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    /// A sentence for the agent's model, which fixes the set.
    pub detail: String,
}

impl SetError {
    pub(crate) fn new(code: SetCode, question: Option<&str>, detail: impl Into<String>) -> Self {
        Self {
            code,
            question: question.map(str::to_owned),
            detail: detail.into(),
        }
    }
}

impl fmt::Display for SetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.question {
            Some(q) => write!(f, "{} ({q}): {}", self.code, self.detail),
            None => write!(f, "{}: {}", self.code, self.detail),
        }
    }
}

impl std::error::Error for SetError {}

impl Classify for SetError {
    fn class(&self) -> ErrorClass {
        self.code.class()
    }
}
