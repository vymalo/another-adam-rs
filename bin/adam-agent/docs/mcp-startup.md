# MCP startup: instructions, timeouts, prompts

- What a server says at initialize is appended to the instructions once, at startup.
- `timeoutSecs` and `connectTimeoutSecs` set its timeouts, capped by `MCP_MAX_CALL_SECS`.
- Its prompts are commands `<server>__<prompt>`, on the card, expanded when a message names one.

A control plane connects no server and refuses a message naming such a prompt (`invalid params`, one warning at start). The `dev/agents/painter` folder and `dev/painter-e2e.sh` show all three on a mock. See [`mcp.json`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#timeouts-instructions-and-prompts).

A server that is down at startup is exit 69, so a supervisor restarts the process. A mistake in the files or policy is 78. A tool call that fails later is an error result the model reads.

Back to [adam-agent](../README.md).
