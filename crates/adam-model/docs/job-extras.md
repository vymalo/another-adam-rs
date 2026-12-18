# adam-model: job doubles and errors

Doubles: `MockJobs` (`finish_text`, `fail`, `expire`, `hang_after_accept_once`, `idempotent_submit`, `found_by_key`, and the counts `submits`, `created`, `finds`, `polls`, `cancels`), `MockModel::with_jobs`, `serving_batches()`, `serving_tier()`. The adapter suite is `model_jobs_conformance!` in [`adam-model-testkit`](../../adam-model-testkit/README.md).

`ModelError` (`#[non_exhaustive]`) gains `NotFound` and `NoCapacity { retry_after }`. `NoCapacity` means a service tier (flex, spot) had no capacity: `Transient`, **never billed**, never carrying usage. `Downgrade` is **closed**, so a `match` without `_` must add `NoCapacity`. `UrgencyNote::log()` writes the `warn` line of target `adam_model::urgency`.
