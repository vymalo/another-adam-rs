# The agent folder and export (8)

**`SI_MEMORY_DIR`** **Unset: L1 is on anyway**, in a `memory` folder of the state directory, the first that is set of `$STATE_DIRECTORY` (systemd; its first entry), `$XDG_STATE_HOME/adam`, then `.adam` under `ADAM_AGENT_DIR` (the coder, which can run the files embedded in its binary, uses `.adam` in its working directory instead); the folder is created when missing, and a directory that cannot be created is one warning and the run goes on without a memory (decision 12). `SI_MEMORY=off`, or a folder whose `si_memory:` key is `off` (a chat agent's), opens and creates nothing. A path that is not an existing directory is exit 78, and so is a folder another process already holds (an agent is a single main process: the folder is locked by `<folder>/.lock`). `<folder>/.origin` is the id of this copy of the memory: a folder copied for another agent must not take it along. Read by the worker roles of `adam-agent` and of `adam-coder`: the coder opens the folder with the same adapter and offers the two tools to a run as the lazy `memory` group (one loader line in its first request); with the memory off, its first request is what it was

**Whose memory it is** (ADR 0107) follows `PERSON_MODE`, for this folder and for `MEMORY_URL`. There is no variable of its own.

| `PERSON_MODE` | L1 and L2 |
|---|---|
| `optional` or `required` | one for each verified person with this agent. A run with no verified person has no memory: the two tools say so, and a repository's lessons are not shown |
| `off` | L1 for each calling server (its bearer token), and one L2 scope named after the agent, shared by every run. A server that calls for several people is one caller, so do not serve several people with a memory this way |

Moving from `off` to on does not move what was learnt: the old entries stay in the folder and in the store, and no person is served them.
