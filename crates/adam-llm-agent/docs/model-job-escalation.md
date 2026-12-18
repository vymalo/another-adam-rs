# When a job expires, runs long or is cancelled

Continues [a run parked on a provider's job](model-job.md).

| Step | What happens |
|---|---|
| expired | `JobPoll::Expired` is not a request failure. The call is made again one level more immediate (`Urgency::more_immediate`), under key `<old key>/up:<level>`; `polls` restarts. Warning target `adam_llm_agent::model_job`. With no level left it fails as transient. An expired job is never cancelled |
| too long | `UrgencyPolicy::job_max_wait` (else the mechanism's window) caps the wait, measured from the journaled `parked_since`. A wake past the cap cancels the job (best effort) and escalates as above |
| cancel | `Agent::on_cancelled` cancels the job in `model_job`, best effort, once per cancel commit |

A crash between the provider accepting a job and the journal replays the submit with the same key. A provider that finds jobs by key makes none; one that honours an idempotency key answers the same id; one that does neither may keep one duplicate job (warning logged; it costs, never breaks the run). A job's answer is dropped as stale, like any answer, if a message arrived that it did not read. Tests: `tests/model_job.rs`.

A tier (`Mechanism::Tier`: flex or spot, D7) is not a job: the turn makes one ordinary `complete` or `stream` call whose request carries the resolved urgency (`Deferred`). The client retries
