# The bench: the agents

Part of the [bench guide](../README.md).

## The agents

`bench/pins.json` is the one place the agents are pinned; `bench/compose.yaml` names the same coder image and a test holds
them equal.

| Pin | Value | |
|---|---|---|
| coder image | `ghcr.io/vymalo/another-adam-rs/coder:sha-f6824bb@sha256:1c1d…60c9`, revision `f6824bb97684…` | *verified 2026-11-29*: the digest by an anonymous manifest request to `ghcr.io` for the tag the `coder` workflow pushed for main `f6824bb` (the Responses wire, ADR 0097 W2); its `instructions.md` is the one on main after W6, with the new "Windows" section (left out, see the table) |
| OpenCode V2 | `@opencode/cli` 2.3.0, platform package `@opencode/cli-linux-x64`, integrity `sha512-8T3K…FFg==` | *verified 2026-11-17* on `registry.npmjs.org`: the newest 2.x at least three days old (2.3.0 was published 2026-11-13, the platform package at 08:43 UTC, `@opencode/cli` at 08:54); the integrity is of the exact tarball that is mounted and was computed again from the download; the tarball holds `package/bin/opencode`, a 250 MB native executable (`@opencode/cli` itself has only a `postinstall` that picks a platform package and a launcher; nothing is installed at run time) |

|  | adam-coder | OpenCode |
|---|---|---|
| Driver | `lib/agents/adam.mjs` | `lib/agents/opencode.mjs` |
| Runs in | a coder container of the task image on the host's Docker (`RUN_ENVIRONMENT=local`), its binaries and agent folder mounted read-only | a container of the task image on the host's Docker |
| Working copy | its worktree `/work/workspaces/<run>/<slot>` of the base on the git server (a repository of this run's own) | a clone of the same base at `/work/workspaces/oc-<run>-a<n>/<slot>` |
| Statement | one line (`In <repository> (base branch main), do this task:`) and the statement | the statement, byte for byte, on stdin |
| Network | the slot's: the meter, the git server, postgres and the mock (the coder's own network) | the slot's: the same network as the coder's, the meter and the stack's shared services |
| Ends | polling `GetTask` every 10 s | the container's status, or the time limit |
| Usage it reports | `usage/v1` totals of the task | `step_finish` events and `opencode session export` |

**The base** (`lib/base.mjs`). Made once for a task image, inside the image with no network: its repository at its base
commit, plus one commit that links the ignored top-level entries (`node_modules`, a build directory) to the image's own.
Both agents clone that bare repository; patch collection leaves the links out (`adapterSymlinks`).

**adam** (`lib/agents/adam.mjs`, `lib/a2a.mjs`). Settings that already exist, no change to the coder:

| Setting | Value |
|---|---|
| `ALLOWED_REPO_HOSTS`, `ALLOW_LOCAL_REPOS` | `git-server`, `true` (a development setting; the chart never sets it) |
| `GITHUB_API_URL`, `GITHUB_TOKEN` | the WireMock mock, a dummy |
| `ADAM_AGENT_DIR` | `/etc/adam/agent`, mounted read-only from the image's revision (`git archive`), **without `mcp.json`**: no GitHub MCP server, as OpenCode has none |
| `WORKSPACE_SWEEP_SECS` | `0`: the worktree stays until it is copied |
| `RUN_ENVIRONMENT`, `DEVCONTAINER_RUNTIME` | `local`, `off`: a run's commands run in the coder's own container, which is the task image |
| `MODEL_WIRE` | the configuration's `wire` (default `responses`, adam's own since ADR 0097 W6; the meter serves all three since W7). OpenCode speaks `chat`. An image that ignores the variable speaks its own default wire: if that is not the configured one the meter answers `404`, so the mismatch shows at once and is never silently measured as another wire |
| `MODEL_BASE_URL`, `MODEL_API_KEY`, `MODEL`, `MODEL_CONTEXT_WINDOW` | the meter's address with the run's token, a dummy, `bench-model`, the configured window. The window keeps the old name, now the deprecated alias of `DEFAULT_MODEL_CONTEXT_WINDOW` (ADR 0088), because the pinned image predates the new one: it moves with the pin |
| `A2A_BEARER_TOKENS` | a random value for each run |
| `GIT_SANDBOX_SOCKET`, `DEVCONTAINER_DEPLOYMENT_ID` | the git sandbox's socket on the work directory; `bench-slot-N` |
| the turn limit | the agent folder's `max_turns` is set to `limits.steps`, the value OpenCode's `steps` gets |

**The agent folder** (`lib/gitops.mjs`, `ensureAgentFolder`) is made once for the pinned revision and step limit: `git archive` at the pin, `mcp.json` removed, `max_turns` set, in a temporary directory beside the destination and renamed into place. A preparation that rejects cleans its temporary directory and leaves no partial folder; a process killed mid-preparation leaves the temporary sibling behind, never a partial destination, and a later preparation ignores it. Two slots that ask for the same folder at the same moment make it once: they are serialised per destination in the harness process, so the second waits and finds the first one's marker rather than deleting a folder the first slot's coder may have mounted. A second harness process on the same home is refused by the ledger's lock before it prepares anything.

The bearer is in a private field of the client: in no log line, error, result or saved file (the saved task is redacted of it and of the run's token), and every request has a timeout of 15 s. **Polling decides**: the stream
of `SendStreamingMessage` is read for latency and the per-call usage reports only. A task that is `input-required` gets one
fixed reply, `Nobody can answer questions in this run; decide yourself and finish.`, in the same task. The second time it
parks (a new status timestamp), at the time limit (50 minutes) and when the meter refuses a call, the harness sends
`CancelTask`, waits the configured cancel grace and then stops the coder; the run is collected only after that stop is confirmed. One nudge ever: it is sent once, when the state first parks, and never again because an answer was slow. Exits: `done`, `failed`, `canceled`, `rejected`, `timeout`, `budget_hit`, `stopped_by_cap`, `input_required`,
`infra` (six polls in a row failed, or the task wants a sign-in (`auth-required`): the run is `Interrupted`, then `Failed_infra`, and is tried again at the next start).
The final tree is the one run directory of the emptied work directory, read as a tar stream into a directory the harness owns and turned
into a patch, after the coder is removed and the containers it started are reaped and both are confirmed; the pushed `agent/<run>` branch is the cross-check (`crossCheckBranch`).

**OpenCode V2** (`lib/agents/opencode.mjs`, `lib/npm.mjs`). The binary is fetched from npm, checked against the pinned
integrity **before anything is written**, extracted and mounted read-only at `/opt/bench/opencode`.

```sh
cd <clone> && opencode run --standalone --format json --model bench/bench-model --auto --title <run> < instruction.md
```

**The binary is a glibc executable** (interpreter `/lib64/ld-linux-x86-64.so.2`; it also needs libstdc++, libgcc_s and glibc's resolver
modules), so a task image on **musl** (Alpine: the SWE-bench Pro teleport images) cannot start it: its shell says
`/opt/bench/opencode: not found` and the container exits 127 (reproduced 2026-11-20 in the teleport image). In prepare the driver
asks each image once whether `/lib64/ld-linux-x86-64.so.2` exists (`lacksLoader`, `lib/glibc.mjs`); where it does not, the run
and export containers get the glibc runtime of the pinned coder image (`Stack.ensureGlibc`: the loader and nine libraries copied
once with `docker cp -L` into `$BENCH_HOME/stack/glibc`) mounted **read-only at the places glibc looks**
(`glibcMounts`). Nothing else changes: no environment variable, no loader invoked by hand (OpenCode starts its private server
from its own `execPath`, which a hand-invoked loader breaks), and an image that has glibc is run exactly as before. *Verified
2026-11-20* with the pinned binary, uid 10001, in the teleport image: the whole run script ran the scripted task to the end,
with the meter's name resolved from `/etc/hosts`. When a start fails (exit 125, 126, 127 and no events), the shell's own
message goes to the pipe that becomes `stderr.txt`, not to the container's stderr: the driver reads it from there, keeps
`runs/<run>-a<n>/opencode/stderr.txt`, puts it in the error and in `prepare-stderr.txt`.

`OPENCODE_CONFIG_CONTENT` (`opencodeConfig`), **given on stdin** and read into the variable by the script (it holds the run's token, which is then on no command line): the provider `bench` (`@ai-sdk/openai-compatible`) at the meter's address with a
dummy key, the model's limits (context from the configuration, output 8192), the same model for the small calls,
`agent.build.steps` 200, `autoupdate` off, `share` off, and the permission

| `*` | `webfetch` | `websearch` | `external_directory` |
|---|---|---|---|
| allow | deny | deny | deny |

and `question: deny`: nobody can answer, so the fixed reply of the adam side has no counterpart. 

with `OPENCODE_DISABLE_MODELS_FETCH=true` and `OPENCODE_DISABLE_AUTOUPDATE=1`. Its `HOME` is on the shared output
directory, so the export (`opencode session export --standalone <session>`) can run in a second container after a run that
was killed at the time limit. The export is kept as raw JSON, with the run's token taken out of every kept file.
`--standalone` gives the run a private server: no background service is left in the container.

**An isolated home.** `HOME` and the three XDG directories (`XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME`) are the
run's own, under its output directory, and the run and the export both set them. The image's global skill directories,
`/.claude` and `/.opencode`, are hidden with an empty read-only directory mounted over each, so the clone's upward search
finds nothing there; only a skill directory inside the clone, which is the repository's own text, is read. *Verified
2026-11-18* in the smoke test: with `HOME=/`, OpenCode read the image's global `/.claude/skills` and every model call
carried about 2.85k tokens more.
