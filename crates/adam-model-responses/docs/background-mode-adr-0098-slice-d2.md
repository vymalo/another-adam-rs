# Background mode (ADR 0098, slice D2)

A stream is read by its events (`response.output_item.added`/`done`, `response.output_text.delta`,
`response.refusal.delta`, `response.function_call_arguments.delta`/`done`,
`response.reasoning_summary_text.delta`); the terminal object of `response.completed` or
`response.incomplete` is the truth and what `Finished` holds, so a stream and a complete answer are
the same response. A tool call is announced (`ToolCallComplete`) once its arguments parse as an
object. `response.failed` and `error` end the stream with an error classed from the `code`
(`context_length_exceeded`, `rate_limit*`, `invalid_*` are the request's; the rest transient).
A stream that ends with no terminal event is transient.

## Background mode (ADR 0098, slice D2)
