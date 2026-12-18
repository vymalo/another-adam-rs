# adam-model-http: errors and SSE

## Status table (`errors::from_http`)

| Status | Error |
|---|---|
| `401`, `403` | `Auth` |
| `429` | `ModelBusy`, waiting `Retry-After` (seconds or HTTP date), else `RateLimit-Reset`, else the `reset=` of `RateLimit`. No header: `retry_after: None` |
| `408`, `5xx` | `Transient` |
| context-length `400`, `413`, `422` | `ContextLength` |
| other `4xx` | `InvalidRequest` |

An error object inside a `200` or a stream is the model's, never a gateway refusal, never a park. An answer saying the tool-call arguments are not valid JSON (llama.cpp's message, or code `model_output_invalid`) is `OutputInvalid`, class `Rejected`: the run does not resend. Upstream text in an error is cut to 160 characters (`errors::MAX_DETAIL`). A run records at most 300 characters of an error (`MAX_ERROR_CHARS`), and keeps an agent's own failure up to 32,768 (`MAX_VERDICT_CHARS`).

`refusal_code` reads the slug in this order. First the `Error-Code` header. Then the `details.error_code` of a signed-wire answer's error item. Then the last segment of an RFC 9457 `type`. Last, `error.code` or `error.details.error_code` of a JSON body.

Bodies and streams: [SSE](sse.md).
