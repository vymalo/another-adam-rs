# Jobs (ADR 0098, slice D3) (3)

| `MockJobs::expire(&JobId)`, `MockModel::serving_batches()`, `MockModel::serving_tier()` | test doubles: end a job as expired (a poll answers `Expired`); list `Mechanism::Batch` beside `Background` so a `Bulk` call has a level to fall to; list `Mechanism::Tier` (one ordinary call, no job: the request carries `Deferred`) |
| `ModelJobs::cancel(&JobId, &JobScope)` | idempotent; an unknown id is `NotFound` |
| `JobScope { model, run }` | what a poll or a cancel says to the endpoint beside the id: they are requests to the same gateway, bound to the same run and signed like a call, so the run cannot be left out (a deviation from the ADR's sketch, which gave the id alone) |
| `MockJobs`, `MockModel::with_jobs(Arc<MockJobs>)` | an in-memory provider: `finish_text`, `fail`, `hang_after_accept_once` (a submit the provider accepted and nobody heard of), `idempotent_submit`, `found_by_key`, and the counts `submits`, `created`, `finds`, `polls`, `cancels` |

Nothing in a job waits and dropping a future never cancels one: the caller owns the wait (the agent loop's journaled
park, [`adam-llm-agent`](../../adam-llm-agent/README.md)). `ModelError` gains `NotFound` (it is `#[non_exhaustive]`).
