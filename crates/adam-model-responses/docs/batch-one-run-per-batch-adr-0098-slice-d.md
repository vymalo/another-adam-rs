# Batch, one run per batch (ADR 0098, slice D4)

`.with_batch(BatchOptions::default())` turns on OpenAI Batch: `ModelClient::serves` then lists `Batch` (window 24 h,
`/v1/responses` only, at most 50,000 requests and 200 MB, `Retention::Days(30)`, **no lookup by key**) and `jobs()` is
`Some`. A job port only: `complete` and `stream` of a `Bulk` call stay `Unsupported`. The job id is `batch:<batch id>`. A submit goes
by the request's `urgency` (`Bulk` a batch, `Deferred` background); one for a mechanism that is off is `Unsupported`.
