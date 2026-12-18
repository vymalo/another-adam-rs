# Task sources

Part of the [tasks](tasks.md) guide. Format: [the task format](tasks-format.md).

| Source | Where | What the repository holds |
|---|---|---|
| public: SWE-bench Pro V2 | `scaleapi/SWE-bench_Pro-os` cloned under `$BENCH_HOME/upstream` at **the commit you pin** (`tasks.upstreamCommit`; there is no default) | `bench/tasks/public.lock.json`: ids, checksums, image digests, the seed. **No task content, ever.** |
| own: mined from your clones | full local clones in `tasks.clones` | `bench/tasks/own/<id>/`: your `instruction.md`, `own.json` (commit ids, test command, toolchain pins), the lock `own.lock.json`. No hidden test content: it is read from the clone at build |

```json
"tasks": {
  "upstreamCommit": "0123456789abcdef0123456789abcdef01234567",
  "clones": { "demo": "/home/me/src/demo" },
  "workspaceImage": "registry.example.test/workspace@sha256:<64 hex digits>",
  "verifierNetworks": ["bench-verifier"]
}
```

Other fields:

* `upstreamUrl`: default the public repository; `https:`, `file:`, `ssh:` or an absolute path, never starting with `-`.
* `upstreamDir` (default `v2`).
* `selfRepo`: the agent's own repository, default `another-adam-rs`; `null` for no cap of its own.
* `seed` (default `1`) and `verifierNetworks` (see [the verifier network](grading-the-verifier-network.md)). The task commands read the same file as the rest, so it must be a whole configuration.
