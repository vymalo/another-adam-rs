# A busy model

A gateway whose slots are full answers HTTP `429` with a `Retry-After` (seconds or an HTTP date; else `RateLimit-Reset`).
`adam-model-http` maps it to `ModelError::ModelBusy { retry_after }`, class `RateLimited`. Not busy: `NoCapacity` (a `503`,
or a tier's `429` that speaks of capacity) and `Refused` (a refusal with a problem type). A person's own rate limit on the
same gateway looks the same, so every plain `429` is read as busy.

`LlmAgent` skips the step's generic retry. It waits **exactly** the `Retry-After` on a timer and repeats the call, as a
bounded job on the journaled clock:

- at most `ModelParking::busy_attempts` waits (default 5);
- at most `ModelParking::busy_cap` in all from the first busy answer (default 2 minutes); a wait that would pass it is not
  started;
- no `Retry-After`, or past a bound: the run fails with `the model is busy ...; try again in a moment`.

A cancel ends the wait at once, with no further request. While it waits the A2A task is `working`, its status message
reads `busy, you're in the queue`, and its metadata holds `adam.wait: "model_busy"` and `adam.retry_after_secs`, gone once
the model answers.
