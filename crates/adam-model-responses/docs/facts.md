# adam-model-responses: facts and tests

## Verified 2026-12-03 (background guide)

The `background` request and `completion_window` values; `2h` and `8h` omit `stream`; polling `GET /v1/responses/{id}`; `cancel`; resuming with `starting_after`. Background mode stores response data temporarily, even with `store: false` or Zero Data Retention. A response created without streaming cannot be streamed later.

## Unverified

- that `starting_after` returns events strictly after that number;
- that the discounted windows need the Standard tier, that `cancel` takes an empty body, and the status and `code`s of cancelled and failed responses;
- that a gateway passes `background`, these paths, `store`, `include`, or a `function_call_output` with images unchanged;
- that `include` is accepted for a model that does not reason.

Verified 2026-11-29 against OpenAI's reference, with sources on the ADR 0097 evidence page.

## Tests

`cargo test -p adam-model-responses` needs no network: background, conformance, jobs, batch, mixed, wire, chain, and unit tests.

`tests/wiremock_compose.rs` runs every scripted model against the compose `mock-openai`, as completion and as stream, which must agree. It does nothing unless `ADAM_TEST_MOCK_OPENAI_URL` is set (CI sets it). `tests/live.rs` makes one real round trip when `ADAM_TEST_OPENAI_BASE_URL` and `ADAM_TEST_OPENAI_API_KEY` are set. It has **not been run**, and the nightly skips it.

`aws-lc` (default) is the TLS provider. A host with its own uses `default-features = false` (`xtask check tls-provider`).
