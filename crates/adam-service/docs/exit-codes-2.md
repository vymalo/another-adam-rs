# Exit codes (2)

| Code | Name | Root cause |
|---|---|---|
| 0 | | clean shutdown after a signal |
| 78 | `EX_CONFIG` | `ConfigError`, `OpenAiConfigError`, `ServeError::NoCard`, `ServeError::ChildSessions`, `ServeError::AgentModes`, `ServeError::PersonKeys`, `ServeError::ActivityWithoutTokens`, or any error whose class is `Invalid` (including what a binary classifies with `exit_code_with`: a mistake in the agent's files) |
| 69 | `EX_UNAVAILABLE` | a `Transient`, `RateLimited` or `Conflict` error: the store, an MCP server |
| 71 | `EX_OSERR` | an `io::Error`, `ServeError::Bind`: a port that cannot be bound |
| 70 | `EX_SOFTWARE` | `HostError` (a component stopped, panicked or ended while still needed), a panicked task, a `Corrupt` or `Internal` error |
| 64 | `EX_USAGE` | not from the walk: a binary's `export` command line that `export::parse_args` refuses (feature `export`) |
| 1 | | anything else |

A `HostError` decides whatever its source is: an `io::Error` from the server is not a 71, and a store error
from a worker not a 69.
