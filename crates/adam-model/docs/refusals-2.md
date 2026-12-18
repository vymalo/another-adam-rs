# Refusals (2)

ADR 0067
decision 3. A client that gets an answer of status 400 or above builds a `Refusal` and asks its provider
`parks(&refusal)`. `Park::No` keeps the error the call always had (`StaticBearer`, the device grant and
`RenewingCredentials` answer it, so a wrong key fails as before); any other answer is `Refused { .., park }`.
The slug `model_locked` on a status other than `402` is `ModelLocked` for every provider. A `402` is `Refused`
with the slug `over_limit` whatever the gateway's problem document called it, so the person reads one event: the run
tries another model once and parks until it is woken when none is left (ADR 0067 decision 3, amended
2026-11-25). Nothing parks a run in this crate: the LLM agent's park is its own slice.

`InjectedRun` answers by the slug, whatever the status, and a `402` says the person's usage limit is
reached whatever the slug. The slug is the `Error-Code` header (the stream form of a gateway's refusal), or the
`details.error_code` of the error item of a signed-wire answer, or else the `type` of an `application/problem+json`
body, or the `error.code` (OpenAI's shape) or `error.details.error_code` (Anthropic's shape) of a JSON body
(`adam_model_http::errors::refusal_code`):
