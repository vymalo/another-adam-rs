# The error (`adam-model`)

`ModelError::ModelBusy { retry_after }` is class `RateLimited` (retryable, `retry_after()` is the wait). A `429` is read as
busy whatever it means, because a person's own rate limit on the same gateway looks identical (*unverified* 2026-12-14). A
`429` with a gateway problem type stays `Refused`; one whose body speaks of capacity on a tier call stays `NoCapacity`.
