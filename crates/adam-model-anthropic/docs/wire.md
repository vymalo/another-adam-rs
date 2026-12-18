# adam-model-anthropic: messages on the wire

| adam | Messages |
|---|---|
| `system` | `system`: one text block with the cache breakpoint (a string if the cache is off) |
| `Message::User` | `text` and `image` blocks. An image with no bytes is its stand-in line |
| `Message::Assistant`, this binding | the turn's **raw content blocks** in order: `thinking` with `signature`, `redacted_thinking`, `text`, `tool_use`, tool-search blocks |
| `Message::Assistant`, other binding | a `text` block and one `tool_use` per call. No thinking |
| `ContentPart::File` | refused before any call (`InvalidRequest`, `Invalid`): no file by id on this wire, never dropped (ADR 0112) |
| `Message::Tool` | a `tool_result` (`content`: text, or `[text, image...]`; `is_error` on failure). A round's results and the person's next words are **one** user message, results first |
| `Message::WordsAdded` | a text block of the user turn at its place, after the tool results and the `system` breakpoint (ADR 0097 W3b) |
| `Message::ToolsAdded` | nothing in messages. Its tools are the suffix of `tools`, `defer_loading: true` when a tool search exists |

Parameters, tools and reasoning: [request parameters](params.md).
