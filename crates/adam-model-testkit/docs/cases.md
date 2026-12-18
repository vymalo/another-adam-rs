# Model testkit: wire cases

| Case | Pins down |
|---|---|
| `a_text_answer` | the text, `FinishReason::Stop`, input and output tokens; one call, no retry |
| `a_streamed_text_answer_equals_the_complete_one` | the stream's pieces joined are the text; `Finished` is the complete response |
| `a_tool_call_survives_a_round_trip` | id, name, arguments, `FinishReason::ToolCalls`; the second request carries the question, the call and its result |
| `a_streamed_tool_call_equals_the_complete_one` | a call whose arguments stream equals the complete one |
| `usage_says_the_cached_tokens` | `cached_input_tokens` is part of `input_tokens`, complete and streamed |
| `a_refusal_is_its_text_and_a_content_filter_finish`, `a_streamed_refusal_...` | a refusal is the model's words with `FinishReason::ContentFilter`, not an error |
| `each_failing_status_has_its_class` | `429` with `Retry-After` rate limited, `500` and `503` transient and retryable, `401` unauthenticated, `400` invalid; complete and streamed; the client never retries |
| `a_file_is_sent_by_id_or_refused_with_a_class` | a file by id (`ContentPart::File`) is sent with its id, or refused whole as `Invalid`: no retry, no call, no id in the error. Never dropped |
| `the_same_input_is_the_same_bytes` | a request built twice is the same bytes (the cache prefix rule, ADR 0044) |

Still to come with the wires that need them: parallel calls, a reasoning round trip, an image in, the signature header
(ADR 0097 decision 1).
