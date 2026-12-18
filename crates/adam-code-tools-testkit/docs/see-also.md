# See also

the guard, `settle`, then `after_run` once, in that order (ANR-1455); a failing `after_run` is the tool's error with
the guard already settled; a missing tool is the workspace's answer or the result; the command is scrubbed and a failed
one carries its repeat key. `run`'s default `output` is `on_error`: a success is one line with the call's output id (the
output kept, read back), or `(no output)`; `full` and a failure show the output; a wrong value is refused before the guard; a workspace that defaults `run` to
`full` shows a call that gives none whole, a call's `on_error` still wins, and `run_command`'s default does not reach it.
`cargo test -p adam-code-tools-testkit` (needs `git`); nothing needs a database.

## See also

[`adam-code-tools`](../../adam-code-tools/README.md), [`adam-coder`](../../../crates/adam-coder/README.md).
