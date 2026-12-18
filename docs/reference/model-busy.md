# A busy model

What the engine does when a model gateway answers HTTP `429` because its slots for a model are full. This is
reference: each part states what a crate does and where its tests are.

## The error (`adam-model`)

`ModelError::ModelBusy { retry_after }` (HTTP `429` from a model gateway whose slots are full, with the wait it asked): class `RateLimited` (retryable, `retry_after()` is the wait), so a caller that knows nothing of it behaves as for a rate limit. A `429` is read as busy whatever it means, because a person's own rate limit on the same gateway cannot be told apart from a full model by status or headers (*unverified* 2026-12-14). A `429` that carries a gateway problem type stays a refusal (`Refused`), and one whose body speaks of capacity on a tier call stays `NoCapacity`. `adam-llm-agent` waits and asks again within bounds (below).

## The wait (`adam-llm-agent`)

A model call the gateway answered with HTTP `429` and a `Retry-After` (`ModelError::ModelBusy`) is **not** retried by the
step's backoff. The run keeps its conversation, sets `Conversation::model_wait` with `busy` (`BusyWait`: `attempt`,
`max_attempts`, `retry_after_secs`), the reason `busy, you're in the queue` (`BUSY_REASON`) and parks on a timer for
**exactly** the wait the gateway said (not the 30 s backoff of other parks), then makes the same call again. Bounds
(`ModelParking`, set with `LlmAgentBuilder::model_parking`): `busy_attempts` waits at most (default `DEFAULT_MODEL_BUSY_ATTEMPTS`
= 5) and `busy_cap` in all from the first busy answer on the journaled clock (default `DEFAULT_MODEL_BUSY_CAP` = 2 min);
a wait that would pass the cap is not started. A `429` with no wait, or one past a bound, fails the run with
`model call failed: the model is busy ...; try again in a moment`. A cancel ends the park as it ends any wait and
no request follows; an answered call clears `model_wait`. A2A shows the task `working` with the reason and the metadata
`adam.wait: "model_busy"` ([`adam-a2a-runtime`](../../crates/adam-a2a-runtime/docs/model-park.md#a-run-parked-on-the-model)). Tests:
`tests/model_busy.rs`.

## What an A2A client sees (`adam-a2a-runtime`)

A run parked on a busy model (`state.model_wait.busy`) shows its task as `working`, the reason `busy, you're in the queue` as the status message, and on that message the metadata `adam.wait: "model_busy"` and `adam.retry_after_secs` (the wait the gateway asked, in whole seconds; `WAIT_METADATA_KEY`, `WAIT_MODEL_BUSY`, `RETRY_AFTER_METADATA_KEY` of `adam-a2a`). The metadata is gone once the model answers, and a busy wait is a timer park like any other, so a message or a resume reaches it too

Tests: the unit test `a_busy_model_is_working_with_the_wait_in_the_status_metadata` of
`crates/adam-a2a-runtime/src/convert.rs`.
