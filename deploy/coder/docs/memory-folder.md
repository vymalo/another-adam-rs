# One main process per memory folder

An agent is one main process. It may have subprocesses, never a second main process over its local state. The process that opens the self-improvement memory folder (`config.siMemoryDir`) locks it; a second process on it stops at startup (exit 78).

So a memory claim (`config.siMemoryClaim`) belongs to one pod, and the chart refuses it with `replicaCount` above 1. Without a claim each pod has its own `emptyDir`, which is safe.

Back to [the chart](../README.md).
