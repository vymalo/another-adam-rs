# Deployment view

## Where a run's files and processes live

The coder keeps a **workspace** per run: `<root>/workspaces/<run>/`, a directory of slots, each a
repository's worktree, a scratch project or a **reference** (a repository read beside the one the run works on and never
written: a detached checkout that a run pod mounts read-only,
[References](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/workspace-and-environments.md#references)). Its commands run through the `Environment` port: in the
coder's own container (`Local`) or in a Kubernetes pod of the run's own (`KubeEnvironment`); ADR 0052 removed
the third environment, a repository's devcontainer on a container service.

Runs move between workers at every step, but a workspace lives on one worker's disk. The deployer picks
a **placement** (`adam_host::Placement`, read from `WORKSPACE_PLACEMENT`;
[ADR 0002](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0002-workspace-placement.md)):

| `WORKSPACE_PLACEMENT` | Worker root | Claims | Needs `WORKER_ID` |
|---|---|---|---|
| `shared` (default) | `WORKSPACE_ROOT`, one volume for all workers | `ClaimScope::Any` | no |
| `affinity` | `WORKSPACE_ROOT/<WORKER_ID>` | `ClaimScope::Pinned` | yes |
| `isolated` | `WORKSPACE_ROOT`, a volume of this worker only | `ClaimScope::Pinned` | yes |
| `a2a-only` | none | `Any` | refused by the `coder` profile |

A pinned run keeps an **owner** next to its lease, set by the first pinned claim and never cleared. A
pinned run whose owner is gone is stranded: keep worker ids stable and do not scale pinned workers in.
Slots, the environments' sequences and states, and the mirror lock are in
[Workspace and environments](../reference/workspace-and-environments.md).

The **package caches** (npm, pnpm, cargo) are not part of a workspace: they are one deployment-level volume at `/cache`, mounted
by every pod that runs toolchains (the coder, its run pods) and shared by all of them, off by default
([ADR 0040](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0040-a-shared-package-cache-at-cache.md); chart value `cache`). Installed trees (`node_modules`, `target/`) stay in the workspace.

The **kept output** of a long command, or of a long MCP result, is a file of the run too:
`<root>/outputs/<run>/<id>.txt`, written by the coder's own process (never by a pod) after the text is scrubbed
of the process's secrets, read back by `read_output`, and removed with the run by the janitor. Nothing of it is
in the journal. An agent that is only a folder has no volume: it keeps a long MCP result in the run's own state, up
to 4 MiB.

```mermaid
sequenceDiagram
    participant M as model
    participant L as LlmAgent step
    participant T as run_command / run_checks
    participant K as FileKept (crates/adam-coder/src/kept.rs)
    participant R as read_output
    M->>L: call run_command
    L->>T: journaled step tool:CALL_ID
    Note over T: the output is captured from the pipes (the first 4 MiB and 64 KiB, and the tail)
    Note over K: scrubbed, a cut capture's end cut back at a place no secret straddles
    T->>K: keep(run, id, the captured output, omitted)
    K-->>T: lines kept
    T-->>L: head, tail, output id
    L-->>M: the result (journaled: the same bytes on a replay)
    M->>L: call read_output(id, offset)
    L->>R: journaled step tool:CALL_ID
    R->>K: page(root run, id, offset, limit)
    K-->>R: lines and the last line (more / end)
    R-->>L: the page
```

```mermaid
stateDiagram-v2
    [*] --> Short: the output fits 16 KiB
    [*] --> Kept: it does not
    Short --> [*]: shown whole, nothing kept
    Kept --> Kept: read_output reads a page
    Kept --> Cut: over 4 MiB
    Cut --> Kept: the first 4 MiB are kept, and the view and the last page say so
    Kept --> Refused: the run's 64 MiB, or a link in the way
    Refused --> [*]: head and tail only, the result says so
    Kept --> [*]: the janitor removes it with the run
```

The **images** a model sees are kept the same way, apart from the text: the history holds an `ImageRef` (SHA-256,
type, size, dimensions, origin) and never a byte. Where the bytes are depends on the agent. The inbound message holds
them (and `Conversation::pending_images`, at most 2 MiB) until the first step reads it. After that the coder has them
**on its volume**, `<root>/images/<scope>/<sha256>.<ext>`, per conversation, and in the process's memory once a request
has read them: the hash is checked on the first read, and the checked bytes are kept for the life of the process (64 MiB
in all, oldest first) so a later turn sends them without reading the file again (a file changed after that first read is
not re-read). They are never in the journal, the state or the stored record (an MCP image of a server with `files: true`
is also a file artifact and is journaled as every artifact is). An agent that is only a folder keeps them in the run's
state (base64, within the 4 MiB it shares with kept outputs) **and** in the journal of the tool step that kept them, as a
kept output is, within a run's 6 MiB of journaled image bytes. Whether they are sent at all is the deployment's word
(`MODEL_INPUT_MODALITIES`): an image is admitted or replaced by a line once, when it enters the history, and what a
request sends about it follows the settings now, so the prompt a request starts with only grows while the settings stay.
See [Images in](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#images-in) and [the coder](../reference/coder-agent.md#images).

A **command that keeps running** (`start_command`, a development server) writes into the same file as it prints, line by line,
after the secrets are scrubbed, and has a record `<id>.cmd` beside it. The coder holds the process (the worker that started it is its
owner and writes a beat into the record at every sweep); the other workers see it through the record, and stop it by writing a stop
request that the owner's sweep carries out. A process group is killed whatever ended the leader; what a run starts ends with the run
(a process that leaves its group with `setsid` is the exception). Who stops it, and the lifecycle, are in
[The coder agent](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#commands-that-keep-running).

```mermaid
sequenceDiagram
    participant A as CoderAgent::step<br/>(any worker)
    participant C as Commands (ToolEnv)
    participant R as outputs/RUN/ID.cmd
    participant W as the sweep component<br/>BACKGROUND_SWEEP_SECS (the owner)
    participant S as Store
    participant J as Janitor
    participant E as Environment
    A->>C: stop_run, when the root run is done or failed, or any run parks on the person
    A->>R: a stop request in each fresh record another worker owns
    Note over A,C: a cancel commits Failed and never calls the agent's step
    loop every BACKGROUND_SWEEP_SECS
        W->>C: sweep
        C->>S: load_run for each run that has a command
        S-->>C: finished, or not known
        C->>C: stop_run, when the run is over
        C->>R: read: a stop request or another owner stops the command, else the beat is written
    end
    J->>S: the standing of each workspace
    J->>C: stop_run, before the release
    J->>R: settle_over_run: kill by pid and group what the records name, they say gone
    J->>E: release(run)
    W->>C: stop_all, when the worker stops (gone: the worker stopped)
```

```mermaid
stateDiagram-v2
    [*] --> Starting: reserved and recorded
    Starting --> Running: spawned
    Starting --> Stopped: it could not be started
    Running --> Exited: ended by itself
    Running --> Stopped: a stop, its lifetime, the run ended, another worker took the run
    Starting --> Gone: a stale record is settled
    Running --> Gone: a stale record is settled, or the worker stops
    Exited --> [*]
    Stopped --> [*]
    Gone --> [*]
```

A **language server** (`file_diagnostics`, `find_definition`, `find_references`) is the same kind of process with a pipe on
stdin: the coder holds one per run, slot, language and project root **on this worker**, spoken to in JSON-RPC with `Content-Length`
frames, and stops it where it stops a command that keeps running (the registry is `Commands::language_servers()`, so
the agent's step, the sweep, the janitor and `use_repository_environment` reach it with no new wiring). There is no record on the volume
and no beat: a run that another worker takes up starts a server there (placement `shared`; `affinity` and `isolated` keep a run where
it is), and the first worker's server stops by itself when it is idle or its run is over. The tools, the limits and the lifecycle:
[The coder agent](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#language-servers).

```mermaid
sequenceDiagram
    participant T as file_diagnostics, find_definition, find_references
    participant C as Commands.language_servers (Servers)
    participant P as server process<br/>own process group, stdin and stdout piped
    participant E as EnvSession
    participant A as CoderAgent::step
    participant W as the sweep component
    participant J as Janitor
    T->>C: get_or_start (run, slot, language, root)
    C->>E: prepare (ExecSpec::background), spawn
    C->>P: initialize, initialized
    T->>P: sync, then the request, within the wait
    Note over P: idle for LANGUAGE_SERVER_IDLE_SECS: its supervisor stops it
    A->>C: stop_run, when the root run ends, a run parks on the person, or use_repository_environment runs
    W->>C: sweep: stop_run for a run that is over or cancelled
    J->>C: stop_run, before the release
    W->>C: stop_all, when the worker stops
    C->>P: kill the process group
    C->>E: kill the exec id, then what the group left
```
