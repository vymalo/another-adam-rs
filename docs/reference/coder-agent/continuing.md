# Continuing a task

A rework is a new task that references a finished one (A2A server).

`prepare_workspace`'s `branch` is accepted only for a branch that a `commit_and_push` of that conversation recorded for
that repository. Once checks pass, `open_pull_request` moves that branch to the run's commits, which updates the same pull
request. Details: coder README.
