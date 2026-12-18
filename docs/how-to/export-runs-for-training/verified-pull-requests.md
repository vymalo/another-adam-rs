# Export runs for training: verified pull requests

Part of [export runs for training](../export-runs-for-training.md).

A coder run that opens a pull request records which one, and whether the checks passed on exactly its head:

```json
"outcome":{"status":"done","artifacts":[...],
  "pull_requests":[{"number":42,"repository":"5f0c...","verified":true}],
  "checks":{"passed":true,"reports":3,"failed":2}}
```

`verified` is `false` when a person accepted red checks, when the failure was the base branch's, and for a run from before the field. `checks` counts the run's verdicts and says whether the last passed. `repository` is a pseudonym. The records of one repository share it, so you can keep a repository out of a split without its name leaving the store. Any agent can fill these fields from the artifacts `pull_request` and `checks` (the crate README, *The outcome contract*).

```sh
EXPORT_PSEUDONYM_KEY=... ADAM_PROFILE=coder adam-agent export --verified-only --require lang=rust --out verified.jsonl
```

**Several stores into one dataset.** A source is the store behind a runtime (PostgreSQL, MongoDB, SQLite, memory). A sink is JSON Lines to a file or standard output. A Rust program can give the library's `Exporter` several labelled sources and get one dataset. Each record names its `source`, and ids link across stores because the key is the export's. A new source or sink is an adapter that passes the suites of [`adam-export-testkit`](../../../crates/adam-export-testkit/README.md).