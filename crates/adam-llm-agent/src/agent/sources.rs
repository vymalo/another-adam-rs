//! Tool sources and the system prompt.

use super::*;

/// Whether the history holds a call that started a session or sent to one.
pub(super) fn has_started_session(state: &Conversation) -> bool {
    // A compaction that cut the call away says so: the run still waits for, and cancels, the
    // sessions it started.
    state.compactions.iter().any(|c| c.sessions)
        || state.messages.iter().any(|m| {
            m.tool_calls()
                .iter()
                .any(|c| c.name == SUBAGENT_START || c.name == SUBAGENT_SEND)
        })
}

/// What the tool sources add to a request: their tools (refined, minus what a source holds back) and
/// their instructions. The one place both the model turn and the summary request read them, so the
/// head of the two is the same bytes. Returns what the sources said of the tools they offered.
///
/// Last, with `inject`, every tool's schema gets the optional `after_previous` (see [`order`]); the names
/// of the tools whose own schema has one are returned beside the notes, and the turn records them.
pub(super) async fn apply_sources(
    sources: &[DynToolSource],
    source_ctx: Option<&SourceCtx>,
    narrowing: &SessionNarrowing,
    request: &mut ModelRequest,
    inject: bool,
) -> Sourced {
    let (notes, offered, carried, restricted, words) = match source_ctx {
        Some(source_ctx) => offered_by(sources, source_ctx, narrowing, request).await,
        None => {
            // No sources, but a session's `tools` and `deny_tools` hold all the same.
            narrowing.retain(&mut request.tools);
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new())
        }
    };
    let own = order::prepare(&mut request.tools, inject);
    Sourced {
        notes,
        own_order: own,
        offered,
        carried,
        restricted,
        words,
    }
}

/// What [`apply_sources`] read of the request: the notes of the sources, the tools whose schema has
/// `after_previous`, the loaded tools the request carried **before** and **after** a source
/// withheld any, and the tools a source **restricts** on this message. A restricted tool stays in
/// `request.tools` (the array of a run is never edited, ADR 0097); a tool a source does not offer
/// is already out of it.
pub(super) struct Sourced {
    pub(super) notes: Vec<ToolNote>,
    pub(super) own_order: Vec<String>,
    pub(super) offered: Vec<String>,
    pub(super) carried: Vec<String>,
    pub(super) restricted: Vec<String>,
    /// What the sources say to the instructions now, one part each ([`instructed`]). **Not** in
    /// `request.system`: [`settle_words`] decides what the prompt of the call is.
    pub(super) words: Vec<String>,
}

/// Whether a tool added after a run's first call is a suffix of the tools array (`true`) or a
/// record in the input (`false`), for the wire and the model's profile. The match is closed on
/// purpose: a new wire fails to compile here until its cache rule is written down (ADR 0097,
/// decision 4).
///
/// * Chat Completions has no place in the history for a tool: the array grows by a suffix, which
///   the provider's prefix cache survives as a tail (`tools_appended` records the turn).
/// * Responses keeps the array whole and declares the tool in an `additional_tools` item, **only
///   for a model whose profile says `additionalTools: true`**. An endpoint that does not know the
///   item (llama.cpp refuses it: "Cannot determine type of 'item'") gets the suffix, as on chat.
///   Nothing is assumed from the endpoint's name.
/// * Anthropic (slice W5) takes a suffix of the array too, and its client marks the tools the
///   history records as added (`Message::ToolsAdded`) `defer_loading: true` when it has a tool
///   search tool, which keeps the cache (a deferred tool is not in the prefix); without one the
///   suffix costs what it costs on chat.
pub(super) fn additions_extend_array(
    wire: adam_model::Wire,
    profile: Option<&adam_model::ModelProfile>,
) -> bool {
    match wire {
        adam_model::Wire::Chat | adam_model::Wire::Anthropic => true,
        adam_model::Wire::Responses => {
            !profile.is_some_and(|profile| profile.additional_tools == Some(true))
        }
    }
}

/// The tools array a request of this run sends: the run's fixed array and, on a wire whose
/// additions extend the array, what the history records as added.
pub(super) fn sent_array(fixed: &[ToolSpec], added: &[ToolSpec], extend: bool) -> Vec<ToolSpec> {
    let mut out = fixed.to_vec();
    if extend {
        out.extend(added.iter().cloned());
    }
    out
}

/// What the model is told when the words in force change after the run's first call: the lead-in
/// of a [`Message::WordsAdded`] record. The record is complete text, so every wire sends the same
/// words.
pub(super) const WORDS_ADDED_LEAD: &str = "Instructions added during this run. They apply from here on, with \
the weight of the system prompt:";

/// The line before the headings of the words a [`Message::WordsAdded`] record takes back.
pub(super) const WORDS_ENDED_LEAD: &str = "These instructions no longer apply:";

/// The first line of a part of words, cut to a heading's length: how a record names what it takes back.
pub(super) fn words_heading(part: &str) -> String {
    let line = part.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let line = line.trim();
    match line.char_indices().nth(80) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

/// The text of the record of a change of the words in force, or `None` when nothing changed.
pub(super) fn words_record(now: &[String], told: &[String]) -> Option<String> {
    let added: Vec<&String> = now.iter().filter(|part| !told.contains(part)).collect();
    let ended: Vec<&String> = told.iter().filter(|part| !now.contains(part)).collect();
    if added.is_empty() && ended.is_empty() {
        return None;
    }
    let mut text = String::new();
    if !ended.is_empty() {
        text.push_str(WORDS_ENDED_LEAD);
        for part in &ended {
            text.push_str("\n- ");
            text.push_str(&words_heading(part));
        }
    }
    if !added.is_empty() {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(WORDS_ADDED_LEAD);
        for part in &added {
            text.push_str("\n\n");
            text.push_str(part);
        }
    }
    Some(text)
}

/// A change of the words in force, as the turn records it: the text of the record in the history and
/// the parts in force after it. Both are written together, or neither (an answer that did not read a
/// message that arrived leaves them to the next call, which finds the change again).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct WordsChange {
    pub(super) text: String,
    pub(super) now: Vec<String>,
}

/// What a model call's system prompt is.
pub(super) struct SettledWords {
    /// The prompt to send.
    pub(super) system: Option<String>,
    /// The prompt the run starts with, when this is its first call (or the first since a journal
    /// that held none, or since the agent's own text changed): to be written to
    /// [`Conversation::fixed_system`].
    pub(super) fixed: Option<FixedSystem>,
    /// What the sources say now, when it differs from what the run has told the model.
    pub(super) change: Option<WordsChange>,
}

/// Decide the system prompt of one model call (ADR 0097, slice W3b): `base` is the agent's own text
/// now and `parts` what the sources say to the instructions now.
///
/// * First call: the prompt is `base` and the parts, and it is the run's from here on.
/// * Later: the prompt is the fixed one, byte for byte; the difference between the parts now and the
///   ones in force is a **record** in the history (a load's words, a mode the message picked, a mode
///   it left), never an edit of the prompt.
pub(super) fn settle_words(
    base: Option<&str>,
    parts: &[String],
    fixed: Option<&FixedSystem>,
) -> SettledWords {
    match fixed.filter(|fixed| fixed.is_of(base)) {
        None => {
            let first = FixedSystem::first(base, parts.to_vec());
            SettledWords {
                system: first.sent(),
                fixed: Some(first),
                change: None,
            }
        }
        Some(fixed) => SettledWords {
            system: fixed.sent(),
            fixed: None,
            change: words_record(parts, &fixed.words).map(|text| WordsChange {
                text,
                now: parts.to_vec(),
            }),
        },
    }
}

/// What a model call's tools are, once the sources have said what they offer now.
pub(super) struct Settled {
    /// The array to send.
    pub(super) array: Vec<ToolSpec>,
    /// The array the run starts with, when this is its first call (or the first since a journal
    /// that did not record one): to be written to [`Conversation::fixed_tools`].
    pub(super) fixed: Option<Vec<ToolSpec>>,
    /// The tools this call adds to what the run had: recorded in the history, in front of the
    /// answer, as [`Message::ToolsAdded`].
    pub(super) added: Vec<ToolSpec>,
    /// The choice to send: the request's own, narrowed to the allowed set when a source restricts.
    pub(super) choice: ToolChoice,
    /// The names of every tool the model has (the array and what was added), for the carried set.
    pub(super) in_play: Vec<String>,
    /// Whether the array this request sends is longer than the one before it.
    pub(super) grew: bool,
}

/// Decide the tools of one model call (ADR 0097, decision 4): `current` is what the sources offer
/// now, `restricted` what they hold back without taking it out of the array.
///
/// * First call: the array is `current`, and it is the run's from here on.
/// * Later: the array is the fixed one; a tool in `current` that the run does not have is an
///   **addition**, never an insertion; a tool the sources stopped offering stays listed and its
///   call is refused.
/// * Restriction: the allowed set is every tool in play that the sources still offer and do not
///   restrict. The model is not told: it is the choice that narrows, on the wire that has the
///   member, and the refusal at call time on every wire.
pub(super) fn settle_tools(
    current: &[ToolSpec],
    restricted: &[String],
    fixed: &[ToolSpec],
    added_before: &[ToolSpec],
    extend: bool,
    choice: &ToolChoice,
) -> Settled {
    let (base, added, first) = if fixed.is_empty() {
        (current.to_vec(), Vec::new(), true)
    } else {
        let known = |name: &str| {
            fixed
                .iter()
                .chain(added_before)
                .any(|spec| spec.name == name)
        };
        let added: Vec<ToolSpec> = current
            .iter()
            .filter(|spec| !known(&spec.name))
            .cloned()
            .collect();
        (fixed.to_vec(), added, false)
    };
    let mut all_added: Vec<ToolSpec> = added_before.to_vec();
    all_added.extend(added.iter().cloned());
    let array = sent_array(&base, &all_added, extend);
    let in_play: Vec<String> = base
        .iter()
        .chain(all_added.iter())
        .map(|spec| spec.name.clone())
        .collect();
    let allowed: Vec<String> = in_play
        .iter()
        .filter(|name| current.iter().any(|spec| &spec.name == *name) && !restricted.contains(name))
        .cloned()
        .collect();
    let choice = match choice {
        ToolChoice::Auto if !in_play.is_empty() && allowed.is_empty() => ToolChoice::None,
        ToolChoice::Auto if allowed.len() < in_play.len() => ToolChoice::Allowed(allowed),
        other => other.clone(),
    };
    Settled {
        grew: !added.is_empty() && extend,
        fixed: first.then(|| base.clone()),
        added,
        array,
        choice,
        in_play,
    }
}

/// The loaded tools `request` carries, in the run's load order.
pub(super) fn carried_loaded(source_ctx: &SourceCtx, request: &ModelRequest) -> Vec<String> {
    source_ctx
        .loaded()
        .iter()
        .flat_map(|one| one.tools.iter())
        .filter(|tool| request.tools.iter().any(|spec| spec.name == tool.as_str()))
        .cloned()
        .collect()
}

/// The heading a session's `instructions` are rendered under (ADR 0054, decision 4): they follow the
/// folder's own text, and the text above wins — which is what the heading says.
pub(super) const SESSION_INSTRUCTIONS_HEADING: &str = "## Instructions from the parent agent or the person\n\n\
They are added to the instructions above, which take precedence over them.\n\n";

/// `system` with the session's `instructions` after it, when the round's header carries any: a
/// session's text never replaces the folder's, it follows it under the heading.
pub(super) fn with_session_instructions(
    system: Option<String>,
    config: Option<&adam_runtime::SessionConfig>,
) -> Option<String> {
    let Some(text) = config
        .and_then(|c| c.instructions.as_deref())
        .map(str::trim)
        .filter(|t| !t.is_empty())
    else {
        return system;
    };
    Some(match system {
        Some(own) if !own.trim().is_empty() => {
            format!("{own}\n\n{SESSION_INSTRUCTIONS_HEADING}{text}")
        }
        _ => format!("{SESSION_INSTRUCTIONS_HEADING}{text}"),
    })
}

/// The sources' part of [`apply_sources`], and what a session's narrowing holds back.
pub(super) async fn offered_by(
    sources: &[DynToolSource],
    source_ctx: &SourceCtx,
    narrowing: &SessionNarrowing,
    request: &mut ModelRequest,
) -> (
    Vec<ToolNote>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
) {
    let (more, notes) = offered(sources, source_ctx, &request.tools).await;
    request.tools.extend(more);
    // What a source has already given the run during itself goes at the end, after everything:
    // a load appends to the tools array and never inserts into it, so the request before is a byte
    // prefix of this one (ADR 0044, decision 1). The copy it had in place is taken out.
    let appended = appended_by(sources, source_ctx).await;
    if !appended.is_empty() {
        let names: Vec<&str> = appended.iter().map(|spec| spec.name.as_str()).collect();
        request
            .tools
            .retain(|spec| !names.contains(&spec.name.as_str()));
        request.tools.extend(appended);
    }
    refined(sources, source_ctx, &mut request.tools).await;
    // What the sources still hold, before the tier holds anything back: a tool it hides on this
    // message is not one the run lost, while a tool a group no longer holds is. A source that does
    // not track its loaded tools falls back to what the request carried before the withhold.
    // A tool a tracking source still holds is kept even when the request does not carry it this
    // turn (its source could not list it): only a source that does not track falls back to what
    // the request carried.
    let offered = match crate::source::loaded_offered(sources, source_ctx).await {
        (tools, true) => tools,
        (tracked, false) => {
            let mut tools = carried_loaded(source_ctx, request);
            for tool in tracked {
                if !tools.contains(&tool) {
                    tools.push(tool);
                }
            }
            tools
        }
    };
    // What a source holds back is not shown, the agent's own tools included.
    let names: Vec<&str> = request.tools.iter().map(|t| t.name.as_str()).collect();
    let held = withheld(narrowing, sources, source_ctx, &names).await;
    // A tool a source does not offer leaves the array; one it restricts stays in it, and the run
    // refuses its call (and a wire with an allowed set leaves it out of the set): the tier and a
    // mode narrow what may be called, never the array the cache was made from (ADR 0097).
    let restricted: Vec<String> = held
        .iter()
        .filter(|h| !h.is_unlisted())
        .map(|h| h.tool.clone())
        .collect();
    if held.iter().any(Withheld::is_unlisted) {
        request
            .tools
            .retain(|t| !held.iter().any(|h| h.is_unlisted() && h.tool == t.name));
    }
    let carried = carried_loaded(source_ctx, request);
    // What the sources add to the instructions (the agents a person mentioned, a mode, a group the
    // run loaded): the parts, for the loop to compare with what the run has told the model.
    let words = instructed(sources, source_ctx).await;
    (notes, offered, carried, restricted, words)
}

/// The summary call of a compaction as the journal records it: the summary (none when the model said
/// nothing), the cut it was made for, and the call's tokens and id for its usage report.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Summarised {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) summary: Option<String>,
    pub(super) cut: usize,
    pub(super) usage: adam_model::Usage,
    pub(super) call: String,
    /// Why a `compaction.before` hook refused the summary (ADR 0050, slice H9): the history is
    /// shortened instead, and the reason is what the step says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) vetoed: Option<String>,
    /// The action a deciding hook asked for (ADR 0050, decision 11, slice H1d), recorded in the
    /// step itself: a replay that finds the step recorded asks no hook again, and the loop
    /// performs the action as its own journaled step after this one. **Always written** (`null`
    /// when no hook asked for one) — the `compact:` step is itself the step of the `Compact`
    /// action (decision 11), so its record says plainly that it carries no further action — and
    /// `null` from a record written before H1d.
    #[serde(default)]
    pub(super) action: Option<adam_plugin::HookAction>,
}

/// The id of the summary call `n` of `run` in its usage report: made inside the journaled step, like
/// [`call_id`], and apart from every model turn's.
pub(super) fn compaction_call_id(run: RunId, n: usize) -> String {
    let mut suffix = uuid::Uuid::new_v4().simple().to_string();
    suffix.truncate(8);
    format!("{run}-k{n}-{suffix}")
}

/// The id of the resume a run forwards to the child `child` when the inbound `waking` woke it
/// (ADR 0067 decision 5): derived from both, so a step that runs again writes the same id, and a
/// child that receives the copy drops it (its `read_ids`) and makes no call.
pub(super) fn forwarded_resume_id(waking: &str, child: RunId) -> String {
    format!("{}:{waking}:{child}", crate::MODEL_RESUME_KIND)
}

/// The id of the message by which a run hands the person's message `answer` down to `child`: derived,
/// as [`forwarded_resume_id`] is.
pub(super) fn forwarded_answer_id(answer: &str, child: RunId) -> String {
    format!("adam.answer:{answer}:{child}")
}

/// `messages` with every tool output over [`OVERFLOW_OUTPUT_CHARS`] shortened, for the summary
/// request that follows a rejection: the history was too long for the provider once already.
pub(super) fn shortened_for_overflow(messages: &[Message]) -> Vec<Message> {
    messages
        .iter()
        .map(|m| match m {
            Message::Tool {
                call_id,
                content,
                is_error,
                images,
                extra_content,
            } => {
                let len = content.chars().count();
                let short = (len > OVERFLOW_OUTPUT_CHARS)
                    .then(|| {
                        crate::history::shorten_output(content, len - OVERFLOW_OUTPUT_CHARS, None)
                    })
                    .flatten();
                Message::Tool {
                    extra_content: extra_content.clone(),
                    call_id: call_id.clone(),
                    content: short.unwrap_or_else(|| content.clone()),
                    is_error: *is_error,
                    images: images.clone(),
                }
            }
            other => other.clone(),
        })
        .collect()
}

/// Whether a model turn recomputes the loaders: every run's first turn (so a dev reload's new
/// catalogue replaces a stale one), and any turn whose state has none (a journal written before
/// they existed).
pub(super) fn loaders_needed(turns: u32, loaders: &[Loader]) -> bool {
    turns == 0 || loaders.is_empty()
}

/// Whether a call of `tool` acts on a session (an effect outside the run's own state).
pub(super) fn has_effect(tool: &str) -> bool {
    matches!(tool, SUBAGENT_START | SUBAGENT_SEND | SUBAGENT_CLOSE)
}

/// Whether a round of the session is doing work somebody will want to read. A round that only
/// closes the session is not: it calls no model, ends by itself and reports nothing new, so a run
/// neither waits for it at the end of a turn nor cancels it when it ends.
/// `event` with a session's `mode` (ADR 0089 slice C2) and the `keep_open` it means, which a hook
/// of before reads.
pub(super) fn with_mode(
    event: adam_plugin::HookEvent,
    mode: adam_runtime::SessionMode,
) -> adam_plugin::HookEvent {
    event
        .plain("mode", mode.as_str())
        .plain("keep_open", mode.keeps_open())
}

/// `event` with the mode a session tool's answer names ([`with_mode`]); an answer of before names
/// only `keep_open`, which is said as it is.
pub(super) fn with_answer_mode(
    event: adam_plugin::HookEvent,
    answer: &Value,
) -> adam_plugin::HookEvent {
    match answer
        .get("mode")
        .and_then(Value::as_str)
        .and_then(adam_runtime::SessionMode::parse)
    {
        Some(mode) => with_mode(event, mode),
        None => match answer.get("keep_open").and_then(Value::as_bool) {
            Some(keep) => event.plain("keep_open", keep),
            None => event,
        },
    }
}

pub(super) fn does_work(session: &SessionSummary) -> bool {
    session.does_work()
}

#[cfg(test)]
mod late_tools_tests {
    use adam_model::{ToolChoice, ToolSpec, Wire};
    use serde_json::json;

    use super::*;

    fn tool(name: &str) -> ToolSpec {
        ToolSpec {
            name: name.into(),
            description: String::new(),
            parameters: json!({"type": "object"}),
        }
    }

    fn profile(declared: Option<bool>) -> adam_model::ModelProfile {
        adam_model::ModelProfile {
            additional_tools: declared,
            ..Default::default()
        }
    }

    /// Only a Responses model whose profile says `additionalTools: true` keeps the array whole.
    #[test]
    fn only_a_declared_responses_model_takes_the_item() {
        assert!(!additions_extend_array(
            Wire::Responses,
            Some(&profile(Some(true)))
        ));
        assert!(additions_extend_array(
            Wire::Responses,
            Some(&profile(Some(false)))
        ));
        assert!(additions_extend_array(
            Wire::Responses,
            Some(&profile(None))
        ));
        assert!(additions_extend_array(Wire::Responses, None));
        assert!(additions_extend_array(
            Wire::Chat,
            Some(&profile(Some(true)))
        ));
    }

    /// A chat made when the deployment declared the item holds an addition in its history: when the
    /// deployment no longer declares it, the next call's array carries that tool, after the fixed ones.
    #[test]
    fn an_addition_the_history_holds_is_in_the_array_when_the_model_does_not_declare() {
        let fixed = [tool("a"), tool("b")];
        let before = [tool("late")];
        let current = [tool("a"), tool("b"), tool("late"), tool("newer")];
        let settled = settle_tools(&current, &[], &fixed, &before, true, &ToolChoice::Auto);
        let names: Vec<&str> = settled.array.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["a", "b", "late", "newer"]);
        let kept = settle_tools(&current, &[], &fixed, &before, false, &ToolChoice::Auto);
        let names: Vec<&str> = kept.array.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["a", "b"], "a declared model keeps the array whole");
    }
}
