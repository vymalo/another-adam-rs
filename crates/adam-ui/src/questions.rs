//! `questions { title?, intro?, questions[] }`: ask the person a set of questions, one step each
//! (`questions/v1`, <https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1.md>).
//!
//! The model writes the set without `v` and `askId`. The tool adds them, maps the pictures an option
//! names (`attachments: [{sha256, caption?}]`, files the agent uploaded) to file references, checks the
//! set with [`adam_questions::QuestionSet::validate`] and **refuses an invalid one to the model with
//! the error's code**. A valid set parks the run (`ToolError::NeedsInput`) with the set as the
//! question's interface: the A2A status message holds the readable text and a data part of
//! `application/vnd.vymalo.questions+json`.
//!
//! The answer comes back as a data part of `application/vnd.vymalo.questions-answer+json`
//! ([`Tool::read_answer`]): it is checked against the set (`validate_answers_with`), a broken one is
//! asked again with its code, and a good one reaches the model as a short summary (see [`summary`]).
//! "Not now" ends the call with a sentence and the run carries on. Words typed instead of using the
//! set reach the model as they are.
//!
//! An option's `code` is a member that came after the first version of the contract, and a reader that
//! does not know it refuses the set. So it goes out only when the person's message said that its client
//! reads it ([`CONTEXT_QUESTIONS`]); else the code is moved into the question's `description`.
//!
//! `explore` (a helper on an option) is not offered: the agent's card lists no `child-sessions/v1`
//! helper for it, and the contract drops an explore that the card does not list.

pub(crate) mod summary;

use std::sync::Arc;

use adam_a2a_runtime::{ASK_ID_PREFIX, CONTEXT_QUESTIONS};
use adam_llm_agent::{
    AnswerCheck, Refusal, StepIcon, StepStyle, Tool, ToolAccess, ToolCtx, ToolError, ToolOutput,
    parse_args,
};
use adam_model::ToolSpec;
use adam_questions::{
    AnswerCode, AnswerError, Answers, FileLookup, QuestionSet, limits, validate_answers_with,
};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::files::FileIndex;
use crate::surface::safe_id;

pub use summary::{SummaryEntry, entries_any, entries_of, only_choice};

/// The tool's name.
pub const QUESTIONS: &str = "questions";

/// The payload member that holds the answer (see `adam_a2a_runtime::PAYLOAD_QUESTIONS_ANSWER`).
const ANSWER_KEY: &str = adam_a2a_runtime::PAYLOAD_QUESTIONS_ANSWER;

/// The id of the set the tool asks for the call `call_id`: `ask-` and the call's id as an
/// identifier, at most 64 characters. An answer names it, so a reader that holds the call can tell
/// which question the answer is for.
#[must_use]
pub fn ask_id(call_id: &str) -> String {
    let room = limits::MAX_ID_CHARS - ASK_ID_PREFIX.len();
    let id: String = safe_id(call_id).chars().take(room).collect();
    format!("{ASK_ID_PREFIX}{id}")
}

/// `questions`. Made by [`Ui::tools`](crate::Ui::tools).
#[derive(Clone)]
pub struct Questions {
    files: Arc<FileIndex>,
}

impl std::fmt::Debug for Questions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Questions").finish_non_exhaustive()
    }
}

impl Questions {
    pub(crate) fn new(files: Arc<FileIndex>) -> Self {
        Self { files }
    }
}

/// What the model passes.
#[derive(Debug, Deserialize)]
struct Args {
    title: Option<String>,
    intro: Option<String>,
    questions: Vec<Value>,
}

const DESCRIPTION: &str = "Ask the person one or more questions and wait for the answers. Use it only when you cannot go on without them, or to get explicit consent before something that cannot be undone. Ask everything you need in ONE call: the person answers the set a step at a time and sends it once. Never write the options in your reply text. Keep each `prompt` short (one line); put the detail, why you ask or what an option means, in `description`. When there is a sensible default, mark that one option `recommended: true`. A question's `kind` is `single` (pick one option; the person can always write their own answer), `multiple` (pick several; `min`, `max`), `text` (a typed answer; `multiline`, `maxLength`), `number` (`min`, `max`, `step`, `unit`, as decimal strings like \"12.5\"), `date` (YYYY-MM-DD; `min`, `max`) or `file` (the person attaches files; `mediaTypes`, `maxFiles`). `single` and `multiple` take 2 to 20 `options`, each with a `label` (a few words), an optional `description` and `recommended`, an optional `code` (the lines it stands for, plain text), and `attachments` (1 to 4 files you uploaded, each `{sha256, caption?}`, never a URL). A limit goes in its member (`max: 2` for \"pick up to 2\", `min: \"0\"` for a number that cannot be negative): a limit written only in a `prompt` or a `description` is not enforced, and the person can answer past it. A question is required unless you say `required: false`. At most 8 questions. Ids are optional (q1, q2, ... and o1, o2, ...). The answers come back as a short summary: each question, what was chosen or written, the person's notes, and what was skipped. If the person chooses Not now, you get no answers and carry on without them. A set that breaks a rule is refused with its error code: fix it and call again.";

fn parameters() -> Value {
    let id = json!({"type": "string", "pattern": "^[A-Za-z0-9_.:-]{1,64}$"});
    let option = json!({
        "type": "object",
        "properties": {
            "id": id,
            "label": {"type": "string", "minLength": 1, "maxLength": limits::MAX_LABEL_CHARS, "description": "The option's title: a few words, one line"},
            "description": {"type": "string", "maxLength": limits::MAX_OPTION_DESCRIPTION_CHARS, "description": "What the option means or costs, in a short sentence"},
            "code": {"type": "string", "minLength": 1, "maxLength": limits::MAX_CODE_BYTES},
            "recommended": {"type": "boolean", "description": "The default you suggest (at most one option of a single question)"},
            "attachments": {
                "type": "array", "minItems": 1, "maxItems": limits::MAX_ATTACHMENTS_PER_OPTION,
                "description": "Files you uploaded to the person, shown with the option",
                "items": {"type": "object", "properties": {
                    "sha256": {"type": "string", "pattern": "^[0-9a-f]{64}$", "description": "The SHA-256 of a file you uploaded in this conversation"},
                    "caption": {"type": "string", "description": "A name for it when it has none"}},
                    "required": ["sha256"]}}
        },
        "required": ["label"]
    });
    json!({
        "type": "object",
        "properties": {
            "title": {"type": "string", "maxLength": limits::MAX_TITLE_CHARS, "description": "A few words above the set"},
            "intro": {"type": "string", "description": "Markdown shown before the first question, at most 2 KiB"},
            "questions": {
                "type": "array", "minItems": 1, "maxItems": limits::MAX_QUESTIONS,
                "items": {
                    "type": "object",
                    "properties": {
                        "id": id,
                        "kind": {"enum": ["single", "multiple", "text", "number", "date", "file"]},
                        "prompt": {"type": "string", "minLength": 1, "maxLength": limits::MAX_PROMPT_CHARS, "description": "The question, short, one line, plain text"},
                        "description": {"type": "string", "description": "Why you ask, or what the answer changes (Markdown, at most 2 KiB)"},
                        "required": {"type": "boolean", "description": "true by default"},
                        "options": {"type": "array", "minItems": limits::MIN_OPTIONS, "maxItems": limits::MAX_OPTIONS, "items": option, "description": "single and multiple only"},
                        "min": {"type": ["integer", "string"], "description": "multiple: the fewest choices (a whole number); number: the least, a decimal string; date: the first day"},
                        "max": {"type": ["integer", "string"], "description": "multiple: the most choices; number: the most; date: the last day"},
                        "step": {"type": "string", "description": "number only: a decimal string above zero"},
                        "unit": {"type": "string", "maxLength": limits::MAX_UNIT_CHARS, "description": "number only: what it counts (EUR, kg)"},
                        "multiline": {"type": "boolean", "description": "text only"},
                        "maxLength": {"type": "integer", "minimum": 1, "maximum": limits::MAX_TEXT_CHARS, "description": "text only"},
                        "mediaTypes": {"type": "array", "minItems": 1, "maxItems": limits::MAX_MEDIA_TYPES, "items": {"type": "string"}, "description": "file only: such as image/*"},
                        "maxFiles": {"type": "integer", "minimum": 1, "maximum": limits::MAX_FILES, "description": "file only"}
                    },
                    "required": ["kind", "prompt"]
                }
            }
        },
        "required": ["questions"]
    })
}

/// The set the model wrote, as the contract's JSON: `v` and `askId` added, ids that were left out
/// made, attachments mapped to file references, and any `explore` dropped.
fn build(ask_id: &str, args: Args, files: &FileIndex) -> Result<Value, String> {
    let mut set = Map::new();
    set.insert("v".into(), json!(limits::VERSION));
    set.insert("askId".into(), json!(ask_id));
    if let Some(title) = args.title.filter(|t| !t.trim().is_empty()) {
        set.insert("title".into(), json!(title));
    }
    if let Some(intro) = args.intro.filter(|t| !t.trim().is_empty()) {
        set.insert("intro".into(), json!(intro));
    }
    let mut questions = Vec::with_capacity(args.questions.len());
    for (n, question) in args.questions.into_iter().enumerate() {
        let Value::Object(mut question) = question else {
            return Err(format!("question {} is not an object", n + 1));
        };
        question
            .entry("id")
            .or_insert_with(|| json!(format!("q{}", n + 1)));
        bounds(&mut question);
        if let Some(Value::Array(options)) = question.get_mut("options") {
            for (m, option) in options.iter_mut().enumerate() {
                let Value::Object(option) = option else {
                    return Err(format!(
                        "option {} of question {} is not an object",
                        m + 1,
                        n + 1
                    ));
                };
                option
                    .entry("id")
                    .or_insert_with(|| json!(format!("o{}", m + 1)));
                option.remove("explore");
                if let Some(attachments) = option.remove("attachments") {
                    option.insert("attachments".into(), attach(&attachments, files)?);
                }
            }
        }
        questions.push(Value::Object(question));
    }
    set.insert("questions".into(), Value::Array(questions));
    Ok(Value::Object(set))
}

/// Move the `code` of the options into the question's `description` (Markdown), for a client that did
/// not say it reads the member: it would refuse the whole set. The person still sees the code before
/// the options, each piece under its option's label.
fn code_in_words(set: &mut QuestionSet) -> Result<(), String> {
    use adam_questions::Spec;
    for question in &mut set.questions {
        let (Spec::Single { options } | Spec::Multiple { options, .. }) = &mut question.spec else {
            continue;
        };
        let mut words = question.description.clone().unwrap_or_default();
        let mut moved = false;
        for option in options {
            let Some(code) = option.code.take() else {
                continue;
            };
            moved = true;
            // Longer than any run of backticks inside, so that the code cannot end its own block.
            let inside = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
            let fence = "`".repeat(3.max(inside + 1));
            if !words.is_empty() {
                words.push_str("\n\n");
            }
            words.push_str(&format!(
                "{}:\n\n{fence}\n{}\n{fence}",
                option.label,
                code.trim_end()
            ));
        }
        if words.len() > limits::MAX_MARKDOWN_BYTES {
            return Err(format!(
                "this person's app shows an option's `code` only inside the question's `description`, and with it \
                 the description of `{}` is over 2 KiB. Shorten the code and call `questions` again.",
                question.id
            ));
        }
        if moved {
            question.description = Some(words);
        }
    }
    Ok(())
}

/// The bounds of a question in the type its kind takes, when the model wrote them in the other one that `parameters` allows
/// (`["integer", "string"]`): the whole numbers of a `multiple` question (`"max": "2"` is `2`), the decimal strings of a `number`
/// question (`"min": 0` is `"0"`). Without it such a set is refused, and a model that drops the bound to get past the refusal
/// leaves the person a limit in words only, which nothing enforces. Anything else is left for the set's checks to refuse.
fn bounds(question: &mut Map<String, Value>) {
    let kind = question
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    match kind.as_str() {
        "multiple" => {
            for name in ["min", "max"] {
                if let Some(Value::String(text)) = question.get(name)
                    && let Ok(n) = text.trim().parse::<u32>()
                {
                    question.insert(name.into(), json!(n));
                }
            }
        }
        "number" => {
            for name in ["min", "max", "step"] {
                if let Some(Value::Number(n)) = question.get(name) {
                    let text = n.to_string();
                    question.insert(name.into(), json!(text));
                }
            }
        }
        _ => {}
    }
}

/// `[{sha256, caption?}]` as file references.
fn attach(attachments: &Value, files: &FileIndex) -> Result<Value, String> {
    let Some(list) = attachments.as_array() else {
        return Err("`attachments` must be a list of {sha256, caption?}".to_owned());
    };
    let mut refs = Vec::with_capacity(list.len());
    for item in list {
        let sha = item
            .get("sha256")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)
            .ok_or("an attachment needs a `sha256`: the hash of a file you uploaded")?;
        let Some(mut file) = files.get(&sha) else {
            return Err(format!(
                "no file with sha256 {sha} was uploaded by you in this conversation: only a file \
                 you sent by reference can be attached to an option"
            ));
        };
        if file.filename.is_none() {
            file.filename = item
                .get("caption")
                .and_then(Value::as_str)
                .filter(|c| !c.trim().is_empty())
                .map(str::to_owned);
        }
        refs.push(serde_json::to_value(file).map_err(|e| e.to_string())?);
    }
    Ok(Value::Array(refs))
}

/// The set as numbered lines (a lone question with no title is not numbered) a person who sees no step
/// can read and answer in words.
pub(crate) fn readable(set: &QuestionSet) -> String {
    use adam_questions::Spec;
    let mut out = String::new();
    if let Some(title) = &set.title {
        out.push_str(title);
        out.push('\n');
    }
    // One question and no title is a plain question: no number in front of it.
    let numbered = set.questions.len() > 1 || set.title.is_some();
    for (n, q) in set.questions.iter().enumerate() {
        if numbered {
            out.push_str(&format!("{}. ", n + 1));
        }
        out.push_str(&q.prompt);
        if !q.required {
            out.push_str(" (optional)");
        }
        match &q.spec {
            Spec::Single { options } | Spec::Multiple { options, .. } => {
                let list: Vec<String> = options
                    .iter()
                    .map(|o| {
                        if o.recommended {
                            format!("{} (recommended)", o.label)
                        } else {
                            o.label.clone()
                        }
                    })
                    .collect();
                out.push_str(&format!(": {}, or your own answer", list.join(", ")));
                for option in options {
                    if let Some(code) = &option.code {
                        out.push_str(&format!("\n{}:", option.label));
                        for line in code.lines() {
                            out.push_str(&format!("\n    {line}"));
                        }
                    }
                }
            }
            Spec::Date { .. } => out.push_str(" (a day, YYYY-MM-DD)"),
            Spec::Number {
                unit: Some(unit), ..
            } => out.push_str(&format!(" (a number, in {unit})")),
            Spec::Number { .. } => out.push_str(" (a number)"),
            Spec::File { .. } => out.push_str(" (attach files)"),
            Spec::Text { .. } => {}
        }
        out.push('\n');
    }
    out.trim_end().to_owned()
}

/// What a message says to the pending set.
enum Checked {
    /// No answer data: the person's words, handed over as they are.
    Words,
    /// A good answer, or Not now: what the model reads.
    Summary(String),
    /// An answer that breaks a rule: the set is asked again.
    Refused(Refusal),
}

/// Read the answer in the inbound `payload` against `set`, with the checks of section 7 of the
/// contract: `Ok(None)` when the payload holds no answer data (the person's words),
/// `Ok(Some(answers))` for a good answer or Not now, and the code that refuses it otherwise.
///
/// The one reader of an answer: the tool's [`read_answer`](Tool::read_answer) calls it for an answer
/// that came as a data part, and `adam-engine`'s `answer_questions` calls it before it delivers a
/// typed one, so both refuse with the same code. The files an answer names are the ones the payload's
/// `files` carry, with their media types.
///
/// # Errors
///
/// The [`AnswerError`] of the rule the answer breaks.
pub fn read_answers(set: &QuestionSet, payload: &Value) -> Result<Option<Answers>, AnswerError> {
    // Words typed in the composer answer the set as words: the model reads them as they are.
    let Some(raw) = payload.get(ANSWER_KEY) else {
        return Ok(None);
    };
    if payload.get("answerParts").is_some() {
        return Err(not_offered("send one answer at a time"));
    }
    let Ok(answers) = serde_json::from_value::<Answers>(raw.clone()) else {
        return Err(not_offered("the answer is not readable"));
    };
    let sent: Vec<(String, String)> = payload
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some((
                f.get("fileId")?.as_str()?.to_owned(),
                f.get("mediaType")?.as_str()?.to_owned(),
            ))
        })
        .collect();
    let lookup = |id: &str| match sent.iter().find(|(file, _)| file == id) {
        Some((_, media)) => FileLookup::InThreadAs(media.clone()),
        None => FileLookup::NotInThread,
    };
    validate_answers_with(set, &answers, lookup)?;
    Ok(Some(answers))
}

/// An answer that is not one the contract takes.
fn not_offered(detail: &str) -> AnswerError {
    AnswerError {
        code: AnswerCode::NotOffered,
        question: None,
        detail: detail.to_owned(),
    }
}

/// Check the answer in `payload` against the pending set `ui`.
fn check_answer(ui: Option<&Value>, payload: &Value) -> Checked {
    let Some(set) = ui.and_then(|ui| serde_json::from_value::<QuestionSet>(ui.clone()).ok()) else {
        return Checked::Words;
    };
    match read_answers(&set, payload) {
        Ok(None) => Checked::Words,
        Ok(Some(answers)) if answers.skipped == Some(true) => {
            Checked::Summary(summary::skipped(&set))
        }
        Ok(Some(answers)) => Checked::Summary(summary::answered(&set, &answers)),
        Err(error) => {
            let rule = error.code.as_str();
            let text = format!(
                "I could not use that answer ({rule}): {}\n\n{}",
                error.detail,
                readable(&set)
            );
            let mut refusal = Refusal::new(text, serde_json::to_value(&set).ok(), rule.to_owned());
            if let Some(question) = error.question {
                refusal = refusal.about(question);
            }
            Checked::Refused(refusal)
        }
    }
}

/// [`Tool::read_answer`] for a tool whose question is a set of its own writing (the coder's consent
/// tools): the same check as `questions` makes, so an answer to another set is asked again and a
/// broken one is refused with its code.
#[must_use]
pub fn read_set_answer(ui: Option<&Value>, payload: &Value) -> AnswerCheck {
    match check_answer(ui, payload) {
        Checked::Words => AnswerCheck::Accept,
        Checked::Summary(text) => AnswerCheck::Read(text),
        Checked::Refused(refusal) => AnswerCheck::Refuse(refusal),
    }
}

/// What the answer in the inbound `payload` says to the pending set `ui`, as the summary the model
/// reads: `Some` for a good answer and for Not now, `None` for words, an answer that breaks a rule,
/// or a set that cannot be read. For a reader that must judge an answer before the run does (the
/// coder's consent), by the same check.
#[must_use]
pub fn answer_summary(ui: &Value, payload: &Value) -> Option<String> {
    match check_answer(Some(ui), payload) {
        Checked::Summary(text) => Some(text),
        Checked::Words | Checked::Refused(_) => None,
    }
}

#[async_trait]
impl Tool for Questions {
    /// Asks the person: the loop runs it alone whatever it says (ADR 0049).
    fn access(&self, _args: &Value) -> ToolAccess {
        ToolAccess::Alone
    }

    /// The step of a call is called "Ask you", and drawn as thinking.
    fn step_style(&self) -> StepStyle {
        StepStyle::default()
            .with_label("Ask you")
            .with_icon(StepIcon::Think)
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: QUESTIONS.to_owned(),
            description: DESCRIPTION.to_owned(),
            parameters: parameters(),
        }
    }

    fn asks_user(&self) -> bool {
        true
    }

    fn read_answer(
        &self,
        _call_id: &str,
        _args: &Value,
        ui: Option<&Value>,
        payload: &Value,
    ) -> AnswerCheck {
        read_set_answer(ui, payload)
    }

    async fn call(&self, ctx: &ToolCtx, args: Value) -> Result<ToolOutput, ToolError> {
        let args: Args = match parse_args(QUESTIONS, args) {
            Ok(args) => args,
            Err(refusal) => return Ok(refusal),
        };
        let json = match build(&ask_id(ctx.call_id()), args, &self.files) {
            Ok(json) => json,
            Err(problem) => return Ok(ToolOutput::error(problem)),
        };
        let mut set: QuestionSet = match serde_json::from_value(json) {
            Ok(set) => set,
            Err(problem) => {
                return Ok(ToolOutput::error(format!(
                    "the questions are not a valid set (unparsable): {problem}. Fix it and call \
                     `questions` again."
                )));
            }
        };
        if let Err(error) = set.validate() {
            return Ok(ToolOutput::error(format!(
                "the questions are refused ({}): {}. Fix it and call `questions` again.",
                error.code, error.detail
            )));
        }
        let text = readable(&set);
        let reads_code = ctx
            .context(CONTEXT_QUESTIONS)
            .is_some_and(|reads| reads["optionCode"] == Value::Bool(true));
        if !reads_code && let Err(problem) = code_in_words(&mut set) {
            return Ok(ToolOutput::error(problem));
        }
        let ui = serde_json::to_value(&set)
            .map_err(|e| ToolError::Permanent(format!("the set cannot be written: {e}")))?;
        Err(ToolError::needs_input_with_ui(text, ui))
    }
}
