# Inbound messages

## File parts

`default_inbound` and `vymalo_inbound` (`src/files_in.rs`) read a message's file parts.

| Part | Becomes |
|---|---|
| `raw` PNG, JPEG, GIF or WebP (by its bytes) | payload `images` `{name, mediaType, data}`: at most 4 and 2 MiB each |
| any other `raw`, a `url`, or an image over the cap | one text line: `[attached: report.pdf (pdf, 84.0 KiB); only images are read]`, `[linked: <url>]` |
| data part | one line `[data <type>: <JSON>]`, JSON on one line, at most 4 KiB, cut with `...` |
| data part `application/vnd.vymalo.file-ref+json` | payload `files` (max 10), see below |

**A link is never fetched.** A message of only a picture or only a non-image file is accepted; one
with no text and no image is `invalid params`. Names pass `safe_file_name` (letters, digits, `.`,
`_`, `-`, at most 64). Lines come from `SystemLine`, so a title in them cannot pose as the person's
words; readers of the person's words skip them (`is_system_line`).

A `file-refs/v1` reference (`fileId`, `mediaType`, `size`, `filename?`) of a type in
`FILE_INPUT_TYPES` goes in `files`. Another type or an eleventh becomes a line. A malformed one
refuses the message (`invalid params`, naming the member, never its value). The caps equal
`adam-llm-agent`'s ([A2A server](../../../docs/reference/a2a-server.md)).

Question sets and `sessionSend`: [questions](questions.md).
