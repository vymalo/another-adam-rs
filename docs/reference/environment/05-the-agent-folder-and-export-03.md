# The agent folder and export (3)

| Variable | Meaning | Default |
|---|---|---|
| `SI_MEMORY` | the deployment's ceiling on the self-improvement memory (ADR 0081 decision 11), `on` or `off`; anything else is exit 78. It only **narrows** a folder's `si_memory:` key: `off` here is off whatever the folder says, and a folder's `off` is off whatever this says (the key). Read by the worker roles of `adam-agent` and of `adam-coder` (the coder is the first client of the memory, ADR 0081); the coder's own `si_memory:` key is absent, so it is on | `on` |
| `SI_MEMORY_DIR` | the folder L1 keeps its problems in (ADR 0081 decision 2), one folder per process: `adam-agent` opens it with the folder adapter and offers `si_recall`/`si_record` to a run whose `si_memory:` key and `SI_MEMORY` both allow one. Details follow the table. | the state directory's `memory` folder |
| `SI_MEMORY_STORE` | where L1 lives (`adam-agent` alone): `folder`, the one of `SI_MEMORY_DIR`, or `database`, the PostgreSQL of `DATABASE_URL`. `database` is for an agent whose disk does not outlive it, or that several replicas serve: they share one L1. **Exit 78:** any other value, a `DATABASE_URL` that is not PostgreSQL, or `SI_MEMORY_DIR` beside `database`. File key `memory.si_store` | `folder` |
