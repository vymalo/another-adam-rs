# Write an agent: the `limits:` key

Part of [frontmatter](frontmatter.md).

| Key | Meaning |
|---|---|
| `max_inline_upload_bytes` | root only: the largest file sent inline (`uploads/v1`; a larger one asks for a slot), 1 to 268435456 (256 MiB) |
| `max_turns`, `max_tool_calls`, `max_history_tokens` | the run's caps |
| `max_output_tokens` | the output cap this agent asks for, at least 1. Absent: its preset's, the profile's, then 128,000, clamped to the model's limit and window (ADR 0064) |
| `max_parallel` | tool calls of one turn at once, 1 to 32; it lowers the deployment's `MAX_PARALLEL_TOOL_CALLS` |
| `max_open_sessions`, `max_working_sessions`, `max_session_rounds` | root only: with a subagent the agent also offers sessions over A2A, and these lower the card's `maxOpen`. They lower `SESSION_MAX_OPEN`, `SESSION_MAX_WORKING` and `SESSION_MAX_ROUNDS` for the sessions this agent starts, never raise them |
