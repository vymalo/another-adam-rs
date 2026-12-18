# adam-model-anthropic: what comes back

- `text` blocks are text. `tool_use` blocks are calls (streamed input that is not JSON becomes `ToolCall::invalid_arguments`). `thinking` text is `ModelResponse::reasoning`, not in history.
- `stop_reason`: `end_turn` and `stop_sequence` are `Stop`; `tool_use` is `ToolCalls`; `max_tokens` and `model_context_window_exceeded` are `Length`; `refusal` is `ContentFilter`; `pause_turn` is `Other("pause_turn")`, not resumed here.
- Usage: the API's `input_tokens` counts only what no cache served or took. The client's `input_tokens` adds `cache_read_input_tokens` and `cache_creation_input_tokens` (`cached_input_tokens`, `cache_write_input_tokens`). A gateway's `usage.billing_id` is `Usage::billing_id`, absent when the call was not debited.

A stream is read by events: `message_start`, `content_block_start`, `content_block_delta` (`text_delta`, `thinking_delta`, `signature_delta`, `input_json_delta`), `content_block_stop`, `message_delta`, `message_stop`, `ping`, `error`. `message_stop` ends it, and the function that reads a whole body sums the blocks, so a stream and a complete answer agree. A stream ending without `message_stop` is transient.
