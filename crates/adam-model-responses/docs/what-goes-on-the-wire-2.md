# What goes on the wire (2)

| `Message::Tool` | `function_call_output` (`call_id`, `output`: the text, or `[input_text, input_image...]` when the tool returned images); `is_error` has no counterpart and is not sent |
| `tools` | `{"type":"function","name","description","parameters","strict":false}`; `strict` is written because omitting it makes Responses try to turn the schema strict |
| `tool_choice` | `auto`, `none`, `required`, `{"type":"function","name"}`, and `ToolChoice::Allowed(names)` as `{"type":"allowed_tools","mode":"auto","tools":[{"type":"function","name"}]}` (*verified 2026-11-29*, function-calling guide): the tier narrows the choice and `tools` stays whole. A `Message::ToolsAdded` is an `{"type":"additional_tools","role":"developer","tools":[...]}` input item at its place only if the profile says `additionalTools` (*verified 2026-11-29*, tool-search guide) |
| `max_output_tokens`, `temperature`, `top_p`, `metadata` | the members of the same name |
| `reasoning_effort` | `reasoning.effort` whenever the request has a level; a profile's chat-only `reasoningWire` is **ignored** here |
| always | `include: ["reasoning.encrypted_content"]`, `stream: true` when streaming; `store: true` (*Chained conversations*), `store: false` for background, batch and `with_chaining(false)` |
