# Model testkit: the job port (ADR 0098, D3)

`model_jobs_conformance!(make)` generates one `#[tokio::test]` per case for an `adam_model::ModelJobs` adapter. `make`
is a path to `fn() -> impl JobsFixture`:

- `client() -> DynModel`: async; its `jobs()` must be `Some`, over a provider mock.
- `model()`.
- `finish(&JobId, text)`: make the provider end a job, which only its side can do.
- provided: `urgency()` (what the cases submit at: `Deferred`, `Bulk` for a batch) and `unknown_id()` (an id of the
  provider's shape it never issued, `resp_nobody`).

| Case | Pins down |
|---|---|
| `a_submit_returns_before_the_job_ends` | a submit returns the provider's id without waiting |
| `a_job_is_pending_then_done_with_the_answer` | `Pending`, then `Done` with the text |
| `an_unknown_job_is_not_found` | a poll and a cancel of an unknown id are `NotFound` |
| `a_cancelled_job_polls_as_cancelled` | cancel, then poll, is `Cancelled` |
| `cancel_is_idempotent` | a second cancel is `Ok` |
| `a_job_is_found_by_its_key_when_the_client_says_it_can` | `find` returns the job when `serves` says `lookup_by_key`, else nothing |

`MockJobs` of `adam-model` passes it (`tests/mock_jobs.rs`, with and without lookup by key), and so does the Responses
client (`adam-model-responses/tests/jobs_conformance.rs`). The cases are also functions in `job_cases`.
