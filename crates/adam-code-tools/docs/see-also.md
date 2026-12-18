# See also

[`adam-code-tools-testkit`](../../adam-code-tools-testkit/README.md) (the conformance cases of `CodeWorkspace`),

[`adam-coder`](../../../crates/adam-coder/README.md) (the tools that use these), [`adam-workspace`](../../adam-workspace/README.md)
(the environment a command runs in), ADR 0047.

## The step of a command that did not pass

A command that ran and did not pass is still a **result** for the model (`ToolOutput::is_error` stays
`false`), and `run` marks any such command `ToolOutput::failing_step()`, so its step is drawn failed instead of completed; `run_command` (a look) does so only for a timeout, a stop, a signal or an exit of 2 or more, since exit 1 is often a look's answer (`grep` found nothing). A workspace
may let a call ask for more time than a call that asks for none gets (`CommandWorkspace::most_timeout`, `PersonDir::with_most_timeout`,
`output::timeout_within`).
