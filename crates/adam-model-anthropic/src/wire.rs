//! The Messages wire format: the request body, the reading of a message object, and the assembly of
//! streamed events. Pure functions, no I/O.
//!
//! Every fact about the API is dated in the crate README and on the evidence page of ADR 0097.

use std::collections::{BTreeMap, BTreeSet};

use adam_model::{
    ContentPart, FinishReason, ImageData, ImageRef, Message, ModelDelta, ModelError, ModelProfile,
    ModelRequest, ModelResponse, ProviderTurn, ReasoningEffort, ReasoningWire, ToolCall,
    ToolChoice, ToolSpec, Usage, Wire,
};
use base64::Engine as _;
use serde_json::{Map, Value, json};

use crate::{CacheTtl, Thinking, ToolSearch};

/// The members of a body that the client owns: an extra body may not set them.
pub(crate) const RESERVED_BODY_KEYS: [&str; 7] = [
    "model",
    "max_tokens",
    "system",
    "messages",
    "tools",
    "tool_choice",
    "stream",
];

/// What a client adds to every request beside the [`ModelRequest`] itself.
#[derive(Clone, Copy)]
pub(crate) struct RequestOptions<'a> {
    pub(crate) extra_body: Option<&'a Map<String, Value>>,
    /// The client's stable id of the endpoint: the blocks of a turn go back only to the model alias,
    /// wire and endpoint that produced them.
    pub(crate) endpoint: &'a str,
    pub(crate) default_max_tokens: u32,
    pub(crate) cache: Option<CacheTtl>,
    pub(crate) thinking: Option<Thinking>,
    pub(crate) tool_search: Option<ToolSearch>,
    /// The profile of the request's model, for a `thinking_budget` reasoning wire.
    pub(crate) profile: Option<&'a ModelProfile>,
}

// ---------------------------------------------------------------- request --

/// Serialize `req` as a Messages body.
pub(crate) fn build_request(
    req: &ModelRequest,
    stream: bool,
    options: RequestOptions<'_>,
) -> Result<Vec<u8>, ModelError> {
    // A file is named by id to the gateway, which only the Responses wire can do: refuse it with a
    // class, never drop it (ADR 0112).
    req.refuse_files("Messages")?;
    if let Some(t) = req.temperature
        && !t.is_finite()
    {
        return Err(ModelError::invalid_request("temperature must be finite"));
    }
    if let Some(p) = req.top_p
        && !p.is_finite()
    {
        return Err(ModelError::invalid_request("top_p must be finite"));
    }
    if req.tools.is_empty() && matches!(req.tool_choice, ToolChoice::Required | ToolChoice::Tool(_))
    {
        return Err(ModelError::invalid_request(
            "tool_choice requires at least one tool",
        ));
    }
    let call_extra = req.extra_body.as_ref().filter(|extra| !extra.is_empty());
    if let Some(key) = RESERVED_BODY_KEYS
        .iter()
        .find(|key| call_extra.is_some_and(|extra| extra.contains_key(**key)))
    {
        return Err(ModelError::invalid_request(format!(
            "the request's extra body sets `{key}`, which the client owns"
        )));
    }

    let max_tokens = req.max_output_tokens.unwrap_or(options.default_max_tokens);
    let mut body = Map::new();
    body.insert("model".into(), json!(req.model));
    body.insert("max_tokens".into(), json!(max_tokens));
    if let Some(system) = req.system.as_deref().filter(|s| !s.is_empty()) {
        body.insert("system".into(), system_value(system, options.cache));
    }
    body.insert("messages".into(), Value::Array(messages(req, options)?));
    if !req.tools.is_empty() {
        body.insert("tools".into(), Value::Array(tools(req, options)));
        body.insert("tool_choice".into(), tool_choice(&req.tool_choice));
    }
    if let Some(t) = req.temperature {
        body.insert("temperature".into(), json!(t));
    }
    if let Some(p) = req.top_p {
        body.insert("top_p".into(), json!(p));
    }
    // `metadata` takes `user_id` and nothing else (*verified 2026-11-29*, the API reference).
    if let Some(user) = req.metadata.get("user_id").filter(|u| !u.is_empty()) {
        body.insert("metadata".into(), json!({"user_id": user}));
    }
    let mut members = body;
    for extra in [options.extra_body, call_extra].into_iter().flatten() {
        for (key, value) in extra {
            members.insert(key.clone(), value.clone());
        }
    }
    reasoning_members(req, options, max_tokens, &mut members)?;
    if stream {
        members.insert("stream".into(), json!(true));
    }
    serde_json::to_vec(&Value::Object(members))
        .map_err(|e| ModelError::invalid_request("request is not serializable").with_source(e))
}

fn cache_control(ttl: CacheTtl) -> Value {
    match ttl {
        CacheTtl::FiveMinutes => json!({"type": "ephemeral"}),
        CacheTtl::OneHour => json!({"type": "ephemeral", "ttl": "1h"}),
    }
}

/// The system prompt: a string, or, with a cache breakpoint, one text block that carries it.
fn system_value(system: &str, cache: Option<CacheTtl>) -> Value {
    match cache {
        None => json!(system),
        Some(ttl) => json!([{
            "type": "text",
            "text": system,
            "cache_control": cache_control(ttl),
        }]),
    }
}

/// `thinking` and `output_config.effort`, from the typed level of the request, the profile's
/// `thinking_budget` wire and the client's own `thinking`. The typed members replace what the extra
/// body holds of `thinking`; `output_config`'s other members stay. The one exception is the
/// `thinking_budget` wire, which writes only `thinking.type` and `thinking.budget_tokens` into the
/// extra body's `thinking` object and keeps its other members (a gateway's `clear_thinking`; ADR 0063,
/// amended 2026-11-28); a `thinking` that is not an object is replaced.
fn reasoning_members(
    req: &ModelRequest,
    options: RequestOptions<'_>,
    max_tokens: u32,
    members: &mut Map<String, Value>,
) -> Result<(), ModelError> {
    let mut thinking = options.thinking.map(thinking_value);
    let mut effort: Option<&'static str> = None;
    let mut merge_siblings = false;
    if let Some(level) = req.reasoning_effort {
        let budget_wire = options
            .profile
            .is_some_and(|p| p.reasoning_wire == Some(ReasoningWire::ThinkingBudget));
        if budget_wire {
            if level == ReasoningEffort::None {
                return Err(ModelError::invalid_request(format!(
                    "the model {:?} cannot send reasoning effort `none` through the `thinking_budget` wire: the wire has no disabled form",
                    req.model
                )));
            }
            let budget = options
                .profile
                .and_then(|p| p.reasoning_budgets.as_ref())
                .and_then(|budgets| budgets.get(&level).copied());
            let Some(budget) = budget else {
                return Err(ModelError::invalid_request(format!(
                    "the model {:?} has no thinking budget for reasoning effort {:?}",
                    req.model,
                    level.as_str()
                )));
            };
            thinking = Some(thinking_value(Thinking::Enabled {
                budget_tokens: budget,
            }));
            merge_siblings = true;
        } else {
            match level {
                ReasoningEffort::None => thinking = Some(thinking_value(Thinking::Disabled)),
                ReasoningEffort::Minimal | ReasoningEffort::Low => effort = Some("low"),
                ReasoningEffort::Medium => effort = Some("medium"),
                ReasoningEffort::High => effort = Some("high"),
                ReasoningEffort::XHigh => effort = Some("xhigh"),
                ReasoningEffort::Max => effort = Some("max"),
            }
        }
    }
    if let Some(thinking) = thinking {
        if thinking["type"] == "enabled"
            && thinking["budget_tokens"]
                .as_u64()
                .is_some_and(|b| b >= u64::from(max_tokens))
        {
            return Err(ModelError::invalid_request(
                "the thinking budget must be below max_tokens",
            ));
        }
        let mut thinking = thinking;
        if merge_siblings
            && let (Some(Value::Object(mut existing)), Value::Object(wire)) =
                (members.remove("thinking"), thinking.clone())
        {
            // The wire's two members overwrite the extra body's; its other members stay.
            existing.extend(wire);
            thinking = Value::Object(existing);
        }
        members.insert("thinking".into(), thinking);
    }
    if let Some(effort) = effort {
        let mut config = match members.remove("output_config") {
            Some(Value::Object(existing)) => existing,
            _ => Map::new(),
        };
        config.insert("effort".into(), json!(effort));
        members.insert("output_config".into(), Value::Object(config));
    }
    Ok(())
}

fn thinking_value(thinking: Thinking) -> Value {
    match thinking {
        Thinking::Adaptive(None) => json!({"type": "adaptive"}),
        Thinking::Adaptive(Some(display)) => {
            json!({"type": "adaptive", "display": display.as_str()})
        }
        Thinking::Enabled { budget_tokens } => {
            json!({"type": "enabled", "budget_tokens": budget_tokens})
        }
        Thinking::Disabled => json!({"type": "disabled"}),
    }
}

/// The names of the tools the history records as added after the run's first call.
fn added_names(req: &ModelRequest) -> BTreeSet<&str> {
    req.messages
        .iter()
        .filter_map(|m| match m {
            Message::ToolsAdded { tools } => Some(tools),
            _ => None,
        })
        .flatten()
        .map(|t| t.name.as_str())
        .collect()
}

/// The `tools` array: the tool search tool first when the client sends one, then the run's array in
/// its order. The cache breakpoint is on the last tool the run **started with**; a tool the history
/// says was added later is deferred when there is a search tool to find it by.
fn tools(req: &ModelRequest, options: RequestOptions<'_>) -> Vec<Value> {
    let added = added_names(req);
    let defer = options.tool_search.is_some();
    let mut out = Vec::with_capacity(req.tools.len() + 1);
    if let Some(search) = options.tool_search {
        out.push(match search {
            ToolSearch::Regex => json!({
                "type": "tool_search_tool_regex_20251119",
                "name": "tool_search_tool_regex",
            }),
            ToolSearch::Bm25 => json!({
                "type": "tool_search_tool_bm25_20251119",
                "name": "tool_search_tool_bm25",
            }),
        });
    }
    let start = out.len();
    let mut last_started = None;
    for (i, spec) in req.tools.iter().enumerate() {
        let late = added.contains(spec.name.as_str());
        let mut tool = tool_def(spec);
        if late && defer {
            tool["defer_loading"] = json!(true);
        }
        if !late {
            last_started = Some(start + i);
        }
        out.push(tool);
    }
    // A tool with `defer_loading` cannot carry `cache_control` (*verified 2026-11-29*, tool search
    // page): the breakpoint is on a tool that is not deferred.
    if let (Some(ttl), Some(i)) = (options.cache, last_started) {
        out[i]["cache_control"] = cache_control(ttl);
    }
    out
}

fn tool_def(spec: &ToolSpec) -> Value {
    let schema = if spec.parameters.is_null() {
        json!({"type": "object", "properties": {}})
    } else {
        spec.parameters.clone()
    };
    json!({
        "name": spec.name,
        "description": spec.description,
        "input_schema": schema,
    })
}

/// `tool_choice` (*verified 2026-11-29*, tool use pages: `auto`, `any`, `tool`, `none`). `Allowed`
/// is `auto`: a changed `tool_choice` invalidates the messages cache, so the subset is never sent
/// and the call-time refusal enforces it (ADR 0097, the owner's answer of 2026-11-29).
fn tool_choice(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto | ToolChoice::Allowed(_) => json!({"type": "auto"}),
        ToolChoice::None => json!({"type": "none"}),
        ToolChoice::Required => json!({"type": "any"}),
        ToolChoice::Tool(name) => json!({"type": "tool", "name": name}),
    }
}

struct Turn {
    role: &'static str,
    blocks: Vec<Value>,
}

fn push_turn(turns: &mut Vec<Turn>, role: &'static str, blocks: Vec<Value>) {
    if blocks.is_empty() {
        return;
    }
    match turns.last_mut() {
        // Consecutive user turns are one: the results of a round of calls, then a person's words.
        // The results come first (*verified 2026-11-29*, handle tool calls page).
        Some(last) if last.role == "user" && role == "user" => {
            last.blocks.extend(blocks);
            last.blocks
                .sort_by_key(|b| i32::from(b["type"] != "tool_result"));
        }
        _ => turns.push(Turn { role, blocks }),
    }
}

/// The `messages` of the history, in order. An assistant turn bound to this request's model, wire
/// and endpoint goes back as the provider's own blocks, value for value; any other renders its
/// neutral fields.
fn messages(req: &ModelRequest, options: RequestOptions<'_>) -> Result<Vec<Value>, ModelError> {
    let mut turns: Vec<Turn> = Vec::with_capacity(req.messages.len());
    for message in req.messages.iter() {
        match message {
            Message::User { content } => {
                let blocks = content
                    .iter()
                    .filter_map(|part| match part {
                        ContentPart::Text { text } if text.is_empty() => None,
                        ContentPart::Text { text } => Some(json!({"type": "text", "text": text})),
                        ContentPart::Image(image) => Some(image_block(image, &req.image_data)),
                        // `build_request` refused a request with a file before it got here.
                        ContentPart::File(_) => None,
                    })
                    .collect();
                push_turn(&mut turns, "user", blocks);
            }
            Message::Assistant {
                content,
                tool_calls,
                provider,
                ..
            } => {
                let replay = provider.as_ref().and_then(|turn| {
                    turn.replay_items(&req.model, Wire::Anthropic, options.endpoint)
                });
                if let Some(raw) = replay {
                    push_turn(&mut turns, "assistant", raw.to_vec());
                    continue;
                }
                let mut blocks = Vec::new();
                let text = joined_text(content);
                if !text.is_empty() {
                    blocks.push(json!({"type": "text", "text": text}));
                }
                for call in tool_calls {
                    // A call whose text was not JSON goes back as `{}`: the text is not echoed.
                    let input = match (&call.invalid_arguments, &call.arguments) {
                        (None, input @ Value::Object(_)) => input.clone(),
                        _ => json!({}),
                    };
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": call.id,
                        "name": call.name,
                        "input": input,
                    }));
                }
                push_turn(&mut turns, "assistant", blocks);
            }
            // The record says where a tool was added; this wire marks it by name in `tools`.
            Message::ToolsAdded { .. } => {}
            // Words the run was given after its first call: a text block in the user turn at the
            // point they came, after the cache breakpoint of `system` (ADR 0097, slice W3b).
            Message::WordsAdded { text } => {
                push_turn(
                    &mut turns,
                    "user",
                    vec![json!({"type": "text", "text": text})],
                );
            }
            Message::Tool {
                call_id,
                content,
                is_error,
                images,
                ..
            } => {
                let mut block = json!({"type": "tool_result", "tool_use_id": call_id});
                if images.is_empty() {
                    if !content.is_empty() {
                        block["content"] = json!(content);
                    }
                } else {
                    let mut parts = Vec::new();
                    if !content.is_empty() {
                        parts.push(json!({"type": "text", "text": content}));
                    }
                    parts.extend(images.iter().map(|i| image_block(i, &req.image_data)));
                    block["content"] = Value::Array(parts);
                }
                if *is_error {
                    block["is_error"] = json!(true);
                }
                push_turn(&mut turns, "user", vec![block]);
            }
        }
    }
    if let Some(ttl) = options.cache
        && let Some(last) = turns.last_mut()
    {
        // Thinking blocks cannot carry `cache_control`: the breakpoint is on the last block that can.
        if let Some(block) = last
            .blocks
            .iter_mut()
            .rev()
            .find(|b| !matches!(b["type"].as_str(), Some("thinking" | "redacted_thinking")))
            && let Some(object) = block.as_object_mut()
        {
            object.insert("cache_control".into(), cache_control(ttl));
        }
    }
    Ok(turns
        .into_iter()
        .map(|t| json!({"role": t.role, "content": t.blocks}))
        .collect())
}

fn joined_text(parts: &[ContentPart]) -> String {
    parts
        .iter()
        .map(|part| match part {
            ContentPart::Text { text } => text.as_str(),
            ContentPart::Image(_) | ContentPart::File(_) => "",
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// An image as a base64 `image` block, or, with no bytes to send, the line that says so.
fn image_block(image: &ImageRef, data: &ImageData) -> Value {
    match data.get(&image.sha256) {
        Some(bytes) => json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": image.media_type,
                "data": base64::engine::general_purpose::STANDARD.encode(bytes),
            },
        }),
        None => json!({"type": "text", "text": image.missing_line()}),
    }
}

// --------------------------------------------------------------- response --

/// Parse a non-streaming response body.
pub(crate) fn parse_completion(body: &[u8]) -> Result<ModelResponse, ModelError> {
    let value: Value = serde_json::from_slice(body).map_err(|e| {
        if e.is_eof() {
            ModelError::transient("response body ended early").with_source(e)
        } else {
            ModelError::protocol("response is not JSON").with_source(e)
        }
    })?;
    parse_message(&value)
}

/// Read a message object (a body, or what the stream's events add up to).
pub(crate) fn parse_message(value: &Value) -> Result<ModelResponse, ModelError> {
    if value.get("type").and_then(Value::as_str) == Some("error") {
        return Err(error_event(value));
    }
    let content: &[Value] = value
        .get("content")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    let mut reasoning: Vec<&str> = Vec::new();
    for block in content {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => text.push_str(block.get("text").and_then(Value::as_str).unwrap_or("")),
            Some("tool_use") => tool_calls.push(tool_call(block)?),
            Some("thinking") => {
                if let Some(t) = block
                    .get("thinking")
                    .and_then(Value::as_str)
                    .filter(|t| !t.is_empty())
                {
                    reasoning.push(t);
                }
            }
            // `redacted_thinking`, the server tool blocks and anything a later API adds are kept in
            // the items and have no neutral form.
            _ => {}
        }
    }
    let mut finish = match value.get("stop_reason").and_then(Value::as_str) {
        Some("tool_use") => FinishReason::ToolCalls,
        Some("max_tokens" | "model_context_window_exceeded") => FinishReason::Length,
        Some("refusal") => FinishReason::ContentFilter,
        Some("end_turn" | "stop_sequence") | None => FinishReason::Stop,
        Some(other) => FinishReason::Other(other.to_owned()),
    };
    // The calls are what matters to the agent loop, whatever the stop reason says.
    if !tool_calls.is_empty() && finish == FinishReason::Stop {
        finish = FinishReason::ToolCalls;
    }
    let provider = (!content.is_empty()).then(|| {
        // The parse does not know the request's model alias or endpoint: the client stamps them.
        ProviderTurn::new(String::new(), String::new())
            .with_wire(Wire::Anthropic)
            .with_items(content.to_vec())
    });
    Ok(ModelResponse {
        message: Message::Assistant {
            extra_content: None,
            content: if text.is_empty() {
                Vec::new()
            } else {
                vec![ContentPart::text(text)]
            },
            tool_calls,
            reasoning: None,
            provider,
        },
        finish,
        usage: usage(value.get("usage")),
        reasoning: Some(reasoning.join("\n\n")).filter(|r| !r.is_empty()),
    })
}

fn tool_call(block: &Value) -> Result<ToolCall, ModelError> {
    let name = block
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if name.is_empty() {
        return Err(ModelError::protocol("tool call has no name"));
    }
    let id = block
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| ModelError::protocol("tool call has no id"))?;
    let input = match block.get("input") {
        Some(input @ Value::Object(_)) => input.clone(),
        _ => json!({}),
    };
    Ok(ToolCall::new(id, name, input))
}

/// `usage`: `input_tokens` counts only what was neither read from nor written to the cache
/// (*verified 2026-11-29*, prompt caching page: total input is the three added), so the total is
/// the sum and the two cache fields are its parts.
fn usage(value: Option<&Value>) -> Usage {
    let Some(value) = value.filter(|v| v.is_object()) else {
        return Usage::default();
    };
    let count = |name: &str| value.get(name).and_then(Value::as_u64);
    let read = count("cache_read_input_tokens");
    let write = count("cache_creation_input_tokens").or_else(|| {
        // The breakdown by lifetime says the same when the total is absent.
        let by_ttl = value.get("cache_creation")?;
        let five = by_ttl
            .get("ephemeral_5m_input_tokens")
            .and_then(Value::as_u64);
        let hour = by_ttl
            .get("ephemeral_1h_input_tokens")
            .and_then(Value::as_u64);
        (five.is_some() || hour.is_some()).then(|| five.unwrap_or(0) + hour.unwrap_or(0))
    });
    let input = count("input_tokens")
        .unwrap_or(0)
        .saturating_add(read.unwrap_or(0))
        .saturating_add(write.unwrap_or(0));
    let mut usage = Usage::new(input, count("output_tokens").unwrap_or(0));
    usage.cached_input_tokens = read;
    usage.cache_write_input_tokens = write;
    usage.billing_id = Usage::billing_id_of(value);
    usage.accounted()
}

/// The words a context overflow carries (*unverified*: the reference does not quote the message, this
/// is what the API has answered; a gateway may word it otherwise and then the error stays invalid).
const CONTEXT_WORDS: [&str; 2] = ["prompt is too long", "exceed the context window"];

/// An HTTP failure, with the context overflow told apart (class `Invalid` either way).
pub(crate) fn refine_http_error(error: ModelError) -> ModelError {
    match error {
        ModelError::InvalidRequest { message, .. }
            if CONTEXT_WORDS
                .iter()
                .any(|w| message.to_ascii_lowercase().contains(w)) =>
        {
            ModelError::ContextLength(message)
        }
        other => other,
    }
}

/// The `error` object of an event or of a `200` with an error body: `{"type": "error", "error":
/// {"type", "message"}}` (*verified 2026-11-29*, errors page). Its `type` says the class.
fn error_event(value: &Value) -> ModelError {
    let error = value.get("error").filter(|e| e.is_object());
    let kind = error
        .and_then(|e| e.get("type"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let detail = error
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("no message");
    let message = format!("error in response body: {kind}: {detail}");
    match kind {
        "rate_limit_error" => ModelError::RateLimited { retry_after: None },
        "authentication_error" | "permission_error" => ModelError::Auth(message),
        "invalid_request_error" | "not_found_error" | "request_too_large" | "billing_error" => {
            refine_http_error(ModelError::invalid_request(message))
        }
        // `overloaded_error`, `api_error`, `timeout_error` and any type a later API adds: a failure
        // on the provider's side after it accepted the request.
        _ => ModelError::transient(message),
    }
}

/// The `error` of an `errored` line of a batch's results (*verified 2026-12-03*, the batch
/// processing page: "its `result.error` will be set to the standard error shape"), classed as an
/// `error` event is. A bare `{"type", "message"}` object is wrapped, for a gateway that drops the
/// outer layer.
pub(crate) fn batch_error(error: Option<&Value>) -> ModelError {
    match error {
        Some(value) if value.get("type").and_then(Value::as_str) == Some("error") => {
            error_event(value)
        }
        Some(value) if value.is_object() => error_event(&json!({"type": "error", "error": value})),
        _ => error_event(&json!({"type": "error"})),
    }
}

// ------------------------------------------------------------- streaming --

struct Partial {
    block: Value,
    /// The text of `input_json_delta`s.
    json: String,
}

/// Assembles streamed events into a [`ModelResponse`]. Feed it each `data:` payload with
/// [`Assembler::push`]; `message_stop` ends the message, and what the blocks add up to is read by
/// the same function as a complete body, so a stream and a complete answer are the same.
#[derive(Default)]
pub(crate) struct Assembler {
    blocks: BTreeMap<usize, Partial>,
    stop_reason: Option<String>,
    usage: Map<String, Value>,
    /// The arguments of calls whose text was not JSON, by call id.
    invalid: BTreeMap<String, String>,
    terminal: Option<ModelResponse>,
    announced: BTreeSet<String>,
    started: BTreeSet<String>,
}

/// The most of an invalid argument text that is kept (the journal and the state hold it).
const MAX_INVALID_ARGUMENTS: usize = 8 * 1024;

fn cut_invalid(raw: &str) -> String {
    if raw.len() <= MAX_INVALID_ARGUMENTS {
        return raw.to_owned();
    }
    let mut end = MAX_INVALID_ARGUMENTS;
    while !raw.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} [{} bytes cut]", &raw[..end], raw.len() - end)
}

fn append(block: &mut Value, member: &str, piece: &str) {
    let current = block.get(member).and_then(Value::as_str).unwrap_or("");
    block[member] = Value::String(format!("{current}{piece}"));
}

impl Assembler {
    pub(crate) fn push(&mut self, data: &str) -> Result<Vec<ModelDelta>, ModelError> {
        self.push_event(data, false)
    }

    /// Like [`Assembler::push`] for the event handed over when the connection closed without its
    /// terminator: a payload cut off mid-JSON is a truncated response, so it is transient.
    pub(crate) fn push_last(&mut self, data: &str) -> Result<Vec<ModelDelta>, ModelError> {
        self.push_event(data, true)
    }

    fn merge_usage(&mut self, usage: Option<&Value>) {
        if let Some(Value::Object(fields)) = usage {
            for (key, value) in fields {
                // `billing_id` is the gateway's debit id (a string); the rest are counts.
                if value.is_number() || (key == "billing_id" && value.is_string()) {
                    self.usage.insert(key.clone(), value.clone());
                }
            }
        }
    }

    fn push_event(&mut self, data: &str, last: bool) -> Result<Vec<ModelDelta>, ModelError> {
        let value: Value = serde_json::from_str(data).map_err(|e| {
            if last && e.is_eof() {
                ModelError::transient("stream ended inside an event").with_source(e)
            } else {
                ModelError::protocol("stream event is not JSON").with_source(e)
            }
        })?;
        if self.terminal.is_some() {
            return Ok(Vec::new());
        }
        let index = value
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|i| usize::try_from(i).ok())
            .unwrap_or(0);
        let mut out = Vec::new();
        match value.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                self.merge_usage(value.pointer("/message/usage"));
            }
            Some("content_block_start") => {
                let block = value.get("content_block").cloned().unwrap_or(Value::Null);
                if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                    self.started
                        .insert(block["id"].as_str().unwrap_or_default().to_owned());
                    out.push(ModelDelta::ToolCallStarted {
                        id: block["id"].as_str().unwrap_or_default().to_owned(),
                        name: block["name"].as_str().unwrap_or_default().to_owned(),
                    });
                }
                self.blocks.insert(
                    index,
                    Partial {
                        block,
                        json: String::new(),
                    },
                );
            }
            Some("content_block_delta") => {
                let Some(partial) = self.blocks.get_mut(&index) else {
                    return Err(ModelError::protocol(
                        "stream delta for a content block that never started",
                    ));
                };
                let delta = value.get("delta").unwrap_or(&Value::Null);
                let piece = |name: &str| delta.get(name).and_then(Value::as_str).unwrap_or("");
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        append(&mut partial.block, "text", piece("text"));
                        if !piece("text").is_empty() {
                            out.push(ModelDelta::Text(piece("text").to_owned()));
                        }
                    }
                    Some("thinking_delta") => {
                        append(&mut partial.block, "thinking", piece("thinking"));
                        if !piece("thinking").is_empty() {
                            out.push(ModelDelta::Reasoning(piece("thinking").to_owned()));
                        }
                    }
                    Some("signature_delta") => {
                        append(&mut partial.block, "signature", piece("signature"));
                    }
                    Some("input_json_delta") => {
                        partial.json.push_str(piece("partial_json"));
                        let id = partial.block.get("id").and_then(Value::as_str);
                        if let Some(id) = id.filter(|_| !piece("partial_json").is_empty())
                            && self.started.contains(id)
                        {
                            out.push(ModelDelta::ToolCallArguments {
                                id: id.to_owned(),
                                text: piece("partial_json").to_owned(),
                            });
                        }
                    }
                    // `citations_delta` and any delta a later API adds.
                    _ => {}
                }
            }
            Some("content_block_stop") => {
                if let Some(call) = self.close_block(index) {
                    self.announced.insert(call.id.clone());
                    out.push(ModelDelta::ToolCallComplete(call));
                }
            }
            Some("message_delta") => {
                if let Some(reason) = value.pointer("/delta/stop_reason").and_then(Value::as_str) {
                    self.stop_reason = Some(reason.to_owned());
                }
                self.merge_usage(value.get("usage"));
            }
            Some("message_stop") => self.stop()?,
            Some("error") => return Err(error_event(&value)),
            // `ping` and any event a later API adds (*verified 2026-11-29*, streaming page: new
            // event types may be added).
            _ => {}
        }
        Ok(out)
    }

    /// A block is whole: its argument text becomes its `input`; a call is the value it is.
    fn close_block(&mut self, index: usize) -> Option<ToolCall> {
        let partial = self.blocks.get_mut(&index)?;
        let kind = partial
            .block
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if !matches!(kind.as_deref(), Some("tool_use" | "server_tool_use"))
            || partial.json.trim().is_empty()
        {
            return self.call_of(index);
        }
        match serde_json::from_str::<Value>(&partial.json) {
            Ok(input @ Value::Object(_)) => partial.block["input"] = input,
            _ => {
                partial.block["input"] = json!({});
                if kind.as_deref() == Some("tool_use") {
                    let id = partial.block["id"].as_str().unwrap_or_default().to_owned();
                    self.invalid.insert(id, cut_invalid(&partial.json));
                }
            }
        }
        self.call_of(index)
    }

    fn call_of(&self, index: usize) -> Option<ToolCall> {
        let block = &self.blocks.get(&index)?.block;
        if block.get("type").and_then(Value::as_str) != Some("tool_use") {
            return None;
        }
        let call = tool_call(block).ok()?;
        Some(self.with_invalid(call))
    }

    fn with_invalid(&self, call: ToolCall) -> ToolCall {
        match self.invalid.get(&call.id) {
            Some(raw) => ToolCall::with_invalid_arguments(call.id, call.name, raw.clone()),
            None => call,
        }
    }

    fn stop(&mut self) -> Result<(), ModelError> {
        let open: Vec<usize> = self.blocks.keys().copied().collect();
        for index in open {
            // A block whose stop never came is closed by the end of the message.
            self.close_block(index);
        }
        let mut message = json!({
            "type": "message",
            "content": self.blocks.values().map(|p| p.block.clone()).collect::<Vec<_>>(),
            "usage": Value::Object(self.usage.clone()),
        });
        if let Some(reason) = &self.stop_reason {
            message["stop_reason"] = json!(reason);
        }
        let mut response = parse_message(&message)?;
        if let Message::Assistant { tool_calls, .. } = &mut response.message {
            for call in tool_calls.iter_mut() {
                if let Some(raw) = self.invalid.get(&call.id) {
                    *call = ToolCall::with_invalid_arguments(
                        call.id.clone(),
                        call.name.clone(),
                        raw.clone(),
                    );
                }
            }
        }
        self.terminal = Some(response);
        Ok(())
    }

    /// The calls of the finished message that were never announced while they streamed.
    pub(crate) fn remaining(&mut self) -> Vec<ModelDelta> {
        let Some(response) = &self.terminal else {
            return Vec::new();
        };
        response
            .message
            .tool_calls()
            .iter()
            .filter(|call| !self.announced.contains(&call.id))
            .flat_map(|call| {
                let started =
                    (!self.started.contains(&call.id)).then(|| ModelDelta::ToolCallStarted {
                        id: call.id.clone(),
                        name: call.name.clone(),
                    });
                started
                    .into_iter()
                    .chain([ModelDelta::ToolCallComplete(call.clone())])
            })
            .collect()
    }

    /// Finish the stream. Fails if the server never sent `message_stop`, rather than fabricating a
    /// response from a truncated stream.
    pub(crate) fn finish(self) -> Result<ModelResponse, ModelError> {
        self.terminal
            .ok_or_else(|| ModelError::transient("stream ended without message_stop"))
    }
}
