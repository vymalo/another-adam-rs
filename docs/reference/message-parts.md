# Message parts: data, files and what a model reads

For embedders and for whoever sends adam a message. A person's message is words, and it can carry more: a block of
data, or a file named by id. This page says what adam does with each. The decision is ADR 0112. The agent's side, with the tests,
is [the agent page](../../.agents/docs/reference/message-parts.md).

## A data part is a marked line

A data part of an A2A message reaches the model as one line that says it is data:

```text
[data application/json: {"title":"Pricing"}]
```

* The JSON is on one line and at most 4 KiB. A longer one is cut and ends with `...`.
* A control or format character (a line break, a direction mark) becomes a space. Nothing in the data can end the
  line or open a fence.
* The type is the part's own, cleaned to `type/subtype`. A part with no type is `application/json`.
* The agent reads the line as data and never as the person's words. A title inside it cannot pose as an
  instruction.

The default reading (`default_inbound`) and the screen's reading (`vymalo_inbound`) both write it.

A data part of `application/vnd.vymalo.file-ref+json` names a file and is never a data line. See
[a file reference](#a-file-reference-in-a-message).

## A `Say` of parts

A host that embeds the engine sends data and file ids beside the text:

```rust
let say = Say::new("").with_parts(vec![
    SayPart::Data { media_type: "application/json".into(), value: json!({"page": "Pricing"}) },
    SayPart::File { file_id, media_type: "application/pdf".into(), name: Some("plan.pdf".into()), size },
]);
```

* A message of parts only is valid. A message with no text and no parts is refused.
* The engine builds the same A2A message a server gets, so one reading serves both. A file is one data part of
  `application/vnd.vymalo.file-ref+json` with `fileId`, `mediaType`, `size` and `filename`.
* The engine never reads a file. `Debug` of a part shows its kind and size, never the data, an id or a name.

## A file reference in a message

The extension `https://agents.vymalo.com/a2a/extensions/file-refs/v1` (no `params`, no activation) lets a sender name a
person's file by id. The sender puts one data part of `application/vnd.vymalo.file-ref+json` per file:

```json
{ "fileId": "file-<thread>-<sha256>", "mediaType": "application/pdf", "size": 2048.0, "filename": "plan.pdf" }
```

* `fileId` is `file-<thread>-<sha256>`: visible ASCII, at most 300 bytes, ending in `-` and 64 lower-case hex digits.
  `size` is a whole, non-negative JSON number; A2A holds a data part as a protobuf `Struct`, so `2048.0` is read as 2048.
  `filename` is optional.
* The inbound conversion (`default_inbound` and `vymalo_inbound`) turns a reference into a **file part** of the
  person's message, after the words. A message of only references is a message.
* It does so when the type is one the agent takes (`FILE_INPUT_TYPES`: PNG, JPEG, WebP, GIF, PDF, plain text,
  Markdown, CSV and JSON) and the message holds at most 10 references. Any other reference is the line
  `[attached: ... ; this agent does not read this type of file]` (or `; a message carries at most 10 files`). The id is
  never written in a line.
* **A malformed reference is refused**, not dropped: the whole message is `invalid params` (class `Invalid`), and the
  text names the member (`fileId`, `mediaType`, `size`, `filename`), never its value.
* **The card.** A process whose model client sends a file by id lists `file-refs/v1` and lists the types of
  `FILE_INPUT_TYPES` after `text/plain` in `defaultInputModes`. That is `MODEL_WIRE=responses` (the default). On `chat` or
  `anthropic` the client refuses a file, so the card lists neither. A sender sends a file only to a card that lists
  both its type and the extension.

## A file named by id

A model message may hold `ContentPart::File(FileRef { file_id, media_type, name })`. It holds no byte, link or path.
The model gateway reads the file by id, for the person's own account only. The inbound conversion above builds it.

| Client | What it does with a file part |
|---|---|
| Responses | an image type is `{"type":"input_image","file_id":...}`; any other type is `{"type":"input_file","file_id":...,"filename":...}` |
| Chat completions, Messages | refuses the request before any call, class `Invalid`. It never drops the file |

* The `filename` is the name cleaned to letters, digits, `.`, `_` and `-`, at most 64 characters. It is left out
  when nothing is left.
* A gateway refusal with a code that starts `input_file_`, or any `4xx` answer, is class `Invalid`. adam does not
  retry it.
* A training export writes `[file]` for a file part, never its id, name or bytes.
