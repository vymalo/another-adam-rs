# What a host sets for the local agent, and how a command's step ends

Three things a host that embeds the engine (the desktop app) relies on. Each is in the code it names; the crate READMEs carry the rest.

## The time a command runs

`EngineBuilder::local_agent_command_time(default, most)` sets how long a command of the local agent runs when its call asks for no
`timeout` (`default`, 30 s without the option) and the most a call may ask for (`most`, the default without it).

- Both numbers are written at the end of the descriptions of `run_command` and `run` (`CommandTime`, a `ToolSource` that refines
  them), so the model does not guess.
- The two tools declare `most` plus half a minute as their `Tool::time_limit`. The loop drops a call after 300 s unless the tool
  says it may run longer, so without this a 10 minute command would be cut at 5.
- The command's own timeout, which says what happened, fires first. A stop of the run ends the command at once, whatever its time.
- `CommandWorkspace::most_timeout` is the trait's default method and `output::timeout_within` is the check; `PersonDir::with_most_timeout`
  sets it.

## The step of a command that did not pass

A command that ran and did not pass is a result the model reads (`ToolOutput::is_error` stays `false`), and the tool marks it
`ToolOutput::failing_step()` (field `failed_step`), so its step is drawn failed and not completed. It changes the step's state and nothing
else: artifacts, plan and images are kept, and a hook's `tool.failed` event still follows `is_error`.

- `run` marks any non-zero exit, a timeout and a stop.
- `run_command` (a look) marks a timeout, a stop, a signal and an exit of 2 or more. Exit 1 is often a look's answer (`grep` found
  nothing, `test`, `which`, `diff`), so it stays completed.

## `show` and `ui_catalog` on a screen that sent no catalog

`Ui::screen().requiring_an_offer()` leaves both tools out of the run's tools (`Withheld::unlisted`) when the message's renderer
offered no catalog this turn, or none the thread names. The engine uses it: an embedded host that draws no surface offers a model
nothing it cannot use. The default source and `ThreadTools` keep both tools, as every served agent has them.
