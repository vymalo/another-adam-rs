# Tests of the testkit

- `tests/dir.rs`: the cases over `DirWorkspace` with a writable and a read-only place.
- `tests/write.rs`: the write tools over a recording workspace. The hook is called once per successful write and
  its text appended; a refused write or edit skips it; a failing hook is the tool's error with the file still
  written. `apply_patch` in a repository the test makes calls it once with the changed paths; a patch into
  `.git`, a symlink or a binary is refused.
- `tests/find.rs`, `tests/files.rs`: the `find` and `files` tools over `DirWorkspace`, a workspace that is not
  the coder's (listing, glob, a search that never shows the secret, unknown place, escapes by `..` or symlink).
- `tests/commands.rs`: the command cases, 2 KiB view.
- `tests/run_command.rs`: `inspect::run_command` over a scripted guard. Unchanged or unwatched is the result and
  `running: ...`; kept files `changed files: ...`; an undone or unreadable look is refused with the note
  (`undid a change made by: ...`); refusals before the guard have no note; `output` (ADR 0090): whole by default
  and with `full`, one line with the output id for a success with `on_error`, the output for a failure,
  `(no output)`, a wrong value refused before the guard.
- `tests/run.rs`: `make::run` the same way. Files changed are listed from `git status`; an unchanged run says git
  sees no change; a run that touched git, or after which git could not be read, is refused and undone, without
  `after_run`'s text. The order is guard, `settle`, `after_run` once. `run`'s default
  `output` is `on_error`.
