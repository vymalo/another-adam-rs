# Tools of the coder

## Moving to a library

The file and command tools are moving to [`adam-code-tools`](../../adam-code-tools/README.md) behind a
workspace port (ADR 0047, decision 7). The coder's paths re-export the library, so callers do not change.

| Moved | Where it lives now |
|---|---|
| command running, sandbox meter, access scopes, `Redactor`, `GitAt`, path confinement | `adam_code_tools` (`tools::shell`, `sandbox`, `access`, `gitcli`, `files::confine` re-export it) |
| `list_files`, `find_files`, `search_files`, `read_file(s)`, `write_file`, `edit_file`, `apply_patch` | done by `adam_code_tools::{find,files}`; declared in `tools::{find,files}` (descriptions the model reads, pinned by `tests/tool_specs.rs`) |
| `run_command`, `run` | done by `adam_code_tools::{inspect,make}`; the guard is the coder's `SlotGuard` (`src/tools/workspace.rs`) over the worktree `Snapshot` |

What follows a write or a run (check epoch moved, "Run the checks again before you commit.", the
scratch-project note) is `CodeWorkspace::after_write` and `ToolEnv::after_run`. Tests:
`tests/write_results.rs`, `tests/command_results.rs`.

## Language servers

`file_diagnostics`, `find_definition` and `find_references` are declared here (`tools::lsp`). The
client is [`adam-lsp`](../../adam-lsp/README.md). `adam-lsp-script`, the scripted test server, stays here.
