# The time a command runs

`EngineBuilder::local_agent_command_time(default, most)` sets two limits for a local-agent command. `default` is how long it runs when its call asks for no `timeout` (30 s without the option). `most` is the most a call may ask for.

- Both numbers end the descriptions of `run_command` and `run` (`CommandTime`, a `ToolSource`), so the model does not guess.
- The tools declare `most` plus half a minute as `Tool::time_limit`. The loop drops a call after 300 s unless the tool says
  otherwise, so a 10-minute command would otherwise be cut at 5.
- The command's own timeout fires first. A stop of the run ends the command at once.
- `CommandWorkspace::most_timeout` is the trait's default method, `output::timeout_within` the check,
  `PersonDir::with_most_timeout` the setter.
