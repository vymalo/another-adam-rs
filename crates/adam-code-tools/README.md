# adam-code-tools

The file and command tools of an adam-rs agent, as a library (ADR 0047, decision 7), moving here from
[`adam-coder`](../adam-coder/README.md) in steps behind a `CodeWorkspace` port: the coder implements it over
worktrees, a host over a person's directory. The file and command tools run on Windows too (see below). It sits above
[`adam-workspace`](../adam-workspace/README.md) and depends on `adam-llm-agent` and `adam-runtime`, not the
`adam` facade, so it brings no HTTP client.

| Here | Module |
|---|---|
| `list_files`, `find_files`, `search_files` (walks a person's directory when git cannot list) | `find` |
| `read_file`, `read_files`, `write_file`, `edit_file`, `apply_patch` | `files` |
| `run_command`, `run`, the plumbing they share, `CommandWorkspace` | `inspect`, `make`, `commands`, `output` |

Still the coder's: background commands, `run_checks`, the worktree `Snapshot` and its restores. The
coder's `tools::{shell, sandbox, access}`, `redact` and `gitcli` re-export this crate, so its API is unchanged.

A command that ran and failed is a **result** (`is_error` false). `run` marks it `failing_step()`;
`run_command` only for a timeout, stop, signal or exit 2 and up (exit 1 is often an answer).

Pages: [process pool](docs/process-pool.md), [breaking changes](docs/breaking-changes.md).

Feature `test-util` (`search_files_in`, `read_in`, `write_in`, `edit_in`, `GitAt::plain`) is **only ever a
dev-dependency**: `plain` trusts the `.git` a run's commands write.
Tests: `cargo test -p adam-code-tools` (needs `git`, no database). See
[`adam-code-tools-testkit`](../adam-code-tools-testkit/README.md).

## Windows (ADR 0114)

The file tools (`list_files`, `find_files`, `search_files`, `read_file`, `write_file`, `edit_file`, `apply_patch`) have a
Windows build: a name is its WTF-8 bytes there, and a replaced file keeps its read-only attribute. A command
(`run_command`, `run`, `spawn_seated`, `spawn_prepared`) runs there in a Job Object of
[`adam-process-job`](../adam-process-job/README.md), the way it runs in a process group on Unix. A timeout, a
cancel, `kill_group`, `kill_leftovers` and `kill_group_blocking` end the job and all it started, and a job that is
dropped ends them too. So on Windows a command does not leave a process behind, a command that is not governed
included. The shell is the first `bash.exe`, else `sh.exe`, on `PATH` ([`login_shell`](../adam-workspace/README.md)).
The job sets no memory or CPU limit, as `adam-process-job` offers none; `RunError::Unsupported` stays for a
system that cannot hold a tree, and none answers it now.

The unit tests run on Windows (slice 11), and `cargo xtask ci windows-test` runs them with `tests/windows_commands.rs`.
The symbolic-link and file-identity tests run on both platforms through `src/test_support.rs`: on Windows a read refuses every link ("not supported on Windows") and the tests assert that, where Unix follows a link that stays inside. The tests of the
permission bits, a FIFO, `/proc` and a name that is not UTF-8 are Unix only (`#[cfg(unix)]`), each for its reason.
