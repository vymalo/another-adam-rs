# The wait (`adam-llm-agent`)

The step's backoff does not retry it. The run keeps its conversation and sets `Conversation::model_wait` with `busy` (`BusyWait`: `attempt`, `max_attempts`, `retry_after_secs`) and the reason `busy, you're in the queue` (`BUSY_REASON`). It parks on a timer for **exactly** the wait asked (not the 30 s backoff). Then repeats the call.

Bounds (`ModelParking`, `LlmAgentBuilder::model_parking`):

- `busy_attempts` waits at most (`DEFAULT_MODEL_BUSY_ATTEMPTS` = 5);
- `busy_cap` in all, on the journaled clock (`DEFAULT_MODEL_BUSY_CAP` = 2 min); a wait past it is not started.

A `429` with no wait, or past a bound, fails the run with `model call failed: the model is busy ...; try again in a
moment`. A cancel ends the park and no request follows; an answered call clears `model_wait`. Tests: `tests/model_busy.rs`.
