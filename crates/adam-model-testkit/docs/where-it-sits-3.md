# Where it sits (3)

| Case | What it pins down |
|---|---|
| `a_text_answer` | the text, `FinishReason::Stop`, input and output tokens; one call, no retry |
| `a_streamed_text_answer_equals_the_complete_one` | the stream's pieces joined are the text; its `Finished` is the complete response (text, finish, usage) |
| `a_tool_call_survives_a_round_trip` | the call's id, name and arguments, `FinishReason::ToolCalls`; the second request carries the question, the call and its result |
| `a_streamed_tool_call_equals_the_complete_one` | a call whose arguments stream is the call a complete answer holds |
| `usage_says_the_cached_tokens` | `cached_input_tokens` is a part of `input_tokens`, complete and streamed |
| `a_refusal_is_its_text_and_a_content_filter_finish`, `a_streamed_refusal_...` | a refusal is the model's words with `FinishReason::ContentFilter`, not an error |
| `each_failing_status_has_its_class` | `429` (with `Retry-After`) rate limited, `500` and `503` transient and retryable, `401` unauthenticated, `400` invalid; by class, complete and streamed; the client never retries |
