# Synchronization

Only `tokio::sync` synchronizes state (ADR 0101). `clippy.toml` lists `std::sync` locks, `std::sync::mpsc`, `parking_lot` and `once_cell::sync` as disallowed types in code, tests, test kits and build scripts, so `cargo clippy -D warnings` fails on one.

| The state is | Use |
|---|---|
| held by async code | `tokio::sync::Mutex` or `RwLock` |
| changed by code with no `await` (a `Drop`, a callback, a getter, a non-async port method, an in-memory fake) | `adam_cell::Cell`, a `watch` channel as a cell. `with` takes a closure, so state never crosses an `await` |
| a one-time static | `tokio::sync::OnceCell` via `adam_cell::get_or_init` where there is no `await`, or `adam_cell::Lazy` |
| owned by one task | a `tokio::sync::mpsc` channel |

`adam-cell` is the only crate with a hand-written cell. Most crates depend on it ([the core](../05a-core.md)).
