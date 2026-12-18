# What goes on the wire

| adam | Responses |
|---|---|
| `system` | `instructions` |
| `Message::User` | `{"role":"user","content": "<text>"}`, or `content: [input_text, input_image]` with an image (a `data:` URL; no `detail`) |
| `Message::Assistant` of this binding | the turn's **raw items**, in order (`reasoning` with `encrypted_content`, `message`, `function_call`) |
| `Message::Assistant`, any other binding | `{"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]}` and one `function_call` (`call_id`, `name`, `arguments` text) per call; the reasoning is not sent |
| `Message::WordsAdded` | `{"type":"message","role":"developer","content":[{"type":"input_text","text"}]}` at its place (`user` unless `additionalTools`): `instructions` keeps the bytes of the first call and the cache of the whole input holds (ADR 0097, W3b) |
| `ContentPart::File` | `input_image` with a `file_id` for an image type, else `input_file` with a `file_id` and a cleaned `filename`; a gateway code `input_file_*` is class `Invalid`, not retried. [Message parts](../../../docs/reference/message-parts.md) |
