//! The Responses wire format: the request body, the reading of a response object, and the assembly
//! of streamed events. Pure functions, no I/O.
//!
//! Every fact about the API is dated in the crate README and on the evidence page of ADR 0097.

use std::collections::{BTreeMap, BTreeSet};

use adam_model::{
    ContentPart, FileRef, FinishReason, ImageData, ImageRef, Message, ModelDelta, ModelError,
    ModelRequest, ModelResponse, ProviderTurn, ResponseLink, ToolCall, ToolChoice, Usage, Wire,
};
use adam_model_http::from_error_object;
use base64::Engine as _;
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};

use crate::ReasoningSummary;

/// The members of a body that the runtime owns: `MODEL_EXTRA_BODY` may not set them. `store`,
/// `include` and `previous_response_id` are the stateless contract (ADR 0097 decision 2).
pub(crate) const RESERVED_BODY_KEYS: [&str; 11] = [
    "model",
    "input",
    "instructions",
    "tools",
    "tool_choice",
    "stream",
    "store",
    "include",
    "previous_response_id",
    "background",
    "background_options",
];

/// What a client adds to every request beside the [`ModelRequest`] itself.
#[derive(Clone, Copy, Default)]
pub(crate) struct RequestOptions<'a> {
    /// Members merged into the body; they win over what the runtime wrote, except
    /// [`RESERVED_BODY_KEYS`] (refused when the client is built) and the reasoning effort a typed
    /// level writes.
    pub(crate) extra_body: Option<&'a Map<String, Value>>,
    /// Send [`ModelRequest::prompt_cache_key`] as the body's `prompt_cache_key`.
    pub(crate) prompt_cache_key: bool,
    /// The client's stable id of the endpoint: the items of a turn go back only to the model alias,
    /// wire and endpoint that produced them.
    pub(crate) endpoint: &'a str,
    /// Ask for a summary of the model's reasoning (`reasoning.summary`), which is what a person reads
    /// of it; absent asks for none.
    pub(crate) reasoning_summary: Option<ReasoningSummary>,
    /// Run the call as a background response with this completion window (ADR 0098, slice D2).
    pub(crate) background: Option<crate::BackgroundWindow>,
    /// The deployment's profiles: whether a model takes the `additional_tools` item is read from
    /// its profile (`additionalTools`), and no other way.
    pub(crate) profiles: Option<&'a adam_model::ModelProfiles>,
}

// ---------------------------------------------------------------- request --

/// How a request meets the provider's stored responses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// Nothing is kept at the provider: `store: false`, the whole history, never a
    /// `previous_response_id`. Background and batch calls, and a client built without chaining.
    Stateless,
    /// The response is kept (`store: true`) and the request chains to the last turn the provider
    /// holds, when the history still matches it: only the items after that turn are sent, with its
    /// `previous_response_id`. With no such turn it is a [`State::Full`] request.
    Chain,
    /// The response is kept (`store: true`) and the whole history is sent, with no
    /// `previous_response_id`: the first call of a conversation, a history that no longer matches
    /// the provider's, and the one resend after the provider forgot a response.
    Full,
}

/// A request body and what the client needs to link the answer to it.
pub(crate) struct Built {
    /// The JSON body.
    pub(crate) body: Vec<u8>,
    /// Whether the body names a `previous_response_id`: the caller may send the whole history if
    /// the provider says it does not know that response.
    pub(crate) chained: bool,
    /// The fingerprint state after the whole history of the request, chained or not
    /// ([`Prefix`]): the answer's output items are fed in and it becomes the answer's
    /// [`ResponseLink`](adam_model::ResponseLink).
    pub(crate) prefix: Prefix,
}

/// A running fingerprint of the items of a history (SHA-256 over each item's JSON, length-prefixed
/// so two histories never hash alike by moving a boundary).
#[derive(Clone, Default)]
pub(crate) struct Prefix(Sha256);

impl Prefix {
    pub(crate) fn feed(&mut self, item: &Value) {
        // A `Value` always serializes.
        let bytes = serde_json::to_vec(item).unwrap_or_default();
        self.0.update((bytes.len() as u64).to_be_bytes());
        self.0.update(&bytes);
    }

    pub(crate) fn hex(self) -> String {
        use std::fmt::Write as _;
        self.0
            .finalize()
            .iter()
            .fold(String::with_capacity(64), |mut out, byte| {
                let _ = write!(out, "{byte:02x}");
                out
            })
    }
}

/// The input items of a history, and where each message's items end.
struct Rendered {
    items: Vec<Value>,
    /// `ends[i]` is how many of `items` the messages `0..=i` made.
    ends: Vec<usize>,
}

/// The id a chained request names, and the position in the rendered items after which the new
/// items start. `None` when there is no turn the provider holds that this history still matches.
fn chain_point(req: &ModelRequest, endpoint: &str, rendered: &Rendered) -> Option<(String, usize)> {
    // The last turn this binding replays: the provider holds that one and everything before it.
    let (index, turn) = req
        .messages
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, m)| match m {
            Message::Assistant {
                provider: Some(turn),
                ..
            } if turn
                .replay_items(&req.model, Wire::Responses, endpoint)
                .is_some() =>
            {
                Some((i, turn))
            }
            _ => None,
        })?;
    let link = turn.response.as_ref()?;
    let end = *rendered.ends.get(index)?;
    // Nothing after it: there would be no new input to send.
    if !valid_id(&link.id) || link.prefix.is_empty() || end >= rendered.items.len() {
        return None;
    }
    let mut prefix = Prefix::default();
    for item in &rendered.items[..end] {
        prefix.feed(item);
    }
    (prefix.hex() == link.prefix).then(|| (link.id.clone(), end))
}

/// Serialize `req` as a stateless Responses body: `store: false`, the encrypted reasoning included,
/// never a `previous_response_id`.
pub(crate) fn build_request(
    req: &ModelRequest,
    stream: bool,
    options: RequestOptions<'_>,
) -> Result<Vec<u8>, ModelError> {
    build(req, stream, options, State::Stateless).map(|built| built.body)
}

/// Serialize `req` as a Responses body in `state`.
pub(crate) fn build(
    req: &ModelRequest,
    stream: bool,
    options: RequestOptions<'_>,
    state: State,
) -> Result<Built, ModelError> {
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

    let mut body = Map::new();
    body.insert("model".into(), json!(req.model));
    if let Some(system) = req.system.as_deref().filter(|s| !s.is_empty()) {
        body.insert("instructions".into(), json!(system));
    }
    let takes_additional_tools = options
        .profiles
        .and_then(|profiles| profiles.profile(&req.model))
        .is_some_and(|profile| profile.additional_tools == Some(true));
    let rendered = input_items(req, options.endpoint, takes_additional_tools)?;
    let mut prefix = Prefix::default();
    for item in &rendered.items {
        prefix.feed(item);
    }
    let point = (state == State::Chain)
        .then(|| chain_point(req, options.endpoint, &rendered))
        .flatten();
    let input = match &point {
        Some((id, end)) => {
            body.insert("previous_response_id".into(), json!(id));
            rendered.items[*end..].to_vec()
        }
        None => rendered.items,
    };
    body.insert("input".into(), Value::Array(input));
    if !req.tools.is_empty() {
        body.insert("tools".into(), Value::Array(tools(req)));
        body.insert("tool_choice".into(), tool_choice(&req.tool_choice));
        // The agent runs the calls of one reply together (up to its parallel limit) and says so in its
        // instructions, so the request says the model may make several. OpenAI's default is true, but a
        // self-hosted server decides from its chat template (llama.cpp: a template it does not read as
        // parallel gets a grammar that ends after ONE call). `MODEL_EXTRA_BODY` is merged after this and wins.
        body.insert("parallel_tool_calls".into(), json!(true));
    }
    if let Some(max) = req.max_output_tokens {
        body.insert("max_output_tokens".into(), json!(max));
    }
    if let Some(t) = req.temperature {
        body.insert("temperature".into(), json!(t));
    }
    if let Some(p) = req.top_p {
        body.insert("top_p".into(), json!(p));
    }
    if !req.metadata.is_empty() {
        body.insert("metadata".into(), json!(req.metadata));
    }
    if options.prompt_cache_key
        && let Some(key) = req
            .prompt_cache_key
            .as_deref()
            .filter(|key| !key.is_empty())
    {
        body.insert("prompt_cache_key".into(), json!(key));
    }
    // The members the client owns are written last, so no extra body can undo them.
    let mut members = body;
    for extra in [options.extra_body, call_extra].into_iter().flatten() {
        for (key, value) in extra {
            members.insert(key.clone(), value.clone());
        }
    }
    reasoning_member(req, options, &mut members);
    members.insert("store".into(), json!(state != State::Stateless));
    members.insert("include".into(), json!(["reasoning.encrypted_content"]));
    if let Some(window) = options.background {
        // Only the default window streams (background guide, *verified 2026-12-03*): a stream with
        // `2h` or `8h` is a bug of the caller, never sent.
        if stream && window != crate::BackgroundWindow::Soonest {
            return Err(ModelError::invalid_request(format!(
                "a background call with the {window} window cannot stream"
            )));
        }
        members.insert("background".into(), json!(true));
        members.insert(
            "background_options".into(),
            json!({"completion_window": window.as_str()}),
        );
    }
    if stream {
        members.insert("stream".into(), json!(true));
    }
    let body = serde_json::to_vec(&Value::Object(members))
        .map_err(|e| ModelError::invalid_request("request is not serializable").with_source(e))?;
    Ok(Built {
        body,
        chained: point.is_some(),
        prefix,
    })
}

/// Link `response` to the response object `id` of the provider, given the fingerprint of the
/// history its request carried: the next request may chain to it ([`State::Chain`]). A response with
/// no items, or that the provider gave no usable id, is left unlinked.
pub(crate) fn link(response: &mut ModelResponse, mut prefix: Prefix) {
    let Message::Assistant {
        provider: Some(turn),
        ..
    } = &mut response.message
    else {
        return;
    };
    let Some(link) = turn.response.as_mut() else {
        return;
    };
    for item in &turn.items {
        prefix.feed(item);
    }
    link.prefix = prefix.hex();
}

/// Take the link off `response`: its request was not made to be chained to.
pub(crate) fn unlink(response: &mut ModelResponse) {
    if let Message::Assistant {
        provider: Some(turn),
        ..
    } = &mut response.message
    {
        turn.response = None;
    }
}

/// `reasoning: {effort, summary}`: the typed level of the request writes `effort` over whatever the
/// extra body holds in that object; the object's other members stay. The profile's chat-only
/// `reasoningWire` (ADR 0063) means nothing here: Responses has the one place.
fn reasoning_member(
    req: &ModelRequest,
    options: RequestOptions<'_>,
    members: &mut Map<String, Value>,
) {
    if req.reasoning_effort.is_none() && options.reasoning_summary.is_none() {
        return;
    }
    // A member that is not an object cannot hold `effort`: the typed values replace it.
    let mut reasoning = match members.remove("reasoning") {
        Some(Value::Object(existing)) => existing,
        _ => Map::new(),
    };
    if let Some(level) = req.reasoning_effort {
        reasoning.insert("effort".into(), json!(level.as_str()));
    }
    if let Some(summary) = options.reasoning_summary {
        reasoning.insert("summary".into(), json!(summary.as_str()));
    }
    members.insert("reasoning".into(), Value::Object(reasoning));
}

fn tools(req: &ModelRequest) -> Vec<Value> {
    tool_defs(&req.tools)
}

/// The function declarations of `specs`: the members of `tools` and of an `additional_tools` item.
fn tool_defs(specs: &[adam_model::ToolSpec]) -> Vec<Value> {
    specs
        .iter()
        .map(|t| {
            let parameters = if t.parameters.is_null() {
                json!({"type": "object", "properties": {}})
            } else {
                t.parameters.clone()
            };
            // `strict: false` is written, not left out: a Responses request that omits it tries to
            // normalise the schema into strict mode (every property required, no additional ones),
            // which adam's tool schemas are not written for.
            json!({
                "type": "function",
                "name": t.name,
                "description": t.description,
                "parameters": parameters,
                "strict": false,
            })
        })
        .collect()
}

fn tool_choice(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto => json!("auto"),
        ToolChoice::None => json!("none"),
        ToolChoice::Required => json!("required"),
        ToolChoice::Tool(name) => json!({"type": "function", "name": name}),
        // The array stays whole and only these may be called, so the cache of `tools` holds
        // (*verified 2026-11-29*: function-calling guide, "Restrict tool calls with `tool_choice`
        // `allowed_tools`"; `mode` is `auto` or `required`, each entry `{type: "function", name}`).
        ToolChoice::Allowed(names) => json!({
            "type": "allowed_tools",
            "mode": "auto",
            "tools": names
                .iter()
                .map(|name| json!({"type": "function", "name": name}))
                .collect::<Vec<_>>(),
        }),
    }
}

/// The `input` items of the history, in order. An assistant turn bound to this request's model,
/// wire and endpoint goes back as the provider's own items, value for value; any other renders its
/// neutral fields.
fn input_items(
    req: &ModelRequest,
    endpoint: &str,
    takes_additional_tools: bool,
) -> Result<Rendered, ModelError> {
    let mut items = Vec::with_capacity(req.messages.len() + 4);
    let mut ends = Vec::with_capacity(req.messages.len());
    for message in req.messages.iter() {
        render_message(req, endpoint, takes_additional_tools, message, &mut items)?;
        ends.push(items.len());
    }
    Ok(Rendered { items, ends })
}

/// The items of `message`, pushed on `items`.
fn render_message(
    req: &ModelRequest,
    endpoint: &str,
    takes_additional_tools: bool,
    message: &Message,
    items: &mut Vec<Value>,
) -> Result<(), ModelError> {
    match message {
        Message::User { content } => items.push(json!({
            "role": "user",
            "content": user_content(content, &req.image_data),
        })),
        Message::Assistant {
            content,
            tool_calls,
            provider,
            ..
        } => {
            let replay = provider
                .as_ref()
                .and_then(|turn| turn.replay_items(&req.model, Wire::Responses, endpoint));
            if let Some(raw) = replay {
                items.extend(raw.iter().cloned());
                return Ok(());
            }
            let text = joined_text(content);
            if !text.is_empty() {
                // `type` is written: llama.cpp reads an assistant item by it and refuses one without
                // ("Cannot determine type of 'item'"); OpenAI takes the same item.
                items.push(json!({
                    "type": "message",
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": text}],
                }));
            }
            for call in tool_calls {
                // A call whose text was not JSON goes back as `{}`: the text is not echoed.
                let arguments = if call.invalid_arguments.is_some() {
                    "{}".to_owned()
                } else {
                    serde_json::to_string(&call.arguments).map_err(|e| {
                        ModelError::invalid_request(format!(
                            "arguments of tool call {} are not serializable",
                            call.id
                        ))
                        .with_source(e)
                    })?
                };
                items.push(json!({
                    "type": "function_call",
                    "call_id": call.id,
                    "name": call.name,
                    "arguments": arguments,
                }));
            }
        }
        // Tools the run was given after its first call: the item makes them available from
        // here on, and the `tools` array does not change (ADR 0097, decision 4; *verified
        // 2026-11-29*: tool-search guide, "Add tools at a specific point with
        // `additional_tools`", `role: developer`, the tools after that item only).
        // Only for a model whose profile declares it takes the item (`additionalTools`): for
        // any other the loop has put the tools in the array, and the record sends nothing.
        Message::ToolsAdded { tools } => {
            if takes_additional_tools {
                items.push(json!({
                    "type": "additional_tools",
                    "role": "developer",
                    "tools": tool_defs(tools),
                }));
            }
        }
        // Words the run was given after its first call, at the point they came, so `instructions`
        // keeps the bytes of the first call and the cache of the whole input holds (ADR 0097,
        // slice W3b). A `developer` message for a model whose profile declares it takes late
        // items (`additionalTools`); for any other a `user` message, as the chat wire sends it:
        // llama.cpp turns a developer message into `system`, and a template such as Qwen's
        // refuses one that is not first ("System message must be at the beginning", a 500). The
        // record's text opens with the lead that says the words are the application's own
        // (`WORDS_ADDED_LEAD`), the same marking on every wire. `instructions` is not rewritten
        // instead: that would re-read the whole chat at the provider on every change.
        Message::WordsAdded { text } => items.push(json!({
            "type": "message",
            "role": if takes_additional_tools { "developer" } else { "user" },
            "content": [{"type": "input_text", "text": text}],
        })),
        // The Responses format has no error flag on a call's output, so `is_error` is not sent:
        // a tool describes its failure in its content.
        Message::Tool {
            call_id,
            content,
            images,
            ..
        } => {
            let output = if images.is_empty() {
                Value::String(content.clone())
            } else {
                // The reference lists `input_text`, `input_image` and `input_file` parts as the
                // output of a call (*verified 2026-11-29*, see the crate README).
                let mut parts = vec![json!({"type": "input_text", "text": content})];
                parts.extend(
                    images
                        .iter()
                        .map(|image| image_part(image, &req.image_data)),
                );
                Value::Array(parts)
            };
            items.push(json!({
                "type": "function_call_output",
                "call_id": call_id,
                "output": output,
            }));
        }
    }
    Ok(())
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

/// A user message's content: one string when every part is text (the text parts joined with a
/// blank line, as the chat wire sends them), else typed parts. The [`ContentPart`] match fails to
/// compile when a variant is added, which is where to send it.
fn user_content(parts: &[ContentPart], data: &ImageData) -> Value {
    if !parts
        .iter()
        .any(|part| matches!(part, ContentPart::Image(_) | ContentPart::File(_)))
    {
        return Value::String(joined_text(parts));
    }
    let mut typed = Vec::with_capacity(parts.len());
    for part in parts {
        match part {
            ContentPart::Text { text } if text.is_empty() => {}
            ContentPart::Text { text } => typed.push(json!({"type": "input_text", "text": text})),
            ContentPart::Image(image) => typed.push(image_part(image, data)),
            ContentPart::File(file) => typed.push(file_part(file)),
        }
    }
    Value::Array(typed)
}

/// An image as an `input_image` part: a data URL with the bytes, or, with no bytes to send, the
/// line that says so. No `detail` member is sent (the default is `auto`).
fn image_part(image: &ImageRef, data: &ImageData) -> Value {
    match data.get(&image.sha256) {
        Some(bytes) => json!({
            "type": "input_image",
            "image_url": format!(
                "data:{};base64,{}",
                image.media_type,
                base64::engine::general_purpose::STANDARD.encode(bytes)
            ),
        }),
        None => json!({"type": "input_text", "text": image.missing_line()}),
    }
}

/// A file named by id: an image type is an `input_image` with a `file_id`, any other type an
/// `input_file` with a `file_id` and the file's name, when it has a safe one. The gateway reads the
/// file for the person's own account; adam sends no byte, no link and no path, and a gateway that
/// cannot read the id refuses the request (a final error, ADR 0112 decision 5).
fn file_part(file: &FileRef) -> Value {
    if file.is_image() {
        return json!({"type": "input_image", "file_id": file.file_id});
    }
    let mut part = json!({"type": "input_file", "file_id": file.file_id});
    if let Some(name) = file.name.as_deref().and_then(safe_name) {
        part["filename"] = Value::String(name);
    }
    part
}

/// The longest file name sent, in characters.
const MAX_FILE_NAME_CHARS: usize = 64;

/// `name` as a file name and nothing else: its last path segment, every character that is not an
/// ASCII letter, digit, `.`, `_` or `-` written `_`, no leading dot, at most 64 characters; `None`
/// when nothing is left. The same rule as `adam_runtime::safe_file_name`.
fn safe_name(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(MAX_FILE_NAME_CHARS)
        .collect();
    let clean = clean.trim_start_matches('.');
    (!clean.is_empty()).then(|| clean.to_owned())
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
    // A gateway that answers `200` with a bare error object.
    if value.get("status").is_none()
        && value.get("output").is_none()
        && value.get("error").is_some_and(|e| !e.is_null())
    {
        return Err(from_error_object(&value));
    }
    parse_response(&value)
}

/// A background response as the API first answers it, or as a poll does: its id and the object.
pub(crate) struct Job {
    pub(crate) id: String,
    pub(crate) value: Value,
}

impl Job {
    /// Whether the response is still being made (`queued` or `in_progress`): poll again.
    pub(crate) fn pending(&self) -> bool {
        matches!(
            self.value.get("status").and_then(Value::as_str),
            Some("queued" | "in_progress")
        )
    }
}

/// Whether `id` is safe to put in a URL path: a provider's id is data, never a path.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Read the body of a create or a retrieve of a background response.
pub(crate) fn parse_job(body: &[u8]) -> Result<Job, ModelError> {
    let value: Value = serde_json::from_slice(body).map_err(|e| {
        if e.is_eof() {
            ModelError::transient("response body ended early").with_source(e)
        } else {
            ModelError::protocol("response is not JSON").with_source(e)
        }
    })?;
    if value.get("status").is_none() && value.get("error").is_some_and(|e| !e.is_null()) {
        return Err(from_error_object(&value));
    }
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| valid_id(id))
        .ok_or_else(|| ModelError::protocol("a background response came without a usable id"))?
        .to_owned();
    Ok(Job { id, value })
}

/// Read a response object (a body, or the `response` of a stream's terminal event).
pub(crate) fn parse_response(value: &Value) -> Result<ModelResponse, ModelError> {
    let status = value.get("status").and_then(Value::as_str);
    match status {
        Some("failed") => return Err(response_error(value.get("error"))),
        Some("cancelled") => return Err(ModelError::transient("the response was cancelled")),
        Some("in_progress" | "queued") => {
            return Err(ModelError::protocol("the response is not finished"));
        }
        _ => {}
    }
    let output: &[Value] = value
        .get("output")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);

    let mut text = String::new();
    let mut refused = false;
    let mut tool_calls = Vec::new();
    let mut reasoning: Vec<String> = Vec::new();
    for item in output {
        match item.get("type").and_then(Value::as_str) {
            Some("message") => {
                for part in item
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    match part.get("type").and_then(Value::as_str) {
                        Some("output_text") => {
                            text.push_str(part.get("text").and_then(Value::as_str).unwrap_or(""));
                        }
                        Some("refusal") => {
                            refused = true;
                            text.push_str(
                                part.get("refusal").and_then(Value::as_str).unwrap_or(""),
                            );
                        }
                        _ => {}
                    }
                }
            }
            Some("function_call") => tool_calls.push(tool_call(item)?),
            Some("reasoning") => {
                if let Some(summary) = reasoning_text(item) {
                    reasoning.push(summary);
                }
            }
            // Anything else the model emitted (a hosted tool's call, say) is kept in the items and
            // has no neutral form.
            _ => {}
        }
    }

    let mut finish = match status {
        Some("incomplete") => match value
            .pointer("/incomplete_details/reason")
            .and_then(Value::as_str)
        {
            Some("max_output_tokens") => FinishReason::Length,
            Some("content_filter") => FinishReason::ContentFilter,
            Some(other) => FinishReason::Other(other.to_owned()),
            None => FinishReason::Other("incomplete".to_owned()),
        },
        _ => FinishReason::Stop,
    };
    if refused && finish == FinishReason::Stop {
        finish = FinishReason::ContentFilter;
    }
    // The calls are what matters to the agent loop, whatever `status` says.
    if !tool_calls.is_empty() && finish == FinishReason::Stop {
        finish = FinishReason::ToolCalls;
    }

    let provider = (!output.is_empty()).then(|| {
        // The parse does not know the request's model alias or endpoint: the client stamps them.
        let turn = ProviderTurn::new(String::new(), String::new())
            .with_wire(Wire::Responses)
            .with_items(output.to_vec());
        // The provider's id, unchecked beyond being safe to send back; the client sets the
        // fingerprint ([`link`]) or takes the link off ([`unlink`]). A response that says
        // `"store": false` was not kept (a provider that stores nothing answers so, whatever the
        // request asked): it is no chaining point, so the next request sends the whole history.
        let kept = value.get("store").and_then(Value::as_bool) != Some(false);
        match value
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| kept && valid_id(id))
        {
            Some(id) => turn.with_response(ResponseLink::new(id, "")),
            None => turn,
        }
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

/// What a person reads of a `reasoning` item: its summary parts, or, from a model that sends its
/// raw reasoning text, that text.
fn reasoning_text(item: &Value) -> Option<String> {
    let parts = |key: &str| -> Vec<&str> {
        item.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .filter(|text| !text.is_empty())
            .collect()
    };
    let summary = parts("summary");
    let texts = if summary.is_empty() {
        parts("content")
    } else {
        summary
    };
    (!texts.is_empty()).then(|| texts.join("\n\n"))
}

/// A `function_call` item as the call it asks for. The item's own id (`fc_...`) is kept beside the
/// `call_id` in [`ToolCall::opaque`] (ADR 0097 decision 2).
fn tool_call(item: &Value) -> Result<ToolCall, ModelError> {
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    check_name(&name)?;
    let id = item
        .get("call_id")
        .or_else(|| item.get("id"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map_or_else(fallback_id, str::to_owned);
    let raw = match item.get("arguments") {
        Some(Value::String(raw)) => raw.clone(),
        // A gateway that sends the arguments as an object.
        Some(Value::Object(object)) => Value::Object(object.clone()).to_string(),
        _ => String::new(),
    };
    Ok(build_call(
        id,
        name,
        &raw,
        item.get("id").and_then(Value::as_str),
    ))
}

fn build_call(id: String, name: String, raw: &str, item_id: Option<&str>) -> ToolCall {
    let mut call = match parse_arguments(raw) {
        Ok(arguments) => ToolCall::new(id, name, arguments),
        Err(raw) => ToolCall::with_invalid_arguments(id, name, raw),
    };
    call.opaque = item_id
        .filter(|id| !id.is_empty())
        .map(|id| BTreeMap::from([("item_id".to_owned(), json!(id))]));
    call
}

/// `usage` of a response: the totals and, where the provider breaks them down,
/// `input_tokens_details.cached_tokens`, `input_tokens_details.cache_write_tokens` and
/// `output_tokens_details.reasoning_tokens` (*verified 2026-11-29*). A detail that is absent,
/// `null` or not a whole number leaves its part `None`.
fn usage(value: Option<&Value>) -> Usage {
    let Some(value) = value.filter(|v| v.is_object()) else {
        return Usage::default();
    };
    let count = |pointer: &str| value.pointer(pointer).and_then(Value::as_u64);
    let mut usage = Usage::new(
        count("/input_tokens").unwrap_or(0),
        count("/output_tokens").unwrap_or(0),
    );
    usage.cached_input_tokens = count("/input_tokens_details/cached_tokens");
    usage.cache_write_input_tokens = count("/input_tokens_details/cache_write_tokens");
    usage.reasoning_tokens = count("/output_tokens_details/reasoning_tokens");
    usage.billing_id = Usage::billing_id_of(value);
    // A gateway that counts a part beside its total, not in it, has the part added in.
    usage.accounted()
}

/// The error of a `failed` response (`response.error`): its code says the class.
fn response_error(error: Option<&Value>) -> ModelError {
    let wrapped = json!({"error": error.filter(|e| !e.is_null()).cloned().unwrap_or(Value::Null)});
    classify_error_object(&wrapped, error)
}

/// An error object as the stream says it: `invalid_*` codes and the gateway's `input_file_*` codes
/// (a file it cannot read, ADR 0112 decision 5) are the request's (it will not succeed by being
/// sent again), the rest as [`from_error_object`] reads them.
fn classify_error_object(wrapped: &Value, error: Option<&Value>) -> ModelError {
    let code = error
        .and_then(|e| e.get("code"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if (code.starts_with("invalid_") && code != "invalid_request_error")
        || code.starts_with("input_file_")
    {
        let message = error
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("the model refused the request");
        return ModelError::invalid_request(format!("error in response body: {message}"));
    }
    from_error_object(wrapped)
}

/// The `error` event: its members are `code`, `message`, `param`, `type`, at the top level
/// (*verified 2026-11-29*); a nested `error` object (the WebSocket form) is read too.
fn error_event(value: &Value) -> ModelError {
    let object = value
        .get("error")
        .filter(|e| e.is_object())
        .cloned()
        .unwrap_or_else(|| {
            let mut object = Map::new();
            for key in ["code", "message", "param", "type"] {
                if let Some(member) = value.get(key) {
                    object.insert(key.to_owned(), member.clone());
                }
            }
            Value::Object(object)
        });
    classify_error_object(&json!({"error": object}), Some(&object))
}

/// An id for a tool call the provider gave none: `call_` and 16 random hexadecimal digits, new for
/// every call of every response (the response is journaled with them, so a resumed run reads the
/// ones that were made).
fn fallback_id() -> String {
    use std::hash::{BuildHasher as _, Hasher as _};
    use std::sync::atomic::{AtomicU64, Ordering};
    static MADE: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(MADE.fetch_add(1, Ordering::Relaxed));
    format!("call_{:016x}", hasher.finish())
}

fn check_name(name: &str) -> Result<(), ModelError> {
    if name.is_empty() {
        return Err(ModelError::protocol("tool call has no name"));
    }
    Ok(())
}

/// The most of an invalid argument text that is kept (the journal and the state hold it).
const MAX_INVALID_ARGUMENTS: usize = 8 * 1024;

/// Parse tool-call arguments. Empty means "no arguments"; text that is not JSON comes back as
/// `Err(raw)`, cut to [`MAX_INVALID_ARGUMENTS`] bytes on a char boundary, for the agent to answer
/// the call with an error instead of failing the run.
fn parse_arguments(raw: &str) -> Result<Value, String> {
    if raw.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(raw).map_err(|_| {
        if raw.len() <= MAX_INVALID_ARGUMENTS {
            return raw.to_owned();
        }
        let mut end = MAX_INVALID_ARGUMENTS;
        while !raw.is_char_boundary(end) {
            end -= 1;
        }
        format!("{} [{} bytes cut]", &raw[..end], raw.len() - end)
    })
}

// ------------------------------------------------------------- streaming --

#[derive(Default)]
struct PartialCall {
    id: Option<String>,
    item_id: Option<String>,
    name: String,
    arguments: String,
    started: bool,
    /// How much of `arguments`, in bytes, was said as [`ModelDelta::ToolCallArguments`].
    said: usize,
    announced: bool,
}

impl PartialCall {
    fn value(&mut self) -> ToolCall {
        let id = self.id.get_or_insert_with(fallback_id).clone();
        build_call(
            id,
            self.name.clone(),
            &self.arguments,
            self.item_id.as_deref(),
        )
    }

    /// Whether the argument text is whole: it parses as a JSON **object** (empty text is not: the
    /// provider that sends the name first has not said the arguments yet).
    fn arguments_are_complete(&self) -> bool {
        !self.arguments.trim().is_empty()
            && matches!(parse_arguments(&self.arguments), Ok(Value::Object(_)))
    }
}

/// Assembles streamed events into a [`ModelResponse`]. Feed it each `data:` payload with
/// [`Assembler::push`]; the terminal event (`response.completed` or `response.incomplete`) carries
/// the whole response, which is what [`Assembler::finish`] returns: the deltas are for whoever
/// watches, the terminal object is the truth, so a stream and a complete answer are the same.
#[derive(Default)]
pub(crate) struct Assembler {
    /// The calls of the output, by `output_index`.
    calls: BTreeMap<usize, PartialCall>,
    /// The items `response.output_item.done` said, by `output_index`: the output of a gateway whose
    /// terminal object leaves `output` empty.
    done_items: BTreeMap<usize, Value>,
    terminal: Option<ModelResponse>,
    started: BTreeSet<String>,
    announced: BTreeSet<String>,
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
            .get("output_index")
            .and_then(Value::as_u64)
            .and_then(|i| usize::try_from(i).ok())
            .unwrap_or(0);
        let delta = || {
            value
                .get("delta")
                .and_then(Value::as_str)
                .filter(|d| !d.is_empty())
                .map(str::to_owned)
        };
        let mut out = Vec::new();
        match value.get("type").and_then(Value::as_str) {
            Some("response.output_item.added") => {
                if let Some(item) = value.get("item") {
                    self.item_seen(index, item, &mut out);
                }
            }
            Some("response.output_item.done") => {
                if let Some(item) = value.get("item") {
                    self.item_seen(index, item, &mut out);
                    self.done_items.insert(index, item.clone());
                }
            }
            Some("response.function_call_arguments.delta") => {
                if let Some(delta) = delta() {
                    let call = self.calls.entry(index).or_default();
                    call.arguments.push_str(&delta);
                    if let (true, Some(id)) = (call.started && !call.announced, &call.id)
                        && let Some(text) =
                            call.arguments.get(call.said..).filter(|t| !t.is_empty())
                    {
                        out.push(ModelDelta::ToolCallArguments {
                            id: id.clone(),
                            text: text.to_owned(),
                        });
                        call.said = call.arguments.len();
                    }
                    self.announce(index, &mut out);
                }
            }
            Some("response.function_call_arguments.done") => {
                if let Some(arguments) = value.get("arguments").and_then(Value::as_str) {
                    arguments.clone_into(&mut self.calls.entry(index).or_default().arguments);
                    self.announce(index, &mut out);
                }
            }
            Some("response.output_text.delta" | "response.refusal.delta") => {
                out.extend(delta().map(ModelDelta::Text));
            }
            Some("response.reasoning_summary_text.delta" | "response.reasoning_text.delta") => {
                out.extend(delta().map(ModelDelta::Reasoning));
            }
            // The second summary part of an item starts a new paragraph: the pieces then join to
            // what the finished response says (its parts joined with a blank line).
            Some("response.reasoning_summary_part.added") => {
                if value
                    .get("summary_index")
                    .and_then(Value::as_u64)
                    .is_some_and(|i| i > 0)
                {
                    out.push(ModelDelta::Reasoning("\n\n".to_owned()));
                }
            }
            Some("response.completed" | "response.incomplete" | "response.failed") => {
                let mut response = value.get("response").cloned().unwrap_or(Value::Null);
                if response
                    .get("output")
                    .and_then(Value::as_array)
                    .is_none_or(Vec::is_empty)
                    && !self.done_items.is_empty()
                    && let Value::Object(object) = &mut response
                {
                    object.insert(
                        "output".to_owned(),
                        Value::Array(self.done_items.values().cloned().collect()),
                    );
                }
                self.terminal = Some(parse_response(&response)?);
            }
            Some("error") => return Err(error_event(&value)),
            // `response.created`, `response.in_progress`, the content-part and `*.done` events, the
            // hosted tools' events, and any event a later API adds: nothing to do.
            _ => {}
        }
        Ok(out)
    }

    /// An output item announced (`added`) or finished (`done`): a `function_call` is a call that
    /// started, and the arguments its `done` carries are whole.
    fn item_seen(&mut self, index: usize, item: &Value, out: &mut Vec<ModelDelta>) {
        if item.get("type").and_then(Value::as_str) != Some("function_call") {
            return;
        }
        let call = self.calls.entry(index).or_default();
        if let Some(id) = item
            .get("call_id")
            .or_else(|| item.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            call.id.get_or_insert_with(|| id.to_owned());
        }
        if let Some(item_id) = item.get("id").and_then(Value::as_str) {
            call.item_id.get_or_insert_with(|| item_id.to_owned());
        }
        if let Some(name) = item.get("name").and_then(Value::as_str)
            && call.name.is_empty()
        {
            name.clone_into(&mut call.name);
        }
        if let Some(arguments) = item.get("arguments").and_then(Value::as_str)
            && !arguments.is_empty()
        {
            arguments.clone_into(&mut call.arguments);
        }
        if !call.started && !call.name.is_empty() {
            call.started = true;
            let id = call.id.get_or_insert_with(fallback_id).clone();
            self.started.insert(id.clone());
            out.push(ModelDelta::ToolCallStarted {
                id,
                name: call.name.clone(),
            });
        }
        self.announce(index, out);
    }

    /// Say the call at `index` is complete, the first time its arguments parse as an object.
    fn announce(&mut self, index: usize, out: &mut Vec<ModelDelta>) {
        let Some(call) = self.calls.get_mut(&index) else {
            return;
        };
        if call.announced || call.name.is_empty() || !call.arguments_are_complete() {
            return;
        }
        call.announced = true;
        let value = call.value();
        self.announced.insert(value.id.clone());
        out.push(ModelDelta::ToolCallComplete(value));
    }

    /// The finished response, kept: a stream cut and resumed asks again after each segment.
    pub(crate) fn finished(&self) -> Result<ModelResponse, ModelError> {
        self.terminal.clone().ok_or_else(|| {
            ModelError::transient("stream ended without response.completed or response.incomplete")
        })
    }

    /// The calls of the finished response that were never announced while they streamed.
    pub(crate) fn remaining(&mut self) -> Vec<ModelDelta> {
        let Some(response) = &self.terminal else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for call in response.message.tool_calls() {
            if !self.started.contains(&call.id) {
                out.push(ModelDelta::ToolCallStarted {
                    id: call.id.clone(),
                    name: call.name.clone(),
                });
            }
            if !self.announced.contains(&call.id) {
                out.push(ModelDelta::ToolCallComplete(call.clone()));
            }
        }
        out
    }

    /// Finish the stream. Fails if the server never sent a terminal event, rather than fabricating
    /// a response from a truncated stream.
    pub(crate) fn finish(self) -> Result<ModelResponse, ModelError> {
        self.terminal.ok_or_else(|| {
            ModelError::transient("stream ended without response.completed or response.incomplete")
        })
    }
}
