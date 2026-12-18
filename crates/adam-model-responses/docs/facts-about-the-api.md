# Facts about the API

`.with_mixed_batches(MixOptions::new(window, max_lines))` (**off by default**, with `.with_batch`) puts the `Bulk` calls of
several runs in one upload with a manifest; each run keeps its own job id `batch:<id>#<base64url key>`. A call with no
run, or no pair, takes the one-run path (never dropped). One run's `cancel` abandons its
line; the batch is cancelled only when every line is. The gateway's contract:
[Mixed batches](../../../docs/reference/mixed-batches.md); the rules and tests: [agent page](../../../.agents/docs/reference/mixed-batches.md).

## Facts about the API
