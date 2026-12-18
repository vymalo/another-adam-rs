# Where it sits (2)

| Item | What |
|---|---|
| `HttpEndpoint::new(&Settings, DynCredentials)` | the client of one endpoint: validates the base URL and the extra headers, builds the HTTP client (no redirect, default headers, a user agent, `connect_timeout`), no network call. `Settings { base_url, path, endpoint_prefix, user_agent, timeout, extra_headers }` |
| `HttpEndpoint::post(Post)` | one call: asks the provider for headers, sends the **exact bytes** of `Post::body`, retries once after a `401` the provider asks to retry (`ModelCredentials::rejected`), and maps a status of 400 or above: a `402` the provider parks is `Refused { over_limit }`, the slug `model_locked` is `ModelLocked`, a park is `Refused` (status, slug and wait only, never a body or a header), anything else is `from_http`. `Post { body, streaming, model, run, prompt_statement, headers }` |
| `HttpEndpoint::post_tier(Post)` | `post` for a call on a cheaper service tier (ADR 0098 D7): an answer of no capacity (`503`, or `429` whose body says `capacity`, `errors::no_capacity`; never one with a gateway problem type) is `ModelError::NoCapacity`, class `Transient`; every other status maps as in `post` |
