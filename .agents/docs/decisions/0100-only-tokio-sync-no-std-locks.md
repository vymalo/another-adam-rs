# 0100: the evidence, the survey and the gates

For people: [0100. Only `tokio::sync`: no lock, once-cell or channel of `std` anywhere](../../../docs/decisions/0100-only-tokio-sync-no-std-locks.md),
which states the decision. This page holds how the workspace was surveyed, how each kind of site was converted, what to
check when a site is added, and how the refusal was proven. Surveyed at `origin/main` `7aa92beb` on 2026-11-29.

## The survey (before the change)

| Kind | Command at `7aa92beb` | Result |
|---|---|---|
| Files with a `std` `Mutex` or `RwLock` | `git grep -lE 'std::sync::(\{[^}]*\b(Mutex\|RwLock)\b\|Mutex\|RwLock)\|Mutex as StdMutex' -- 'crates/*.rs' 'bin/*.rs'` | 136 |
| `Mutex<`, `Mutex::new`, `StdMutex` outside tokio's | `git grep -nE '\bMutex<\|Mutex::new\|Mutex::default\|StdMutex'` minus `tokio::sync::Mutex` | 532 lines |
| `OnceLock` | `git grep -nE '\bOnceLock\b'` | 48 lines (a `static` in 20 test or testkit files, a field in `adam-runtime`'s `seal.rs` and three test rigs, and the one `#[tool]` generates) |
| `LazyLock` | `git grep -nE '\bLazyLock\b'` | 15 lines, all in `adam-export` (`facets.rs`, `scrub.rs`) |
| `Once` | `git grep -nE 'Once::new'` | 1 (`adam-mcp-testkit`'s `logs.rs`) |
| `std::sync::mpsc` | `git grep -nE 'std::sync::mpsc'` | 7 files: `adam-hook-exec` (`program.rs`), `adam-assembly` (`dev.rs`), `adam-otel` (`install.rs`, `tests/export.rs`), `adam-code-tools` (`shell.rs`), and the two `binary.rs` tests of `run-signer` and `adam-egress`; plus `adam-workspace`'s `safe_fs/race.rs` test |
| `parking_lot`, `once_cell`, `lazy_static`, `blocking_*` | `git grep -nE 'parking_lot\|once_cell\|lazy_static\|blocking_(lock\|read\|write\|send\|recv)'` | none in code (two test names that say "blocking send") |

## How each kind was converted

| Site | Became | Where to read it |
|---|---|---|
| A field `Mutex<T>` read by getters and setters | `adam_cell::Cell<T>`, `with` / `read` / `get` / `set` | everywhere; the first is `crates/adam-core/src/store/memory.rs` |
| A guard held to the end of a function (`let mut inner = self.inner.lock()...`) | `self.inner.with(\|inner\| { ... })` over the rest of the block | `crates/adam-core/src/store/memory.rs`; every `return` and `?` of such a block was read (see below) |
| A helper `fn lock(&self) -> MutexGuard` | removed; its callers go to the cell | `crates/adam-a2a/src/memory.rs`, `crates/adam-model/src/mock.rs`, `crates/adam-store-testkit/src/fault.rs` |
| `T` that is only `Send` (a connection) | `Arc<tokio::sync::Mutex<Connection>>`, `lock_owned().await`, the guard moved into `spawn_blocking` | `crates/adam-store-sqlite/src/lib.rs` (`blocking`) |
| `T` that holds boxed futures | `tokio::sync::Mutex`, awaited where the slot is filled and read | `crates/adam-llm-agent/src/agent.rs` (`early_slot`) |
| A `static Mutex` | `adam_cell::Lazy<Cell<T>>` | `bin/adam-coder/src/kept.rs` (`KEEP_LOCK`, `WARNED`), `crates/adam-engine/src/engine.rs` (`LIVE_IDS`) |
| `static OnceLock<T>` | `OnceCell<T>` with `const_new()`, read with `adam_cell::get_or_init(&X, ...)` | the tests of `adam-memory`, `adam-run-cert-broker`, `adam-code-tools-testkit`; `adam-workspace`'s `git_gate.rs`, `environment.rs`, `slot_dir.rs`, `testing_sandbox.rs` |
| The `OnceLock` of `#[tool]`'s expansion | `#krate::__private::OnceCell` and `get_or_init` | `crates/adam-macros/src/expand.rs`, `crates/adam-llm-agent/src/private.rs` |
| `LazyLock<Regex>` | `thread_local!`, read with `with(Clone::clone)` (a `Regex` clones cheaply) | `crates/adam-export/src/facets.rs`, `scrub.rs` |
| `Once` | a `OnceCell<()>` and `get_or_init` (the body is idempotent: a second `set_global_default` is refused) | `crates/adam-mcp-testkit/src/logs.rs` |
| The reader-writer lock of the redactor | one `Cell` (`read` for a scan, `with` for a change) | `crates/adam-code-tools/src/redact.rs` |
| `std::sync::mpsc` in a test, answer awaited in an async test | `tokio::sync::oneshot` and `tokio::time::timeout` | `crates/adam-otel`, `crates/adam-code-tools/src/shell.rs` |
| `std::sync::mpsc` in a sync test | `unbounded_channel` and a `Runtime::block_on(timeout(recv))` of the test's own | `bin/run-signer/tests/binary.rs`, `bin/adam-egress/tests/binary.rs` |
| The watcher thread's channel | `tokio::sync::mpsc::unbounded_channel` and a current-thread runtime that thread owns | `crates/adam-assembly/src/dev.rs` (`watch`, `reload_when_quiet`) |
| The hook adapter's reply channels and write queue | `AnswerSlot` (a `Cell<Option<Answer>>` and the waiter's `Thread`, `park_timeout`) and `Queue` (a bounded `VecDeque` in a `Cell`, the writer thread parked while it is empty) | `crates/adam-hook-exec/src/program.rs` |

## What to check when a site is added or moved

1. `cargo clippy --workspace --all-targets --locked -- -D warnings` (with the features of CLAUDE.md): a `disallowed-types`,
   `disallowed-methods` or `disallowed-macros` warning is the answer. Nothing allows one: there is no `#[allow]` for these
   lints in the workspace (`git grep -n 'disallowed' -- '*.rs'` is empty).
2. **A `return`, `?`, `break` or `continue` inside a `with` or `read` closure leaves the closure, not the function.** When
   a block that held a guard is wrapped, check that the closure is the whole rest of the function (then the value it
   returns is the function's) or that the early exit is decided after it. The audit of this change: a script listed every `.with(` or
   `.read(` closure of the diff whose body names `return`, `break`, `continue` or `?` (61 of them) and whether the
   closure ends a function body; the 11 that did not were read, and the ones that sat in a block that is not a function body (`adam-admission-local`'s `acquire_seat` and `take_tokens`,
   `adam-acp`'s `Cmd::Prompt`, `adam-code-tools`'s `person.rs`, `adam-hook-exec`'s `request`, the repository fake of
   `bin/adam-coder/tests/common/mod.rs`) were rewritten to decide after the closure.
3. `T: Send + Sync` for a `Cell`. A compile error that says a type "cannot be shared between threads safely" at a
   `Cell` is the sign of a `Send`-only value: a `tokio::sync::Mutex`, or a `Sync` bound in the signature (and a
   note in the crate's README).
4. A closure cannot return a borrow of the state: `lifetime may not live long enough` at a `with`/`read` means the result
   needs an owned copy (`.cloned()`, `.collect::<Vec<_>>()`).

## Gates and what was seen

The commands of CLAUDE.md "Commands": `cargo fmt --all --check`; both `cargo clippy` lines; `cargo test --workspace --doc
--locked`; `cargo nextest run --workspace --locked --features ...`; `node tools/docs-check/check-docs.mjs`. The database
suites (`ADAM_TEST_POSTGRES_URL`, `ADAM_TEST_MONGODB_URI`, Redis, the cluster tests) skip without their variable (Rule 7) and
need a Docker daemon: they were not run where this change was written, and CI's `ADAM_TEST_REQUIRE_DB=1` runs them.

*Proven 2026-11-29*: a scratch module in `adam-budget` with `use std::sync::{Mutex, OnceLock}`, a
`static OnceLock`, `std::sync::mpsc::channel()` and `Mutex::blocking_lock()` raised eight `disallowed` warnings from
`clippy.toml`; the module was removed.
