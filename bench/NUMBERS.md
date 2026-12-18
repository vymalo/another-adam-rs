# The three numbers the faster-coder epic rests on

The epic argues that the coder is slower than OpenCode on the same tasks, on three figures. Here is what each is and how to reproduce it from a ledger.

```sh
node bench/bin/bench.mjs numbers --ledger /path/to/ledger.jsonl
```

The command is read-only: no configuration, key or network. It folds the ledger's `call` and `state` records (`bench/lib/meter.mjs`) into one row per agent, then prints the basis of each figure. The code is `bench/lib/numbers.mjs`, the cases `bench/test/numbers.test.mjs`.

| Figure | Means | Computed from | State |
|---|---|---|---|
| **Calls per task** | model calls an agent spends on a task it finished, and the ratio between two agents | `call` records of phase `settled` of `Done` runs, all attempts, per agent | any ledger; a ratio needs both agents |
| **Cache share of the fixed prompt** | how much of the first prompt a run re-reads from the cache | `usage.cached / usage.input` over settled calls with the run's **first** prompt fingerprint | any ledger that records `usage` |
| **Checks step's share** | the share of the coder's work the check tool takes | **not derivable**: the ledger never records how long a tool ran | see below |

* [The figure the ledger cannot answer](docs/numbers-the-checks-figure.md)
* [Where the published values come from](docs/numbers-published-values.md)
* [Hidden outputs: before and after](docs/numbers-hidden-outputs.md), with `--against`

The speed claims live in the epic and in adam ADR 0048. A change to a figure is a change here first.
