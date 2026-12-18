# Facts the wire rests on (2)

*Verified 2026-12-03* from the batch processing page
(https://platform.claude.com/docs/en/build-with-claude/batch-processing) and the cancel reference
(https://platform.claude.com/docs/en/api/messages/batches/cancel): the endpoints above; `stream`, `speed`,
`fallbacks` and `max_tokens: 0` are not supported in a batch; `custom_id` is 1 to 64 of `[A-Za-z0-9_-]`;
`processing_status` is `in_progress`, `canceling` or `ended`; four result types, `result.error` in the
standard error shape; results in any order, matched by `custom_id`; 100,000 requests or 256 MB; expiry after
24 hours, most batches within 1 hour; request and response data kept for 29 days, results downloadable for
29 days; 50% off, stacking with prompt caching, cache hits best-effort (30 to 98 percent seen).
