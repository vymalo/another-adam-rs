# adam-model: refusals

ADR 0067 decision 3. A client that gets status 400 or above builds a `Refusal` and asks its provider `parks(&refusal)`. `Park::No` keeps the error the call always had. Any other answer is `Refused { .., park }`. Nothing here parks a run.

`model_locked` on a status other than 402 is `ModelLocked`. A `402` is `Refused` with `over_limit` whatever the problem document said. The run tries another model once, then parks until woken.

A gateway's `own_key_refused` (403) and `own_key_cap_reached` (429), the refusals of a call to a person's own model, are `OwnKey` whatever the provider would park: final, never parked or retried, and a run on a person's own model never falls back to a platform model on any answer (ADR 0137). `model_not_found`, `provider_limited`, `502` and `503` keep the readings they had. The person reads the gateway's own sentence, taken from the JSON body, the stream's error item or the signed-wire item.

`InjectedRun` reads the slug from the `Error-Code` header, a signed-wire item's `details.error_code`, a problem body's `type`, or a JSON body's `error.code`.

| Answer | Park |
|---|---|
| `unauthenticated`, `run_not_bound`, `lease_expired`, `missing_identity`, `signature_refused` | `OnTimer(FIRST_PARK)` |
| any `402` | `UntilWoken` |
| `prompt_expired` | `UntilWoken` (the person's next signed message) |
| `prompt_signature_invalid`, `prompt_signature_required` | `No` |
| `rate_limited`, `unavailable`, `project_too_many_in_flight`, `project_unavailable`, `budget_unavailable` | `OnTimer` of `Retry-After`, within `FIRST_PARK ..= MAX_PARK` |
| no slug on a `401` or `403` | `OnTimer(FIRST_PARK)` (*unverified*) |
| anything else | `No` |

## The person's signature

adam signs no model call (owner, 2026-12-03). `PromptStatement { user, binding }` holds the person's COSE envelope and base64url CBOR preimage. `Debug` hides both. `InjectedRun` sends them unchanged on every call as `Prompt-User-Signature` (at most 1,024 characters) and `Prompt-Binding` (at most 1,368), beside `X-Run-Id`. A newer message's pair replaces them. In a project whose owner pays, `with_pledge` adds the owner's signed statement, sent as `Project-Pledge` (at most 1,024 characters) with its pair and never with another; `with_prompt` puts all of them on a call. The gateway verifies. This crate checks shape and size only.
