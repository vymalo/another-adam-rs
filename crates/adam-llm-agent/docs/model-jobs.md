# adam-llm-agent: a run parked on a job

ADR 0098, slice D3. When `adam_model::resolve` picks a mechanism other than the stream and the client has `jobs()`, the turn's call is a **job** the run parks on.

![submit, park, wake, poll](job.svg)

Builder: `urgency(Urgency)`, `urgency_policy` (ceiling, fallback, retention) and `job_poll(Duration)` (least wait between polls, 60 s).

| Step | Journal and state |
|---|---|
| submit | in step `model:<turn>`: `find(key)` if the client can, else `submit(key, ..)`. Key: `<run>/model:<turn>`. The step records `{"job": {key, id, scope, mechanism, seen}}`, a pending call |
| park | `Conversation::model_job` at `/model_job` (`turn`, `key`, `id`, `scope`, `polls`, `parked_since`, `wake_at`). It sleeps until the journaled clock plus the poll interval, or the provider's hint if longer |
| wake | the same step **polls once**. Pending parks again. Done is the answer. Failure is the call's failure. `Cancelled` fails the run |

Expiry, the wait cap and cancel: [escalation](job-escalation.md).

A crash after the provider accepts a job but before the step is journaled replays the submit with the same key. A provider that finds jobs by key, or honours the key, makes no second job. One that does neither may keep **one duplicate**: a warning is logged. It costs money, not correctness.

A stale answer is dropped, as any answer is when a message arrived that it did not read. A **tier** (`Mechanism::Tier`) is not a job: one ordinary call carries `Deferred`. Tests: `tests/model_job.rs`.
