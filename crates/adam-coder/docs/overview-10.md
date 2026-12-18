# Overview (10)

A file that changed takes effect at the next tool call that asks for the run's session (`ToolEnv::session`). It never takes
effect by itself. That call reads the plan again, replaces the pod and runs the commands in the new one. A refused file fails
that call closed and leaves the pod alone.

```mermaid
sequenceDiagram
  participant O as Orchestrator (A2A client)
  participant S as adam-coder (A2A server)
  participant R as Runtime + workers
  participant M as Model (OpenAI-compatible)
  participant W as Worktree
  participant G as Git remote + GitHub
  O->>S: SendStreamingMessage "in repo X, do Y"
  S->>R: start run (task id = run id)
  loop until the model stops
    R->>M: next turn
    M-->>R: tool calls
    R->>W: prepare_workspace / read_file, write_file, apply_patch / run_checks
    R-->>O: progress (status updates)
  end
  R->>G: commit_and_push (with pull_request), or open_pull_request
  R-->>O: artifacts (checks, branch, pull_request) then completed
```
