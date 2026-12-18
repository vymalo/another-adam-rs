# The job port (ADR 0098, slice D3) (2)

`model_jobs_conformance!(make)` generates one `#[tokio::test]` per case for an adapter of `adam_model::ModelJobs`. `make` is a
path to a `fn() -> impl JobsFixture`: `client() -> DynModel` (async; its `jobs()` must be `Some`, over a mock of the
provider), `model()`, `finish(&JobId, text)` (make the provider end a job, which only its side can do), and, provided, `urgency()` (the urgency the cases submit at: `Deferred`, `Bulk` for a batch) and `unknown_id()` (an id of the provider's shape it never issued: `resp_nobody`).

| Case | What it pins down |
|---|---|
| `a_submit_returns_before_the_job_ends` | a submit returns the provider's id without waiting for the answer |
| `a_job_is_pending_then_done_with_the_answer` | a poll is `Pending`, then `Done` with the text the provider ended it with |
| `an_unknown_job_is_not_found` | a poll and a cancel of an unknown id are class `NotFound` |
| `a_cancelled_job_polls_as_cancelled` | cancel, then poll, is `Cancelled` |
| `cancel_is_idempotent` | a second cancel is `Ok` |
| `a_job_is_found_by_its_key_when_the_client_says_it_can` | `find` returns the submitted job when `serves` says `lookup_by_key`, and nothing otherwise or for another key |
