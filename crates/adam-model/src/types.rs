use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ReasoningEffort;

/// One request to a model.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ModelRequest {
    /// Model alias understood by the gateway.
    pub model: String,
    /// System prompt, sent ahead of `messages`.
    #[serde(default)]
    pub system: Option<String>,
    /// Conversation so far, shared with the caller's history rather than copied: a request clones
    /// this `Arc` (one refcount), so a retry, a child round or a second call of a turn never copies
    /// the history. It still reads as a slice at every adapter (an `Arc<Vec<T>>` derefs to `[T]`).
    #[serde(default)]
    pub messages: Arc<Vec<Message>>,
    /// Tools the model may call.
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
    /// How the model may use `tools`.
    #[serde(default)]
    pub tool_choice: ToolChoice,
    /// Upper bound on generated tokens.
    #[serde(default)]
    pub max_output_tokens: Option<u32>,
    /// Sampling temperature.
    #[serde(default)]
    pub temperature: Option<f32>,
    /// Nucleus sampling mass; absent leaves the model's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    /// Headers for this call alone, beside the client's own. A name that looks like a credential
    /// is refused ([`is_credential_header`]): the model's key is the deployment's.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Members merged over this call's body at its top level, after the client's own extra body.
    /// The members the client owns ([`RESERVED_BODY_KEYS`]) are refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_body: Option<serde_json::Map<String, Value>>,
    /// How much the model should reason for this call (ADR 0063), when the caller sets a level.
    /// Absent sends nothing and leaves the model's own default, which may reason. The client sends
    /// it through the wire of the request's model profile; a level that profile does not declare is
    /// refused before the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    /// Forwarded as request metadata where the backend supports it.
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    /// A stable key for the requests of one conversation, to route them to the same prompt cache
    /// where the backend has one that takes it (`prompt_cache_key` of OpenAI's chat completions).
    /// The agent loop always says it when the run has a conversation id; whether it goes on the
    /// wire is the client's choice. Never the id itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_cache_key: Option<String>,
    /// The id of the root run this call belongs to, from in-process state (never a message's
    /// context), which an injector in front of the model reads to find the run's credential (ADR 0067).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// The person's envelope and its binding for the run (`prompt-statement/v1`, ADR 0104),
    /// from the run's state, for a provider that sends them ([`InjectedRun`](crate::InjectedRun)).
    /// Not serialized, like [`image_data`](Self::image_data): no journal holds it, and the body of
    /// a call never carries it.
    #[serde(skip)]
    pub prompt_statement: Option<crate::PromptStatement>,
    /// The bytes of the images that `messages` name ([`ImageRef::sha256`]), for a client that can
    /// send them. The agent loop fills it inside the step that calls the model and never journals
    /// it: it is not serialized, so neither a journal nor a stored history ever holds a byte of an
    /// image. A reference with no entry here is sent as its stand-in text.
    #[serde(skip)]
    pub image_data: ImageData,
    /// How long this call may wait for its answer (ADR 0098). [`Urgency::Interactive`](crate::Urgency::Interactive) (the
    /// default) streams or completes as before. A client that serves a lazier level
    /// ([`ModelClient::serves`](crate::ModelClient::serves)) answers it by its mechanism: the
    /// Responses client's background mode for [`Urgency::Deferred`](crate::Urgency::Deferred). A client that does not serve
    /// the level refuses the call with class `Unsupported`; the caller [`resolve`](crate::resolve)s
    /// first and asks for what was resolved.
    #[serde(default, skip_serializing_if = "is_interactive")]
    pub urgency: crate::Urgency,
}

fn is_interactive(urgency: &crate::Urgency) -> bool {
    *urgency == crate::Urgency::Interactive
}

/// The body members a client owns: no extra body may set them.
pub const RESERVED_BODY_KEYS: [&str; 5] = ["model", "messages", "tools", "tool_choice", "stream"];

/// Whether a header name looks like it carries a credential (`authorization`, an API key, a cookie,
/// a token, a secret, a password, a signature, a pledge and the like), so a hook can never set the model's key.
/// Case and `_` against `-` do not matter.
pub fn is_credential_header(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase().replace('_', "-");
    const PARTS: [&str; 11] = [
        "authorization",
        "authentication",
        "api-key",
        "apikey",
        "cookie",
        "token",
        "secret",
        "password",
        "credential",
        "signature",
        "pledge",
    ];
    name == "auth" || name.starts_with("x-auth") || PARTS.iter().any(|part| name.contains(part))
}

/// The bytes of the images of one [`ModelRequest`], by SHA-256. Its `Debug` says how many and how
/// large, never the bytes.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ImageData(BTreeMap<String, Arc<[u8]>>);

impl ImageData {
    /// No image.
    pub fn new() -> Self {
        Self::default()
    }

    /// Hold `bytes` for the image whose SHA-256 is `sha256`.
    pub fn insert(&mut self, sha256: impl Into<String>, bytes: Arc<[u8]>) {
        self.0.insert(sha256.into(), bytes);
    }

    /// The bytes of the image with this SHA-256.
    pub fn get(&self, sha256: &str) -> Option<&Arc<[u8]>> {
        self.0.get(sha256)
    }

    /// How many images.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there is no image.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for ImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bytes: usize = self.0.values().map(|b| b.len()).sum();
        write!(f, "ImageData({} images, {bytes} bytes)", self.0.len())
    }
}

/// The bytes of JSON per token that [`ModelRequest::tools_size`] estimates a tool list with.
pub const TOOLS_BYTES_PER_TOKEN: u64 = 4;

impl ModelRequest {
    /// How big the tool list of this request is: its bytes as JSON (each tool as a model client
    /// sends it, name, description and schema) and an estimate of its tokens, at
    /// [`TOOLS_BYTES_PER_TOKEN`] bytes a token, rounded up. `None` when the request has no tool. A
    /// host that wants to show what the tool list costs reads it from [`Usage`], where the agent
    /// records it per call.
    pub fn tools_size(&self) -> Option<(u64, u64)> {
        if self.tools.is_empty() {
            return None;
        }
        let bytes: u64 = self
            .tools
            .iter()
            .map(|tool| serde_json::to_string(tool).map_or(0, |json| json.len() as u64))
            .sum();
        Some((bytes, bytes.div_ceil(TOOLS_BYTES_PER_TOKEN)))
    }

    /// A request for `model` with no messages, tools or limits.
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            ..Self::default()
        }
    }

    /// Refuse the request when any message names a file by id, for a client whose wire cannot send
    /// one: [`ModelError::InvalidRequest`](crate::ModelError::InvalidRequest), class `Invalid`. A client that cannot send a file calls
    /// this first, so a file is never dropped without a word. `wire` names the client in the
    /// error, which never holds an id or a name.
    ///
    /// # Errors
    ///
    /// `InvalidRequest` when a message holds a [`ContentPart::File`].
    pub fn refuse_files(&self, wire: &str) -> Result<(), crate::ModelError> {
        let files: usize = self.messages.iter().map(|m| m.files().len()).sum();
        if files == 0 {
            return Ok(());
        }
        Err(crate::ModelError::invalid_request(format!(
            "the {wire} client cannot send a file by id ({files} in this request)"
        )))
    }
}

/// How the model may use the tools of a request.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolChoice {
    /// The model decides whether to call a tool.
    #[default]
    Auto,
    /// The model must not call a tool.
    None,
    /// The model must call some tool.
    Required,
    /// The model must call the named tool.
    Tool(String),
    /// The model decides, but only among the named tools: the array of `tools` stays whole and
    /// only these may be called (ADR 0097, decision 4). How the access tier and a mode narrow a
    /// run without editing the array. On the Responses wire it is `tool_choice`
    /// `{type: "allowed_tools", mode: "auto"}`; a wire with no such member does not send it, and
    /// the call is refused when it is made, which the loop does on every wire (rule 4).
    Allowed(Vec<String>),
}

/// The protocol a model client speaks (ADR 0097).
///
/// Part of the binding of a [`ProviderTurn`]: what one wire's provider attached to a turn (typed
/// items, signatures) means to that wire alone. Closed on purpose: a new wire must fail to compile
/// in every host and store that matches on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wire {
    /// Chat completions (`POST /chat/completions`), the wire adam spoke before the others: the
    /// default of a turn that names none, so a journal written before the wire existed still binds.
    #[default]
    Chat,
    /// The Responses API (`POST /responses`).
    Responses,
    /// Anthropic's Messages API (`POST /messages`).
    Anthropic,
}

impl Wire {
    /// The name as a journal and a setting spell it: `chat`, `responses`, `anthropic`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Responses => "responses",
            Self::Anthropic => "anthropic",
        }
    }

    /// Whether this is [`Wire::Chat`]: the default, which a turn does not write.
    #[must_use]
    pub const fn is_chat(&self) -> bool {
        matches!(self, Self::Chat)
    }
}

impl std::fmt::Display for Wire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a provider attached to a turn, kept value for value and bound to the model alias, the wire
/// and the endpoint that produced it. Never interpreted here, never sent to another binding.
///
/// A provider may attach members this client does not model (Gemini's
/// `extra_content.google.thought_signature`, and siblings) to an assistant message or to one of its
/// tool calls, and a typed wire attaches whole items ([`items`](Self::items): the Responses API's
/// encrypted `reasoning` items, Anthropic's `thinking` blocks with their signatures). They are part
/// of the next request's bytes or the provider refuses it (or forgets what the model thought), so
/// they ride the conversation's JSON (journal, stored history, a resume, a compaction) and are sent
/// back unchanged — but only to the model alias, wire and endpoint that made them. A run that
/// switches model, wire or gateway (the frontier fallback, a person's choice, a configuration
/// change) renders the turn from its neutral fields instead ([`Message::Assistant`]'s `content`,
/// `tool_calls` and `reasoning`), so a switch loses what the provider kept and nothing else.
///
/// A turn written before the wire existed has none and is [`Wire::Chat`]'s; its bytes are the same
/// as before, and so are the bytes of every turn of that wire ([`wire`](Self::wire) is not written
/// for it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderTurn {
    /// The request's model alias that produced these members.
    pub model: String,
    /// The endpoint's stable id (the client computes it, with a prefix of its wire's; not a secret,
    /// but a fingerprint of the base URL: it confirms a guess).
    pub endpoint: String,
    /// The wire of the client that produced them. Absent in a journal written before it existed
    /// (chat completions, the only wire then) and not written for chat completions.
    #[serde(default, skip_serializing_if = "Wire::is_chat")]
    pub wire: Wire,
    /// The assistant message's members this client does not model (`extra_content`, and siblings).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub members: BTreeMap<String, Value>,
    /// The raw reasoning value when the provider sent an object/array (a reasoning block) that
    /// this client reduces to text; echoed back in place of the text when the client echoes
    /// reasoning at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<Value>,
    /// The provider's output items of the turn, value for value, in the order it sent them
    /// (Responses: `reasoning` with `encrypted_content`, `message`, `function_call`; Anthropic:
    /// `thinking` blocks with their signatures). A request to the same binding replays them
    /// ([`replay_items`](Self::replay_items)); any other renders the neutral fields. Empty for a
    /// wire that has none (chat completions), and then not written. Opaque and large: never logged,
    /// never shown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Value>,
    /// Where the provider holds this turn, when it does: the id of the response that made it and a
    /// fingerprint of everything the provider has read up to and including it
    /// ([`ResponseLink`]). The Responses wire chains the next request to it
    /// (`previous_response_id`) and sends only what came after, while the fingerprint still
    /// matches the history. Absent for a wire that holds no state, and then not written; a journal
    /// that has none is read as before and sends the whole history. Boxed so that a message that
    /// has none does not grow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<Box<ResponseLink>>,
}

/// Where a provider holds an assistant turn: a stored response, and the history it covers.
///
/// `prefix` is a fingerprint (hex SHA-256) of the input items of the request that made the turn and
/// of the turn's own output items, in order. A later request may chain to `id` only if the first
/// items of its own history, up to the end of this turn, have the same fingerprint: a compaction,
/// an edit or a switch of binding changes it, and the request is then sent in full. The id is
/// the provider's data: the client checks that it is safe to send before it trusts it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseLink {
    /// The id of the stored response (`resp_...`).
    pub id: String,
    /// The fingerprint of the history the provider read to make it, and its output (hex SHA-256).
    /// Empty until the client that made the request has set it, and then never matches.
    pub prefix: String,
}

impl ResponseLink {
    /// A link to the response `id`, covering the history fingerprinted by `prefix`.
    pub fn new(id: impl Into<String>, prefix: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            prefix: prefix.into(),
        }
    }
}

impl ProviderTurn {
    /// A turn of chat completions with no members and no items, bound to the model alias `model` and
    /// the endpoint id `endpoint`. [`with_wire`](Self::with_wire) says another wire.
    pub fn new(model: impl Into<String>, endpoint: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            endpoint: endpoint.into(),
            wire: Wire::Chat,
            members: BTreeMap::new(),
            reasoning: None,
            items: Vec::new(),
            response: None,
        }
    }

    /// The same turn, produced by `wire`.
    #[must_use]
    pub fn with_wire(mut self, wire: Wire) -> Self {
        self.wire = wire;
        self
    }

    /// The same turn with the provider's `items`, in the order it sent them.
    #[must_use]
    pub fn with_items(mut self, items: Vec<Value>) -> Self {
        self.items = items;
        self
    }

    /// The same turn, held by the provider as the response `link`.
    #[must_use]
    pub fn with_response(mut self, link: ResponseLink) -> Self {
        self.response = Some(Box::new(link));
        self
    }

    /// Whether this turn was produced by the model alias `model` over `wire` at `endpoint`. All
    /// three must match, and the model and the endpoint must be non-empty on both sides: an
    /// unstamped turn, or a client that does not know its endpoint, matches nothing (fail closed).
    pub fn is_bound_to(&self, model: &str, wire: Wire, endpoint: &str) -> bool {
        !self.model.is_empty()
            && !self.endpoint.is_empty()
            && !model.is_empty()
            && !endpoint.is_empty()
            && self.model == model
            && self.wire == wire
            && self.endpoint == endpoint
    }

    /// The raw items to send back in place of this turn's neutral fields: `Some` only when the
    /// turn is bound to the request's model, wire and endpoint ([`is_bound_to`](Self::is_bound_to))
    /// and holds items; `None` otherwise, and the request renders the neutral fields. This is the
    /// one place the rule is decided, so a wire never replays what another produced.
    pub fn replay_items(&self, model: &str, wire: Wire, endpoint: &str) -> Option<&[Value]> {
        (self.is_bound_to(model, wire, endpoint) && !self.items.is_empty())
            .then_some(self.items.as_slice())
    }
}

/// One turn of a conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    /// Input from the user.
    User {
        /// The content of the message.
        content: Vec<ContentPart>,
    },
    /// Output from the model.
    Assistant {
        /// Text the model produced.
        content: Vec<ContentPart>,
        /// Tools the model asked to run.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<ToolCall>,
        /// What the model thought before it wrote the above, **kept only when the model's client
        /// is set to send it back** (a provider in thinking mode that requires it, DeepSeek's with
        /// tools). `None` otherwise: a client that does not echo reasoning never puts it here, so
        /// it is never in the stored history and never sent. It is not [`Message::text`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reasoning: Option<String>,
        /// The opaque members the provider attached to this turn, kept value for value and bound to
        /// the model alias and endpoint that produced them ([`ProviderTurn`]). `None` when the
        /// provider sent none, so a message without them is the same bytes as before and an older
        /// journal decodes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<ProviderTurn>,
        /// Members of the message object itself, namespaced by maker (`{"adam": {…}}` beside
        /// `{"google": {…}}`), the shape of a provider's `extra_content`. `None` when there are
        /// none, so a message without them is the same bytes as before and an older journal
        /// decodes. The `adam` maker is adam's own and is never sent to a model nor kept from
        /// one ([`ADAM_MAKER`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extra_content: Option<BTreeMap<String, Value>>,
    },
    /// The result of running a tool the model asked for.
    Tool {
        /// The [`ToolCall::id`] this answers.
        call_id: String,
        /// What the tool returned (or the error text).
        content: String,
        /// Whether the tool failed.
        #[serde(default)]
        is_error: bool,
        /// Images the tool returned, by reference (never the bytes). A client with a model that
        /// sees sends them after the run of tool messages; a client without one says each in a
        /// line. Empty for nearly every result, and then not serialized, so a history with no
        /// image is the same bytes as before and an older journal decodes.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<ImageRef>,
        /// The same carrier as [`Message::Assistant::extra_content`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extra_content: Option<BTreeMap<String, Value>>,
    },
    /// Tools the run was given **after** its first call, at this point of the history (ADR 0097,
    /// decision 4): a group it loaded, a server a person attached. The tools array of a run is
    /// never edited, so an addition is recorded where it happened and each wire renders it the
    /// way it keeps its cache: Responses as an `additional_tools` item here, chat completions
    /// as a suffix of the array. Written by the loop, never by a model. A binary older than this
    /// variant cannot read a journal that holds one (drain, then upgrade).
    ToolsAdded {
        /// The added tools, in the order they were appended. Stored with each `parameters` as
        /// JSON text ([`stored_tools`]), so a store that re-orders keys keeps their bytes.
        #[serde(with = "stored_tools")]
        tools: Vec<ToolSpec>,
    },
    /// Words the run was given **after** its first call, at this point of the history (ADR 0097,
    /// slice W3b): a group it loaded, a mode a message picked. The system prompt of a run is the
    /// bytes of its first call and is never edited, so the words are recorded where they came and
    /// each wire renders them in the input, after the cache breakpoint of the system: Responses as
    /// a `developer` message, chat completions and Anthropic as a user message. Written by the loop,
    /// never by a model; the text is complete (the lead-in is part of it), so every wire sends the
    /// same words. A binary older than this variant cannot read a journal that holds one (drain,
    /// then upgrade).
    WordsAdded {
        /// The words, as the model reads them.
        text: String,
    },
}

/// The maker name of adam's own members in a message's `extra_content`. It is adam's alone: a
/// request never carries it and a model's reply never keeps it ([`strip_adam_member`]).
pub const ADAM_MAKER: &str = "adam";

/// Remove adam's maker from the `extra_content` member of a provider's members map (a reply's
/// message members, or a tool call's), dropping the member only if adam's maker was in it and
/// nothing else is. Everything else stays as the provider sent it, an empty object included.
pub fn strip_adam_member(members: &mut BTreeMap<String, Value>) {
    if let Some(Value::Object(makers)) = members.get_mut("extra_content")
        && makers.remove(ADAM_MAKER).is_some()
        && makers.is_empty()
    {
        members.remove("extra_content");
    }
}

impl Message {
    /// A user message with a single text part.
    pub fn user_text(text: impl Into<String>) -> Self {
        Self::User {
            content: vec![ContentPart::text(text)],
        }
    }

    /// An assistant message with a single text part and no tool calls.
    pub fn assistant_text(text: impl Into<String>) -> Self {
        Self::Assistant {
            content: vec![ContentPart::text(text)],
            tool_calls: Vec::new(),
            reasoning: None,
            provider: None,
            extra_content: None,
        }
    }

    /// A successful tool result.
    pub fn tool_result(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self::Tool {
            call_id: call_id.into(),
            content: content.into(),
            is_error: false,
            images: Vec::new(),
            extra_content: None,
        }
    }

    /// A failed tool result.
    pub fn tool_error(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self::Tool {
            call_id: call_id.into(),
            content: content.into(),
            is_error: true,
            images: Vec::new(),
            extra_content: None,
        }
    }

    /// A successful tool result that also returns images.
    pub fn tool_result_with_images(
        call_id: impl Into<String>,
        content: impl Into<String>,
        images: Vec<ImageRef>,
    ) -> Self {
        Self::Tool {
            extra_content: None,
            call_id: call_id.into(),
            content: content.into(),
            is_error: false,
            images,
        }
    }

    /// A user message of `text` and the images that go with it.
    pub fn user_with_images(text: impl Into<String>, images: Vec<ImageRef>) -> Self {
        let mut content = vec![ContentPart::text(text)];
        content.extend(images.into_iter().map(ContentPart::Image));
        Self::User { content }
    }

    /// The text of the message: all text parts concatenated (for a tool
    /// message, its content).
    pub fn text(&self) -> String {
        match self {
            Self::User { content } | Self::Assistant { content, .. } => {
                content.iter().map(ContentPart::as_text).collect()
            }
            Self::Tool { content, .. } => content.clone(),
            Self::ToolsAdded { .. } => String::new(),
            Self::WordsAdded { text } => text.clone(),
        }
    }

    /// The images of the message: the image parts of a user or assistant message, or the images a
    /// tool returned.
    pub fn images(&self) -> Vec<&ImageRef> {
        match self {
            Self::User { content } | Self::Assistant { content, .. } => content
                .iter()
                .filter_map(|part| match part {
                    ContentPart::Image(image) => Some(image),
                    ContentPart::Text { .. } | ContentPart::File(_) => None,
                })
                .collect(),
            Self::Tool { images, .. } => images.iter().collect(),
            Self::ToolsAdded { .. } | Self::WordsAdded { .. } => Vec::new(),
        }
    }

    /// The files of the message, named by id: the file parts of a user message, in order; empty for
    /// every other role.
    pub fn files(&self) -> Vec<&FileRef> {
        match self {
            Self::User { content } => content
                .iter()
                .filter_map(|part| match part {
                    ContentPart::File(file) => Some(file),
                    ContentPart::Text { .. } | ContentPart::Image(_) => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The reasoning an assistant message keeps for the model (see [`Message::Assistant`]);
    /// `None` for other roles and for a client that does not echo it.
    pub fn reasoning(&self) -> Option<&str> {
        match self {
            Self::Assistant { reasoning, .. } => reasoning.as_deref(),
            _ => None,
        }
    }

    /// The tool calls of an assistant message; empty for other roles.
    pub fn tool_calls(&self) -> &[ToolCall] {
        match self {
            Self::Assistant { tool_calls, .. } => tool_calls,
            _ => &[],
        }
    }
}

/// A piece of message content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    /// Plain text.
    Text {
        /// The text.
        text: String,
    },
    /// An image, by reference. The bytes are not here: they are kept by the agent and reach the
    /// model through [`ModelRequest::image_data`].
    Image(ImageRef),
    /// A file the person uploaded, named by its id. No byte of it is here or anywhere in adam: the
    /// model gateway reads the file by id, for the person's own account only. Closed on purpose:
    /// every client handles it or refuses it with a class ([`FileRef`]).
    File(FileRef),
}

impl ContentPart {
    /// A text part.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text { text: text.into() }
    }

    /// The text of this part: empty for an image or a file.
    pub fn as_text(&self) -> &str {
        match self {
            Self::Text { text } => text,
            Self::Image(_) | Self::File(_) => "",
        }
    }
}

/// A file a message names by id: no byte of it, no link and no path.
///
/// An id is the gateway's word for a file the person uploaded; it means nothing outside the
/// person's own account. A client that can send a file (the Responses client) names it to the
/// gateway by `file_id`; a client that cannot refuses the request with a classed error and never
/// drops the part. `Debug` shows the type and never the id or the name.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRef {
    /// The file's id.
    pub file_id: String,
    /// The file's media type, such as `image/png` or `application/pdf`.
    pub media_type: String,
    /// The file's name, for the gateway to quote: a file name, never a path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl FileRef {
    /// A file `file_id` of `media_type`, with no name.
    pub fn new(file_id: impl Into<String>, media_type: impl Into<String>) -> Self {
        Self {
            file_id: file_id.into(),
            media_type: media_type.into(),
            name: None,
        }
    }

    /// This file with a name.
    #[must_use]
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Whether the file is an image, by its media type: the Responses wire names an image as
    /// `input_image` and any other file as `input_file`.
    pub fn is_image(&self) -> bool {
        self.media_type
            .split(';')
            .next()
            .is_some_and(|kind| kind.trim().to_ascii_lowercase().starts_with("image/"))
    }
}

impl std::fmt::Debug for FileRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileRef")
            .field("media_type", &self.media_type)
            .finish_non_exhaustive()
    }
}

/// Where an image came from. Closed on purpose: a new origin must fail to compile wherever the
/// deployment's allowed sources are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageOrigin {
    /// The person sent it.
    Person,
    /// A tool read it from the run's workspace (the coder's `read_file`).
    Workspace,
    /// An MCP server's result held it.
    Mcp,
}

impl ImageOrigin {
    /// The word a deployment writes for this origin (`MODEL_IMAGE_SOURCES`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Workspace => "workspace",
            Self::Mcp => "mcp",
        }
    }
}

/// An image a message names. It holds what a request needs to say about the image and no byte of
/// it: the bytes are looked up by `sha256`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageRef {
    /// SHA-256 of the bytes, 64 lower-case hexadecimal digits.
    pub sha256: String,
    /// `image/png`, `image/jpeg`, `image/gif` or `image/webp`, checked against the bytes.
    pub media_type: String,
    /// The size of the image in bytes.
    pub bytes: u64,
    /// Width in pixels, read from the header.
    pub width: u32,
    /// Height in pixels, read from the header.
    pub height: u32,
    /// A name for people and the model to call it by: a file name, never a path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where it came from.
    pub origin: ImageOrigin,
}

impl ImageRef {
    /// What a client says in place of an image whose bytes it does not have.
    pub fn missing_line(&self) -> String {
        format!(
            "[image not shown: {} could not be loaded; read it again if it matters]",
            self.label()
        )
    }

    /// `shot.png (png, 120.0 KiB, 800×600)`: the name when there is one, then the type as a word
    /// ([`type_word`]), the size and the dimensions.
    pub fn label(&self) -> String {
        let name = self.name.as_deref().unwrap_or("image");
        format!(
            "{name} ({}, {}, {}\u{d7}{})",
            type_word(&self.media_type),
            human_bytes(self.bytes),
            self.width,
            self.height
        )
    }
}

/// A media type as one word, its subtype: `png` for `image/png`. The lines a person's message
/// carries about an image or a file name its type this way and never as `type/subtype`, which a
/// reader of the person's words (the coder's rule about the repositories a task named) could take
/// for an `owner/repo`.
pub fn type_word(media_type: &str) -> &str {
    media_type.rsplit('/').next().unwrap_or(media_type)
}

/// `1.4 MiB`, `120.0 KiB` or `812 bytes`.
pub fn human_bytes(len: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let f = len as f64;
    if len < 1024 {
        format!("{len} bytes")
    } else if len < 1024 * 1024 {
        format!("{:.1} KiB", f / 1024.0)
    } else {
        format!("{:.1} MiB", f / (1024.0 * 1024.0))
    }
}

/// What a deployment says its model can read besides text, for one model alias. Text only unless
/// the deployment declares more: it is never guessed from a model's name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct InputModalities {
    /// The limits for images, or `None` when the model is not declared to see.
    pub images: Option<ImageLimits>,
}

impl InputModalities {
    /// Text only.
    pub fn text_only() -> Self {
        Self::default()
    }

    /// Text and images within `limits`.
    pub fn with_images(limits: ImageLimits) -> Self {
        Self {
            images: Some(limits),
        }
    }
}

/// The limits on the images a run sends to a model that sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageLimits {
    /// The most bytes of one image.
    pub max_bytes: u64,
    /// The most images one run admits.
    pub max_count: usize,
    /// The longest side of an image, in pixels.
    pub max_side: u32,
    /// The origins the deployment lets reach the model.
    pub sources: std::collections::BTreeSet<ImageOrigin>,
}

/// A tool the model may call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// Tool name, unique within a request.
    pub name: String,
    /// What the tool does, for the model.
    pub description: String,
    /// JSON Schema of the tool's arguments.
    pub parameters: Value,
}

/// Serde for tools a run **stores** (the fixed array, [`Message::ToolsAdded`]): each tool's
/// `parameters` is kept as its JSON **text**, not as an object. A store may keep state in a
/// form that re-orders object keys (PostgreSQL `jsonb` sorts them by length, then bytes); the
/// tools array of a run must come back byte for byte (ADR 0097, decision 4; ADR 0044), and a
/// string survives any JSON store unchanged. Reading also accepts `parameters` as an object.
pub mod stored_tools {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::Value;

    use super::ToolSpec;

    #[derive(Serialize)]
    struct Out<'a> {
        name: &'a str,
        description: &'a str,
        parameters: String,
    }

    #[derive(Deserialize)]
    struct In {
        name: String,
        description: String,
        parameters: Value,
    }

    /// Write each tool with its `parameters` as JSON text.
    pub fn serialize<S: Serializer>(tools: &[ToolSpec], serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = Vec::with_capacity(tools.len());
        for tool in tools {
            let parameters =
                serde_json::to_string(&tool.parameters).map_err(serde::ser::Error::custom)?;
            out.push(Out {
                name: &tool.name,
                description: &tool.description,
                parameters,
            });
        }
        out.serialize(serializer)
    }

    /// Read tools whose `parameters` is JSON text (as written) or an object.
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<ToolSpec>, D::Error> {
        read(Vec::<In>::deserialize(deserializer)?)
    }

    fn read<E: serde::de::Error>(raw: Vec<In>) -> Result<Vec<ToolSpec>, E> {
        raw.into_iter()
            .map(|tool| {
                let parameters = match tool.parameters {
                    Value::String(text) => serde_json::from_str(&text).map_err(E::custom)?,
                    other => other,
                };
                Ok(ToolSpec {
                    name: tool.name,
                    description: tool.description,
                    parameters,
                })
            })
            .collect()
    }

    /// The same for an `Option<Vec<ToolSpec>>` (null is `None`).
    pub mod optional {
        use serde::{Deserialize, Deserializer, Serializer};

        use super::{In, ToolSpec};

        /// Write `Some` tools as the parent module does, `None` as null.
        pub fn serialize<S: Serializer>(
            tools: &Option<Vec<ToolSpec>>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            match tools {
                Some(tools) => super::serialize(tools, serializer),
                None => serializer.serialize_none(),
            }
        }

        /// Read null as `None`, anything else as the parent module does.
        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<Vec<ToolSpec>>, D::Error> {
            Option::<Vec<In>>::deserialize(deserializer)?
                .map(super::read)
                .transpose()
        }
    }
}

/// The `arguments` of a call whose text was not JSON.
pub const INVALID_ARGUMENTS_MARKER: &str = "arguments were not valid JSON";

/// A tool call requested by the model.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Identifier the tool result must echo ([`Message::Tool::call_id`]).
    pub id: String,
    /// Name of the tool to run.
    pub name: String,
    /// Parsed JSON arguments. When the model's text was not JSON (see
    /// [`ToolCall::invalid_arguments`]) this is the JSON string [`INVALID_ARGUMENTS_MARKER`], not
    /// an object: a binary that predates `invalid_arguments` reads the state without that field,
    /// and a typed tool rejects a string, so the call cannot run there with empty arguments.
    pub arguments: Value,
    /// The raw argument text, when it did not parse as JSON (bounded by the client that parsed
    /// it). A call with this set must not run: the agent answers it with an error that quotes the
    /// text. Clients echo it to the model as `{}`, never as text. Older journals, which lack it,
    /// decode as `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalid_arguments: Option<String>,
    /// The call object's members this client does not model (`extra_content`, and siblings), kept
    /// value for value. Provenance is the enclosing [`Message::Assistant`]'s
    /// [`provider`](ProviderTurn): a call's members are sent only when that turn is bound to the
    /// request's model alias and endpoint. `None` when the provider attached none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opaque: Option<BTreeMap<String, Value>>,
}

impl ToolCall {
    /// A call with parsed arguments.
    pub fn new(id: impl Into<String>, name: impl Into<String>, arguments: Value) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            arguments,
            invalid_arguments: None,
            opaque: None,
        }
    }

    /// A call whose argument text was not JSON: `arguments` is [`INVALID_ARGUMENTS_MARKER`] and
    /// `raw` is kept.
    pub fn with_invalid_arguments(
        id: impl Into<String>,
        name: impl Into<String>,
        raw: impl Into<String>,
    ) -> Self {
        Self {
            invalid_arguments: Some(raw.into()),
            ..Self::new(id, name, Value::String(INVALID_ARGUMENTS_MARKER.into()))
        }
    }
}

/// A finished model turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelResponse {
    /// The assembled message; always [`Message::Assistant`].
    pub message: Message,
    /// Why the model stopped.
    pub finish: FinishReason,
    /// Token accounting.
    pub usage: Usage,
    /// What the model thought on the way to `message`, when the provider says it
    /// (`reasoning_content` or `reasoning`): for people to read, **not** part of the answer and not
    /// of the history. An agent shows it and drops it; it reaches the history only through
    /// [`Message::Assistant::reasoning`], and only for a client set to echo it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
}

impl ModelResponse {
    /// A response with only text: [`FinishReason::Stop`], zero usage.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            message: Message::assistant_text(text),
            finish: FinishReason::Stop,
            usage: Usage::default(),
            reasoning: None,
        }
    }

    /// A response asking for tool calls: [`FinishReason::ToolCalls`], no text,
    /// zero usage.
    pub fn tool_calls(tool_calls: Vec<ToolCall>) -> Self {
        Self {
            message: Message::Assistant {
                extra_content: None,
                content: Vec::new(),
                tool_calls,
                reasoning: None,
                provider: None,
            },
            finish: FinishReason::ToolCalls,
            usage: Usage::default(),
            reasoning: None,
        }
    }
}

/// Why the model stopped generating.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    /// Natural end of the turn.
    Stop,
    /// The model wants tools run.
    ToolCalls,
    /// The output token limit was reached.
    Length,
    /// The provider's content filter stopped the output.
    ContentFilter,
    /// Any other provider-specific reason.
    Other(String),
}

/// Token accounting for one call, or for several summed.
///
/// The accounting is AG-UI 1.0's `TokenUsage`: `input_tokens` and `output_tokens` are **totals**,
/// and the optional counts are **parts** of them, never additions. `reasoning_tokens` is part of
/// `output_tokens`; `cached_input_tokens` (read from a provider's cache) and
/// `cache_write_input_tokens` (written to it) are disjoint parts of `input_tokens`. A part is
/// `None` when the provider did not say. [`accounted`](Self::accounted) brings a provider that
/// reports a part beside a smaller total back to this rule.
///
/// Build one with [`Usage::new`] and the `with_*` methods; the struct is `#[non_exhaustive]`, so a
/// later count is not a breaking change. Every member but the two totals is left out of the JSON
/// while it is `None`, so a usage recorded before the parts existed reads the same.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Usage {
    /// Tokens in the prompt: every prompt token the call was charged for, cached ones included.
    pub input_tokens: u64,
    /// Tokens generated, reasoning included.
    pub output_tokens: u64,
    /// The part of [`output_tokens`](Self::output_tokens) spent on reasoning, when the provider says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    /// The part of [`input_tokens`](Self::input_tokens) read from the provider's cache, when the
    /// provider says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    /// The part of [`input_tokens`](Self::input_tokens) written to the provider's cache on this call,
    /// when the provider says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_input_tokens: Option<u64>,
    /// Set when the call ran more immediately, so dearer, than it asked: what it asked for and
    /// what it got (ADR 0098,
    /// decision 4). `None` when it ran as asked, and then left out of the JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub urgency: Option<crate::UrgencyNote>,
    /// The model gateway's `billing_id` for the call: an opaque string of at most
    /// [`MAX_BILLING_ID_BYTES`] bytes that says which debit paid for it. `None` when the gateway
    /// sent none (the call was not debited, or the provider is not a gateway). It belongs to one
    /// call, so a sum of calls has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_id: Option<String>,
    /// The bytes of the tool list the call sent, as JSON ([`ModelRequest::tools_size`]); `None`
    /// when the call sent no tool. It belongs to one call, so a sum of calls has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools_bytes: Option<u64>,
    /// An estimate of the tokens of that tool list, at [`TOOLS_BYTES_PER_TOKEN`] bytes a token: the
    /// provider's own count of the prompt does not say how much of it the tools take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools_tokens: Option<u64>,
}

/// The most bytes of a gateway's `billing_id` that [`Usage`] keeps.
pub const MAX_BILLING_ID_BYTES: usize = 128;

impl Usage {
    /// `input` prompt tokens and `output` generated ones, no parts.
    pub fn new(input: u64, output: u64) -> Self {
        Self {
            input_tokens: input,
            output_tokens: output,
            ..Self::default()
        }
    }

    /// With `tokens` of the output spent on reasoning.
    #[must_use]
    pub fn with_reasoning_tokens(mut self, tokens: u64) -> Self {
        self.reasoning_tokens = Some(tokens);
        self
    }

    /// With `tokens` of the input read from the provider's cache.
    #[must_use]
    pub fn with_cached_input_tokens(mut self, tokens: u64) -> Self {
        self.cached_input_tokens = Some(tokens);
        self
    }

    /// With `tokens` of the input written to the provider's cache.
    #[must_use]
    pub fn with_cache_write_input_tokens(mut self, tokens: u64) -> Self {
        self.cache_write_input_tokens = Some(tokens);
        self
    }

    /// With the note of a call that ran more immediately than it asked.
    #[must_use]
    pub fn with_urgency(mut self, note: crate::UrgencyNote) -> Self {
        self.urgency = Some(note);
        self
    }

    /// With the size of the tool list the call sent ([`ModelRequest::tools_size`]).
    #[must_use]
    pub fn with_tools_size(mut self, size: Option<(u64, u64)>) -> Self {
        self.tools_bytes = size.map(|(bytes, _)| bytes);
        self.tools_tokens = size.map(|(_, tokens)| tokens);
        self
    }

    /// With the gateway's `billing_id`. An empty one, or one longer than [`MAX_BILLING_ID_BYTES`]
    /// bytes, is not kept: the contract bounds it, and a cut id would name another debit.
    #[must_use]
    pub fn with_billing_id(mut self, id: impl Into<String>) -> Self {
        let id = id.into();
        self.billing_id = (!id.is_empty() && id.len() <= MAX_BILLING_ID_BYTES).then_some(id);
        self
    }

    /// `billing_id` of a provider's `usage` object, when it is a string [`with_billing_id`]
    /// keeps.
    ///
    /// [`with_billing_id`]: Self::with_billing_id
    pub fn billing_id_of(usage: &serde_json::Value) -> Option<String> {
        let id = usage.get("billing_id")?.as_str()?;
        Self::default().with_billing_id(id).billing_id
    }

    /// `input_tokens + output_tokens`, saturating.
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    /// The same counts under the accounting of the type: a provider that reports a part beside a
    /// smaller total has the part **added in** (AG-UI's rule for a producer), so that every part
    /// fits in its total. Reasoning above the output is added to the output; cache reads and writes
    /// above the input are added to the input. Counts that already follow the rule are unchanged,
    /// so applying it twice changes nothing.
    #[must_use]
    pub fn accounted(mut self) -> Self {
        if let Some(reasoning) = self.reasoning_tokens
            && reasoning > self.output_tokens
        {
            self.output_tokens = self.output_tokens.saturating_add(reasoning);
        }
        let cache = self
            .cached_input_tokens
            .unwrap_or(0)
            .saturating_add(self.cache_write_input_tokens.unwrap_or(0));
        if cache > self.input_tokens {
            self.input_tokens = self.input_tokens.saturating_add(cache);
        }
        self
    }

    /// The counts of two calls together, each saturating. A part one of them did not report counts
    /// as zero beside one the other did, and stays `None` when neither did.
    #[must_use]
    pub fn saturating_add(self, other: Self) -> Self {
        let part = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
        };
        Self {
            input_tokens: self.input_tokens.saturating_add(other.input_tokens),
            output_tokens: self.output_tokens.saturating_add(other.output_tokens),
            reasoning_tokens: part(self.reasoning_tokens, other.reasoning_tokens),
            cached_input_tokens: part(self.cached_input_tokens, other.cached_input_tokens),
            cache_write_input_tokens: part(
                self.cache_write_input_tokens,
                other.cache_write_input_tokens,
            ),
            // Two calls have no one note: it survives only when both say the same.
            urgency: if self.urgency == other.urgency {
                self.urgency
            } else {
                None
            },
            // A debit belongs to one call: a sum of calls has no one id.
            billing_id: None,
            // So does a tool list.
            tools_bytes: None,
            tools_tokens: None,
        }
    }
}

/// One item of a streamed completion.
///
/// `#[non_exhaustive]`: a client may say more about a stream later, and a consumer that matches
/// this has no reason to fail to compile on a variant it does not know (it ignores it). A consumer
/// in this workspace still names every variant it handles, and one more arm, so that the known ones
/// are checked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
// `Finished` carries the whole response, whose provider turn now holds the wire and the provider's
// items (ADR 0097): one per call, and boxing it would break every consumer's pattern for a call
// that costs a network round trip.
#[allow(clippy::large_enum_variant)]
pub enum ModelDelta {
    /// A piece of generated text.
    Text(String),
    /// A piece of the model's reasoning (`reasoning_content`, `reasoning`), which a provider in
    /// thinking mode sends before the answer. Not part of the answer: see
    /// [`ModelResponse::reasoning`]. The pieces concatenate to it.
    Reasoning(String),
    /// The model started a tool call. Arguments arrive only in
    /// [`ModelDelta::Finished`], once they parse as JSON.
    ToolCallStarted {
        /// Call identifier.
        id: String,
        /// Tool name.
        name: String,
    },
    /// A piece of the argument text of a tool call that started, as the model writes it: the pieces
    /// of one `id` concatenate to a prefix of the arguments, which is not JSON until it is whole.
    /// Only for showing what a call is about to do. Nothing may run on it: a call runs on
    /// [`ModelDelta::ToolCallComplete`] or [`ModelDelta::Finished`]. A client that cannot say it, or
    /// that restarted a call's text, says none.
    ToolCallArguments {
        /// The id [`ModelDelta::ToolCallStarted`] gave the call.
        id: String,
        /// The piece.
        text: String,
    },
    /// The arguments of a tool call are complete: the text of them parses as a JSON **object**,
    /// and the call holds exactly what [`ModelDelta::Finished`] will hold for it (same id, same
    /// name, same arguments), so a consumer may start it before the turn ends.
    ///
    /// A client says it **once** per call: the first time the accumulated argument text parses as
    /// an object, and for every call it did not say it for, immediately before
    /// [`ModelDelta::Finished`]. Empty argument text is not complete on its own (it parses as
    /// `{}`): a provider that sends the id and the name first and the arguments after must not
    /// announce `{}`. A call with no name yet is not a call: a client announces it when its name
    /// arrives, and `Finished` refuses one that never has a name. A call whose arguments never
    /// parse as JSON is announced with
    /// [`ToolCall::invalid_arguments`] set, and does not run. A model that does not stream says
    /// none of this.
    ToolCallComplete(ToolCall),
    /// The final item: the fully assembled response.
    Finished(ModelResponse),
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_size_of_a_requests_tool_list_is_its_json_and_an_estimate_of_its_tokens() {
        let mut request = ModelRequest::new("m");
        assert_eq!(request.tools_size(), None, "no tool, no size");
        request.tools = vec![ToolSpec {
            name: "read_file".into(),
            description: "read a file".into(),
            parameters: serde_json::json!({"type": "object"}),
        }];
        let bytes = serde_json::to_string(&request.tools[0]).unwrap().len() as u64;
        assert_eq!(
            request.tools_size(),
            Some((bytes, bytes.div_ceil(TOOLS_BYTES_PER_TOKEN)))
        );
        let usage = Usage::new(10, 2).with_tools_size(request.tools_size());
        assert_eq!(usage.tools_bytes, Some(bytes));
        let json = serde_json::to_value(&usage).unwrap();
        assert!(json.get("tools_bytes").is_some());
        assert!(
            serde_json::to_value(Usage::new(10, 2))
                .unwrap()
                .get("tools_bytes")
                .is_none(),
            "a report without the size reads as it did"
        );
    }

    #[test]
    fn a_sum_of_calls_has_no_tool_list() {
        let a = Usage::new(1, 1).with_tools_size(Some((100, 25)));
        let b = Usage::new(2, 2).with_tools_size(Some((120, 30)));
        let sum = a.saturating_add(b);
        assert_eq!((sum.tools_bytes, sum.tools_tokens), (None, None));
    }

    use serde::de::DeserializeOwned;
    use serde_json::json;

    use super::*;
    use crate::Classify;

    fn roundtrip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: T) {
        let json = serde_json::to_string(&value).expect("serialize");
        let back: T = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(value, back, "via {json}");
    }

    #[test]
    fn a_file_part_is_named_by_id_and_says_nothing_else() {
        let file = FileRef::new("file-t-abc", "application/pdf").named("plan.pdf");
        roundtrip(ContentPart::File(file.clone()));
        assert_eq!(
            serde_json::to_value(ContentPart::File(file.clone())).unwrap(),
            json!({"type": "file", "file_id": "file-t-abc", "media_type": "application/pdf", "name": "plan.pdf"})
        );
        // A part with no name writes none, and one written without a name reads back.
        let bare = ContentPart::File(FileRef::new("f", "image/png"));
        assert_eq!(
            serde_json::to_value(&bare).unwrap(),
            json!({"type": "file", "file_id": "f", "media_type": "image/png"})
        );
        roundtrip(bare);
        assert_eq!(ContentPart::File(file.clone()).as_text(), "");
        let shown = format!("{file:?}");
        assert!(shown.contains("application/pdf"), "{shown}");
        assert!(
            !shown.contains("file-t-abc") && !shown.contains("plan"),
            "{shown}"
        );
    }

    #[test]
    fn an_image_type_is_read_whatever_its_case_or_parameters() {
        for (kind, image) in [
            ("image/png", true),
            ("IMAGE/WEBP", true),
            ("image/jpeg; q=1", true),
            ("application/pdf", false),
            ("text/plain", false),
            ("images", false),
        ] {
            assert_eq!(FileRef::new("f", kind).is_image(), image, "{kind}");
        }
    }

    #[test]
    fn a_request_with_a_file_is_refused_for_a_client_that_cannot_send_one() {
        let mut req = ModelRequest::new("m");
        assert!(req.refuse_files("chat completions").is_ok());
        std::sync::Arc::make_mut(&mut req.messages).push(Message::user_text("hi"));
        assert!(req.refuse_files("chat completions").is_ok());
        std::sync::Arc::make_mut(&mut req.messages).push(Message::User {
            content: vec![ContentPart::File(FileRef::new("file-secret", "image/png"))],
        });
        let error = req.refuse_files("chat completions").unwrap_err();
        assert_eq!(error.class(), crate::ErrorClass::Invalid);
        let shown = error.to_string();
        assert!(
            shown.contains("chat completions") && !shown.contains("secret"),
            "{shown}"
        );
        assert_eq!(req.messages[1].files().len(), 1);
        assert!(req.messages[0].files().is_empty());
    }

    /// Re-order every object's keys the way PostgreSQL `jsonb` does: shorter keys first, then by
    /// bytes.
    fn jsonb_order(value: Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut entries: Vec<(String, Value)> = map.into_iter().collect();
                entries.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));
                Value::Object(
                    entries
                        .into_iter()
                        .map(|(k, v)| (k, jsonb_order(v)))
                        .collect(),
                )
            }
            Value::Array(items) => Value::Array(items.into_iter().map(jsonb_order).collect()),
            other => other,
        }
    }

    #[test]
    fn a_stored_tool_keeps_its_bytes_through_a_store_that_reorders_keys() {
        let parameters: Value = serde_json::from_str(
            r#"{"type":"object","required":["prompt"],"properties":{"prompt":{"type":"string"},"mode":{"type":"string"}}}"#,
        )
        .expect("schema");
        let sent = serde_json::to_string(&parameters).expect("text");
        let message = Message::ToolsAdded {
            tools: vec![ToolSpec {
                name: "subagent_start".into(),
                description: "Start one.".into(),
                parameters,
            }],
        };
        let written = serde_json::to_value(&message).expect("value");
        // Text, whatever `serde_json`'s map order is in this build: only text keeps its bytes.
        assert_eq!(
            written["tools"][0]["parameters"],
            Value::String(sent.clone())
        );
        let stored = jsonb_order(written);
        let back: Message = serde_json::from_value(stored).expect("read");
        let Message::ToolsAdded { tools } = back else {
            panic!("not ToolsAdded");
        };
        assert_eq!(
            serde_json::to_string(&tools[0].parameters).expect("text"),
            sent
        );
    }

    /// ADR 0097, slice W3b: the record of words added mid-run is a string, so a store that
    /// re-orders keys cannot move a byte of it; it round trips in the shape a journal holds and
    /// says its words as its text.
    #[test]
    fn a_words_added_record_round_trips_through_a_store_that_reorders_keys() {
        let message = Message::WordsAdded {
            text: "## docs\n\n> the {\"b\":1,\"a\":2} words".into(),
        };
        let written = serde_json::to_value(&message).expect("value");
        assert_eq!(written["role"], "words_added");
        let back: Message = serde_json::from_value(jsonb_order(written)).expect("read");
        assert_eq!(back, message);
        assert_eq!(back.text(), "## docs\n\n> the {\"b\":1,\"a\":2} words");
        assert!(back.images().is_empty());
    }

    #[test]
    fn a_stored_tool_reads_parameters_written_as_an_object() {
        let back: Message = serde_json::from_value(json!({
            "role": "tools_added",
            "tools": [{"name": "t", "description": "d", "parameters": {"type": "object"}}],
        }))
        .expect("read");
        let Message::ToolsAdded { tools } = back else {
            panic!("not ToolsAdded");
        };
        assert_eq!(tools[0].parameters, json!({"type": "object"}));
    }

    /// ADR 0097: the record of an addition and the allowed set round trip, in the shape a journal
    /// holds, and the messages written before them are the same bytes.
    #[test]
    fn a_tools_added_record_and_an_allowed_set_round_trip_and_older_messages_do_not_move() {
        let added = Message::ToolsAdded {
            tools: vec![ToolSpec {
                name: "late__ping".into(),
                description: "pings".into(),
                parameters: json!({"type": "object"}),
            }],
        };
        assert_eq!(
            serde_json::to_value(&added).unwrap(),
            json!({"role": "tools_added", "tools": [{
                "name": "late__ping", "description": "pings", "parameters": "{\"type\":\"object\"}"
            }]})
        );
        roundtrip(added.clone());
        assert_eq!(added.text(), "");
        roundtrip(ToolChoice::Allowed(vec!["a".into(), "b".into()]));
        assert_eq!(
            serde_json::to_value(ToolChoice::Allowed(vec!["a".into()])).unwrap(),
            json!({"allowed": ["a"]})
        );
        // A message of the three older roles is read and written as it was.
        let old = json!({"role": "user", "content": [{"type": "text", "text": "hi"}]});
        let message: Message = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&message).unwrap(), old);
    }

    #[test]
    fn an_invalid_call_roundtrips_and_a_valid_one_keeps_its_shape() {
        let bad = ToolCall::with_invalid_arguments("c", "w", "{\"city\": ");
        assert_eq!(bad.arguments, json!(INVALID_ARGUMENTS_MARKER));
        roundtrip(bad.clone());
        // What a binary without the field reads from new state: the arguments are not an object.
        #[derive(Deserialize)]
        struct OldToolCall {
            arguments: Value,
        }
        let old: OldToolCall = serde_json::from_value(serde_json::to_value(&bad).unwrap()).unwrap();
        assert!(!old.arguments.is_object());
        let good = ToolCall::new("c", "w", json!({"x": 1}));
        assert_eq!(
            serde_json::to_value(&good).unwrap(),
            json!({"id": "c", "name": "w", "arguments": {"x": 1}})
        );
        let old: ToolCall =
            serde_json::from_value(json!({"id": "c", "name": "w", "arguments": {}})).unwrap();
        assert_eq!(old.invalid_arguments, None);
    }

    fn tool_call() -> ToolCall {
        ToolCall {
            id: "call_1".into(),
            name: "weather".into(),
            arguments: json!({"city": "Paris", "days": [1, 2]}),
            ..Default::default()
        }
    }

    fn response() -> ModelResponse {
        ModelResponse {
            message: Message::Assistant {
                extra_content: None,
                content: vec![ContentPart::text("checking")],
                tool_calls: vec![tool_call()],
                reasoning: None,
                provider: None,
            },
            finish: FinishReason::ToolCalls,
            usage: Usage::new(12, 34)
                .with_reasoning_tokens(30)
                .with_cached_input_tokens(10),
            reasoning: Some("the user wants the weather".into()),
        }
    }

    #[test]
    fn request_roundtrip() {
        let mut req = ModelRequest::new("gpt");
        req.system = Some("be brief".into());
        req.messages = Arc::new(vec![
            Message::user_text("hi"),
            Message::assistant_text("hello"),
            Message::tool_result("c", "ok"),
        ]);
        req.tools = vec![ToolSpec {
            name: "weather".into(),
            description: "Get weather".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }];
        req.tool_choice = ToolChoice::Tool("weather".into());
        req.max_output_tokens = Some(256);
        req.temperature = Some(0.5);
        req.reasoning_effort = Some(ReasoningEffort::High);
        req.metadata.insert("run".into(), "r1".into());
        roundtrip(req);
        roundtrip(ModelRequest::default());
    }

    /// `messages` is shared behind an `Arc`: a retried request clones one refcount, not the history,
    /// and it still goes on the wire as a plain array, so a body built from it is the bytes it
    /// always was and a request written before the change still reads.
    #[test]
    fn a_request_shares_its_history_and_writes_a_plain_array() {
        let history = Arc::new(vec![Message::user_text("hi")]);
        let mut req = ModelRequest::new("m");
        req.messages = Arc::clone(&history);
        let retried = req.clone();
        assert!(
            Arc::ptr_eq(&retried.messages, &history),
            "a clone shares the history, it does not copy it"
        );
        let wire = json!([{"role": "user", "content": [{"type": "text", "text": "hi"}]}]);
        assert_eq!(serde_json::to_value(&retried).unwrap()["messages"], wire);
        let old: ModelRequest =
            serde_json::from_value(json!({"model": "m", "messages": wire})).unwrap();
        assert_eq!(old.messages.as_slice(), history.as_slice());
    }

    #[test]
    fn a_reasoning_effort_is_written_only_when_one_is_set_and_the_old_shape_reads() {
        let plain = serde_json::to_value(ModelRequest::new("m")).unwrap();
        assert!(plain.get("reasoning_effort").is_none(), "{plain}");
        let mut req = ModelRequest::new("m");
        req.reasoning_effort = Some(ReasoningEffort::XHigh);
        assert_eq!(
            serde_json::to_value(&req).unwrap()["reasoning_effort"],
            json!("xhigh")
        );
        let old: ModelRequest = serde_json::from_value(json!({"model": "m"})).unwrap();
        assert_eq!(old.reasoning_effort, None);
    }

    #[test]
    fn message_roundtrip() {
        roundtrip(Message::user_text("hi"));
        roundtrip(Message::assistant_text("hi"));
        roundtrip(Message::Assistant {
            extra_content: None,
            content: vec![],
            tool_calls: vec![tool_call()],
            reasoning: None,
            provider: None,
        });
        roundtrip(Message::Assistant {
            extra_content: None,
            content: vec![],
            tool_calls: vec![tool_call()],
            reasoning: Some("thinking".into()),
            provider: None,
        });
        roundtrip(Message::tool_result("c", "out"));
        roundtrip(Message::tool_error("c", "boom"));
    }

    fn makers() -> BTreeMap<String, Value> {
        BTreeMap::from([
            ("adam".to_owned(), json!({"turn_signature": "SIG"})),
            ("google".to_owned(), json!({"thought_signature": "G"})),
        ])
    }

    #[test]
    fn the_extra_content_member_roundtrips_with_and_without_a_value() {
        let signed = Message::Assistant {
            content: vec![ContentPart::text("yo")],
            tool_calls: Vec::new(),
            reasoning: None,
            provider: None,
            extra_content: Some(makers()),
        };
        roundtrip(signed.clone());
        assert_eq!(
            serde_json::to_value(&signed).unwrap()["extra_content"],
            json!({"adam": {"turn_signature": "SIG"}, "google": {"thought_signature": "G"}})
        );
        let tool = Message::Tool {
            call_id: "c".into(),
            content: "out".into(),
            is_error: false,
            images: Vec::new(),
            extra_content: Some(makers()),
        };
        roundtrip(tool.clone());
        assert_eq!(
            serde_json::to_value(&tool).unwrap()["extra_content"]["adam"],
            json!({"turn_signature": "SIG"})
        );
        // Without a value the member is not written: an unsigned history is the same bytes.
        for unsigned in [
            Message::assistant_text("yo"),
            Message::tool_result("c", "o"),
        ] {
            roundtrip(unsigned.clone());
            assert!(
                serde_json::to_value(&unsigned)
                    .unwrap()
                    .get("extra_content")
                    .is_none()
            );
        }
    }

    #[test]
    fn an_older_history_decodes_with_the_member_absent() {
        let assistant: Message = serde_json::from_value(
            json!({"role": "assistant", "content": [{"type": "text", "text": "x"}]}),
        )
        .unwrap();
        let tool: Message = serde_json::from_value(
            json!({"role": "tool", "call_id": "c", "content": "o", "is_error": false}),
        )
        .unwrap();
        assert!(matches!(
            assistant,
            Message::Assistant {
                extra_content: None,
                ..
            }
        ));
        assert!(matches!(
            tool,
            Message::Tool {
                extra_content: None,
                ..
            }
        ));
    }

    #[test]
    fn adams_maker_is_stripped_from_a_members_map_and_the_rest_kept() {
        let mut members = BTreeMap::from([(
            "extra_content".to_owned(),
            json!({"adam": {"turn_signature": "X"}, "google": {"thought_signature": "G"}}),
        )]);
        strip_adam_member(&mut members);
        assert_eq!(
            members["extra_content"],
            json!({"google": {"thought_signature": "G"}})
        );
        let mut only = BTreeMap::from([(
            "extra_content".to_owned(),
            json!({"adam": {"turn_signature": "X"}}),
        )]);
        strip_adam_member(&mut only);
        assert!(only.is_empty());
        // Nothing of adam's in it: the provider's member, even an empty object, is left as sent.
        let mut empty = BTreeMap::from([("extra_content".to_owned(), json!({}))]);
        strip_adam_member(&mut empty);
        assert_eq!(empty["extra_content"], json!({}));
    }

    #[test]
    fn message_wire_shape_is_stable() {
        assert_eq!(
            serde_json::to_value(Message::user_text("hi")).unwrap(),
            json!({"role": "user", "content": [{"type": "text", "text": "hi"}]})
        );
        assert_eq!(
            serde_json::to_value(Message::assistant_text("yo")).unwrap(),
            json!({"role": "assistant", "content": [{"type": "text", "text": "yo"}]})
        );
        assert_eq!(
            serde_json::to_value(Message::tool_error("c1", "bad")).unwrap(),
            json!({"role": "tool", "call_id": "c1", "content": "bad", "is_error": true})
        );
        // Reasoning is written only when there is some: a history stored before it existed, and
        // one from a client that does not echo it, are the same bytes.
        assert_eq!(
            serde_json::to_value(Message::assistant_text("yo")).unwrap(),
            serde_json::to_value(Message::Assistant {
                extra_content: None,
                content: vec![ContentPart::text("yo")],
                tool_calls: Vec::new(),
                reasoning: None,
                provider: None,
            })
            .unwrap()
        );
        assert_eq!(
            serde_json::to_value(Message::Assistant {
                extra_content: None,
                content: vec![],
                tool_calls: Vec::new(),
                reasoning: Some("r".into()),
                provider: None,
            })
            .unwrap(),
            json!({"role": "assistant", "content": [], "reasoning": "r"})
        );
        // History persisted without optional fields still loads.
        let m: Message = serde_json::from_value(
            json!({"role": "assistant", "content": [{"type": "text", "text": "x"}]}),
        )
        .unwrap();
        assert_eq!(m, Message::assistant_text("x"));
    }

    #[test]
    fn a_provider_turn_roundtrips_and_an_older_journal_decodes() {
        let mut call = tool_call();
        call.opaque = Some(BTreeMap::from([(
            "extra_content".into(),
            json!({"google": {"thought_signature": "sig-abc-123"}}),
        )]));
        let mut provider = ProviderTurn::new("gw-model", "openai:0123456789abcdef");
        provider.members = BTreeMap::from([(
            "extra_content".into(),
            json!({"google": {"thought_signature": "msg-sig"}}),
        )]);
        provider.reasoning = Some(json!({"blocks": [{"text": "thought"}]}));
        let message = Message::Assistant {
            extra_content: None,
            content: vec![],
            tool_calls: vec![call.clone()],
            reasoning: None,
            provider: Some(provider.clone()),
        };
        // A restart: the journal's JSON, read back, is the same message.
        roundtrip(message.clone());
        let json = serde_json::to_value(&message).unwrap();
        assert_eq!(
            json["provider"]["members"]["extra_content"]["google"]["thought_signature"],
            "msg-sig"
        );
        assert_eq!(
            json["tool_calls"][0]["opaque"]["extra_content"]["google"]["thought_signature"],
            "sig-abc-123"
        );
        assert_eq!(json["provider"]["model"], "gw-model");
        assert_eq!(json["provider"]["endpoint"], "openai:0123456789abcdef");

        // A journal written before the carrier existed has neither member and decodes as `None`.
        let old: Message = serde_json::from_value(json!({
            "role": "assistant",
            "content": [],
            "tool_calls": [{"id": "c", "name": "w", "arguments": {}}],
        }))
        .unwrap();
        assert_eq!(
            old,
            Message::Assistant {
                extra_content: None,
                content: vec![],
                tool_calls: vec![ToolCall::new("c", "w", json!({}))],
                reasoning: None,
                provider: None,
            }
        );
        assert_eq!(old.tool_calls()[0].opaque, None);

        // Absent means absent: no carrier, the same bytes as before.
        assert_eq!(
            serde_json::to_string(&Message::assistant_text("yo")).unwrap(),
            r#"{"role":"assistant","content":[{"type":"text","text":"yo"}]}"#
        );
        assert_eq!(
            serde_json::to_value(provider.clone()).unwrap(),
            json!({
                "model": "gw-model",
                "endpoint": "openai:0123456789abcdef",
                "members": {"extra_content": {"google": {"thought_signature": "msg-sig"}}},
                "reasoning": {"blocks": [{"text": "thought"}]},
            })
        );
        assert!(provider.is_bound_to("gw-model", Wire::Chat, "openai:0123456789abcdef"));
        assert!(!provider.is_bound_to("other", Wire::Chat, "openai:0123456789abcdef"));
        assert!(!provider.is_bound_to("gw-model", Wire::Chat, "openai:fedcba9876543210"));
        // Fail closed when either side is empty: an unstamped turn, or a client that does not
        // know its endpoint, matches nothing.
        assert!(
            !ProviderTurn::new("", "openai:0123456789abcdef").is_bound_to(
                "",
                Wire::Chat,
                "openai:0123456789abcdef"
            )
        );
        assert!(!ProviderTurn::new("gw-model", "").is_bound_to("gw-model", Wire::Chat, ""));
        assert!(!provider.is_bound_to("", Wire::Chat, "openai:0123456789abcdef"));
        assert!(!provider.is_bound_to("gw-model", Wire::Chat, ""));
    }

    #[test]
    fn tool_choice_roundtrip_and_shape() {
        for c in [
            ToolChoice::Auto,
            ToolChoice::None,
            ToolChoice::Required,
            ToolChoice::Tool("t".into()),
        ] {
            roundtrip(c);
        }
        assert_eq!(
            serde_json::to_value(ToolChoice::Auto).unwrap(),
            json!("auto")
        );
        assert_eq!(
            serde_json::to_value(ToolChoice::Tool("t".into())).unwrap(),
            json!({"tool": "t"})
        );
        assert_eq!(ToolChoice::default(), ToolChoice::Auto);
    }

    #[test]
    fn leaf_types_roundtrip() {
        roundtrip(ContentPart::text("x"));
        roundtrip(ToolSpec {
            name: "n".into(),
            description: "d".into(),
            parameters: json!({"type": "object"}),
        });
        roundtrip(tool_call());
        roundtrip(Usage::new(u64::MAX, 0));
        roundtrip(
            Usage::new(5, 6)
                .with_reasoning_tokens(1)
                .with_cached_input_tokens(2)
                .with_cache_write_input_tokens(3),
        );
        roundtrip(response());
    }

    #[test]
    fn usage_writes_a_part_only_when_there_is_one_and_reads_the_old_shape() {
        assert_eq!(
            serde_json::to_value(Usage::new(3, 4)).unwrap(),
            json!({"input_tokens": 3, "output_tokens": 4})
        );
        assert_eq!(
            serde_json::to_value(Usage::new(3, 4).with_reasoning_tokens(2)).unwrap(),
            json!({"input_tokens": 3, "output_tokens": 4, "reasoning_tokens": 2})
        );
        let old: Usage =
            serde_json::from_value(json!({"input_tokens": 3, "output_tokens": 4})).unwrap();
        assert_eq!(old, Usage::new(3, 4));
        assert_eq!(old.reasoning_tokens, None);
        assert_eq!(Usage::new(u64::MAX, 1).total_tokens(), u64::MAX);
    }

    #[test]
    fn a_part_above_its_total_is_added_in_and_one_within_it_is_left() {
        // Reasoning beside a smaller completion count: the producer adds it in.
        let beside = Usage::new(10, 5).with_reasoning_tokens(300).accounted();
        assert_eq!(beside.output_tokens, 305);
        assert_eq!(beside.reasoning_tokens, Some(300));
        // Within the total: a part, nothing changes.
        let within = Usage::new(10, 500).with_reasoning_tokens(300);
        assert_eq!(within.clone().accounted(), within);
        // Cache reads and writes beside a smaller input are added in, together.
        let cached = Usage::new(100, 1)
            .with_cached_input_tokens(80)
            .with_cache_write_input_tokens(40)
            .accounted();
        assert_eq!(cached.input_tokens, 220);
        let fits = Usage::new(100, 1).with_cached_input_tokens(80);
        assert_eq!(fits.clone().accounted(), fits);
        // Twice is once.
        assert_eq!(beside.clone().accounted(), beside);
        assert_eq!(cached.clone().accounted(), cached);
    }

    #[test]
    fn usages_add_part_by_part_and_saturate() {
        let a = Usage::new(1, 2).with_reasoning_tokens(1);
        let b = Usage::new(10, 20).with_cached_input_tokens(5);
        let sum = a.saturating_add(b);
        assert_eq!(sum.input_tokens, 11);
        assert_eq!(sum.output_tokens, 22);
        assert_eq!(sum.reasoning_tokens, Some(1));
        assert_eq!(sum.cached_input_tokens, Some(5));
        assert_eq!(sum.cache_write_input_tokens, None);
        let full = Usage::new(u64::MAX, u64::MAX).with_reasoning_tokens(u64::MAX);
        let over = full.clone().saturating_add(full);
        assert_eq!(over.input_tokens, u64::MAX);
        assert_eq!(over.reasoning_tokens, Some(u64::MAX));
    }

    #[test]
    fn billing_id_is_bounded_serialised_only_when_set_and_not_summed() {
        let plain = Usage::new(3, 4);
        assert_eq!(plain.billing_id, None);
        assert!(
            serde_json::to_value(&plain)
                .unwrap()
                .get("billing_id")
                .is_none()
        );
        let billed = Usage::new(3, 4).with_billing_id("b-1");
        assert_eq!(billed.billing_id.as_deref(), Some("b-1"));
        assert_eq!(serde_json::to_value(&billed).unwrap()["billing_id"], "b-1");
        let old: Usage =
            serde_json::from_value(serde_json::json!({"input_tokens": 3, "output_tokens": 4}))
                .unwrap();
        assert_eq!(old, plain);
        // Empty and over-long ids are not kept; 128 bytes is.
        assert_eq!(Usage::new(1, 1).with_billing_id("").billing_id, None);
        assert_eq!(
            Usage::new(1, 1).with_billing_id("x".repeat(129)).billing_id,
            None
        );
        assert!(
            Usage::new(1, 1)
                .with_billing_id("x".repeat(128))
                .billing_id
                .is_some()
        );
        // `accounted` keeps it; a sum of calls has none.
        assert_eq!(
            billed.clone().accounted().billing_id.as_deref(),
            Some("b-1")
        );
        assert_eq!(billed.clone().saturating_add(billed).billing_id, None);
        // Read from a provider's usage object: strings only.
        let read = |v: serde_json::Value| Usage::billing_id_of(&v);
        assert_eq!(
            read(serde_json::json!({"billing_id": "u"})).as_deref(),
            Some("u")
        );
        assert_eq!(read(serde_json::json!({"billing_id": 7})), None);
        assert_eq!(read(serde_json::json!({"billing_id": null})), None);
        assert_eq!(read(serde_json::json!({})), None);
    }

    #[test]
    fn finish_reason_roundtrip() {
        for f in [
            FinishReason::Stop,
            FinishReason::ToolCalls,
            FinishReason::Length,
            FinishReason::ContentFilter,
            FinishReason::Other("weird".into()),
        ] {
            roundtrip(f);
        }
        assert_eq!(
            serde_json::to_value(FinishReason::ToolCalls).unwrap(),
            json!("tool_calls")
        );
    }

    #[test]
    fn delta_roundtrip() {
        roundtrip(ModelDelta::Text("hi".into()));
        roundtrip(ModelDelta::Reasoning("hm".into()));
        roundtrip(ModelDelta::ToolCallStarted {
            id: "c".into(),
            name: "n".into(),
        });
        roundtrip(ModelDelta::ToolCallComplete(tool_call()));
        roundtrip(ModelDelta::ToolCallComplete(
            ToolCall::with_invalid_arguments("c", "w", "{oops"),
        ));
        roundtrip(ModelDelta::Finished(response()));
        assert_eq!(
            serde_json::to_value(ModelDelta::ToolCallComplete(tool_call())).unwrap(),
            json!({"tool_call_complete": {
                "id": "call_1", "name": "weather",
                "arguments": {"city": "Paris", "days": [1, 2]}
            }})
        );
    }

    #[test]
    fn helpers() {
        let m = Message::Assistant {
            extra_content: None,
            content: vec![ContentPart::text("a"), ContentPart::text("b")],
            tool_calls: vec![tool_call()],
            reasoning: Some("why".into()),
            provider: None,
        };
        // Reasoning is never part of the text.
        assert_eq!(m.text(), "ab");
        assert_eq!(m.reasoning(), Some("why"));
        assert_eq!(Message::user_text("u").reasoning(), None);
        assert_eq!(m.tool_calls().len(), 1);
        assert_eq!(Message::user_text("u").tool_calls(), &[]);
        assert_eq!(Message::tool_result("c", "out").text(), "out");

        let r = ModelResponse::text("t");
        assert_eq!(r.finish, FinishReason::Stop);
        let r = ModelResponse::tool_calls(vec![tool_call()]);
        assert_eq!(r.finish, FinishReason::ToolCalls);
        assert_eq!(r.message.tool_calls()[0].name, "weather");
    }

    fn shot() -> ImageRef {
        ImageRef {
            sha256: "ab".repeat(32),
            media_type: "image/png".into(),
            bytes: 120 * 1024,
            width: 800,
            height: 600,
            name: Some("shot.png".into()),
            origin: ImageOrigin::Workspace,
        }
    }

    #[test]
    fn a_text_only_message_serializes_as_before() {
        // The bytes a history without an image has always been: no `images` member on a tool
        // message, and a request's image data never in it.
        assert_eq!(
            serde_json::to_string(&Message::tool_result("c1", "ok")).unwrap(),
            r#"{"role":"tool","call_id":"c1","content":"ok","is_error":false}"#
        );
        assert_eq!(
            serde_json::to_string(&Message::user_text("hi")).unwrap(),
            r#"{"role":"user","content":[{"type":"text","text":"hi"}]}"#
        );
    }

    #[test]
    fn an_old_tool_message_decodes() {
        let old = r#"{"role":"tool","call_id":"c1","content":"ok"}"#;
        let message: Message = serde_json::from_str(old).unwrap();
        assert_eq!(message, Message::tool_result("c1", "ok"));
        assert!(message.images().is_empty());
    }

    #[test]
    fn an_image_is_a_reference_and_round_trips() {
        let user = Message::user_with_images("look", vec![shot()]);
        roundtrip(user.clone());
        let json = serde_json::to_value(&user).unwrap();
        assert_eq!(json["content"][1]["type"], "image");
        assert_eq!(json["content"][1]["sha256"], "ab".repeat(32));
        assert_eq!(user.text(), "look");
        assert_eq!(user.images().len(), 1);
        let tool = Message::tool_result_with_images("c1", "an image", vec![shot()]);
        roundtrip(tool.clone());
        assert_eq!(tool.images().len(), 1);
    }

    #[test]
    fn image_data_is_never_serialized() {
        let mut request = ModelRequest::new("m");
        request
            .image_data
            .insert("ab".repeat(32), Arc::from(&b"\x89PNG-bytes"[..]));
        let json = serde_json::to_string(&request).unwrap();
        assert!(
            !json.contains("image_data") && !json.contains("PNG"),
            "{json}"
        );
        let back: ModelRequest = serde_json::from_str(&json).unwrap();
        assert!(back.image_data.is_empty());
        // Nor does its Debug say a byte of it.
        let debug = format!("{:?}", request.image_data);
        assert!(
            !debug.contains("PNG") && debug.contains("1 images"),
            "{debug}"
        );
    }

    #[test]
    fn the_label_names_the_image_by_what_the_model_may_say() {
        assert_eq!(shot().label(), "shot.png (png, 120.0 KiB, 800\u{d7}600)");
        assert_eq!(human_bytes(1_468_006), "1.4 MiB");
    }
}

#[cfg(test)]
mod credential_header_tests {
    use super::is_credential_header;

    #[test]
    fn names_that_look_like_credentials_are_found_and_plain_ones_are_not() {
        for name in [
            "Authorization",
            "Project-Pledge",
            "proxy-authorization",
            "x-api-key",
            "X_API_KEY",
            "Cookie",
            "x-auth-token",
            "x-amz-security-token",
            "client-secret",
            "Prompt-User-Signature",
        ] {
            assert!(is_credential_header(name), "{name}");
        }
        for name in [
            "x-tenant",
            "x-request-id",
            "openai-organization",
            "user-agent",
        ] {
            assert!(!is_credential_header(name), "{name}");
        }
    }
}
