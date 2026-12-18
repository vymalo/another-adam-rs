# `mock-openai` scenarios

Selected by the request header `X-Mock-Scenario: <name>` or `[mock:<name>]` anywhere in the body. Mappings:
`dev/wiremock/mock-openai/`.

| Scenario | Answer |
|---|---|
| (none) | a text answer; with `"stream": true` an SSE stream: role chunk, text chunks, finish chunk, a usage chunk (empty `choices`), `data: [DONE]` |
| `tool-call` | a call of the **first tool the request declares** with arguments `{}` (`finish_reason: tool_calls`), streamed or not. Once the history holds a `tool` message it answers in text, so an agent loop ends |
| `rate-limit` | `429` with `Retry-After: 2` |
| `server-error` | `500` |
| `unauthorized` | `401` `invalid_api_key` |
| `context-length` | `400` `context_length_exceeded` |

These apply to every model except `mock-coder` and `mock-assistant`, which follow their scripts. The error scenarios apply
to streaming and non-streaming requests and persist as long as the header or keyword is sent.
