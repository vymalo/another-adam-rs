# Cross-cutting concepts

Infrastructure sits behind ports. State is synchronized with `tokio::sync` only. Every error carries a class. Plugins decide at fixed points of the loop.

| Page | Holds |
|---|---|
| [Ports of the core](crosscutting/01-ports-of-the-core.md) | store, model, A2A, events, tools |
| [Ports of the coder](crosscutting/05-ports-of-the-coder.md) | workspace, code host, environment, admission |
| [Ports of memory and export](crosscutting/06-ports-of-memory-and-export.md) | memory, runs out |
| [Synchronization](crosscutting/02-synchronization.md) | `tokio::sync`, `adam_cell` |
| [Errors](crosscutting/03-errors.md) | `ErrorClass` and what each class does |
| [Plugins and hooks](crosscutting/04-plugins-and-hooks.md) | decision points |
| [Resource governance](08a-resource-governance.md) | admission, confine |
| [Configuration, secrets and telemetry](08b-configuration-secrets-and-telemetry.md) | the loader, redaction, OTLP |

## Rules every port follows

* No implementation type in a trait signature; a driver error is a boxed `source`.
* A store passes `store_conformance!`. To add a backend, implement `Store` and add one line ([testing](../how-to/testing/adding-a-backend.md)).
* The guarantee is the version CAS in `Store::commit_run`, not the lease.
