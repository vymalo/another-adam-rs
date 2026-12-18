# What goes on the wire (6)

What comes back: the `text` blocks as text; `tool_use` blocks as calls (a streamed input that is not
JSON becomes `ToolCall::invalid_arguments`, as on the other wires); `thinking` text as
`ModelResponse::reasoning` (not in the history). `stop_reason`: `end_turn` and `stop_sequence` are
`Stop`, `tool_use` is `ToolCalls`, `max_tokens` and `model_context_window_exceeded` are `Length`,
`refusal` is `ContentFilter` (the words it said are the text), `pause_turn` is `Other("pause_turn")`
(a server-tool loop that hit its limit: not resumed here). Usage: `input_tokens` of the API counts
only what no cache served or took, so the client's `input_tokens` is that plus `cache_read_input_tokens`
plus `cache_creation_input_tokens`, which are `cached_input_tokens` and `cache_write_input_tokens`. A gateway's `usage.billing_id` (a string, in the message or in the last `message_delta`) is `Usage::billing_id`; absent when the call was not debited.
