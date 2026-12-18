# Errors

With `PERSON_MODE` `optional` or `required`, `ToolEnv::workspaces_for(ctx)` gives each verified person their own git mirrors
(`git/p-<label>/...`). A run with no verified person gets a permanent error, never the shared mirror. With
`off` nothing changes ([the page](../../../.agents/docs/reference/person-mirrors.md)). With `PERSON_LEASE_KEY_FILE` it asks GitHub as the person first ([how](../../../docs/reference/coder-agent.md#what-the-person-may-do-on-a-repository)).

## Errors

The library errors it composes are classified (see
[`adam-error`](../../../crates/adam-error/README.md)); this crate adds `ConfigError`
(`Invalid`: the same environment never works; it lists every problem and never
a secret). A component of the process that stops while still needed (the server
or the workers) is an `adam_host::HostError`, which names the component and is
`Internal`.
