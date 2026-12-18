# The bench: how OpenCode runs

Part of [the agents](the-agents.md). `lib/agents/opencode.mjs`, `lib/npm.mjs`.

The binary is fetched from npm, checked against the pinned integrity **before anything is written**, extracted and mounted read-only at `/opt/bench/opencode`.

```sh
cd <clone> && opencode run --standalone --format json --model bench/bench-model --auto --title <run> < instruction.md
```

`--standalone` gives the run a private server, so no background service is left in the container.

`OPENCODE_CONFIG_CONTENT` (`opencodeConfig`) is **given on stdin** and read into the variable by the script, so the run's token is on no command line. It holds:

* the provider `bench` (`@ai-sdk/openai-compatible`) at the meter's address with a dummy key;
* the model's limits (context from the configuration, output 8192), and the same model for the small calls;
* `agent.build.steps` 200, `autoupdate` off, `share` off;
* the permission below, and `question: deny`: nobody can answer, so adam's fixed reply has no counterpart here.

| `*` | `webfetch` | `websearch` | `external_directory` |
|---|---|---|---|
| allow | deny | deny | deny |

Also set: `OPENCODE_DISABLE_MODELS_FETCH=true` and `OPENCODE_DISABLE_AUTOUPDATE=1`.

Its `HOME` is on the shared output directory. So the export (`opencode session export --standalone <session>`) can run in a second container after a run killed at the time limit. The export is kept as raw JSON, the run's token taken out of every kept file.
