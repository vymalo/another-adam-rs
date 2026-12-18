# Upgrade a deployment: the pod's life during a rollout

Part of [upgrade an adam deployment](../upgrade-an-adam-deployment.md).

![The old pod drains, the new one migrates](the-pods-life.svg)

A rollout loses no run. A step cut short runs again from the last commit, as its journal says, so a tool must be safe
to repeat ([the worker](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/architecture.md#the-worker-claim-step-journal-commit)). The lease is 30 seconds by
default: another worker takes a cut step within about that time. If a run seems stuck afterwards,
[read its state](../read-a-stuck-run.md).
