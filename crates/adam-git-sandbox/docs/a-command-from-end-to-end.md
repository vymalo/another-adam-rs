# A command from end to end

```sh
GIT_SANDBOX_LISTEN=/run/git/git.sock GIT_SANDBOX_ROOT=/work adam-git-sandbox &
GIT_SANDBOX_SOCKET=/run/git/git.sock adam-git -C /work/workspaces/run/slot status --porcelain
```

## A command from end to end

```mermaid
sequenceDiagram
    participant C as client (the coder, or adam-git)
    participant S as server: accept loop
    participant H as connection task
    participant G as git, in a process group of its own

    C->>S: connect to the socket (mode 0600)
    S->>H: spawn a task
    C->>H: request frame (argv, cwd, env)
    H->>H: version? arguments? cwd a plain directory below the root? environment allow-list
    alt not acceptable
        H-->>C: refused frame, one log line
    else
        H->>G: the server's own git, an empty environment plus the allowed pairs
        C->>H: stdin frames, stdin end
        H->>G: stdin
        G-->>H: stdout, stderr
        H-->>C: stdout and stderr frames
        G-->>H: exit
        H->>G: SIGKILL to the process group (what the command left running)
        H-->>C: one log line, then the exit frame
    end
```
