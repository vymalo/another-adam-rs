# Errors (2)

A failure ends the process with one structured log line, `adam-coder failed`
(JSON on stdout, fields `error`, the whole scrubbed cause chain, and `code`),
and nothing on stderr. The exit code (`src/exit.rs`, `exit_code`) comes from
walking the `anyhow` chain from the outside in and taking the first match (the walk is
`adam_service::exit_code_with`, which knows the errors of the service; `src/exit.rs` adds the coder's own, a
workspace, the agent files and their assembly):
