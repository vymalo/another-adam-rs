# adam-service

The A2A service shared by every agent binary: the run store chosen from `DATABASE_URL` (PostgreSQL, MongoDB or
SQLite), the runtime and its workers, the A2A router, cross-process notifications where the store has them, the
process's common configuration and its exit codes.

`adam-agent` is this crate plus the agent it serves, in one of two profiles: `chat`, and `coder` from `adam-coder`
(`Profile` and its two shared rules live in `profile`, ADR 0109). What differs (tools, files, credentials) stays in the
binary. This crate is the generic half of what `adam-coder` once held: the same components, order, drain and log
lines.

The binary reads its files and configuration, assembles its agent, and hands this crate the agent's name, its card
and a closure that registers it on the runtime. Nothing here knows what an agent does.

![Where the crate sits](sits.svg)

## Pages

- Start: [the process](docs/process.md) · [components and roles](docs/components.md) · [exit codes](docs/exit-codes.md)
- Model settings: [images](docs/images.md) · [urgency and background](docs/urgency.md) ·
  [peak hours and provider](docs/provider.md) · [batch and tier](docs/batch.md)
- [Memory promotion](docs/memory.md) · [Card extensions](docs/extensions.md) · [Features](docs/features.md)
- `A2A_RESOURCES` (on by default) and `A2A_RESOURCES_BEARER_TOKENS`: `resources/v1`, see [Card extensions](docs/extensions.md); `Agents::resources_of` gives the pools
- [Person](docs/person.md) · [The process's leaf](docs/leaf.md) · [The shared table and `config`](docs/config.md)

Older sections (API at a glance, environment, tests, `GET /internal/activity`):
