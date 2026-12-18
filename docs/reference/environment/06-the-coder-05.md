# The coder (5)

| Variable | Meaning | Default |
|---|---|---|
| `CHECK_TIMEOUT_SECS`, `CHECK_OUTPUT_TAIL_BYTES` | limits of one `run_checks`, `run_command` or `run`: the time limit is also the most a call's `timeout` may ask for (a larger one is an error); an output over the size is shown as head and tail, the whole kept for `read_output`. The size also bounds an **MCP server's result**: a longer one is kept and shown as a first page within it (ADR 0090; it was 64 KiB). A folder agent served by `adam-agent` has 16 KiB. Whether a command that succeeds shows its output is **no variable**: it is the call's `output`, else the root agent file's `limits.output`, else the tool's own default ([agent files](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#agent-and-subagent-files-instructionsmd-subagentsmd-agentmd), ADR 0090 slice T3) | `900`, `16384` |
| `BACKGROUND_COMMANDS_MAX` | commands of one run that keep running (`start_command`) at once, 1 to 16; `0` is refused: exit 78 naming the variable | `4` |
| `BACKGROUND_COMMAND_MAX_SECS` | how long such a command may run before it is stopped, 60 to 86400; `0` is refused (exit 78) | `3600` |
