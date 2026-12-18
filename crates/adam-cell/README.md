# adam-cell

State that code with no `await` changes in place, with no lock of `std`'s (ADR 0101).

adam-rs's rule is `tokio::sync` and nothing else: no `std::sync::Mutex`, `RwLock`, `Condvar`, `Barrier`,
`Once`, `OnceLock`, `LazyLock` or `mpsc`, no `parking_lot`, `once_cell::sync` or `lazy_static`. Where the caller is async, an awaited
`tokio::sync::Mutex` is the lock. Where it is not (a `Drop`, a callback, a fake), use a `Cell`.

```rust
let seen = adam_cell::Cell::new(Vec::<String>::new());
seen.with(|v| v.push("a".to_owned())); // any thread, no await
assert_eq!(seen.get(), vec!["a".to_owned()]);
```

| Method | What |
|---|---|
| `with(\|s\| ..)`, `read(\|s\| ..)` | run a closure on the state in place, or read only |
| `get()`, `set(v)`, `replace(v)`, `take()` | copy (`T: Clone`) or replace the state |
| `get_or_init(&once_cell, \|\| v)` | `OnceCell::get_or_init` with no `await`: `init` runs at most once |
| `Lazy::new(\|\| v)` | a `static` filled on first use, read through `Deref` |
| `OnceCell` | `tokio::sync::OnceCell`, re-exported (`const_new()`) |

- **Never held across an await.** `with` takes a closure. `with` on the same cell inside its closure deadlocks;
  two different cells are fine.
- **`T: Send + Sync`**: a `watch` channel lends `&T` to any thread. A value that is only `Send` goes behind an
  awaited `tokio::sync::Mutex`.
- **No poisoning, no blocking** (`clippy.toml` refuses `blocking_lock`).
- `init` of `get_or_init` must not call `get_or_init` on the same cell: a thread that arrives meanwhile
  `yield_now`s until the value is there.

