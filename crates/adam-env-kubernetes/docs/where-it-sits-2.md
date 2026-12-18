# Where it sits (2)

A run's commands (`run_command`, `run`, `run_checks` and everything they start) go through the run's `EnvSession`: the
coder `prepare`s a command and spawns it. The files, the paths and all git work stay in the coder, which holds the credentials;
**a path means the same in the pod as in the coder**, because the pod mounts the parts of the coder's workspace volume it needs at the same paths.
**A run pod sees only its own run** ([below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md#what-a-run-pod-mounts)). **No GitHub credential, database URL or bearer token is ever in a run pod.**

**The session says what its pod reserves**: `EnvSession::sandbox_shape()` is the template's requests, which the coder weights each
command's time by when it reports the run's sandbox usage (ADR 0043). This crate
only says the shape; the coder spawns the commands and times them.
