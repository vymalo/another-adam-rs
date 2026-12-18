# Data parts and file references

Continues [file-parts](file-parts.md).

**Data parts** become one line, `[data <media type>: <JSON>]` (`SystemLine::Data`): JSON on one line, at most `MAX_DATA_LINE_BYTES` (4 KiB), cut with `...`; the media type is cleaned to `type/subtype` (`application/json` if none). A title or field in it cannot pose as the person's words.

**File references** (`application/vnd.vymalo.file-ref+json`, `file-refs/v1`) are never data lines. A valid reference (`fileId` `file-<thread>-<sha256>`, `mediaType`, `size` as a JSON number that may read `2048.0`, `filename?`) of a type in `adam_a2a::FILE_INPUT_TYPES` goes in the payload's `files`, at most `MAX_INBOUND_FILE_REFS` (10); the agent loop makes a file part of it. Another type or an eleventh is an `[attached: ...]` line. A malformed reference refuses the message (`invalid params`, naming the member, never its value). The id is never quoted. The caps equal `adam-llm-agent`'s (a test holds them).

States: [the A2A server](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#images-in).
