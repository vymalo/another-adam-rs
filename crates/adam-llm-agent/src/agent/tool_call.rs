//! Deciding and recording a tool call.

use super::*;

/// What a tool announced as the run's answer, and whether it ended the turn with it.
pub(super) struct Announcement {
    pub(super) text: String,
    pub(super) ends_turn: bool,
}

impl Conversation {
    /// Keep an announcement: the last one wins, and it ends the turn only if it says so.
    pub(super) fn announce(&mut self, announcement: Announcement) {
        self.announced = Some(announcement.text);
        self.announced_final = announcement.ends_turn;
    }
}

/// What a call with the arguments in `call` shares with the other calls of its turn, from the agent's
/// own tool and its sources: [`LlmAgent::access_of`] is this, for a call the loop is scheduling.
///
/// The loop asks it twice for a call a hook rewrote — the schedule was made from the model's
/// arguments, and the rewrite runs only if it changes nothing (ADR 0049, ADR 0050 decision 7).
pub(super) fn access_of(
    hooks: &HookSet,
    own: Option<&DynTool>,
    sources: &[DynToolSource],
    call: &ToolCall,
) -> ToolAccess {
    if call.invalid_arguments.is_some() {
        return ToolAccess::Independent;
    }
    // A call a hook may ask the person about runs by itself: the ask is known only in the call's
    // own step, and the person is asked about one call at a time, in the model's order (ADR 0050
    // decision 12). The calls that need no yes still run together.
    if hooks.asks_about(&call.name) {
        return ToolAccess::Alone;
    }
    match own {
        Some(tool) => {
            if tool.asks_user() || (is_session_tool(&call.name) && call.name != SUBAGENT_START) {
                ToolAccess::Alone
            } else {
                tool.access(&call.arguments)
            }
        }
        None if sources.is_empty() => ToolAccess::Independent,
        None => sources
            .iter()
            .map(|source| source.access(&call.name, &call.arguments))
            .find(|access| !access.is_alone())
            .unwrap_or(ToolAccess::Alone),
    }
}

/// The hooks' `before_tool` for one call (ADR 0050, slice H1): they may rewrite the arguments in
/// `args`, and the first verdict other than `Continue` decides. `Some(output)` is the refusal the
/// call ends with — its result, and what the step records; `None` means the call runs.
///
/// A hook that fails never lets the call through: a retryable failure is the step's own
/// ([`ToolError::Transient`], so the transition is tried again and the call runs afresh), and any
/// other failure denies the call. A rewrite that would change what the call touches
/// ([`ToolAccess`]) is refused the same way, because the schedule of the turn was made from the
/// model's arguments (ADR 0049).
///
/// An `Ask` (slice H8) is recorded with its question in [`HookedOutput::approval`] and the arguments
/// the hooks left, and the call is not run in this step: the run parks for the person's approval,
/// and on yes the call runs in its own step. When `approvable` is `false` (a child run that may not
/// ask the person, or a firing of a schedule) the ask is recorded as a `deny` and answered with
/// [`NOT_APPROVABLE`]: nobody would answer it.
pub(super) fn decide_before(
    hooks: &HookSet,
    call: &ToolCall,
    args: &mut Value,
    (own, sources): (Option<&DynTool>, &[DynToolSource]),
    approvable: bool,
    recorded: &mut Vec<HookDecision>,
    action: &mut Option<adam_plugin::HookAction>,
) -> Result<Option<HookedOutput>, ToolError> {
    if hooks.is_empty() {
        return Ok(None);
    }
    let tool = call.name.as_str();
    let verdict = hooks.before_tool(&mut HookedCall {
        tool,
        arguments: &mut *args,
    });
    // The schedule of the turn was made from the model's arguments (ADR 0049): a rewrite that would
    // change what the call touches is refused, because two calls the loop started together were
    // ordered from the arguments it has. A call a person approves runs with the arguments the hooks
    // left, so the rule holds for an ask too.
    let changes_access = |args: &Value| {
        if *args == call.arguments {
            return false;
        }
        let mut rewritten = call.clone();
        rewritten.arguments = args.clone();
        access_of(hooks, own, sources, &rewritten) != access_of(hooks, own, sources, call)
    };
    let changed_access = || {
        format!(
            "a hook rewrote the arguments of `{tool}` so that the call would touch what the \
             schedule of the turn was not made from: the call is not run"
        )
    };
    let mut refuse = |verdict: &str,
                      reason: String,
                      plugin: Option<&str>,
                      action: Option<&adam_plugin::HookAction>| {
        let decision = match plugin {
            Some(plugin) => {
                HookDecision::new(HookDecision::TOOL_BEFORE, verdict, Some(&reason)).by(plugin)
            }
            None => HookDecision::new(HookDecision::TOOL_BEFORE, verdict, Some(&reason)),
        };
        recorded.push(decision);
        HookedOutput {
            output: ToolOutput::error(reason).sanitized(),
            hooks: recorded.clone(),
            args: None,
            events: Vec::new(),
            approval: None,
            action: action.cloned(),
        }
    };
    match verdict {
        // An action is a decision: the call still runs (the action is performed as the loop's own
        // step after this one), and the action is recorded here for the journal.
        Ok(Decision::Continue) => {
            if !changes_access(args) {
                return Ok(None);
            }
            Ok(Some(refuse(
                HookDecision::FAILED,
                changed_access(),
                None,
                action.as_ref(),
            )))
        }
        Ok(Decision::Act(asked)) => {
            *action = Some(asked);
            if !changes_access(args) {
                return Ok(None);
            }
            Ok(Some(refuse(
                HookDecision::FAILED,
                changed_access(),
                None,
                action.as_ref(),
            )))
        }
        Ok(Decision::Deny(reason)) => Ok(Some(refuse(
            HookDecision::DENY,
            reason,
            None,
            action.as_ref(),
        ))),
        Ok(Decision::Ask(question)) => {
            if changes_access(args) {
                return Ok(Some(refuse(
                    HookDecision::FAILED,
                    changed_access(),
                    None,
                    action.as_ref(),
                )));
            }
            // Nobody can answer this run (ADR 0045 decision 9): the ask is read as a denial.
            if !approvable {
                return Ok(Some(refuse(
                    HookDecision::DENY,
                    format!("{NOT_APPROVABLE}. The question was: {question}"),
                    None,
                    action.as_ref(),
                )));
            }
            // The run parks for the person's approval (slice H8). The output is what a build that
            // predates the slice reads: an error, so the call stays unrun there too.
            recorded.push(HookDecision::new(
                HookDecision::TOOL_BEFORE,
                HookDecision::ASK,
                Some(&question),
            ));
            Ok(Some(HookedOutput {
                output: ToolOutput::error(format!("awaiting approval: {question}")).sanitized(),
                hooks: recorded.clone(),
                args: (*args != call.arguments).then(|| args.clone()),
                events: Vec::new(),
                approval: Some(question),
                action: action.as_ref().cloned(),
            }))
        }
        Ok(Decision::Stop(reason)) => Ok(Some(refuse(
            HookDecision::STOP,
            reason,
            None,
            action.as_ref(),
        ))),
        Err(error) if error.is_retryable() => Err(ToolError::Transient(error.to_string())),
        Err(error) => Ok(Some(refuse(
            HookDecision::FAILED,
            format!("the hook `{}` failed: {}", error.plugin, error.reason),
            Some(&error.plugin),
            action.as_ref(),
        ))),
    }
}

/// The hooks' `after_tool` for one call (ADR 0050, slice H1): they may rewrite the text the model
/// will read, and the first verdict other than `Continue` decides. The result is the output the step
/// records.
///
/// At this point ask and refuse are not verdicts the point allows (the call already ran): both are
/// recorded as a failure and the result becomes an error, so nothing a hook was meant to hold back
/// reaches the model. A hook that fails does the same, except that a retryable failure is the step's
/// own, and the call runs again (at-least-once, as for any step that is not yet recorded).
///
/// An action is a decision with something to perform beyond the verdict (slice H1d): the answer
/// goes on as rewritten, and the action is recorded in `action` so the loop performs it as its own
/// journaled step after this one.
pub(super) fn decide_after(
    hooks: &HookSet,
    tool: &str,
    args: &Value,
    answered: Result<ToolOutput, ToolError>,
    recorded: &mut Vec<HookDecision>,
    action: &mut Option<adam_plugin::HookAction>,
) -> Result<ToolOutput, ToolError> {
    let mut output = answered?;
    if hooks.is_empty() {
        return Ok(output);
    }
    let mut text = std::mem::take(&mut output.content);
    // The arguments the call ran with, as a hook reads them. A rewrite here changes nothing: the call
    // already ran, and only the text it answered is still open to a plugin.
    let mut ran = args.clone();
    let verdict = hooks.after_tool(
        &HookedCall {
            tool,
            arguments: &mut ran,
        },
        &mut HookedText { text: &mut text },
    );
    // What a refusal leaves: the reason as an error result, and the time the call already ran still
    // counted, nothing else kept.
    let mut refuse = |output: ToolOutput, verdict: &str, reason: String, plugin: Option<&str>| {
        let decision = match plugin {
            Some(plugin) => {
                HookDecision::new(HookDecision::TOOL_AFTER, verdict, Some(&reason)).by(plugin)
            }
            None => HookDecision::new(HookDecision::TOOL_AFTER, verdict, Some(&reason)),
        };
        recorded.push(decision);
        let mut refused = ToolOutput::error(reason);
        refused.sandbox = output.sandbox;
        refused.sanitized()
    };
    match verdict {
        Ok(Decision::Continue) => {
            output.content = text;
            Ok(output.sanitized())
        }
        Ok(Decision::Act(asked)) => {
            // An action is recorded beside the verdict: the answer goes on as rewritten, and the
            // action is performed as the loop's own step after this one.
            *action = Some(asked);
            output.content = text;
            Ok(output.sanitized())
        }
        Ok(Decision::Deny(reason)) => Ok(refuse(output, HookDecision::DENY, reason, None)),
        Ok(Decision::Ask(question)) => Ok(refuse(
            output,
            HookDecision::FAILED,
            format!("a hook may not ask after the call ran: {question}"),
            None,
        )),
        Ok(Decision::Stop(reason)) => Ok(refuse(output, HookDecision::STOP, reason, None)),
        Err(error) if error.is_retryable() => Err(ToolError::Transient(error.to_string())),
        Err(error) => Ok(refuse(
            output,
            HookDecision::FAILED,
            format!("the hook `{}` failed: {}", error.plugin, error.reason),
            Some(&error.plugin),
        )),
    }
}

/// The result of a call with what the call reported as sandbox usage: in the result of a call that
/// returned one, which the step journals, and else in `unjournaled`.
pub(super) fn with_reported_sandbox(
    tool_ctx: &ToolCtx,
    unjournaled: &Cell<SandboxUsage>,
    result: Result<ToolOutput, ToolError>,
) -> Result<ToolOutput, ToolError> {
    let reported = tool_ctx.reported_sandbox();
    match result {
        Ok(mut output) => {
            output.sandbox.merge(&reported);
            Ok(output)
        }
        Err(error) => {
            unjournaled.with(|state| state.merge(&reported));
            Err(error)
        }
    }
}

/// What a journaled step read of a round this run started, to count its tokens.
#[derive(Serialize, Deserialize)]
pub(super) enum RoundUsage {
    /// The round still works: nothing to count yet.
    Working,
    /// The round is not there (a call that started none, or one purged): nothing to count.
    Gone,
    /// The round has ended: what its state kept.
    Counted {
        totals: Option<UsageTotals>,
        sandbox: Option<SandboxUsage>,
    },
}

impl ToolResult {
    /// An answer that is an error result with `text`, and nothing else.
    pub(super) fn error(call_id: &str, text: String) -> Self {
        Self::Answered {
            message: Message::tool_error(call_id.to_owned(), text),
            artifacts: Vec::new(),
            answer: None,
            repeat_key: None,
            plan: None,
            loaded: Vec::new(),
            kept: None,
            reported: Vec::new(),
            pinned: false,
            kept_images: Vec::new(),
            action: None,
        }
    }
}

#[allow(
    clippy::large_enum_variant,
    reason = "a turn's message is the value; boxing it would allocate for every tool answer"
)]
pub(super) enum ToolResult {
    Answered {
        message: Message,
        artifacts: Vec<ArtifactRef>,
        /// What the tool announced as the run's answer, from a result that is not an error.
        answer: Option<Announcement>,
        /// What the tool said makes this answer equal to another of the same call (`doom_loop`).
        repeat_key: Option<String>,
        /// The plan the tool returned, from a result that is not an error.
        plan: Option<Box<Plan>>,
        /// The groups and tools the run has loaded, from a result that is not an error: the whole
        /// list.
        loaded: Vec<Loaded>,
        /// A long output the tool asks the run to keep in its state.
        kept: Option<Box<KeptOutput>>,
        /// The rounds of sessions whose reports the result gives, from a result that is not an
        /// error.
        reported: Vec<RunId>,
        /// The result is pinned ([`ToolOutput::pinned`]), from a result that is not an error.
        pinned: bool,
        /// The bytes of the images the result returns, for the run to keep in its own state (only
        /// when the agent has no image store), from a result that is not an error.
        kept_images: Vec<KeptImage>,
        /// The action a deciding hook asked for (ADR 0050, decision 11, slice H1d), when one was
        /// recorded in the call's step. The loop performs it as its own journaled step after this
        /// one. Absent when no hook asked for one.
        action: Option<adam_plugin::HookAction>,
    },
    NeedsInput {
        question: String,
        ui: Option<Value>,
    },
    /// A hook asked a person to approve the call (ADR 0050, slice H8): the run parks on the
    /// question, and on yes runs the call with `arguments`.
    NeedsApproval {
        question: String,
        arguments: Value,
    },
    AwaitRun(RunId),
    AwaitSession(RunId),
    AwaitRemote {
        task: String,
        timeout_ms: Option<u64>,
    },
}

/// What a source's call may run beyond the `timeout_ms` its listing gave the tool: the time the
/// source itself needs to answer after its own limit.
pub(super) const SOURCE_LIMIT_MARGIN: Duration = Duration::from_secs(10);

/// What the model is told when a call ran past its time limit.
/// A duration in words, to the minute past an hour: `24 h`, `1 h 30 min`, `5 min`, `45 s`.
pub(super) fn words_of(d: Duration) -> String {
    let secs = d.as_secs();
    match (secs / 3600, (secs % 3600) / 60) {
        (0, 0) => format!("{secs} s"),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

pub(super) fn timed_out(tool: &str, limit: Duration) -> String {
    format!(
        "`{tool}` did not finish within {} and was stopped. What it had done is not undone: look \
         at the state again before relying on it, and try a smaller step.",
        if limit.subsec_nanos() == 0 {
            format!("{} s", limit.as_secs())
        } else {
            format!("{} ms", limit.as_millis())
        }
    )
}

/// Run a call of a tool within `limit`. The call gets a token of its own, a child of the run's: when
/// the limit passes the token fires, the tool has [`TOOL_STOP_GRACE`] to stop, and then its future
/// is dropped. The answer is an error result, unless the tool finished with a real (not an error)
/// result before that, at the instant of the limit or while it was told to stop. It runs inside the
/// journaled step, so a replay reads the recorded answer and never waits, and no clock is read in a
/// transition.
/// The span of one model call ([ANR-1346]): the alias the request names, whether it is a
/// compaction's summary, and its token counts once it answers.
///
/// **No prompt, no message, no tool spec, no answer** — a model call's content is not telemetry
/// (pantry `otel-conventions`). A provider is not a field: the loop is not told one.
///
/// [ANR-1346]: https://github.com/vymalo/another-adam-rs/issues
pub(super) fn model_span(alias: &str, compaction: bool) -> tracing::Span {
    tracing::info_span!(
        "adam.model",
        alias = %alias,
        compaction,
        input_tokens = tracing::field::Empty,
        output_tokens = tracing::field::Empty,
    )
}

/// The span of one tool call ([ANR-1346]): the tool's name, from the set the agent offers, and
/// nothing the call read or wrote.
///
/// [ANR-1346]: https://github.com/vymalo/another-adam-rs/issues
pub(super) fn tool_span(tool: &str) -> tracing::Span {
    tracing::info_span!("adam.tool", tool = %tool)
}

pub(super) async fn within<F, Fut>(
    tool_ctx: &ToolCtx,
    name: &str,
    limit: Duration,
    call: F,
) -> Result<ToolOutput, ToolError>
where
    F: FnOnce(ToolCtx) -> Fut,
    Fut: std::future::Future<Output = Result<ToolOutput, ToolError>>,
{
    let token = tool_ctx.cancel_token().child();
    let fut = call(tool_ctx.clone().with_cancel_token(token.clone()));
    tokio::pin!(fut);
    tokio::select! {
        // Biased toward the tool: a call that finishes at the very instant the timer fires has
        // finished, and its result is the one that counts.
        biased;
        out = &mut fut => out,
        () = tokio::time::sleep(limit) => {
            token.cancel();
            match tokio::time::timeout(TOOL_STOP_GRACE, &mut fut).await {
                // It finished by itself while it was being told to stop, with a result and not an
                // error: that result is what happened (a pull request that was opened must not be
                // reported as stopped, or the model may open another).
                Ok(Ok(output)) if !output.is_error => Ok(output),
                _ => Ok(ToolOutput::error(timed_out(name, limit))),
            }
        }
    }
}

/// The call that is the third in a row with the same result is refused after this many that ran.
pub(super) const DOOM_LOOP_AFTER: u32 = 2;

/// The refusals after which a run is ended with the closing turn (`limit: "repeated_call"`).
pub(super) const DOOM_LOOP_REFUSALS: u32 = 2;

/// What the model is told when it makes the third identical call in a row.
pub(super) fn repeated_call(tool: &str) -> String {
    format!(
        "Not run: this is the third call in a row of `{tool}` with the same arguments, and the last \
         two gave the same result. Calling it again will not change it. Change your approach: other \
         arguments, another tool, or answer with what you know."
    )
}

/// FNV-1a over the parts, each followed by a zero byte: stable across processes and versions
/// (`DefaultHasher` is not), which a hash kept in the durable state must be.
pub(super) fn fnv_hex(parts: &[&str]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.bytes().chain(std::iter::once(0)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

/// `value` as text with the keys of every object in order, whatever order the map keeps them in.
pub(super) fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// The tool name and the canonical arguments of a call, hashed (the raw text for arguments that
/// were not JSON).
pub(crate) fn call_key(call: &ToolCall) -> String {
    match &call.invalid_arguments {
        Some(raw) => fnv_hex(&[&call.name, "raw", raw]),
        None => {
            let mut text = String::new();
            canonical(&call.arguments, &mut text);
            fnv_hex(&[&call.name, "json", &text])
        }
    }
}

/// The transition a transient tool failure fails: the step's record is abandoned with the try, and
/// the retry runs the turn's calls again (ADR 0049 decision 9). The end of the call was said as it
/// happened, by [`LlmAgent::say_outcome`].
pub(super) fn transient_failure(
    call: &ToolCall,
    outcome: &Result<HookedOutput, ToolError>,
    policy: Option<RetryPolicy>,
) -> Option<AgentError> {
    let (reason, class) = outcome.as_ref().err()?.retry_parts()?;
    Some(tool_transient(
        format!("tool `{}` failed: {reason}", call.name),
        class,
        policy.map(|p| (call.name.as_str(), p)),
    ))
}

/// The key a tool's failures count under: `tool:<name>`, the name and never the call id, so a tool
/// called again in a later turn counts as the same step (ADR 0061, decision 3).
pub fn tool_retry_key(tool: &str) -> String {
    format!("tool:{tool}")
}

/// An `AgentError::Transient` of `class` with `message`, under `policy` (the tool's name and its
/// policy) when there is one: a tool's retryable failure, or the model's (with no policy).
pub(super) fn tool_transient(
    message: String,
    class: adam_error::ErrorClass,
    policy: Option<(&str, RetryPolicy)>,
) -> AgentError {
    let error = AgentError::Transient {
        message,
        retry_after: None,
        class,
        retry: None,
        source: None,
    };
    match policy {
        Some((tool, policy)) => error.with_retry(tool_retry_key(tool), policy),
        None => error,
    }
}

/// Checks what a `model.request` hook left in a request and, if it is allowed, writes it back:
/// no header that looks like a credential, no body member the client owns, a finite top-p.
pub(super) fn apply_hooked(
    request: &mut ModelRequest,
    temperature: Option<f32>,
    top_p: Option<f32>,
    headers: std::collections::BTreeMap<String, String>,
    extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    max_output_tokens: Option<u32>,
    metadata: std::collections::BTreeMap<String, String>,
) -> Result<(), ModelFailure> {
    if let Some(name) = headers
        .keys()
        .find(|name| adam_model::is_credential_header(name))
    {
        return Err(ModelFailure::by_hook(
            format!(
                "a hook set the header `{name}`, which looks like a credential: the model's key is the deployment's"
            ),
            false,
        ));
    }
    if let Some(key) = adam_model::RESERVED_BODY_KEYS
        .iter()
        .find(|key| extra_body.as_ref().is_some_and(|b| b.contains_key(**key)))
    {
        return Err(ModelFailure::by_hook(
            format!("a hook set the body member `{key}`, which the client owns"),
            false,
        ));
    }
    if top_p.is_some_and(|p| !p.is_finite()) {
        return Err(ModelFailure::by_hook(
            "a hook set a top_p that is not finite".to_owned(),
            false,
        ));
    }
    request.top_p = top_p;
    request.headers = headers;
    request.extra_body = extra_body;
    request.temperature = temperature;
    request.max_output_tokens = max_output_tokens;
    request.metadata = metadata;
    Ok(())
}

/// Whether `doom_loop` would refuse a call of `key` now, from the committed state alone: the third
/// call in a row with the same tool, the same arguments and the same result does not run.
pub(super) fn doom_loop_would_refuse(repeats: Option<&Repeats>, key: &str) -> bool {
    repeats.is_some_and(|repeats| {
        repeats.key == key
            && (repeats.count >= DOOM_LOOP_AFTER
                || repeats.failing >= DOOM_LOOP_AFTER
                || repeats.marked >= DOOM_LOOP_AFTER)
    })
}

/// Count the answer of a call that ran: one more in a row when its key and its result are those of
/// the call before, a new run of one otherwise.
pub(super) fn record_answer(
    state: &mut Conversation,
    key: String,
    message: &Message,
    repeat_key: Option<String>,
) {
    let Message::Tool {
        content, is_error, ..
    } = message
    else {
        state.repeats = None;
        return;
    };
    let answer = fnv_hex(&[if *is_error { "error" } else { "ok" }, content]);
    let failed = u32::from(*is_error);
    match &mut state.repeats {
        Some(repeats) if repeats.key == key => {
            // Same call again: the same answer counts up; a different one starts the count over. A
            // call that errs again counts as a failure in a row whatever the error says (a result
            // that carries a duration or a path never repeats to the byte).
            if repeats.answer == answer {
                repeats.count += 1;
            } else {
                repeats.count = 1;
                repeats.answer = answer;
            }
            repeats.failing = if *is_error { repeats.failing + 1 } else { 0 };
            // The same repeat key again counts up whatever the text says.
            repeats.marked = match (&repeats.marked_with, &repeat_key) {
                (Some(before), Some(now)) if before == now => repeats.marked + 1,
                (_, Some(_)) => 1,
                (_, None) => 0,
            };
            repeats.marked_with = repeat_key;
        }
        slot => {
            *slot = Some(Repeats {
                key,
                answer,
                count: 1,
                refused: 0,
                failing: failed,
                marked: u32::from(repeat_key.is_some()),
                marked_with: repeat_key,
            });
        }
    }
}

/// The output of a run that ended at a limit, with the answer of its closing turn.
pub(super) fn limited_output(
    state: &Conversation,
    limit: LimitKind,
    text: String,
    truncated: bool,
    stream: Option<String>,
) -> Value {
    let mut output = json!({
        "text": text,
        "artifacts": state.artifacts,
        "limited": true,
        "limit": limit.as_str(),
    });
    if truncated {
        output["truncated"] = json!(true);
    }
    if let Some(stream) = stream {
        output["stream"] = json!(stream);
    }
    output
}

/// The longest part of the text of an invalid call that its error quotes.
pub(super) const INVALID_ARGUMENTS_QUOTE: usize = 2048;

/// The calls of a turn as the loop runs them: `after_previous` taken out of each (the tool, its access, the
/// doom-loop key, the hooks and the step's input never see it), and the ids of the calls that said `true`.
/// A call whose value is not a boolean does not run: it becomes a call whose arguments are
/// [`order::BAD_ORDER_MARKER`] and whose `invalid_arguments` hold the value, which `shortcut` answers. A tool in `own` has its own `after_previous`: its calls are left as they
/// are. The history keeps what the model said.
pub(super) fn ordered_by_the_model(
    calls: Vec<ToolCall>,
    own: &[String],
) -> (Vec<ToolCall>, Vec<String>) {
    let mut barriers = Vec::new();
    let calls = calls
        .into_iter()
        .map(|mut call| {
            if call.invalid_arguments.is_some() || own.contains(&call.name) {
                return call;
            }
            match order::take(&mut call.arguments) {
                order::Order::Plain => {}
                order::Order::After => barriers.push(call.id.clone()),
                order::Order::Bad(value) => {
                    call.invalid_arguments = Some(value);
                    call.arguments = Value::String(order::BAD_ORDER_MARKER.into());
                }
            }
            call
        })
        .collect();
    (calls, barriers)
}

/// What the model is told when the arguments of its call were not JSON.
pub(super) fn invalid_arguments(name: &str, raw: &str, output_cut: bool) -> String {
    let why = serde_json::from_str::<Value>(raw)
        .err()
        .map_or_else(String::new, |e| format!(": {e}"));
    let mut end = raw.len().min(INVALID_ARGUMENTS_QUOTE);
    while !raw.is_char_boundary(end) {
        end -= 1;
    }
    let more = if end < raw.len() { " ..." } else { "" };
    let cut = if output_cut {
        " The reply was cut at the output limit, so the arguments are probably incomplete: send less in one call."
    } else {
        ""
    };
    format!(
        "the arguments of `{name}` are not valid JSON{why}. The call did not run. \
         What you sent: {}{more}{cut}",
        &raw[..end]
    )
}

/// A child's output as the text of the tool result. An `LlmAgent` child finishes with
/// `{"text": ..., "artifacts": [...]}` and the parent's model gets the text (the same reading the
/// A2A adapter has of an output); another string is passed as it is, and anything else as JSON.
pub(crate) fn render_output(output: Option<&Value>) -> String {
    let text = match output {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) if matches!(o.get("text"), Some(Value::String(_))) => o
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        Some(other) => other.to_string(),
    };
    if text.trim().is_empty() {
        return "(the run finished without output)".to_owned();
    }
    let text = backstop(&text, "", false).into_owned();
    // A child that ran out of turns or tool calls still answered, from its closing turn.
    let limited = output.and_then(|o| {
        (o.get("limited") == Some(&Value::Bool(true)))
            .then(|| o.get("limit").and_then(Value::as_str))
            .flatten()
    });
    match limited {
        Some(limit) => format!(
            "{text}\n\n(the run stopped at its `{limit}` limit; this answer may be incomplete)"
        ),
        None => text,
    }
}
