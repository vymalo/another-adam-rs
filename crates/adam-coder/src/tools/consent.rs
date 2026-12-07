//! `request_repository { repo_url, reason }`, and what a person's yes means.
//!
//! The coder works on the repositories the person named, and on no other (see
//! [`named`](super::named)). When a task needs another one (to read from, or to change too), the
//! model does not get to decide: it calls this tool, which **asks the person**, with a question the
//! tool writes (it names the repository, and quotes the model's reason, capped), and only the
//! person's yes adds the repository to the ones `prepare_workspace` accepts.
//!
//! The sequence (tool, form, answer, grant, `prepare_workspace`) and the states of a repository
//! (`NotGranted`, `Asked`, `Granted`, `Refused`) are drawn in the crate's README, "The rules, in
//! code".
//!
//! **The model never grants.** The grant is recorded by the agent
//! ([`CoderAgent`](crate::CoderAgent)) from the conversation: the result of a
//! `request_repository` call is the person's answer, and it counts only for the repository named
//! in *that call's* argument, which is also the one the question named. An answer to a question the
//! model wrote itself (`questions`) grants nothing, however it is worded, and neither does anything
//! a tool printed.
//!
//! What an answer says (`answer_of`): the person picked the option `yes` of the set, which is a
//! **yes**, or the option `no`, which is a **no**. **Only the set's own answer counts**: it names the
//! set it was made on (`ask-<the call's id>`), and an answer to any other set is a stranger's
//! (`surface_of_answer`). Words never count, however they are worded: a bare `yes` answers whatever the
//! person was last asked, and a model can ask something else in the same turn. Anything else (`wait`,
//! `?`, a set that picked nothing) is **neither**: nothing is recorded, so a repository is not refused
//! for good by a message that did not refuse it, and the question can be asked again. The model still
//! gets the person's answer as the call's result, so it can answer it. A free-text answer still names
//! whatever repository it names, as every answer of the person does.
//!
//! **A reference is asked the same way and grants less.** With `reference`, the tool asks whether a
//! repository that a prepared repository's own `.agents/references.json` declared may be **read**
//! (never written): the question says which repository declared it, quotes what the declaration says,
//! and its yes is recorded under the subject `reference:<key>`, which never names the repository, so
//! `prepare_workspace` still refuses it. The address asked about is the declaration's, recorded when the
//! repository was prepared; one the model made up is refused.
//!
//! **No person, no question.** In a run another agent started (`ask_agent` of `thread-tools/v1`: a
//! message's grant named an asked agent, `adam_a2a_runtime::asked_by_an_agent`; once one did, for the
//! rest of the conversation), nobody can agree, so the consent tools ask nothing: `ask` returns an
//! error result the model can act on.

use adam::prelude::*;
use adam_a2a_runtime::{CONTEXT_CALLER, answered_set, asked_by_an_agent};
use adam_model::ToolCall;
use adam_ui::{QUESTIONS, ask_id, entries_any, only_choice};
use adam_workspace::{RepoRef, WorkspaceError};
use serde_json::{Value, json};

use super::create::{CREATE_REPOSITORY, CREATED_PREFIX, consent_of};
use super::named::key_of_argument;
use super::notes::RunNotes;
use super::{Outcome, ToolEnv, non_empty, notes_error};

/// The tool's name.
pub const REQUEST_REPOSITORY: &str = "request_repository";

/// The longest reason that is shown to the person, in characters: more is cut, with `…`.
pub const MAX_REASON_CHARS: usize = 300;

/// The id of the question of the set, and so the name of the entry the answer comes back on
/// (`- consent "..."`, then `  chose yes "..."`).
pub(crate) const QUESTION_ID: &str = "consent";

/// Whether the result of a call to `tool` is what the person said: `questions` (the model's own
/// question) and the tools whose question the tool wrote. These results are the person's words,
/// read for the repositories they name ([`CoderAgent`](crate::CoderAgent)). Of them only the
/// consent tools' answers can **grant**, and only for their own subject ([`answer_of`]).
pub(crate) fn is_answered_by_the_person(tool: &str) -> bool {
    tool == QUESTIONS || is_consent_tool(tool)
}

/// Whether `tool` asks the person a set of its own writing: a consent tool, and the merge.
pub(crate) fn asks_a_set(tool: &str) -> bool {
    is_consent_tool(tool) || tool == super::admin::MERGE_PULL_REQUEST
}

/// Whether `call` is a question about reading a repository as a reference. Its answer is a consent
/// to that and **names no repository**, whether it came back as a form or as words: the words of a
/// yes (`Yes, read acme/lib`) hold the address, and a person who typed them did not name it as the
/// repository to work on.
pub(crate) fn is_reference_question(call: &ToolCall) -> bool {
    call.name == REQUEST_REPOSITORY && reference_of(&call.arguments).is_some()
}

/// Whether `tool` asks a question of its own writing, whose answer is a consent.
pub(crate) fn is_consent_tool(tool: &str) -> bool {
    tool == REQUEST_REPOSITORY || tool == CREATE_REPOSITORY
}

/// What a consent tool asked the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    /// What the answer is recorded for: the repository's key for `request_repository`,
    /// `owner/name:private|public` for `create_repository`.
    pub subject: String,
}

/// What a call of a consent tool asked the person, from its arguments and the run's notes. `None`
/// when the arguments are not something that could have been asked (nothing was asked, so nothing
/// was answered): a question about a reference that no prepared repository declared at that address
/// was never put.
pub(crate) fn asked_by(tool: &str, arguments: &Value, notes: &RunNotes) -> Option<Asked> {
    match tool {
        REQUEST_REPOSITORY => {
            let url = arguments.get("repo_url")?.as_str()?;
            let key = key_of_argument(url)?;
            display_name(url)?;
            Some(if let Some(name) = reference_of(arguments) {
                // The branch is the declaration's, recorded when the repository was prepared.
                let (_, declared) = notes.declared_reference(name)?;
                if key_of_argument(&declared.url).as_deref() != Some(key.as_str()) {
                    return None;
                }
                Asked {
                    subject: reference_subject(&key, declared.branch.as_deref()),
                }
            } else {
                Asked { subject: key }
            })
        }
        CREATE_REPOSITORY => consent_of(arguments),
        _ => None,
    }
}

/// What `request_repository` says when nobody needs to be asked.
pub(crate) const ALREADY_GRANTED: &str =
    "That repository is already granted: call prepare_workspace with it. Nobody needs to be asked.";

/// Whether `text`, the result of a call to the consent tool `tool`, is that tool's own words (it
/// asked nobody) and not what the person answered: such a result is neither an answer nor the
/// person's words.
pub(crate) fn is_tools_own_result(tool: &str, text: &str) -> bool {
    match tool {
        REQUEST_REPOSITORY => text == ALREADY_GRANTED || text == REFERENCE_ALREADY_AGREED,
        CREATE_REPOSITORY => text.starts_with(CREATED_PREFIX),
        _ => false,
    }
}

/// How a repository is shown to the person: `owner/name` (a local repository: its name).
pub(crate) fn display_name(url: &str) -> Option<String> {
    let loc = RepoRef::new(url.trim(), "main").locate().ok()?;
    Some(if loc.is_local() {
        loc.name
    } else {
        format!("{}/{}", loc.owner, loc.name)
    })
}

/// The label of the option that says no to adding a repository.
pub(crate) const NO_LABEL: &str = "No";

/// The label of the option that says yes to adding `display`.
pub(crate) fn yes_label(display: &str) -> String {
    format!("Yes, add {display}")
}

/// What a subject starts with when the question was about reading a repository as a reference.
pub(crate) const REFERENCE_SUBJECT_PREFIX: &str = "reference:";

/// The subject of the consent to read the repository with `key` as a reference, at `branch` (`None`:
/// its default branch). Another branch of the same repository is another question.
pub(crate) fn reference_subject(key: &str, branch: Option<&str>) -> String {
    match branch {
        Some(branch) => format!("{REFERENCE_SUBJECT_PREFIX}{key}@{branch}"),
        None => format!("{REFERENCE_SUBJECT_PREFIX}{key}"),
    }
}

/// Whether `subject` is the consent to read a repository as a reference.
pub(crate) fn is_reference_subject(subject: &str) -> bool {
    subject.starts_with(REFERENCE_SUBJECT_PREFIX)
}

/// The name of the declared reference a `request_repository` call asks about, if it asks about one.
pub(crate) fn reference_of(arguments: &Value) -> Option<&str> {
    arguments
        .get("reference")?
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// The label of the option that says yes to reading `display`.
pub(crate) fn read_label(display: &str) -> String {
    format!("Yes, read {display}")
}

/// What `request_repository` says when a reference needs no question: the person agreed already.
pub(crate) const REFERENCE_ALREADY_AGREED: &str = "That reference is already agreed: read it with the file tools, passing its name as `repo`. Nobody needs to be asked.";

/// What an answer says to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Yes: it is recorded, and grants.
    Yes,
    /// No: it is recorded, and the question is not asked again.
    No,
    /// Anything else (`wait`, `?`, `yes please`): nothing is recorded.
    Neither,
}

/// What `answer` (what the person said, without the blocks marked `untrusted`) says to the question.
///
/// It is the summary of a set's answer (`adam_ui::entries_any`) that picked `yes` (or `no`) for the
/// question [`QUESTION_ID`] and nothing else for it. Words are never an answer, whatever they say:
/// nothing else is a yes or a no, and a set that picked nothing says neither.
pub(crate) fn answer_of(answer: &str) -> Answer {
    let Some(entries) = entries_any(answer.trim()) else {
        return Answer::Neither;
    };
    let mut ours = entries.iter().filter(|entry| entry.id == QUESTION_ID);
    let (Some(entry), None) = (ours.next(), ours.next()) else {
        return Answer::Neither;
    };
    match only_choice(entry) {
        Some("yes") => Answer::Yes,
        Some("no") => Answer::No,
        _ => Answer::Neither,
    }
}

/// How the text of an answer relates to the set `call` asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Surface {
    /// No line of it is an answer to a set: words the person wrote.
    Words,
    /// Every answer in it is for the set this very call asked (`ask-<its id>`).
    Own,
    /// An answer for another set, or for none the text names: an answer to a question that is not
    /// this call's, such as a set the model asked earlier and the screen still shows.
    Stranger,
}

/// Whether `text`, the result of `call` or the message answering it, is for the set `call` asked
/// ([`Surface`]). The set is named after the call's id (`questions` and the consent tools do), and an
/// answer names the set it was made on, so an answer to another set is never an answer to this
/// question, whatever its ids and values say.
pub(crate) fn surface_of_answer(call: &ToolCall, text: &str) -> Surface {
    let own = ask_id(&call.id);
    let mut found = false;
    for line in text.lines() {
        if let Some(set) = answered_set(line) {
            found = true;
            if set != Some(own.as_str()) {
                return Surface::Stranger;
            }
        }
    }
    if found { Surface::Own } else { Surface::Words }
}

/// What the id of the one question of the form `merge_pull_request` asks starts with.
pub const MERGE_QUESTION_PREFIX: &str = "merge-";

/// The value of the option of that form that says to merge.
pub const MERGE: &str = "merge";

/// The value of the option of that form that says not now.
pub const NOT_NOW: &str = "not_now";

/// The id of the one question of the form `merge_pull_request` asks, and so what a yes to it is a
/// yes to: `merge-` and 40 hexadecimal digits of a digest of the repository's key, the pull
/// request's number, its head commit `sha`, whether it is merged with checks that did not pass
/// (`red`), the merge `method` and whether its branch is deleted. A pull request whose head moved, or
/// whose checks changed for the worse, has another question, and so has a call for another method.
pub fn merge_question(
    key: &str,
    number: u64,
    sha: &str,
    red: bool,
    method: &str,
    delete_branch: bool,
) -> String {
    use sha2::{Digest as _, Sha256};
    let mut hash = Sha256::new();
    for part in [
        key,
        &number.to_string(),
        sha,
        if red { "red" } else { "green" },
        method,
        if delete_branch { "delete" } else { "keep" },
    ] {
        hash.update(part.len().to_string().as_bytes());
        hash.update(b":");
        hash.update(part.as_bytes());
    }
    let digest = hash.finalize();
    let hex: String = digest.iter().take(20).map(|b| format!("{b:02x}")).collect();
    format!("{MERGE_QUESTION_PREFIX}{hex}")
}

/// The question id and the answer in `answer`, the text of the answer to a `merge_pull_request`
/// call, when it is the answer of that call's own set to the one question the tool asks: `Some((id,
/// true))` for the option [`MERGE`], `Some((id, false))` for [`NOT_NOW`]. Anything else is `None`:
/// words, an answer for another set, more than the one question, a written answer, another option.
/// **Only this set's own answer is a yes to a merge**: no message of the person's, however it is
/// worded, and no set the model asked.
pub(crate) fn merge_answer(call: &ToolCall, answer: &str) -> Option<(String, bool)> {
    let answer = answer.trim();
    if surface_of_answer(call, answer) != Surface::Own {
        return None;
    }
    let entries = entries_any(answer)?;
    let [entry] = entries.as_slice() else {
        return None;
    };
    let plain = |token: &str| {
        !token.is_empty()
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
    };
    if !entry.id.starts_with(MERGE_QUESTION_PREFIX) || !plain(&entry.id) {
        return None;
    }
    match only_choice(entry)? {
        MERGE => Some((entry.id.clone(), true)),
        NOT_NOW => Some((entry.id.clone(), false)),
        _ => None,
    }
}

/// `reason` as one line the person reads inside quotes: whitespace collapsed, quotes made single,
/// at most [`MAX_REASON_CHARS`] characters.
pub(crate) fn quoted_reason(reason: &str) -> String {
    let flat = reason
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('"', "'");
    let mut out: String = flat.chars().take(MAX_REASON_CHARS).collect();
    if flat.chars().count() > MAX_REASON_CHARS {
        out.push('…');
    }
    out
}

/// The arguments of `questions` for a question with two answers: `lead` is the sentence the person
/// reads first and `why` what the agent says to justify asking (both open the set), `title` its heading,
/// `ask` the question itself, `yes` and `no` the labels of its two options.
pub(crate) fn yes_no(lead: &str, title: &str, why: &str, ask: &str, yes: &str, no: &str) -> Value {
    json!({
        "title": title,
        "intro": format!("{lead}\n\n{why}"),
        "questions": [{
            "id": QUESTION_ID,
            "kind": "single",
            "prompt": ask,
            "options": [
                {"id": "yes", "label": yes},
                {"id": "no", "label": no},
            ],
        }],
    })
}

/// How the error result begins that a consent tool gives in a run with no person behind it.
pub const NO_PERSON: &str = "No person is in this conversation";

/// What a consent tool says instead of asking, in a run another agent started: nobody could agree
/// to `what` (`adding acme/lib to this workspace`).
pub(crate) fn nobody_to_agree(what: &str) -> String {
    format!(
        "{NO_PERSON}: another agent asked you, so nobody can agree to {what}, and nobody was asked. \
         Do not ask again and do not try another way: carry on without it, or end your answer by \
         saying that it needs the person's yes, so that the agent that asked you can ask them."
    )
}

/// Park the run on the question `args` (the arguments of `questions`): the same tool the model uses,
/// so a client sees one kind of question.
///
/// **Not in a run another agent started** (the run's context names an asked agent,
/// `adam_a2a_runtime::asked_by_an_agent`, or a message of the conversation ever did,
/// `RunNotes::asked_by_an_agent`): nobody there can agree, and the asking model could answer a
/// question that went out as text with the yes label it reads in it. The tool then returns
/// [`nobody_to_agree`]`(what)` as an error result and nothing is asked.
pub(crate) async fn ask(env: &ToolEnv, ctx: &ToolCtx, args: Value, what: &str) -> Outcome {
    let run = ctx.root_run_id().to_string();
    if asked_by_an_agent(ctx.context(CONTEXT_CALLER))
        || env
            .notes
            .load(&run)
            .await
            .map_err(|e| notes_error(&e))?
            .asked_by_an_agent
    {
        return Ok(ToolOutput::error(nobody_to_agree(what)));
    }
    let tools = env.ui.tools();
    let Some(questions) = tools.get(QUESTIONS) else {
        return Ok(ToolOutput::error(
            "there is no way to ask the person in this deployment",
        ));
    };
    questions.call(ctx, args).await
}

/// Ask the person whether another repository may join this workspace. Use it when the task needs a
/// repository the person did not name: to read something from it, or to change it too. The person
/// is asked a yes or no question that this tool writes, with your reason, and only a yes adds the
/// repository: then call prepare_workspace with it. A no is final for this task: do not ask again
/// for the same repository and do not look for another way to change it. To read a repository that a
/// repository you prepared lists as a reference (its result says so), pass that reference's name as
/// `reference` and its address as `repo_url`: a yes lets you read it with the file tools, passing the
/// name as `repo`, and never lets you change it.
#[tool(
    asks_user,
    label = "Ask to use a repository",
    icon = "think",
    parallel = "exclusive"
)]
pub async fn request_repository(
    env: State<ToolEnv>,
    ctx: &ToolCtx,
    /// https://github.com/<owner>/<repo>
    repo_url: String,
    /// Why the task needs this repository, in one plain sentence (at most 300 characters). The person reads it.
    reason: String,
    /// The name of a reference a prepared repository listed, to read it and never change it. Leave out to ask to add the repository to work on.
    reference: Option<String>,
) -> Outcome {
    let Some(url) = non_empty(&repo_url) else {
        return Ok(ToolOutput::error("repo_url is required"));
    };
    let Some(reason) = non_empty(&reason) else {
        return Ok(ToolOutput::error(
            "reason is required: say in one sentence why the task needs this repository",
        ));
    };
    // The question is shown to the person, so only an address that is one is shown: no whitespace
    // or control character can carry a second line into it.
    let (Some(key), Some(display)) = (key_of_argument(url), display_name(url)) else {
        return Ok(ToolOutput::error(
            "repo_url must be a repository address (https://<host>/<owner>/<repo>)",
        ));
    };
    if !url.chars().all(|c| c.is_ascii_graphic()) {
        return Ok(ToolOutput::error(
            "repo_url must be a repository address without spaces or control characters",
        ));
    }
    if let Some(name) = reference.as_deref().and_then(non_empty) {
        return super::references::ask_to_read(&env, ctx, url, reason, name).await;
    }
    // A repository that could never be added is not worth asking about.
    if let Err(e) = env.workspaces.check_repository(&RepoRef::new(url, "main")) {
        return Ok(match e {
            WorkspaceError::Invalid(why) => ToolOutput::error(format!(
                "{display} cannot be added to this workspace: {why}. Do not ask the person about it."
            )),
            other => ToolOutput::error(other.to_string()),
        });
    }

    let run = ctx.root_run_id().to_string();
    let notes = env.notes.load(&run).await.map_err(|e| notes_error(&e))?;
    // The person's tier is the consent: at `bypass` no form is shown, and a bare name that the
    // `auto` tier counts as named needs no question either.
    if env.is_granted(ctx, &notes, &key).await {
        return Ok(ToolOutput::text(ALREADY_GRANTED));
    }
    if notes.declined(REQUEST_REPOSITORY, &key) {
        return Ok(ToolOutput::error(format!(
            "The person declined to add {display} to this workspace. Do not ask again and do not \
             try another way: carry on without it, or tell the person what you cannot do."
        )));
    }

    // The set opens with the lead and `why`.
    let lead = format!("May I add the repository {display} ({url}) to this workspace?");
    let why = format!("The agent says why: \"{}\"", quoted_reason(reason));
    ask(
        &env,
        ctx,
        yes_no(
            &lead,
            "Add a repository to this workspace",
            &why,
            &format!("Add {display} to this workspace?"),
            &yes_label(&display),
            NO_LABEL,
        ),
        &format!("adding {display} to this workspace"),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(answer: &str) -> Answer {
        answer_of(answer)
    }

    /// The summary of an answer to the set `ask` with the entries `lines` under it.
    fn summary(ask: &str, lines: &str) -> String {
        format!("The person answered your questions ({ask}):\n{lines}")
    }

    const YES: &str = "- consent \"Add acme/lib?\"\n  chose yes \"Yes, add acme/lib\"";

    #[test]
    fn the_set_answers_only_when_it_picked_yes_or_no_for_the_consent_question() {
        assert_eq!(said(&summary("ask-c1", YES)), Answer::Yes);
        assert_eq!(said(&format!("{}\n", summary("ask-c1", YES))), Answer::Yes);
        assert_eq!(
            said(&summary("ask-c1", "- consent \"Add?\"\n  chose no \"No\"")),
            Answer::No
        );
        for neither in [
            summary(
                "ask-c1",
                "- consent \"Add?\"\n  chose yes \"Yes, add acme/lib\"\n  chose no \"No\"",
            ),
            summary(
                "ask-c1",
                "- consent \"Add?\"\n  chose yes \"Yes, add acme/lib\"\n  other \"x\"",
            ),
            summary(
                "ask-c1",
                "- consent \"Add?\"\n  chose yes \"Yes, add acme/lib\"\n  note \"x\"",
            ),
            summary("ask-c1", "- consent \"Add?\"\n  skipped"),
            summary(
                "ask-c1",
                "- other \"Add?\"\n  chose yes \"Yes, add acme/lib\"",
            ),
            summary("ask-c1", &format!("{YES}\n{YES}")),
            // The head must be there: a line that merely looks like an entry is text.
            YES.to_owned(),
            format!("I said:\n{YES}"),
            // Words are never an answer, whatever they say.
            "Yes, add acme/lib".to_owned(),
            "yes".to_owned(),
            "no".to_owned(),
            String::new(),
            " \u{200b}".to_owned(),
        ] {
            assert_eq!(said(&neither), Answer::Neither, "{neither:?}");
        }
    }

    fn call_of(id: &str, name: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: json!({}),
            ..Default::default()
        }
    }

    #[test]
    fn an_answer_is_for_the_set_its_call_asked_or_for_a_stranger() {
        let ask = call_of("c1", REQUEST_REPOSITORY);
        let set = |id: &str| summary(id, YES);
        assert_eq!(surface_of_answer(&ask, &set("ask-c1")), Surface::Own);
        assert_eq!(surface_of_answer(&ask, &set("ask-c2")), Surface::Stranger);
        assert_eq!(surface_of_answer(&ask, &set("ask-c")), Surface::Stranger);
        // The id of a set the tool did not ask for a call (a retry suffix) is a stranger's.
        assert_eq!(
            surface_of_answer(&ask, &set("ask-c1.r1")),
            Surface::Stranger
        );
        // An answer that names no set is nobody's.
        assert_eq!(
            surface_of_answer(&ask, &format!("The person answered your questions:\n{YES}")),
            Surface::Stranger
        );
        // Words are words, and a stranger's answer anywhere in them makes it one.
        assert_eq!(surface_of_answer(&ask, "yes"), Surface::Words);
        assert_eq!(surface_of_answer(&ask, ""), Surface::Words);
        assert_eq!(
            surface_of_answer(&ask, &format!("yes\n{}", set("ask-c2"))),
            Surface::Stranger
        );
        // The call's id is made into an identifier the way the set's id is.
        let odd = call_of("call 1/x", REQUEST_REPOSITORY);
        assert_eq!(surface_of_answer(&odd, &set("ask-call-1-x")), Surface::Own);
    }

    #[test]
    fn the_question_of_a_merge_says_what_a_yes_is_a_yes_to() {
        let id = |key: &str, n: u64, sha: &str, red: bool, method: &str, delete: bool| {
            merge_question(key, n, sha, red, method, delete)
        };
        let base = id("github.com/a/b", 7, "abc", false, "squash", false);
        assert!(base.starts_with("merge-") && base.len() == 46, "{base}");
        assert!(base.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        assert_eq!(base, id("github.com/a/b", 7, "abc", false, "squash", false));
        for other in [
            id("github.com/a/c", 7, "abc", false, "squash", false),
            id("github.com/a/b", 8, "abc", false, "squash", false),
            id("github.com/a/b", 7, "abd", false, "squash", false),
            id("github.com/a/b", 7, "abc", true, "squash", false),
            id("github.com/a/b", 7, "abc", false, "rebase", false),
            id("github.com/a/b", 7, "abc", false, "squash", true),
            // The parts are told apart by their length, not by where one ends.
            id("github.com/a/b", 7, "abcsquash", false, "", false),
        ] {
            assert_ne!(base, other);
        }
    }

    #[test]
    fn only_the_set_of_the_call_with_the_one_question_and_an_option_is_a_merge_answer() {
        let call = call_of("m1", "merge_pull_request");
        let id = merge_question("github.com/a/b", 7, "abc", false, "squash", false);
        let set = |ask: &str, lines: &str| summary(ask, lines);
        let chose = |option: &str| format!("- {id} \"Merge a/b#7?\"\n  chose {option} \"Label\"");
        assert_eq!(
            merge_answer(&call, &set("ask-m1", &chose("merge"))),
            Some((id.clone(), true))
        );
        assert_eq!(
            merge_answer(&call, &format!("{}\n", set("ask-m1", &chose("not_now")))),
            Some((id.clone(), false))
        );
        for no in [
            set("ask-m2", &chose("merge")),
            format!("The person answered your questions:\n{}", chose("merge")),
            chose("merge"),
            format!("merge\n{}", chose("merge")),
            "merge".to_owned(),
            set("ask-m1", &chose("yes")),
            set("ask-m1", &format!("{}\n  other \"x\"", chose("merge"))),
            set("ask-m1", &format!("{}\n  value \"x\"", chose("merge"))),
            set(
                "ask-m1",
                &format!("{}\n  chose not_now \"Not now\"", chose("merge")),
            ),
            set("ask-m1", &format!("- {id} \"Q\"\n  skipped")),
            set("ask-m1", "- consent \"Q\"\n  chose merge \"Merge\""),
            set(
                "ask-m1",
                &format!("{}\n- other \"Q\"\n  chose merge \"Merge\"", chose("merge")),
            ),
            set("ask-m1", ""),
        ] {
            assert_eq!(merge_answer(&call, &no), None, "{no:?}");
        }
    }

    #[test]
    fn a_reason_is_one_short_quoted_line() {
        assert_eq!(
            quoted_reason("  the greeting\n lives in \"greeting.txt\" there "),
            "the greeting lives in 'greeting.txt' there"
        );
        let long = "x".repeat(MAX_REASON_CHARS + 50);
        let cut = quoted_reason(&long);
        assert_eq!(cut.chars().count(), MAX_REASON_CHARS + 1);
        assert!(cut.ends_with('…'));
        let exact = "y".repeat(MAX_REASON_CHARS);
        assert_eq!(quoted_reason(&exact), exact, "not cut at the limit");
    }

    #[test]
    fn a_repository_is_shown_as_owner_and_name() {
        assert_eq!(
            display_name("https://github.com/Acme/Lib.git").as_deref(),
            Some("Acme/Lib")
        );
        assert_eq!(
            display_name("http://git-server:8080/local/library.git").as_deref(),
            Some("local/library")
        );
        assert_eq!(
            display_name("/srv/git/sandbox.git").as_deref(),
            Some("sandbox")
        );
        assert_eq!(display_name("acme/lib"), None);
        assert_eq!(yes_label("acme/lib"), "Yes, add acme/lib");
    }

    #[test]
    fn the_question_has_two_options_and_one_set_question() {
        let args = yes_no(
            "May I?",
            "Add it",
            "Because.",
            "Add it?",
            "Yes, add it",
            "No",
        );
        assert_eq!(args["title"], "Add it");
        assert_eq!(args["intro"], "May I?\n\nBecause.");
        let questions = args["questions"].as_array().unwrap();
        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0]["id"], QUESTION_ID);
        assert_eq!(questions[0]["kind"], "single");
        assert_eq!(questions[0]["prompt"], "Add it?");
        assert_eq!(
            questions[0]["options"],
            json!([{"id": "yes", "label": "Yes, add it"}, {"id": "no", "label": "No"}])
        );
    }

    #[test]
    fn a_question_about_a_reference_is_for_its_repository_and_branch_and_none_other() {
        use super::super::notes::{DeclaredReference, RepoReferencesNote};
        let mut notes = RunNotes::default();
        let declare = |name: &str, branch: Option<&str>| DeclaredReference {
            name: name.to_owned(),
            url: "https://github.com/acme/lib".to_owned(),
            branch: branch.map(str::to_owned),
            description: "d".to_owned(),
        };
        notes.repo_references.insert(
            "app".to_owned(),
            RepoReferencesNote {
                references: vec![declare("lib", None), declare("lib-dev", Some("dev"))],
                ..RepoReferencesNote::default()
            },
        );
        let asking = |url: &str, reference: &str| json!({"repo_url": url, "reason": "r", "reference": reference});
        let lib = "https://github.com/acme/lib";
        let subject = |reference: &str| {
            asked_by(REQUEST_REPOSITORY, &asking(lib, reference), &notes).map(|a| a.subject)
        };
        assert_eq!(
            subject("lib").as_deref(),
            Some("reference:github.com/acme/lib")
        );
        assert_eq!(
            subject("lib-dev").as_deref(),
            Some("reference:github.com/acme/lib@dev"),
            "another branch is another question"
        );
        // Nothing was asked: no declaration of that name, or one at another address.
        assert_eq!(subject("nope"), None);
        assert_eq!(
            asked_by(
                REQUEST_REPOSITORY,
                &asking("https://github.com/acme/other", "lib"),
                &notes
            ),
            None
        );
        // A repository's own question is its key, as before, whatever the notes hold.
        let plain = asked_by(
            REQUEST_REPOSITORY,
            &json!({"repo_url": lib, "reason": "r"}),
            &notes,
        )
        .unwrap();
        assert_eq!(plain.subject, "github.com/acme/lib");
    }

    #[test]
    fn only_these_tools_results_are_the_persons_words() {
        assert!(is_answered_by_the_person("questions"));
        assert!(is_answered_by_the_person("request_repository"));
        assert!(is_answered_by_the_person("create_repository"));
        assert!(!is_answered_by_the_person("read_file"));
        assert!(!is_answered_by_the_person("prepare_workspace"));
        assert!(is_consent_tool("request_repository") && is_consent_tool("create_repository"));
        assert!(!is_consent_tool("questions"));
    }
}
