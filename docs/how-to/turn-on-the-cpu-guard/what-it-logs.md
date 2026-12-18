# CPU guard: what it logs

Part of [the CPU guard](../turn-on-the-cpu-guard.md).

One structured `warn` per flag and per stop, none per sample. Fields:

* `event` (`run_pod_flagged` or `run_pod_stopped`), `rule`, `action`, `source`;
* `run_hash` (the pod's 12-hex label, never the run id), `service`, `namespace`, `pod`;
* the mean and lowest CPU fraction, the window, the samples, the effective thresholds.

Never logged: a command, argument, file name or path, repository, process name, prompt, person, token or key.

Counters, with no run, pod or person label: `adam_run_pod_cpu_guard_flags_total{rule,action}`,
`adam_run_pod_cpu_guard_samples_total{result}` (`ok`, `unavailable`, `no_limit`, `exec_failed`) and
`adam_run_pod_cpu_guard_stops_total`.

A pod with neither a CPU limit nor a request counts as `no_limit`, logged once. A pod that cannot be asked whether a command runs counts as busy, as the idle sweep does. A failed look never stops a run.