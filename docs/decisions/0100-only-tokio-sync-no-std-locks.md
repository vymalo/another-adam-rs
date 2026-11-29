# 0100. Only `tokio::sync`: no lock, once-cell or channel of `std` anywhere

Status: **Accepted** (2026-11-29). The owner's rule, given in the session
<https://claude.ai/code/session_011WiJDpScs3rscaRKSiuPd1> and quoted below. The same rule was applied the same day to
`vymalo/another-agentic-system` (ADR 0115, PR 765), to `vymalo/another-agentic-platform` (AD-081, PR 260) and to
`skyengpro/another-backend` (ADR-0056, PR 306); this record adopts it here, and the patterns below are theirs. The
evidence (the survey at the commit before the change, the order of the work, each proof) is on the agent page:
[0100, the evidence](../../.agents/docs/decisions/0100-only-tokio-sync-no-std-locks.md).

The owner, 2026-11-29: *"Ensure no backend uses std's sync:* too. Only tokio"* and, asked whether statics and locks in
code with no `await` were in scope, *"Everything, no exceptions"*.

## Answer

No `std::sync` synchronisation primitive in this workspace: not a `Mutex`, `RwLock`, `Condvar`, `Barrier`, `Once`,
`OnceLock`, `LazyLock`, `mpsc` or `PoisonError`, in code, tests, test kits, examples or generated code. Not `parking_lot`,
`once_cell::sync` or `lazy_static` either. `Arc`, `Weak` and atomics stay: they are not locks. No `blocking_lock`,
`blocking_read`, `blocking_write`, `blocking_send` or `blocking_recv` of tokio's own: a thread never blocks on a tokio
primitive. `clippy.toml` refuses each of them, so the build says no.

| State | Replacement |
|---|---|
| Touched by code with no `await` (a `Drop`, a callback, a plain getter, a non-async method of a port, a fake, a captured log) | `adam_cell::Cell<T>`: a `tokio::sync::watch` channel with no receiver, changed in place with `send_modify` and read with `borrow`. `with(\|state\| ...)` takes a closure, so the state is never held across an await; `T` is `Send + Sync` |
| Held by async code, or `T` is only `Send` (a database connection, a boxed future) | `tokio::sync::Mutex`, awaited. `adam-store-sqlite`'s connection is one, locked on the runtime and moved owned into the blocking task |
| A counter, a flag | an atomic |
| A `static` computed once | `tokio::sync::OnceCell`, filled by `adam_cell::get_or_init` where there is no await (`init` must be idempotent: two threads that arrive together both run it); `adam_cell::Lazy` for a `static` that is built on first use |
| A pattern in a crate that stays free of async and I/O (`adam-export`) | `thread_local!`: each thread compiles its patterns once, on first use. No lock and no tokio, so the crate gains no dependency |
| A signal to another thread | `tokio::sync::mpsc`, `oneshot`, `watch`, `Notify`; a thread of a test that must wait on one waits inside `Runtime::block_on`; a production thread that owns a hook or a watcher waits for a value in a `Cell` and parks (`std::thread::park_timeout`), which is a thread's own sleep and not a lock |

## Context

This workspace had `std::sync` primitives in 136 files (*verified 2026-11-29 at `7aa92beb`, the head before this change*:
`git grep -nE 'std::sync::(\{[^}]*)?(Mutex|RwLock|OnceLock|LazyLock|Once|mpsc)' -- crates bin` names them):

- **Fakes and test kits**: the in-memory `MemoryStore`, the mock model, the fake Kubernetes API, the scripted agents
  and the captured logs of nearly every test binary. A `Mutex` read from plain setters and getters, from `Drop`s, and
  from `async` methods of a port.
- **Production state** that is touched for a moment and never across an await: the redactor's registry, the
  `LiveAssembly` registry, the admission buckets, the run replay buffer, the image and note caches, the language
  servers' and background commands' tables.
- **Statics**: `OnceLock`s for a temporary directory, a mock server or a path, `LazyLock<Regex>` in `adam-export`, a
  `Once` for a log subscriber, and the `OnceLock` that `#[tool]` generated into every user crate.
- **Threads that wait**: the hook program adapter (`adam-hook-exec`), the file watcher of `LiveAssembly`, and a few
  test threads, on `std::sync::mpsc`.

The owner's reasons are a single family of primitives with one behaviour (no poisoning, no thread blocked on a lock the
runtime owns), and one lint that can say *no*.

## Decision

1. The rule and the table above, with no exception.
2. **A new crate, `adam-cell`**, a leaf over tokio's `sync` feature (`Cell`, `Lazy`, `get_or_init`, `OnceCell`). Every
   crate that changes state from synchronous code depends on it. Crates that stay free of tokio take a `thread_local!`
   instead (`adam-export`).
3. **The build refuses a return.** `clippy.toml` lists each type, method and macro under `disallowed-types`,
   `disallowed-methods` and `disallowed-macros`, each with a reason that points here; CI's
   `cargo clippy ... -D warnings` turns a use into an error. *Proven once, 2026-11-29*: a scratch module with a
   `std::sync::Mutex`, an `OnceLock`, `mpsc::channel()` and `blocking_lock()` raised the `disallowed` warnings, and was
   removed.
4. **`tokio`'s `sync` feature** is already named once, in the root `[workspace.dependencies]`.

## Consequences

- **Built by this change.** The crate `adam-cell`; every `std::sync::Mutex` and `RwLock` became a `Cell` or an awaited
  `tokio::sync::Mutex`; the `OnceLock`s and the `Once` became `OnceCell`s; `adam-export`'s `LazyLock`s became
  `thread_local!`s; the `std::sync::mpsc` of the hook adapter, the watcher and the tests became a parked wait on a
  `Cell`, a tokio channel inside a runtime of the thread's own, or `oneshot`.
- **API changes** (each is in the README of its crate):
  - `adam_plugin::Audit<W>` now needs `W: Write + Send + Sync` (a `Cell` lends `&W` to every thread).
  - `adam_workspace::safe_fs::race::on_checkpoint` (feature `test-util`) takes a closure that is also `Sync`.
  - `adam_llm_agent::__private` also exports `OnceCell` and `get_or_init`, which the code `#[tool]` generates names:
    a crate that names another path with `#[tool(crate = ...)]` must reach them through its own `__private`.
  - `adam_device_state::FakeDevice`'s `Debug` no longer prints the readings.
  - The test doubles that exposed a `Mutex` field now expose a `Cell` field (`adam-export-testkit`'s `SharedBuffer`
    keeps it private).
  - No port trait changed: no required method was added and no bound of a trait was tightened.
- **A `Cell` is not a `Mutex`.** It needs `T: Send + Sync` (a boxed future or a connection goes behind a
  `tokio::sync::Mutex`); a closure cannot return a borrow of the state (return an owned copy, or run the work inside
  `with`); `with` on the same cell from inside its own closure deadlocks, as a second `lock()` would; and an early
  `return` inside the closure leaves the closure, so a function that held a guard and returned from the middle now
  returns a value from the closure and decides after it.
- **A panic no longer poisons.** The old code took poisoned locks over (`unwrap_or_else(PoisonError::into_inner)`);
  tokio's primitives never poison, so the same recovery is now the only behaviour.
- **A thread that waits.** The hook adapter's caller thread and the watcher thread no longer block on a `std` channel;
  they park with a timeout while another thread delivers the value into a `Cell`. That is a thread's sleep, as before:
  the hook methods are synchronous, and a hook call has always held its thread until the program answered or the
  deadline passed.
- **Not covered:** `.agents/skills/rust-skills/checks`, a vendored skill's sample crate outside the workspace (never
  hand-edited), and `parking_lot`, `once_cell` or `std` locks that third-party crates use inside themselves.

## Alternatives rejected

- **`parking_lot` or a `std` lock "for the sync parts".** The owner said *no exceptions*.
- **A `tokio::sync::Mutex` everywhere, with `blocking_lock` in synchronous code.** `blocking_lock` blocks a runtime
  thread on a lock, which is the thing the rule is for. A `Cell` never waits for another holder across an await.
- **`std::sync::mpsc` kept for the hook adapter's threads, as an exception.** *Everything, no exceptions.* The
  replacement is a `Cell` and a parked thread, which needs no runtime.
- **`LazyLock` kept for `adam-export`'s patterns.** The crate does no I/O and starts no runtime; a `thread_local!` costs
  one compile per thread and adds no dependency.
