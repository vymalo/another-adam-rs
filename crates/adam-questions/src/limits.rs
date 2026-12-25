//! The limits of section 4 of the contract, in one place.

/// The version of the set.
pub const VERSION: u32 = 1;
/// Questions a set: 1 to this many.
pub const MAX_QUESTIONS: usize = 8;
/// Options of a `single` or `multiple` question: at least this many.
pub const MIN_OPTIONS: usize = 2;
/// Options of a `single` or `multiple` question: at most this many.
pub const MAX_OPTIONS: usize = 20;
/// Characters of an `askId`, a question `id` and an option `id`.
pub const MAX_ID_CHARS: usize = 64;
/// Characters of a `title`.
pub const MAX_TITLE_CHARS: usize = 80;
/// Characters of a `prompt`.
pub const MAX_PROMPT_CHARS: usize = 200;
/// Bytes of an `intro` and of a question's `description` (2 KiB).
pub const MAX_MARKDOWN_BYTES: usize = 2048;
/// Characters of an option `label`.
pub const MAX_LABEL_CHARS: usize = 120;
/// Characters of an option `description`.
pub const MAX_OPTION_DESCRIPTION_CHARS: usize = 300;
/// Bytes of an option's `code` (2 KiB).
pub const MAX_CODE_BYTES: usize = 2048;
/// Attachments an option.
pub const MAX_ATTACHMENTS_PER_OPTION: usize = 4;
/// Attachments a set.
pub const MAX_ATTACHMENTS_PER_SET: usize = 16;
/// Explores a set (one an option).
pub const MAX_EXPLORES_PER_SET: usize = 3;
/// Bytes of an explore's `brief` (2 KiB).
pub const MAX_BRIEF_BYTES: usize = 2048;
/// Characters of Other and of a `text` answer; the default and the most of `maxLength`.
pub const MAX_TEXT_CHARS: usize = 2000;
/// Characters of an answer entry's `description`, the person's note.
pub const MAX_NOTE_CHARS: usize = 2000;
/// Files of a `file` answer: the most of `maxFiles`.
pub const MAX_FILES: usize = 4;
/// Media types of a `file` question.
pub const MAX_MEDIA_TYPES: usize = 8;
/// Characters of a number's `unit`.
pub const MAX_UNIT_CHARS: usize = 16;
/// Characters of a decimal string.
pub const MAX_DECIMAL_CHARS: usize = 30;
/// A set as JSON: 64 KiB.
pub const MAX_SET_BYTES: usize = 64 * 1024;
/// An answer as JSON: 16 KiB.
pub const MAX_ANSWER_BYTES: usize = 16 * 1024;
