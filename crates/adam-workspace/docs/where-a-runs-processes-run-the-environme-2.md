# Where a run's processes run: the environment port (2)

```mermaid
sequenceDiagram
  participant C as caller (the coder's tools)
  participant E as Environment
  participant S as EnvSession
  participant J as janitor
  C->>E: ensure(workspace, progress)
  E-->>C: steps while it is made (pull, build, start)
  E-->>C: the run's session, the same one on the next call
  C->>S: prepare(ExecSpec: program, cwd, env, hide)
  S-->>C: PreparedCommand (program, args, cwd, env, env_clear, env_remove, exec id)
  C->>C: spawn it in a process group of its own
  alt the command times out, or the run is cancelled
    C->>C: kill the process group
    C->>S: kill(exec id)
  end
  J->>E: release(run), before the workspace is removed
  J->>E: held_runs(), release what a crash left
```

```mermaid
stateDiagram-v2
  [*] --> Unmade: a run starts
  Unmade --> Made: ensure (single-flight per run)
  Unmade --> Failed: ensure fails (Unavailable, Config, Build, Timeout)
  Failed --> Unmade: the next call tries again, or the caller says otherwise
  Made --> Made: prepare, spawn, kill
  Made --> Lost: the environment vanished (Lost)
  Lost --> Unmade: ensure makes it again
  Made --> Released: release(run)
  Failed --> Released: release(run)
  Released --> [*]
```
