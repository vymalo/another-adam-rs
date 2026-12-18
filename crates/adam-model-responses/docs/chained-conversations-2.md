# Chained conversations (2)

The binding of a turn is **model alias, wire and endpoint**. The endpoint id is `responses:` and a
fingerprint of the base URL (the chat wire's is `openai:`), so one URL on two wires is two bindings.
The items of a turn are kept in `ProviderTurn::items` (stamped by the client), the call's own item
id in `ToolCall::opaque` as `item_id`, and they go back only to the same binding; on any other the
request is rendered from the neutral fields, so a switch loses the reasoning and nothing else.

What comes back: the text of the `output_text` parts, a `refusal` part as text with
`FinishReason::ContentFilter`, `function_call` items as calls (arguments that are not JSON become
`ToolCall::invalid_arguments`, as on the chat wire), `reasoning` summaries as
`ModelResponse::reasoning` (not in the history). `status: incomplete` is `Length`
(`max_output_tokens`), `ContentFilter` (`content_filter`) or `Other(reason)`. Usage is
`input_tokens`, `output_tokens`, `input_tokens_details.cached_tokens` and `cache_write_tokens`,
`output_tokens_details.reasoning_tokens`.
