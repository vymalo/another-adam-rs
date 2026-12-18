# A command from end to end (2)

```mermaid
stateDiagram-v2
    [*] --> Reading: accepted
    Reading --> Refused: no request in 10 s, a bad request, a directory outside the root or not plain
    Reading --> Waiting: the request is acceptable
    Waiting --> Running: a place among GIT_SANDBOX_MAX_COMMANDS
    Waiting --> Refused: the server is shutting down
    Running --> Done: git exited
    Running --> Killed: the client went away, or SIGTERM
    Done --> [*]: log line, exit frame, group killed
    Killed --> [*]: group killed, log line
    Refused --> [*]: log line, refused frame
```

A command **never outlives its connection**: when git exits, the server kills the process group it ran in (a filter that
daemonised does not stay); when the client goes away (a timeout, a killed relay) or the server gets SIGTERM, it kills the group
while the command still runs. Dropping the future of [`Client::output`] is how a timeout ends the command.
