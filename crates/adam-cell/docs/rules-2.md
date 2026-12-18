# Rules (2)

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
