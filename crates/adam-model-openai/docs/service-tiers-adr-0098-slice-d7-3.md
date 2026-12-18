# Service tiers (ADR 0098, slice D7) (3)

**No capacity** (`ModelError::NoCapacity`, class `Transient`) is told from an ordinary rate limit by the status and
the words of the body, and only on a tier call: a `503`, or a `429` whose body contains `capacity` (any case).
Neither provider documents the body of those answers (*unverified* 2026-12-03), so the `429` rule reads words, not a
field; a `429` with any other body stays `RateLimited`. An answer that carries a problem type of the gateway's own is
the gateway's refusal and is never read as no capacity.
