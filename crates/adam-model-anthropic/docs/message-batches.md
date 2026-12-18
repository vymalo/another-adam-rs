# Message Batches

A stream is read by its events (`message_start`, `content_block_start`, `content_block_delta` with
`text_delta`, `thinking_delta`, `signature_delta` and `input_json_delta`, `content_block_stop`,
`message_delta`, `message_stop`, `ping`, `error`); `message_stop` ends it and what the blocks add up
to is read by the function that reads a complete body, so a stream and a complete answer are the
same. A stream that ends without `message_stop` is a transient error.

## Message Batches

After `with_message_batches()`, `ModelClient::serves` adds `Mechanism::Batch` (urgency `Bulk`): window 24 h,
at most 100,000 requests or 256 MB, the Anthropic wire only, retention `Days(29)`, **no lookup by key**
(the API cannot list batches by `custom_id`, so `find` answers `None` and a submit made twice makes two
batches), and `jobs()` returns the client as a `ModelJobs` (ADR 0098,
slice D5). A call is **one request in one batch**; nothing waits here, and dropping a future never cancels.
