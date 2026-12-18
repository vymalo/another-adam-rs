# Files and commands

Part of [configuration](configuration.md).

The file is `$BENCH_CONFIG` (default `~/.config/adam-bench/config.json`); results are in `$BENCH_HOME` (default `~/.local/share/adam-bench`, also refused inside a work tree, as are `--ledger`, `--against` and `--out`). The schema is `SCHEMA` in `bench/lib/config.mjs`.

```sh
BENCH_MODEL_API_KEY=... node bench/bin/bench.mjs config    # what may be shown of the configuration
node bench/bin/bench.mjs report                            # report.md from the ledger
node bench/bin/bench.mjs numbers                           # the figures per agent, from the ledger (NUMBERS.md)
node bench/bin/bench.mjs numbers --ledger after.jsonl --against before.jsonl
                                                           # ADR 0090: both ledgers and the change, on the tasks both finished
```
