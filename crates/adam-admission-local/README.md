# adam-admission-local

The in-process `Admission` of adam-rs: one ceiling, held by one process. A `tokio::sync::Semaphore`
per pool and per conversation, and one token bucket for a model's tokens per minute.

## Parts

- [What it does](docs/what-it-does.md), [more](docs/what-it-does-2.md)
- [Scope, Environment, Tests](docs/scope.md), [more](docs/scope-2.md)
