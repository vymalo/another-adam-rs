# adam-model-anthropic: errors

`adam-model-http` maps statuses: `529`, `500`, `504` transient, `429` rate limited with `Retry-After`, `401` and `403` authentication, other `4xx` invalid. A `400` saying the prompt is too long is `ContextLength`. An `error` event, or a `200` with an error body, is classed by `type`:

- `overloaded_error`, `api_error`, `timeout_error`: transient.
- `rate_limit_error`: rate limited.
- `authentication_error`, `permission_error`: authentication.
- `invalid_request_error`, `not_found_error`, `request_too_large`, `billing_error`: invalid.

No retries here.
