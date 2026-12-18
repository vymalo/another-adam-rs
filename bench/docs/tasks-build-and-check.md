# Build and check

Part of the [tasks](tasks.md) guide.

**Build.** `bench tasks build` makes an own task's directory under `$BENCH_HOME/tasks/materialized`. The hidden tests are read from the clone into `tests/test_patch.patch`, the gold without them goes in `solution/`. The image has three parts. One is the workspace image, by digest. One is the repository at `/app` at the base, with history up to the base only. One is the toolchain pins you wrote.

**Check.** `bench tasks check` needs the host's container runtime. Per task it runs the gold patch three times and the empty patch three times **at `/app`**. That is the image's working directory and the real grading path: the original `test.sh` in a fresh container, as upstream does. A task is kept when the gold passes all three and the empty patch fails all three. Otherwise it is dropped with a reason: `gold-fails`, `gold-flaky`, `gold-does-not-apply`, `empty-passes`, `empty-flaky`, `no-gold-patch`, `infra`. It records whether the base has a `.devcontainer`.

* **Networks.** It grades on the stack's networks: `adam-bench_verifier` (internal) and, for a task that asks for the internet, `adam-bench_egress`. It makes missing ones as `bench doctor --start` does, and removes what it made. It uses and keeps those of a running stack. It refuses a verifier network that is not internal, or an owner-named one that does not exist.
* **Cost.** At most 7 grading runs per task: 3 gold, 3 empty, 1 probe.
* **Registries.** A `public` verifier first connects to npm, PyPI and Go. A failure is exit 98, `infra`, never a fail.
