# The agent folder and export (3)

| Variable | Meaning | Default |
|---|---|---|
| `SI_MEMORY` | the deployment's ceiling on the self-improvement memory (ADR 0081 decision 11), `on` or `off`; anything else is exit 78. It only **narrows** a folder's `si_memory:` key: `off` here is off whatever the folder says, and a folder's `off` is off whatever this says ([the key](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#the-self-improvement-memory-si_memory)). Read by the worker roles of `adam-agent` and of `adam-coder` (the coder is the first client of the memory, ADR 0081); the coder's own `si_memory:` key is absent, so it is on | `on` |
| `SI_MEMORY_DIR` | the folder L1 keeps its problems in (ADR 0081 decision 2), one folder per process: `adam-agent` opens it with the folder adapter and offers `si_recall`/`si_record` to a run whose `si_memory:` key and `SI_MEMORY` both allow one. Details follow the table. | the state directory's `memory` folder |
