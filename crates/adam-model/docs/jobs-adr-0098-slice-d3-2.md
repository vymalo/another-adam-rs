# Jobs (ADR 0098, slice D3) (2)

| Item | What |
|---|---|
| `ModelClient::jobs() -> Option<&dyn ModelJobs>` | provided, `None` by default (no implementer breaks); `Arc<T>` forwards it, and so must every wrapper (as `serves`). A client whose `serves` lists a mechanism other than the stream should return `Some` |
| `ModelJobs::submit(&JobKey, ModelRequest) -> JobId` | hand the request to the provider and return its id as soon as it is accepted; the key is derived from the call (`JobKey::for_call(run, turn)`), so a provider that honours it makes no second job |
| `ModelJobs::find(&JobKey, &JobScope) -> Option<JobId>` | provided, `None`: the job a submit under that key made, for a provider that can look it up (`MechanismSupport::lookup_by_key`) |
| `ModelJobs::poll(&JobId, &JobScope) -> JobPoll` | **one** look: `Pending { poll_after }`, `Done(ModelResponse)` (the answer a synchronous call returns), `Cancelled`, or `Expired` (the provider's window passed before it ran the request: not a failure, the caller submits again one level more immediate) (closed on purpose: no `_` arm; **`Expired` is new in D4: a `match` over `JobPoll` must handle it**). A job that ended in failure is `Err`, classed as the same failure of a call; an unknown id is `ModelError::NotFound` (class `NotFound`) |
