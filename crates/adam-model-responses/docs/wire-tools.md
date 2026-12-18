# adam-model-responses: tools and parameters on the wire

| adam | Responses |
|---|---|
| `tools` | `{"type":"function","name","description","parameters","strict":false}`. Omitting `strict` makes Responses try to make the schema strict |
| `tool_choice` | `auto`, `none`, `required`, `{"type":"function","name"}`. `Allowed(names)` is `allowed_tools` with `tools` kept whole (*verified 2026-11-29*) |
| `ToolsAdded` | an `additional_tools` developer item, only if the profile says `additionalTools` |
| `max_output_tokens`, `temperature`, `top_p`, `metadata` | same names |
| `reasoning_effort` | `reasoning.effort` whenever there is a level. A chat-only `reasoningWire` is **ignored** |
| always | `include: ["reasoning.encrypted_content"]`; `stream: true` when streaming; `store: true`, but `false` for background, batch and `with_chaining(false)` |
