# Tests

* `tests/fake_agent.rs`: the client against the fake agent (updates, `fs_root` and symlink
  escapes, the permission modes, cancel, idle timeout, crash and hang handling,
  killing the child and its process group, a cleared environment). Always
  runs; the binary comes from `CARGO_BIN_EXE_adam-acp-fake-agent`.
* `tests/live_opencode.rs`: a real `opencode acp` creating a file.
* Unit tests in `src/error.rs` (`class_table`,
  `spawn_display_does_not_repeat_its_source`), `src/command.rs`, `src/guard.rs`
  and `src/update.rs`.

| Variable | Meaning |
|---|---|
| `ADAM_TEST_OPENCODE` | must be `1` (and `opencode` on `PATH`) to run the live test; otherwise it skips |
| `ADAM_TEST_OPENCODE_CONFIG` | optional inline JSON passed as `OPENCODE_CONFIG_CONTENT` |

The live test is not run in CI.

## See also

[`adam-coder`](../../../crates/adam-coder/README.md),
[`adam-workspace`](../../adam-workspace/README.md),
[`adam-error`](../../adam-error/README.md).
