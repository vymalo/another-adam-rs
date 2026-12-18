# See also

[`adam-model`](../../adam-model/README.md),
[`adam-llm-agent`](../../adam-llm-agent/README.md).

## The gateway's billing id

`usage.billing_id` (a string, in a completion or in the last chunk of a stream, `stream_options.include_usage`) is `Usage::billing_id`,
at most 128 bytes (`MAX_BILLING_ID_BYTES`; an empty or longer one is not kept). The Responses and Messages wires read it the same way (in
`response.usage` of the final event, in the last `message_delta`), and a sum of calls (`saturating_add`, the task's totals) has none. It is absent when the call was not debited, and a value that is not a string is ignored, not an error. Test: `src/wire.rs`
`the_gateways_billing_id_is_kept_when_present_and_absent_otherwise`.

## Batch (ADR 0098, slice D12)
