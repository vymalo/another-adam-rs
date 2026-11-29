# adam-cell

State that code with no `await` changes in place, with no lock of `std`'s (ADR 0101).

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

| `get_or_init(&once_cell, \|\| value)` | `OnceCell::get_or_init` for code with no `await`: the `init` runs at most once, even when threads arrive together |
| `Lazy::new(\|\| value)` | A `static` filled on first use (`static X: Lazy<Cell<u32>> = Lazy::new(\|\| Cell::new(0))`), read through `Deref`; the function runs at most once, as for `get_or_init` |
| `OnceCell` | `tokio::sync::OnceCell`, re-exported, for a `static` (`OnceCell::const_new()`) |

## Rules

- **Never held across an await.** `with` takes a closure, so the state cannot leave it. Calling `with` on the same
  cell inside its own closure deadlocks, as locking a mutex twice does; two different cells are fine.
- **`T: Send + Sync`.** A `watch` channel lends `&T` to readers on any thread. A value that is only `Send` (a
  database connection, a boxed future) goes behind an awaited `tokio::sync::Mutex`.
- **No poisoning.** A panic in the closure leaves the state as the closure left it.
- **`get_or_init` runs `init` at most once.** It is `OnceCell::get_or_init` over an `async` block that has no
  await, polled by hand: the winner finishes on its first poll, and a thread that arrives meanwhile `yield_now`s
  until the value is there. `init` must not call `get_or_init` on the same cell (it would wait for itself).
  Nothing waits on a lock.
- **No blocking.** There is no `blocking_lock` anywhere: `clippy.toml` refuses it.

Tests: `cargo test -p adam-cell`.
