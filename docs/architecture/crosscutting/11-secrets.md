# Secrets

A secret reaches a process from its environment or from a file named by `${file:...}`, never from the configuration file. The server refuses to start without an A2A bearer token ([roles](../05d-processes-and-profiles.md)).

| Where | What holds |
|---|---|
| `adam-config` | `Settings` prints secrets and referenced values redacted; `effective` writes `<redacted>`. No error carries a value |
| Credential types | `StaticToken`, `ScopedToken`, `HostScoped` print `<redacted>` in `Debug` |
| `Redactor` (`adam-code-tools`) | replaces each registered secret and its Base64 form in tool results, errors, check progress and the final failure message |
| `Redactor` (`adam-mcp`) | registers every value `${VAR}` put into an MCP server's command, arguments, environment, URL or headers, in plain, URL-encoded and JSON-escaped form. Server errors and stderr pass through it |
| `StepIo` (`adam-llm-agent`) | redacts every string of a step's input and output, then cuts to 4 KiB and 8 KiB, so a cut leaves no half secret |
| `adam-coder` | `protect` hides each `${VAR}` an `mcp.json` names from run processes (`HidingEnvironment`) and registers its value |
| `adam-otel` | a bad endpoint errors naming the variable, never the value; a URL with a user name or password is refused |

A redactor replaces exact values. It is not a detector: a secret never registered, hashed or split across lines is not found.
