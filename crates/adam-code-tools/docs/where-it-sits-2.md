# Where it sits (2)

It holds what the tools are built on and, so far, the tools that read: `list_files`, `find_files` and
`search_files` (`find`; over a person's own directory they walk it when git cannot list its files), then `read_file` and `read_files` (`files`), and three that write, `write_file`, `edit_file`
and `apply_patch` (`files`). The commands have their port, `CommandWorkspace` with the guard of a command, and the
plumbing `run_command` and `run` share (`commands`, `output`); `run_command` (`inspect`) and `run` (`make`) are here. The
background commands (`start_command`, `stop_command`, `list_commands`), `run_checks` and the worktree's `Snapshot` and its
restores are still the coder's. `adam_coder::tools::{shell, sandbox, access}`, `adam_coder::redact` and
`adam_coder::tools::gitcli` re-export these modules, and the coder's `tools::output` and `ToolEnv::run` delegate to them, so the coder's API and its tests are unchanged.
