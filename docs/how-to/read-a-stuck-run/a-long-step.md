# Read a stuck run: a long step

Part of [what the row says](what-the-row-says.md).

A lease that keeps renewing while nothing commits means a worker is inside one step; the last journal entry says which.

* **A command that has not ended.** A tool's limit is 300 s unless it says otherwise; a cancel kills the command.
* **A run pod not there yet.** A command waits for a quota slot up to `RUN_POD_WAIT_SECS` (chart: 1020 s, binary: 600 s). It also waits for a node to pull the image on first use ([run pods](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/how-to/deploy-the-coder.md#run-pods)). A pod refused in words in the log is the deployment's mistake, not the run's.
* **The git sandbox unreachable.** The step is retried, never run in the coder's own container.
* **A slow model.** The coder waits; a gateway that refuses parks the run on a timer instead.
* **A run pod's network.** A build waiting for a host the proxy refuses: [the egress proxy](../egress-and-run-pod-network.md).

## What not to do

* **Do not delete a run's row.** Its journal, push configs and blobs go with it, and the pull request it opened stays.
* **Do not clear a lease by hand** unless no worker is alive: a second worker would run a step beside the first. The
  later commit loses (compare-and-swap on the version), but both steps' effects happen.
* Finished runs are deleted after `RUN_RETENTION_DAYS` (90), with their journal.
