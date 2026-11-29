# adam-cell

State that code with no `await` changes in place, with no lock of `std`'s (ADR 0100).

adam-rs's rule is `tokio::sync` and nothing else for synchronisation: no `std::sync::Mutex`, `RwLock`,
`Condvar`, `Barrier`, `Once`, `OnceLock`, `LazyLock` or `mpsc`, no `parking_lot`, `once_cell::sync` or
`lazy_static`. An awaited `tokio::sync::Mutex` is the lock where the caller is async. Where it is not (a `Drop`, a
callback, a plain getter, a non-async method of a port, an in-memory fake), a `Cell` is the state.

```rust
let seen = adam_cell::Cell::new(Vec::<String>::new());
seen.with(|v| v.push("a".to_owned())); // from any thread, no await
assert_eq!(seen.get(), vec!["a".to_owned()]);
```

| Method | What |
|---|---|
| `Cell::new(value)` | A cell holding `value` (`Default` too) |
| `with(\|state\| ...)` | Runs the closure on the state in place and returns its result (`watch::Sender::send_modify`) |
| `read(\|state\| ...)` | Runs the closure on the state, read only (`borrow`) |
| `get()` | A copy of the state (`T: Clone`) |
| `set(value)`, `replace(value)`, `take()` | Replace the state; `replace` returns the old one, `take` leaves the default |

| `get_or_init(&once_cell, \|\| value)` | `OnceCell::get_or_init` for code with no `await`: the `init` runs at most once per winner and must be idempotent (see below) |
| `Lazy::new(\|\| value)` | A `static` filled on first use (`static X: Lazy<Cell<u32>> = Lazy::new(\|\| Cell::new(0))`), read through `Deref`; the function must be idempotent, as for `get_or_init` |
| `OnceCell` | `tokio::sync::OnceCell`, re-exported, for a `static` (`OnceCell::const_new()`) |

## Rules

- **Never held across an await.** `with` takes a closure, so the state cannot leave it. Calling `with` on the same
  cell inside its own closure deadlocks, as locking a mutex twice does; two different cells are fine.
- **`T: Send + Sync`.** A `watch` channel lends `&T` to readers on any thread. A value that is only `Send` (a
  database connection, a boxed future) goes behind an awaited `tokio::sync::Mutex`.
- **No poisoning.** A panic in the closure leaves the state as the closure left it.
- **`get_or_init` can run `init` twice.** When two threads arrive together on an empty `OnceCell`, both run
  `init` and the loser's value is dropped, so `init` must be idempotent. A compiled pattern, a generated key
  pair or a `create_dir_all` is; a process-wide registration is not (check for what it makes first).
- **`get_or_init` may yield its thread, never block it.** A `tokio::sync::OnceCell` reads as empty for the few
  instructions in which another thread is storing its value; the loser keeps its value and `yield_now`s until that store
  ends. Nothing waits on a lock.
- **No blocking.** There is no `blocking_lock` anywhere: `clippy.toml` refuses it.

Tests: `cargo test -p adam-cell`.
