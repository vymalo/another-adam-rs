# adam-model-responses: mixed batches

ADR 0098, slice D11. `.with_mixed_batches(MixOptions::new(window, max_lines))` (**off by default**, with `.with_batch`) puts the `Bulk` calls of several runs in one upload with a manifest. Each run keeps its own job id `batch:<id>#<base64url key>`.

- A call with no run, or no signature pair, takes the one-run path. It is never dropped.
- One run's `cancel` abandons its line. The batch is cancelled only when every line is.

The gateway's contract: [Mixed batches](../../../docs/reference/mixed-batches.md). The rules and tests: [agent page](../../../.agents/docs/reference/mixed-batches.md).
