# Tests (3)

`tests/commands.rs` runs the command cases over `DirWorkspace`, with a 2 KiB view so that a long output is a few hundred lines.
`tests/run_command.rs` runs `adam_code_tools::inspect::run_command` over a scripted workspace (`DirWorkspace` with a guard
that answers as told): an unchanged or unwatched look is the result with no note and the progress line `running: ...`; files a
guard kept are said, with `changed files: ...`; an undone or unreadable look is refused with the note, restored or not, with
`undid a change made by: ...`; a refusal of the guard is the answer with the note and nothing runs; the refusals before the
guard (a blank command, a timeout, an unknown place, a `cwd` outside it) have no note and take no guard; a missing tool is
the workspace's answer with `the workspace lacks a tool`, or the command's result when it has none; the command is scrubbed
and a failed one carries its repeat key; `after_run` is never called; and `output` (ADR 0090): the whole output by default and
with `full`, one line with the call's output id for a success with `on_error` (and the output kept, read back from the
workspace's keeper), the output for a failure, `(no output)` for a success that printed nothing, a wrong value refused
