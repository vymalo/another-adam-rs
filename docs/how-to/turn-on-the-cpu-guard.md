# Turn on the CPU guard of run pods (draft)

This page is for the person who runs the coder with `runPods.enabled: true` and wants to stop a run pod that burns CPU with
nothing to show for it, such as a miner a hostile dependency left running. The design is sys#295; the values below are a draft until
the owner reconciles the ADR.

## What it does

Every `sampleSecs` the coder looks at each ready run pod of its own. A pod is **suspect** while its CPU is at or above
`highFraction` of its limit (its request, when it has no limit) **and** no tool has used it for `quietSecs`. It is **flagged** once it
has been suspect for `sustainedSecs`, with no gap in the samples. A low sample, any tool activity, or metrics that cannot be read
start the window again.

A build, a test run or a compile runs inside a tool call, so a command the run is waiting on is activity and is never flagged however
hot the CPU. A `bg-` command (a development server) counts as activity only while the run called a tool in the last `quietSecs`.
The guard catches **detached** work and idle runs. It does not catch a miner hidden in an unending stream of tool calls: the egress
proxy is the wall against a mining pool, and rule R2 (below) is the only signal there.

With `action: stop` the coder **cancels the run first** (reason `cpu_guard`), then deletes the pod, and refuses to make a pod for that
run again. Deleting the pod alone would not stop the run: its next command would make another. The person sees one line, that the
run was stopped by a safety check with reason `cpu_guard`. It has no number and no threshold.

## Before you turn it on

1. **Install metrics-server.** The coder reads the CPU from the metrics API (`metrics.k8s.io`), from outside the pod, so a process in
   the pod cannot fake it. The chart does not ship metrics-server. Without it nothing is judged and nothing is stopped: the guard
   counts each read as `unavailable` and logs it once for each pod.
2. The chart adds one rule to the coder's Role when the guard is on: `get` and `list` on `pods` of `metrics.k8s.io`. Nothing else.
3. Start with `action: flag`. Read the `run_pod_flagged` lines for a while, then switch to `stop`.

## The values

| Value | Variable | Default | Bounds |
|---|---|---|---|
| `runPods.cpuGuard.enabled` | `RUN_POD_CPU_GUARD` | `false` | |
| `runPods.cpuGuard.action` | `RUN_POD_CPU_GUARD_ACTION` | `stop` | `flag` or `stop` |
| `runPods.cpuGuard.source` | `RUN_POD_CPU_GUARD_SOURCE` | `metrics-api` | only `metrics-api` |
| `runPods.cpuGuard.sampleSecs` | `RUN_POD_CPU_GUARD_SAMPLE_SECS` | `30` | 10 to 300 |
| `runPods.cpuGuard.highFraction` | `RUN_POD_CPU_GUARD_HIGH_FRACTION` | `0.8` | 0.5 to 1.0 |
| `runPods.cpuGuard.quietSecs` | `RUN_POD_CPU_GUARD_QUIET_SECS` | `300` | 60 to 3600; with `stop`, at most `sustainedSecs` |
| `runPods.cpuGuard.sustainedSecs` | `RUN_POD_CPU_GUARD_SUSTAINED_SECS` | `600` | 120 to 7200, at least twice `sampleSecs` |
| `runPods.cpuGuard.warmupSecs` | `RUN_POD_CPU_GUARD_WARMUP_SECS` | `120` | 0 to 900 |
| `runPods.cpuGuard.warnSecs` | `RUN_POD_CPU_GUARD_WARN_SECS` | `0` (off) | 0, or 600 to 86400 |

The chart refuses a value out of bounds, and the coder checks them again at start (exit 78). The thresholds are the deployment's:
an agent's own files cannot lower them. The first `warmupSecs` after a pod is ready are ignored, because pulling and unpacking an
image burns CPU. The coder's own variables are on [its page](../reference/environment/06-the-coder.md).

**Rule R2** (`warnSecs`, off by default) logs and counts CPU held high for that long even with tool activity. It never stops a run: a
heavy repository looks the same.

At the defaults, a miner can burn about 15 minutes of a pod's limit (5 quiet minutes and 10 sustained) before it is stopped.

## What it logs

One structured `warn` for each flag and each stop, and nothing for each sample. The fields are `event` (`run_pod_flagged` or
`run_pod_stopped`), `rule`, `run_hash` (the 12-hex label of the pod, never the run id), `service`, `namespace`, `pod`, the mean and
lowest CPU fraction, the window, the samples, the effective thresholds, `action` and `source`. Never logged: a command, an
argument, a file name or path, a repository, a process name, the prompt, the person, a token or key.

The counters are `adam_run_pod_cpu_guard_flags_total{rule,action}`, `adam_run_pod_cpu_guard_samples_total{result}` (`ok`,
`unavailable`, `no_limit`, `exec_failed`) and `adam_run_pod_cpu_guard_stops_total`. None has a run, pod or person label.

A pod with neither a CPU limit nor a request cannot be judged: it counts as `no_limit` and is logged once. A pod that cannot be asked
whether a command runs counts as busy, as the idle sweep does, so a failed look never stops a run.
