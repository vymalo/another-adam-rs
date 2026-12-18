# What goes on the wire (2)

| adam | Messages |
|---|---|
| `system` | `system`: one text block with the breakpoint (a string when the cache is off) |
| `Message::User` | a user turn of `text` and `image` blocks (`source`: `base64`, `media_type`, `data`); an image with no bytes is its stand-in line |
| `Message::Assistant` of this binding | the turn's **raw content blocks**, in order (`thinking` with `signature`, `redacted_thinking`, `text`, `tool_use`, the tool search blocks) |
| `Message::Assistant`, any other binding | a `text` block and one `tool_use` (`id`, `name`, `input`) per call; the thinking is not sent |
| `ContentPart::File` | refused before any call with `InvalidRequest` (class `Invalid`): this wire cannot send a file by id, and a file is never dropped (ADR 0112) |
| `Message::Tool` | a `tool_result` (`tool_use_id`, `content`: the text, or `[text, image...]`; `is_error` when it failed). The results of one round and a person's next words are **one** user message, results first |
| `tools` | `{name, description, input_schema}`; with a tool search, its tool is first |
