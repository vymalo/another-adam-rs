# Concepts: host roles

Part of [concepts](../concepts.md).

One process can be the control plane (the network front), the workers (the loops that claim runs), or both. `Role` is
a closed enum (`all`, `control-plane`, `worker`); `adam-host` supervises the role's components, and `adam-service`'s
`serve` is the whole process for every binary. See
[processes and roles](../../architecture/05d-processes-and-profiles.md#processes-and-roles).
