# adam-model-http: the endpoint

`HttpEndpoint::new(&Settings, DynCredentials)` validates the base URL and extra headers and builds the client (no redirect, default headers, user agent, `connect_timeout`). It makes no network call. `Settings { base_url, path, endpoint_prefix, user_agent, timeout, extra_headers }`.

`post(Post)` is the main call:

- It sends the **exact bytes** of `Post::body`, with headers from the credentials provider.
- After a `401` the provider asks to retry (`ModelCredentials::rejected`), it retries once.
- It maps status 400 and up. A `402` the provider parks is `Refused { over_limit }`. `model_locked` is `ModelLocked`. A park is `Refused` with status, slug and wait only. Anything else is `from_http` ([errors](errors.md)).
- `Post { body, streaming, model, run, prompt_statement, headers }`.

`post_tier(Post)` is `post` on a cheaper service tier (ADR 0098 D7). No capacity is `ModelError::NoCapacity` (`Transient`): a `503`, or a `429` whose body says `capacity`, never one with a gateway problem type.

Also `url`, `endpoint`, `timeout`, `with_credentials`, `with_extra_roots`. Other calls on the same API: [other calls](calls.md).

## Endpoint ids

`endpoint_id(prefix, base)` is `{prefix}:` and 16 hex digits of the SHA-256 of the base URL. **Each wire passes its own prefix** (`openai` for chat completions, as journals hold it), so two wires on one URL never share a `ProviderTurn` binding. `endpoint_for_logs(url)` is scheme, host and port only.
