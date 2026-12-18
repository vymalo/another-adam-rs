# adam-model-responses: the request on the wire

| adam | Responses |
|---|---|
| `system` | `instructions` |
| `Message::User` | `content` text, or `[input_text, input_image]` (a `data:` URL, no `detail`) |
| `Message::Assistant`, this binding | the turn's **raw items** in order: `reasoning` with `encrypted_content`, `message`, `function_call` |
| `Message::Assistant`, other binding | an `output_text` message and one `function_call` per call. No reasoning |
| `Message::WordsAdded` | a `developer` message at its place (`user` unless `additionalTools`): `instructions` keeps the first call's bytes, so the cache holds (ADR 0097 W3b) |
| `ContentPart::File` | `input_image` with `file_id` (image types), else `input_file` with `file_id` and a cleaned `filename`. Code `input_file_*` is `Invalid`. [Message parts](../../../docs/reference/message-parts.md) |
| `Message::Tool` | `function_call_output` (`call_id`, `output`: text, or `[input_text, input_image...]`). No `is_error` |

Tools, parameters and reasoning: [more rows](wire-tools.md).
