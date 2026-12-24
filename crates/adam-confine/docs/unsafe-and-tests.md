# `unsafe` and tests of `adam-confine`

`unsafe` appears in four places, all here; every other crate keeps `forbid(unsafe_code)`.

They are `src/child.rs` (`pre_exec` setting limits), `src/darwin.rs` (`proc_listpids`, `proc_pid_rusage`), `src/helper.rs` (raw Landlock, seccomp,
`prctl`, `close_range` in `adam-sandbox-exec`, after `exec`), `src/engine_check.rs` (the engine canary).

## Tests

`cargo test -p adam-confine`. `confine_conformance!` runs over both backends, including a 700 MB hog that
finishes unconfined and not under 256 MB. Scope cases skip without a user manager;
`ADAM_TEST_REQUIRE_SYSTEMD=1` (CI) makes that a failure.

## Windows

`JobLimits` has no `unsafe` of its own: the Win32 calls are in `adam-process-job`. `tests/windows_limits.rs` runs on a
Windows runner (CI job `windows-test`): a 1.5 GB hog finishes unconfined and is stopped, as memory, under a 512 MB limit;
a spinner is stopped as CPU; a second process over the count is refused; `describe()` is `Partial(["file size"])`. The
`@windows` scenarios of `adam-scenarios` (`features/confine`) say the same in Gherkin. *Unverified*: not run yet.

## macOS

`cargo xtask ci macos-test` on a Mac (CI job `macos-test`). `tests/macos_limits.rs` holds the watchdog and the
background priority; `tests/seatbelt.rs` runs each escape without the sandbox first, where it must work.

## Sandbox tests

`tests/sandbox.rs` runs each escape without the sandbox (it must work), then in it. CI sets
`ADAM_TEST_REQUIRE_SANDBOX=1` where a runner can make `Full`; one that cannot warns and skips those tests, so
a green `sandbox` job proves `Full` only without the warning. `test-util` adds `SandboxPolicy::without(Guard)`
and `with_bwrap`.
