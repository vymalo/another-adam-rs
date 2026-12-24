# CPU guard: before you turn it on

Part of [the CPU guard](../turn-on-the-cpu-guard.md).

1. **Install metrics-server.** The coder reads CPU from the metrics API (`metrics.k8s.io`), from outside the pod, so a
   process in the pod cannot fake it. The chart ships none. Without it nothing is judged or stopped: each read counts
   as `unavailable`, logged once per pod.
2. With the guard on, the chart adds one rule to the coder's Role: `get` and `list` on `pods` of `metrics.k8s.io`.
3. Start with `action: flag`. Read the `run_pod_flagged` lines for a while, then switch to `stop`.

A build, test or compile runs inside a tool call, so a command the run waits on is activity and is never flagged. A
`bg-` command (a dev server) counts as activity only while the run called a tool in the last `quietSecs`.

With `action: stop` the coder **cancels the run first** (reason `cpu_guard`), then deletes the pod. It refuses to make a pod for that run again, because deleting the pod alone would let the next command make another. The person sees one line: stopped by a safety check, reason `cpu_guard`, with no number or threshold. An A2A client reads the same reason as a [code](../../reference/a2a-server/safety-stop.md).

At the defaults a miner can burn about 15 minutes of a pod's limit (5 quiet, 10 sustained) before it is stopped.

The idle sweep spares a pod the guard reads as high on CPU, so the guard can judge it. Once the guard flags or stops the pod, or its CPU falls, the sweep may delete it as usual. With no readable metrics the sweep deletes an idle pod as before.
