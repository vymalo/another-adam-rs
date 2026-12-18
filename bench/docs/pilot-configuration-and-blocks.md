# The bench: one configuration, one ledger, and blocks

Part of [the runner, the pilot and the run](the-runner-pilot-and-run.md).

## One configuration, one ledger

`lib/budget.mjs` (`configFingerprint`): every run of a ledger carries the fingerprint of its configuration. It covers the model id, prices, arms, limits, context window, pins, the two lock files, `tasks.seed` and `tasks.selfRepo`. `pilot`, `confirm`, `run` and `regrade` refuse a ledger with runs of another configuration, name the fields that changed, and say to use a new `BENCH_HOME`.

Left out: `concurrency` (it changes wall time, not a run), the endpoint (the same model elsewhere), and the cap (checked at every `run`). Each field is an HMAC under `$BENCH_HOME/digest.key` (0600), so no file holds a hash of the model id that a guess could test.

## Blocks

`lib/plan.mjs`. A block is one task through all four cells (two agents, two arms). Tasks are shuffled with `tasks.seed`. The cells follow a cyclic Latin square: in each round of four blocks every cell stands at every position once.

A run id is `<task>.<agent>.<arm>`. A plain id is kept. Any other is sanitised, cut and given a short hash of the whole id, and `.agent.arm` is never cut. The longest is `RUN_ID_MAX` (128), which the ledger and the OpenCode driver accept. A container name (Docker's limit is 63) is a hash of the id and never refused.

A task's `source` is `public`, `own`, or `own-self` (an own task from `tasks.selfRepo`, adam-rs itself). The report keeps the three apart.
