# Overview (4)

**The tools are moving to a library.** The file and command tools become
[`adam-code-tools`](../../../crates/adam-code-tools/README.md), behind a workspace port, in steps
(ADR 0047, decision 7). Moved so far: running a
command (`tools::shell`), its sandbox meter (`tools::sandbox`), the tools' access scopes (`tools::access`), the
`Redactor`, `GitAt` with the file listing (`tools::gitcli`, whose git writes and restores stay here) and the paths' confinement
(`tools::files::confine`). These paths re-export the library, so nothing that names them changes. The first tools on the
port are `list_files`, `find_files` and `search_files`, then `read_file` and `read_files`, then `write_file` and
`edit_file`, then `apply_patch`: `tools::find` and `tools::files` still declare them (their descriptions are what the model reads, pinned by
`tests/tool_specs.rs`) and `adam_code_tools::find` and `adam_code_tools::files` do them. What follows a write (the check
epoch moved, "Run the checks again before you commit.", the note of a published scratch project) is the coder's
`CodeWorkspace::after_write` in `src/tools/workspace.rs`, pinned by `tests/write_results.rs`. The commands have their port,
