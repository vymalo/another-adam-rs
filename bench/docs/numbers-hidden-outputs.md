# The bench: hidden outputs, before and after

Part of [the three numbers](../NUMBERS.md).

ADR 0090 hides a successful command's output behind one line and keeps it for `read_output`. Its decision 5 keeps that only if measured. On the same tasks, before and after, compare calls per task, `read_output` calls, input tokens per task and the cache share. **If hidden outputs make the model call `read_output` more often than they save, the default goes back to `full` for that tool.**

It takes two ledgers of the same tasks and arm, from the coder pinned before slice T1 (every output shown) and after:

```sh
node bench/bin/bench.mjs numbers --ledger /path/to/after/ledger.jsonl --against /path/to/before/ledger.jsonl
```

`--against` is the baseline, `--ledger` the series measured. Per agent, only tasks **both** ledgers finished count, matched on the `task` of each run's `Planned` record. Tasks finished in one ledger only, finished runs with no task id, and an agent in one ledger only are listed under the tables. Each agent gets one table (before, after, change) and a line naming decision 5's case:

| `read_output` calls / task | Input tokens / task | Case |
|---|---|---|
| up | down | **weigh**: the owner's call |
| up | same or up | **against `on_error`**: back to `full` |
| same or down | down | **for `on_error`** |
| same or down | same or up | **no saving** |

"Up" is any increase: there is no threshold. The command is read-only.

How the figures are computed, and what the ledger cannot say: [limits](numbers-hidden-outputs-limits.md).
