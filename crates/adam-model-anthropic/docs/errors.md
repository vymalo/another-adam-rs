# Errors

An id is checked (letters, digits, `_`, `-`, at most 128) before a request is made, and an id that fails is
`NotFound`, as is a `404`. Every request goes through the shared signed path, so a credential provider sees
the submit, each poll, the results read and the cancel with their methods and URLs. The usage is what the
result reports: cached tokens are recorded when there are some and **never required** (cache hits in a batch
are best-effort), and the 50% discount is not written into it. A batch is slow, so the 1-hour cache
(`with_prompt_cache(Some(CacheTtl::OneHour))`) gives better hits than the default five minutes.

## Errors

Statuses are mapped by `adam-model-http` (`529`, `500`, `504` transient; `429` rate limited with
`Retry-After`; `401` and `403` authentication; the rest of `4xx` invalid). A `400` whose message says
the prompt is too long is `ModelError::ContextLength` (*unverified* wording: see below). An `error`
event, or a `200` whose body is an error, is classed from its `type`: `overloaded_error`, `api_error`,
`timeout_error` transient; `rate_limit_error`; `authentication_error` and `permission_error`
authentication; `invalid_request_error`, `not_found_error`, `request_too_large`, `billing_error`
invalid. No retries are made here.
