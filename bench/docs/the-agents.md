# The bench: the agents

Part of the [bench guide](../README.md). The runner calls each agent through a driver (`lib/agents/adam.mjs`, `lib/agents/opencode.mjs`).

![The driver's calls: prepare, run, collect, stop, cleanup, and what each agent does in them.](img/driver-calls.svg)

* [Pins and the two arms side by side](agents-pins-and-arms.md), and [the base](agent-base.md) both clone
* [adam: the coder's settings](agent-adam-settings.md), [its agent folder](agent-adam-folder.md) and [how the harness polls it](agent-adam-polling.md)
* [OpenCode: the command and its configuration](agent-opencode-run.md)
* [OpenCode: glibc and an isolated home](agent-opencode-glibc-and-home.md)
* [OpenCode V2: the checked facts](opencode-v2.md), [agent variants](agent-variants.md)
