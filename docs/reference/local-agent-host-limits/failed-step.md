# The step of a command that did not pass

A command that ran and did not pass is a result the model reads (`ToolOutput::is_error` stays `false`). The tool marks it
`ToolOutput::failing_step()` (`failed_step`), so its step is drawn failed. Artifacts, plan and images are kept, and a hook's
`tool.failed` still follows `is_error`.

- `run` marks any non-zero exit, a timeout and a stop.
- `run_command` marks a timeout, a stop, a signal and an exit of 2 or more. Exit 1 is often a look's answer (`grep`, `test`,
  `which`, `diff`), so it stays completed.
