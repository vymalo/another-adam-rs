# Tests

`tests/engine.rs` runs each escape without the layer that stops it (it must work), then with it, per layer
(`--no-landlock`, `--no-seccomp` of the `test-util` feature). It checks that a failing layer makes the profile refuse, that a
failing seccomp ends the process, and that `probe_engine` names the missing layer.

A canary that waits for anything ends itself after a minute. `ADAM_TEST_REQUIRE_SANDBOX=1` turns "this machine has no
Landlock ABI 6 and seccomp" from a skip into a failure.
