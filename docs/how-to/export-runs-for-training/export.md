# Export runs for training: the command

Part of [export runs for training](../export-runs-for-training.md).

Run it with the environment its server uses. It starts no server or worker: it reads the store, writes and exits.
With SQLite, stop the server first.

```sh
EXPORT_PSEUDONYM_KEY=... ADAM_PROFILE=coder adam-agent export --require lang=rust --require dep=cratestack --out coder-runs.jsonl
```

| Flag | Default | What it does |
|---|---|---|
| `--agent NAME` | all the binary's | this agent's runs; repeat |
| `--status done\|failed\|all` | `done` | which runs to keep |
| `--require KIND=VALUE` | none | keep a run only with this facet; repeat to require several |
| `--since`, `--until` | none | last updated in this window (RFC 3339) |
| `--include-compacted` | off | keep runs with summarised history (kept anyway with `--samples turn`) |
| `--verified-only` | off | only runs whose every pull request had its head verified by the run's checks |
| `--include-reasoning` | off | keep the model's reasoning text |
| `--samples run\|turn` | `run` | one record per run, or per assistant turn |
| `--max-tokens N` | none | drop a record over `N` tokens (characters / 4), never cut it |
| `--out PATH` | standard output | a file readable by its owner only |

Exit 64: a wrong command line. Exit 78: an unknown `--agent` or an empty key. Counts go to standard error.

`EXPORT_PSEUDONYM_KEY` keys the pseudonymous ids: reuse it to link two exports (unset: a random key; see
[environment](../../reference/environment.md)). Every field: the [crate README](../../../crates/adam-export/README.md).
