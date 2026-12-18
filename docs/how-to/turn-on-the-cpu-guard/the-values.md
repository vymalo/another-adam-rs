# CPU guard: the values

Part of [the CPU guard](../turn-on-the-cpu-guard.md).

| Value | Variable | Default | Bounds |
|---|---|---|---|
| `runPods.cpuGuard.enabled` | `RUN_POD_CPU_GUARD` | `false` | |
| `.action` | `..._ACTION` | `stop` | `flag` or `stop` |
| `.source` | `..._SOURCE` | `metrics-api` | only `metrics-api` |
| `.sampleSecs` | `..._SAMPLE_SECS` | `30` | 10 to 300 |
| `.highFraction` | `..._HIGH_FRACTION` | `0.8` | 0.5 to 1.0 |
| `.quietSecs` | `..._QUIET_SECS` | `300` | 60 to 3600; with `stop`, at most `sustainedSecs` |
| `.sustainedSecs` | `..._SUSTAINED_SECS` | `600` | 120 to 7200, at least twice `sampleSecs` |
| `.warmupSecs` | `..._WARMUP_SECS` | `120` | 0 to 900 |
| `.warnSecs` | `..._WARN_SECS` | `0` (off) | 0, or 600 to 86400 |

Variables share the prefix `RUN_POD_CPU_GUARD`. The chart refuses a value out of bounds, and the coder checks again at
start (exit 78). The thresholds are the deployment's: an agent's files cannot lower them. The first `warmupSecs` after a
pod is ready are ignored (pulling an image burns CPU). More: [the coder](../../reference/environment/06-the-coder.md).

**Rule R2** (`warnSecs`) logs and counts CPU held high that long even with tool activity. It never stops a run: a heavy
repository looks the same.
