# The bench: unverified, tasks and OpenCode 2.3.0

Part of [tests and what is unverified](tests-and-what-is-unverified.md).

* *Verified 2026-11-17* (`scaleapi/SWE-bench_Pro-os`, `README.md` and `v2/README.md`): the task layout and the image names `ghcr.io/scaleapi/swe-bench_pro-v2:<instance_id>`. *Unverified:* where under `v2/` the task directories and `SHA256SUMS` are. The harness finds any directory with a `task.toml` up to two levels deep, and reads `<upstreamDir>/SHA256SUMS`. Also unverified: the exact form of `SHA256SUMS`, and the form of `solution/`. The check needs a `*.patch` there and drops a task without one as `no-gold-patch`.
* That the miner's file classification (by path) matches your repositories' layouts.
* **OpenCode 2.3.0.** *Verified 2026-11-17:* [the tables](opencode-v2.md). **Unverified at 2.3.0:** the effect of `steps`, `small_model`, `autoupdate` and `share`. Also whether a subagent's background run ends a `run` that the time limit does not (not run). And how an endpoint that answers `429` to every call ends a run (the harness stops it, so it does not matter).
