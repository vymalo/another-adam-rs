# A file reference in a message

The extension `https://agents.vymalo.com/a2a/extensions/file-refs/v1` (no `params`, no activation) lets a sender name a
person's file by id: one data part of `application/vnd.vymalo.file-ref+json` per file.

```json
{ "fileId": "file-<thread>-<sha256>", "mediaType": "application/pdf", "size": 2048.0, "filename": "plan.pdf" }
```

- `fileId` is `file-<thread>-<sha256>`: visible ASCII, at most 300 bytes, ending in `-` and 64 lower-case hex digits. `size`
  is a whole, non-negative number (A2A holds a data part as a protobuf `Struct`, so `2048.0` reads as 2048). `filename` is
  optional.
- The inbound conversion turns a reference into a **file part** after the words.
- It does so when the type is one the agent takes and the message has at most 10 references. The types are `FILE_INPUT_TYPES`: PNG, JPEG, WebP, GIF, PDF, plain text, Markdown, CSV, JSON. Any other becomes `[attached: ... ; this agent does not read this type
  of file]` (or `; a message carries at most 10 files`). The id is never written in a line.
- **A malformed reference is refused**, not dropped: `invalid params` (class `Invalid`), naming the member (`fileId`,
  `mediaType`, `size`, `filename`), never its value.
- **The card.** A process whose model client sends a file by id lists `file-refs/v1` and the `FILE_INPUT_TYPES` after
  `text/plain` in `defaultInputModes`: that is `MODEL_WIRE=responses` (default). On `chat` or `anthropic` the client refuses
  a file, so the card lists neither.
