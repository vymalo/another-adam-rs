# The bench: before each run, and the build

Part of [the stack](the-stack.md).

* **Before every run** the slot's containers are reaped: every container with the slot's labels is removed, and the list is read and required empty. Its work directory is emptied (everything under `/work` but the sandbox's directory, checked). After a run, the agent is stopped and that is confirmed **before** its tree is read.
* **Both arms run as uid 10001** with the same CPU and memory from `lib/runtime.mjs` (4 CPU, 12 GB). A task's own `[environment] cpus` and `memory_mb` are for its environment check and grading. `configFingerprint` records the runtime.
* **`BENCH_COMPOSE_BUILD=0`** starts the stack without `--build`. A host whose builds cannot reach the package mirrors builds the git-server image itself (`docker build -t adam-bench-git-server dev/git-server`) and sets this. `bench doctor` then fails if an image compose would have built is missing (`compose images`). Any other value is refused.
