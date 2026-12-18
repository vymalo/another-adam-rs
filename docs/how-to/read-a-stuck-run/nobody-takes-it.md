# Read a stuck run: nobody takes it

Part of [what the row says](what-the-row-says.md).

* **No worker for the agent.** With `topology: split`, check the worker pod runs and serves its health check. A task
  of an agent no worker serves is never claimed.
* **A pinned run whose owner is gone.** With `workspace.placement: affinity` or `isolated`, a run is bound to the worker that first took it (`owner`). If that pod was scaled in or its id changed, another pinned worker adopts the run one lease TTL after the owner's last renewal. It starts without the first worker's files. A *released* run is not adopted: its owner takes it back ([placement](../../reference/workspace-and-environments.md#placement-which-worker-holds-a-runs-files)).
* **Every worker is busy.** A worker steps four runs at once by default. A long queue is slow, not stuck.
* **Clocks.** A lease ends by the time a worker passes in, so a far-off clock ends leases early or late. Keep NTP on.
