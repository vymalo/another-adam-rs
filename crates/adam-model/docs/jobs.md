# adam-model: jobs

ADR 0098, slice D3. A call that may take minutes to a day is a **job** a run parks on, not a future held open. Nothing here waits, and dropping a future never cancels a job: the caller owns the wait (the agent loop's journaled park, [`adam-llm-agent`](../../adam-llm-agent/README.md)).

| Item | What |
|---|---|
| `ModelClient::jobs() -> Option<&dyn ModelJobs>` | `None` by default. `Arc<T>` and every wrapper must forward it. A client whose `serves` lists a non-stream mechanism should return `Some` |
| `submit(&JobKey, ModelRequest) -> JobId` | returns the id once accepted. `JobKey::for_call(run, turn)` lets a provider that honours it make no second job |
| `find(&JobKey, &JobScope) -> Option<JobId>` | default `None`. For providers that look a job up by key (`MechanismSupport::lookup_by_key`) |
| `poll(&JobId, &JobScope) -> JobPoll` | **one** look. `Pending { poll_after }`, `Done(ModelResponse)`, `Cancelled`, or `Expired` (the window passed unrun: the caller submits again one level more immediate). The enum is closed. A failed job is `Err`. An unknown id is `NotFound` |
| `cancel(&JobId, &JobScope)` | idempotent. An unknown id is `NotFound` |
| `JobScope { model, run }` | sent with each poll and cancel, signed like a call, so the run cannot be left out |

Doubles and new error variants: [job extras](job-extras.md).
