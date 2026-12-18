# Overview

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
