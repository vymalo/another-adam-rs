# The process pool and the OS limits (2)

A process that outlives its call (a background command, a language server) takes its seat with `shell::seat_of`
(`RunError::Busy` when none frees) and starts with `shell::spawn_seated(prepared, governor, seat, stdin)`, which
returns the child and a `Hold`. Dropping the `Hold` kills the process group, stops the scope and only then gives the seat
back; a caller keeps it until the process and its descendants are gone. **New public items, nothing breaks:** `Hold`,
`seat_of`, `spawn_seated`.

`shell::group_members(group)`, `kill_leftovers(group)` and `kill_group_blocking(pid)` read `/proc` for the members of a
process group and SIGKILL them (through the shell's `kill`, as this crate forbids `unsafe`): what a process leaves after its leader
ends, and what a `Drop` kills without a runtime. They moved here from the coder's `tools::background` so that
[`adam-lsp`](../../adam-lsp/README.md) can use them. **New public items, nothing breaks.**
