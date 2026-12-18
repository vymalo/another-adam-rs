# Continuing a task

A rework is a new task that references a finished one ([A2A server](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-new-task-that-continues-a-finished-one)).

`prepare_workspace`'s `branch` is accepted only for a branch that a `commit_and_push` of that conversation recorded for
that repository. Once checks pass, `open_pull_request` moves that branch to the run's commits, which updates the same pull
request. Details: [coder README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#a-task-that-continues-a-task).
