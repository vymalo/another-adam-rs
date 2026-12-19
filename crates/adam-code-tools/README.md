# adam-code-tools

The file and command tools of an adam-rs agent, as a library (ADR 0047, decision 7), moving here from
[`adam-coder`](../adam-coder/README.md) in steps behind a `CodeWorkspace` port: the coder implements it over
worktrees, a host over a person's directory. The file tools run on Windows too; a command does not yet (see below). It sits above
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
(`run_command`, `run`, `spawn_seated`, `spawn_prepared`) is refused with `RunError::Unsupported`, which is a
permanent tool error: the process tree of a command is ended with a process group, Windows has none, and
[`adam-process-job`](../adam-process-job/README.md) is not wired to these tools yet. This crate's own unit tests
are not yet built for Windows.
