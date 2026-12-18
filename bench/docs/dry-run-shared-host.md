# The bench: the dry run on a shared host

Part of [doctor and the dry run](doctor-and-the-dry-run.md). Measured 2026-11-29, rootless Docker 29.9.3.

* **Ports.** The stack publishes `18083`, `18090`, `18081` and `18082`. If another stack holds one, the run dies on `Bind for 127.0.0.1:18083 failed: port is already allocated`. Override them with `BENCH_GIT_PORT`, `BENCH_METER_PORT`, `BENCH_CODER_1_PORT` and `BENCH_CODER_2_PORT`.
* **The temporary home.** A run without `BENCH_HOME` leaves a temporary home with files owned by the container's uid in the rootless mapping. The script's own removal fails ("was not removed; remove it by hand"). Remove it with `docker run --rm -v <dir>:/w alpine sh -c 'rm -rf /w/*'`.

`.github/workflows/bench-dry-run.yml` runs the dry run on `workflow_dispatch` only. The tests in `bench/test` need no container runtime.

**The dry run passed on this machine on 2026-11-19** (Docker 29.9.3 rootless, the pinned coder image). The three environment checks all ran. So did the six runs of phase 1 (grades 1, 1, 0 and their costs), the budget phase and the kill/resume phase.
