# The coder (10)

| Variable | Meaning | Default |
|---|---|---|
| `RUN_POD_CPU_GUARD` | with `kubernetes`: `true` turns on the CPU guard (draft, mining detection). A run pod whose CPU stays high with no tool activity is flagged, and with the action `stop` its run is stopped. **Needs metrics-server** (the chart does not ship it) and the Role rule `get` on `pods` of `metrics.k8s.io`; without them nothing is judged and nothing is stopped | `false` (chart: `runPods.cpuGuard.enabled`) |
| `RUN_POD_CPU_GUARD_ACTION` | `stop` cancels the run with reason `cpu_guard`, deletes its pod and makes no pod for it again; `flag` logs and counts only | `stop` |
| `RUN_POD_CPU_GUARD_SOURCE` | where the CPU is read: `metrics-api`, read from outside the pod, so a process in the pod cannot fake it | `metrics-api` |
| `RUN_POD_CPU_GUARD_SAMPLE_SECS` | how often each pod is looked at; 10 to 300 | `30` |
| `RUN_POD_CPU_GUARD_HIGH_FRACTION` | the fraction of the run container's CPU limit (its request with no limit) that counts as high; 0.5 to 1.0 | `0.8` |
| `RUN_POD_CPU_GUARD_QUIET_SECS` | how long no tool may have used the pod, and no foreground command run in it, to be quiet; 60 to 3600; with `stop` at most the sustained time | `300` |
| `RUN_POD_CPU_GUARD_SUSTAINED_SECS` | how long the pod must be high and quiet, with no gap in the samples, to be flagged; 120 to 7200, at least twice the sample interval | `600` |
