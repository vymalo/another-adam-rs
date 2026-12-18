# The store, the server and the limits (5)

| Variable | Meaning | Default |
|---|---|---|
| `MAX_PARALLEL_TOOL_CALLS` | the most tool calls of one model turn that run at the same time, 1 to 32 (`1` is one at a time); anything else is exit 78. An agent file's `limits.max_parallel` may lower it for that agent, never raise it. **The chart renders `config.maxParallelToolCalls` in every role**, the control plane included: the control plane reads it too, leniently (a bad value is the default there), to hold a person's `start.config` on a helper to the bound the workers' session tools use (ADR 0054). Which calls may overlap is the tools' own declaration (ADR 0049). It also bounds how many commands of one `run_checks` call (`commands`) run at the same time, each still taking a seat of the process pool | `10` |
| `MAX_RUN_CONTINUATIONS` | the most times a `run.ending` hook may keep one run going, 0 to 20; anything else is exit 78. Past it the run ends and its `end:<turn>` step records `capped` (ADR 0050) | `3` |
| `ADAM_HOOKS_FILE` | the deployment's hook programs (ADR 0050, slices P2a and P2b): a JSON file with `programs`, each `{name, command, args?, env?, agents?, points?, deadlineMs?}`. Details follow the table. | unset: no program |
| `HOOKS_ALLOW_PROGRAMS` | `true` lets the process run hook programs at all; a file that names one without it is exit 78 | `false` |
