# Concepts: run, step, journal, lease

Part of [concepts](../concepts.md).

A *run* is one execution of an agent; its id is the A2A task id. The agent works in *steps*: each side effect runs in
`ctx.step` and its outcome goes to the *journal*. After a crash the run is replayed, recorded outcomes are returned
and nothing runs twice. A worker takes a due run with a *lease*, a claim for a time. The lease only avoids wasted work:
correctness is the version check on every commit, so a worker whose lease expired cannot overwrite newer state.

Specified in [the mental model](../../architecture/01-introduction-and-goals.md#the-mental-model),
[the worker](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/architecture.md#the-worker-claim-step-journal-commit) and
[the run lifecycle](../../architecture/06-runtime-view.md#the-run-lifecycle).
