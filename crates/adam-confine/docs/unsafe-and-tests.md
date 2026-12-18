# `unsafe` and tests of `adam-confine`

`unsafe` appears in three places, all here; every other crate keeps `forbid(unsafe_code)`.

Three places, all here: `src/child.rs` (`pre_exec` setting limits), `src/helper.rs` (raw Landlock, seccomp,
`prctl`, `close_range` in `adam-sandbox-exec`, after `exec`), `src/engine_check.rs` (the engine canary).

## Tests

`cargo test -p adam-confine`. `confine_conformance!` runs over both backends, including a 700 MB hog that
finishes unconfined and not under 256 MB. Scope cases skip without a user manager;
`ADAM_TEST_REQUIRE_SYSTEMD=1` (CI) makes that a failure.

## Sandbox tests

`tests/sandbox.rs` runs each escape without the sandbox (it must work), then in it. CI sets
`ADAM_TEST_REQUIRE_SANDBOX=1` where a runner can make `Full`; one that cannot warns and skips those tests, so
a green `sandbox` job proves `Full` only without the warning. `test-util` adds `SandboxPolicy::without(Guard)`
and `with_bwrap`.
