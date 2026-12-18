# The person's signature

| Answer | Park |
|---|---|
| `unauthenticated`, `run_not_bound`, `lease_expired`, `missing_identity`, `signature_refused` | `OnTimer(FIRST_PARK)` |
| any `402` (`over_limit`, `model_locked`, or no problem document) | `UntilWoken` |
| `prompt_expired` | `UntilWoken`: the run waits for the person's next signed message |
| `prompt_signature_invalid`, `prompt_signature_required` | `No` |
| `rate_limited`, `unavailable` | `OnTimer` of `Retry-After`, clamped to `FIRST_PARK ..= MAX_PARK` |
| none (`ProblemType::Absent`), on a `401` or `403` | `OnTimer(FIRST_PARK)`, as `unauthenticated` (*unverified* that an edge's denial has no problem body) |
| `model_locked` on another status, another slug, a `type` that cannot be read (`ProblemType::Unreadable`), none on another status | `No` |

## The person's signature
