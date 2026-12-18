# The bench: what `bench doctor` checks

Part of [doctor and the dry run](doctor-and-the-dry-run.md). `node bench/bin/bench.mjs doctor [--start]`.

It checks:

* Node, and a proxy set without `NODE_USE_ENV_PROXY=1`;
* Docker and its compose plugin (2.24 or newer), and whether the daemon is rootless; an x64 machine;
* free disk in `$BENCH_HOME` and in Docker's root ([the rule](doctor-disk-rule.md));
* the coder image by digest;
* each selected task image ([the probe](doctor-task-image-probe.md)).

With `--start` it also brings the stack up and runs a coder container for each slot and for the grading. It asks the runtime whether it takes the arms' limits. A refusal is a warning: both arms get the same setting.

The exit is 1 when a check fails, including a task image the coder cannot start in.

Every `docker` child, and the `ip` child that finds the meter's address, gets the stack's env allow-list (`dockerEnv`, `lib/containers.mjs`), never the model's key (`bench/test/doctor.test.mjs`).
