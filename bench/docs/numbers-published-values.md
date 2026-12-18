# The bench: where the published values come from

Part of [the three numbers](../NUMBERS.md).

The other two figures are computable today. Neither is published, because the numbers must come from a run: the owner chose the end-of-month bench rerun. A figure is published by running the command on that ledger and writing the value here with the runs and the date.

| Figure | Value | Run(s) | Date |
|---|---|---|---|
| Calls per task, and the ratio | _to be filled from the rerun's ledger_ | | |
| Cache share of the fixed prompt | _to be filled from the rerun's ledger_ | | |

A value must name its runs. The command's table is per agent over every finished run of the ledger it was given. Another ledger gives another number, and neither is wrong.

## Where the ledgers are

They are **not in this repository** and never will be (they hold a run's costs and its prompts' fingerprints). They live in `$BENCH_HOME` on the machine that ran the bench, one `$BENCH_HOME` per series, as `ledger.jsonl` and `reviews.jsonl` (refused inside a work tree). To fill the table:

1. copy those two files, or run `bench numbers --ledger <path>` there, for the series wanted;
2. name the series from its plan of record, which holds the pins and the spend;
3. a recomputed figure comes from step 1. The blind second reading of the 95 runs is prose over the same runs, not a ledger.
