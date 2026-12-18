# OpenAI Batch: what was verified

For the crate: [`adam-model-responses`](../../../crates/adam-model-responses/docs/batch-one-run-per-batch-adr-0098-slice-d.md#batch-one-run-per-batch-adr-0098-slice-d4). This page holds the
evidence behind the batch rows of its README, moved here from it so the README stays under the word cap. Third-party
facts are marked *verified* (date and source) or *unverified* (rule 8).

*Verified 2026-12-03* against the [batch guide](https://developers.openai.com/api/docs/guides/batch), the
[batches](https://developers.openai.com/api/reference/resources/batches) and
[files](https://developers.openai.com/api/reference/resources/files) references: the eight statuses of the README's table; the line and
output line shapes, `custom_id` unique, output in no promised order; an unrun request at expiry is a line with
`response: null` and `error.code` `batch_expired`, completed ones stay in the output file; `24h` is the only window;
`metadata` 16 pairs, values to 512 characters; 50,000 requests and 200 MB; output and error files kept 30 days;
`multipart/form-data` with `purpose=batch`; `GET /files/{id}/content`; a cancel leaves the batch `cancelling` up to ten
minutes; `GET /batches` takes `after` and `limit`, with no documented metadata filter or order (so no `find`: a lost
answer to a submit may make one duplicate batch). *Unverified*: `/` and `:` in a `custom_id`; the codes of a `failed` batch; a `409` for cancelling an ended batch; a
gateway returning `metadata`; `store` and `include` in a batch line.
