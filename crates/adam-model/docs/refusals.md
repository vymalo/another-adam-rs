# adam-model: refusals

ADR 0067 decision 3. A client that gets status 400 or above builds a `Refusal` and asks its provider `parks(&refusal)`. `Park::No` keeps the error the call always had. Any other answer is `Refused { .., park }`. Nothing here parks a run.

`model_locked` on a status other than 402 is `ModelLocked`. A `402` is `Refused` with `over_limit` whatever the problem document said. The run tries another model once, then parks until woken.

`InjectedRun` reads the slug from the `Error-Code` header, a signed-wire item's `details.error_code`, a problem body's `type`, or a JSON body's `error.code`.

| Answer | Park |
|---|---|
| `unauthenticated`, `run_not_bound`, `lease_expired`, `missing_identity`, `signature_refused` | `OnTimer(FIRST_PARK)` |
| any `402` | `UntilWoken` |
| `prompt_expired` | `UntilWoken` (the person's next signed message) |
| `prompt_signature_invalid`, `prompt_signature_required` | `No` |
| `rate_limited`, `unavailable` | `OnTimer` of `Retry-After`, within `FIRST_PARK ..= MAX_PARK` |
| no slug on a `401` or `403` | `OnTimer(FIRST_PARK)` (*unverified*) |
| anything else | `No` |

## The person's signature

adam signs no model call (owner, 2026-12-03). `PromptStatement { user, binding }` holds the person's COSE envelope and base64url CBOR preimage. `Debug` hides both. `InjectedRun` sends them unchanged on every call as `Prompt-User-Signature` (at most 1,024 characters) and `Prompt-Binding` (at most 1,368), beside `X-Run-Id`. A newer message's pair replaces them. The gateway verifies. This crate checks shape and size only.
