# The fake agent and the tests

`adam-acp-fake-agent` (`src/bin/`) is a scripted ACP agent for tests only:
`cargo build -p adam-acp --bin adam-acp-fake-agent`. `FAKE_ACP_SCENARIO` picks a scenario: `script`, `slow`,
`stubborn`, `crash`, `write-file`, `hang-init`, `garbage-stdout`, `prompt-error`, `session-error`,
`stop-reason`, `crash-once`. The binary's module docs list the `FAKE_ACP_*` variables each reads.

- `tests/fake_agent.rs` always runs: updates, `fs_root` and symlink escapes, permission modes, cancel, idle
  timeout, crash and hang handling, killing the child and its process group, a cleared environment.
- `tests/live_opencode.rs` runs a real `opencode acp` creating a file. Not run in CI except by the nightly job
  `live-opencode`. `ADAM_TEST_OPENCODE=1` (and `opencode` on `PATH`) enables it; `ADAM_TEST_OPENCODE_CONFIG` is
  an optional inline JSON for `OPENCODE_CONFIG_CONTENT`.
- Unit tests in `src/error.rs`, `command.rs`, `guard.rs`, `update.rs`.
