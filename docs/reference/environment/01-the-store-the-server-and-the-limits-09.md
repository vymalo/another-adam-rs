# The store, the server and the limits (9)

| Variable | Meaning | Default |
|---|---|---|
| `RUN_RETENTION_SWEEP_SECS` | seconds between two retention sweeps (one also runs at start). 60 to 86400. Several workers may sweep at once | `3600` |
| `WORKER_ID` | lease identity: 1 to 128 of letters, digits, `.`, `_`, `-`, not starting with `.` | random per process; required by `affinity`, `isolated` |

**`ADAM_HOOKS_FILE`** `agents` is the filter (absent: every agent), `points.decide` names deciding points only, a relative `command` is resolved against the file's own directory, and a program's deadline, variables and observed events are validated with `adam-hook-exec`'s rules. A role that runs workers **starts** the programs that apply to the agent it serves at startup, and that agent and its subagents run them before the plugins their files name; a program that cannot start is exit 78, naming the program (fail closed), and a deployment without the file is unchanged. The filter is **the root agent's name** — the set it builds applies to every agent of the assembly, subagents included, so an `agents` list naming only a subagent starts nothing and a warning names the program. A file that names a program is exit 78 unless `HOOKS_ALLOW_PROGRAMS=true`. Nothing is discovered — no cwd, no agent folder, no message; an embedding host passes the directories an agent works on to `HooksSettings::parse_in`, which refuses a file inside one (a repository never declares a program), and **no binary passes such a root today**
