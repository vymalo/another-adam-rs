# adam-model-responses: what comes back

- Text is the `output_text` parts. A `refusal` part is text with `FinishReason::ContentFilter`.
- `function_call` items are calls. Arguments that are not JSON become `ToolCall::invalid_arguments`.
- `reasoning` summaries are `ModelResponse::reasoning`, not in history.
- `status: incomplete` is `Length` (`max_output_tokens`), `ContentFilter` (`content_filter`) or `Other(reason)`.
- Usage: `input_tokens`, `output_tokens`, `input_tokens_details.cached_tokens`, `cache_write_tokens`, `output_tokens_details.reasoning_tokens`.

## Streams

A stream is read by events: `response.output_item.added` and `.done`, `response.output_text.delta`, `response.refusal.delta`, `response.function_call_arguments.delta` and `.done`, `response.reasoning_summary_text.delta`.

The terminal object of `response.completed` or `response.incomplete` is the truth and what `Finished` holds, so a stream and a complete answer are the same response. A tool call is announced (`ToolCallComplete`) once its arguments parse as an object. `response.failed` and `error` end the stream with an error classed from `code`: `context_length_exceeded`, `rate_limit*` and `invalid_*` belong to the request, the rest are transient. A stream with no terminal event is transient.
