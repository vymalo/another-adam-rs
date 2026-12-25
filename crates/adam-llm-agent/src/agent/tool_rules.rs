//! Limits, approval and unattended rules for tool calls.

use super::*;

/// The most tool calls of one turn that run at the same time unless
/// [`LlmAgentBuilder::max_parallel`] says otherwise.
pub const DEFAULT_MAX_PARALLEL: usize = 10;

/// How long a cancelled run waits for its tool to stop a remote task ([`Tool::cancel_remote`]).
pub(super) const CANCEL_REMOTE_TIME: Duration = Duration::from_secs(10);

/// The most [`LlmAgentBuilder::max_parallel`] accepts: a larger value is this.
pub const MAX_PARALLEL_LIMIT: usize = 32;

/// The urgency of a model call of a run nobody waits on (a firing of a schedule, [`is_unattended`])
/// when neither the code ([`LlmAgentBuilder::urgency`]) nor the agent's folder
/// ([`LlmAgentBuilder::folder_urgency`]) says (ADR 0098 decision 10). A client that cannot serve it
/// runs the call as a person's turn would, with a log line and a note in the usage report, unless
/// the deployment's fallback is `fail`.
pub const UNATTENDED_URGENCY: Urgency = Urgency::Deferred;

/// What the model is told when a tool that asks the person, or waits for a child run or a remote
/// task, was called beside other calls: it has nowhere to park there.
pub(super) const NOT_ALONGSIDE: &str = "this tool cannot run alongside others: call it alone";

/// The result a tool that asks the person gets in a run nobody answers, a firing of a schedule (a
/// conversation under `adam.schedule:`, ADR 0060): the run cannot wait for an answer, so the model
/// is told to go on without one.
pub const UNATTENDED: &str = "nobody answers this run: a schedule started it, not a person, so nothing \
can be asked. Do what you can without asking, and say in your final answer what is still needed";

/// The result a tool that asks the person gets in a child run that may not ask (ADR 0045 decision
/// 9): only a round of an `open` session (ADR 0089) that a client shows (`child-sessions/v1`), or one
/// whose parent waits on it and may ask, has somebody to answer it, so the model is told to go on and
/// say what it needs in its report.
pub const NOT_ASKABLE: &str = "nobody can answer this run: only a subagent the main agent \
waits for, or an open session whose client shows child sessions, may ask the person. Do what you can without asking, and say in your \
final answer what is still needed. If you are a helper, the main agent does this step: say so";

/// The result of a call a `before_tool` hook asked a person to approve, in a run nobody can approve
/// it in: a child run that may not ask the person (ADR 0045 decision 9), a firing of a schedule, or a
/// run another agent asked for.
/// Such a run reads `Ask` as `Deny` (ADR 0050, decision 12, slice H8), and the step records a `deny`.
pub const NOT_APPROVABLE: &str = "a hook asks a person to approve this call, and nobody can approve \
it in this run: the call is not run. Do what you can without it, and say in your final answer what \
is still needed. If you are a helper, the main agent does this step: say so";

/// The result of a call a hook asked a person to approve while it ran beside other calls of its
/// turn: the run cannot wait on one of several, so the model is told to call the tool alone.
pub(super) const APPROVAL_NOT_ALONGSIDE: &str = "a hook asks a person to approve this call, which cannot wait \
for an answer beside other calls: the call is not run. Call the tool alone to have it approved";

/// The journaled step that runs a call a person approved (ADR 0050, decision 12, slice H8):
/// `tool:<call id>:approved`. It is taken only after a recorded `Ask` and the person's yes, so its
/// seq never depends on which plugins are configured; a replay that finds it recorded runs nothing.
#[must_use]
pub fn approval_step(call_id: &str) -> String {
    format!("tool:{call_id}:approved")
}

/// Whether a person's answer to an approval is a yes: one of `yes`, `y`, `approve`, `approved`,
/// `allow`, `ok`, `okay`, without regard to case, surrounding space or a final `.` or `!`. Anything
/// else is a no (ADR 0050, decision 12): a call runs only on a clear yes, and the words of any other
/// answer are the reason the call is refused with.
#[must_use]
pub fn approves(answer: &str) -> bool {
    let word = answer
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_lowercase();
    matches!(
        word.as_str(),
        "yes" | "y" | "approve" | "approved" | "allow" | "ok" | "okay"
    )
}

/// The question a person reads for an approval: the hook's own words, then what to answer.
pub(super) fn approval_question(tool: &str, question: &str) -> String {
    format!(
        "{question}\n\nApprove the call to `{tool}`? Answer yes to run it; any other answer \
         refuses it."
    )
}

/// What the model reads for a call nobody answered in time.
pub(super) const NOT_ANSWERED: &str = "not run: nobody approved the call in time. Do not call it \
                                       again unless the person asks; go on without it";

/// What the model reads for a call the person did not approve: the refusal, with their words.
pub(super) fn not_approved(answer: &str) -> String {
    let answer = answer.trim();
    if answer.is_empty() {
        "not run: the person did not approve the call".to_owned()
    } else {
        format!("not run: the person did not approve the call. They answered: {answer}")
    }
}

/// Whether a person can approve a call of the run in `state` (ADR 0050, decision 12, slice H8): it
/// may ask the person (ADR 0045 decision 9) and somebody answers it (it is no firing of a schedule).
pub(super) fn approvable(ctx: &Ctx, state: &Conversation) -> bool {
    state.may_ask_person(ctx.conversation_id())
        && !is_unattended(ctx.conversation_id(), Some(&state.context))
}

/// Whether a person can approve a **tool call** of the run in `state`: [`approvable`], and no other
/// agent is behind its newest message. An agent that asked this one is not the person.
pub(super) fn tool_approvable(ctx: &Ctx, state: &Conversation) -> bool {
    approvable(ctx, state) && !crate::approval::asked_by_an_agent(&state.context)
}

/// Whether nobody answers a run: a firing of a schedule (its conversation is under
/// `adam.schedule:`), or a child of one (its context carries `adam_runtime::UNATTENDED_CONTEXT_KEY`,
/// which the scheduler sets and children inherit).
pub fn is_unattended(conversation_id: Option<&str>, context: Option<&Map<String, Value>>) -> bool {
    conversation_id.is_some_and(|c| c.starts_with(adam_runtime::SCHEDULE_CONVERSATION_PREFIX))
        || context.is_some_and(|c| {
            c.get(adam_runtime::UNATTENDED_CONTEXT_KEY) == Some(&Value::Bool(true))
        })
}

/// Whether a result reports the rounds of sessions: only a call that runs alone may.
pub(super) fn reports_rounds(output: &ToolOutput) -> bool {
    !output.is_error && !output.reported.is_empty()
}

/// Whether `name` is one of the session tools, which run alone, except a `subagent_start` that
/// does not wait: that one says what it shares ([`Tool::access`]).
pub(super) fn is_session_tool(name: &str) -> bool {
    matches!(
        name,
        SUBAGENT_START | SUBAGENT_SEND | SUBAGENT_READ | SUBAGENT_CLOSE
    )
}
