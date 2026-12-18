# Errors (4)

The typed errors it looks for are `StoreError`, `OpenAiConfigError`,
`WorkspaceError`, `RuntimeError`, `HostError`, `AgentFilesError` and the assembly's (including an MCP server
that is down: 69). Because the walk goes
outside in, an unreachable Postgres is 69 although an `io::Error` is at the
bottom of its chain. The values are BSD `sysexits.h`'s, *unverified* (from
memory).

At run time, tool failures are flattened once where they cross to the model:
a `WorkspaceError` or `AcpError` becomes `ToolError::Transient` when
`is_retryable()` and `ToolError::Permanent` otherwise, with the chain printed
once (`adam_error::report`) and then scrubbed.
