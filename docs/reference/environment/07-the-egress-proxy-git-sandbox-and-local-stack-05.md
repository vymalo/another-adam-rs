# The egress proxy, the git sandbox and the local stack (5)

| Variable | Meaning |
|---|---|
| `ADAM_TEST_KUBECONFIG`, `ADAM_TEST_REQUIRE_KUBERNETES=1` | the cluster test of `adam-env-kubernetes` (more `ADAM_TEST_KUBE_*`, among them `ADAM_TEST_KUBE_ISOLATION_MIRROR` and `_ADMIN` for the isolation scenario, in `crates/adam-env-kubernetes/tests/cluster.rs`) |
| `ADAM_TEST_LANGUAGE_SERVERS=1`, `ADAM_TEST_REQUIRE_LANGUAGE_SERVERS=1` | the suite of the real language servers (`crates/adam-coder/tests/real_language_servers.rs`); a language whose server is not on `PATH` is skipped, and the second fails instead of skipping for a server the image has (and turns the suite on; the six of ADR 0091 are skipped until its slice L2). The `image` job of `.github/workflows/coder.yml` runs it in the built image with the second |
| `ADAM_TEST_STDIO_SILENCE_SECS` | seconds of silence with stdin open in the framed-stdio tests (local, run pod); default 20 |
| `ADAM_TEST_REQUIRE_SYSTEMD=1` | `adam-confine`'s scope tests (`crates/adam-confine/tests/conformance.rs`) **fail** instead of skipping when the machine has no systemd user manager that delegates the memory, cpu and pids controllers (the `confine` job of `.github/workflows/ci.yml` sets it) |
| `ADAM_TEST_REQUIRE_MOUNTS=1` | `deploy/coder/tests/git-in-run-pod.sh` (git under a run pod's mounts) fails instead of skipping when it cannot make a mount namespace (CI sets it) |
