# The process pool and the OS limits

`governor::Governor` pairs an `Admission` with a `Confine`. A workspace that returns one from
`CommandWorkspace::governor` has every command of `commands::run`:

- take one seat of `Pool::Processes` (waiting up to `governor::WAIT`, one minute, then `RunError::Busy`);
- run **confined** to `limits_of(&budget)` (the budget's memory and CPU for one command, and `FILE_SIZE_MAX`,
  4 GiB, per file);
- hold the seat until the process is gone. The seat counts under the root run.

A command the OS stopped for a limit is **not an error**: `ShellOutcome::stopped` is set, `render` says
`stopped: memory limit 2 GB (the command was killed)`, and the run goes on. Only commands in this container are
governed (`EnvKind::Local`); a run pod has its own limits. `shell::run_in` is ungoverned;
`run_timed_governed` and `run_captured_governed` take the `Governed` the tools pass.

A process that outlives its call (a background command, a language server) takes a seat with
`shell::seat_of` and starts with `spawn_seated(prepared, governor, seat, stdin)`, which returns the child and
a `Hold`. Dropping the `Hold` kills the process group, stops the scope and only then returns the seat.

`shell::group_members`, `kill_leftovers` and `kill_group_blocking` read `/proc` and SIGKILL a process
group's members (through the shell's `kill`, as this crate forbids `unsafe`). [`adam-lsp`](../../adam-lsp/README.md) uses them.
