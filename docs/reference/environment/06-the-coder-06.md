# The coder (6)

| Variable | Meaning | Default |
|---|---|---|
| `BACKGROUND_SWEEP_SECS` | how often the sweep of each worker looks at the commands it holds: it stops those of a run that is over (a cancel never calls the agent, so this is how long its commands can outlive it), carries out a stop another worker asked for (within one sweep), and writes the **beat** of the others. A record whose beat is older than the larger of three sweeps and 60 s is a dead worker's: set the same value on every worker, and keep the clocks of the workers within 60 s. 1 to 3600; `0` is refused (exit 78) | `15` |
| `LANGUAGE_SERVERS` | `on` offers `file_diagnostics`, `find_definition` and `find_references` (a language server of the run's environment, kept between calls: [The coder agent](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#language-servers)); `off` removes the three tools from the set; anything else is refused: exit 78 naming the variable. Chart: `config.languageServers` | `on` |
| `LANGUAGE_SERVER_IDLE_SECS` | how long a language server that no call uses is kept before it is stopped, 30 to 86400; `0` is refused (exit 78) | `600` |
| `LANGUAGE_SERVERS_MAX` | the most language servers this worker holds at once, for all its runs: the least recently used one that is not working is stopped for the next, and when every one is working the call says so. 1 to 32; `0` is refused (exit 78) | `4` |
