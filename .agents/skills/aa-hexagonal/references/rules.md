# The rules

Checks: [checks](checks.md).

## Frames

- F1. A screen holds 60 fps: 16.7 ms a frame while it scrolls, zooms, pans or animates.
- F2. Three lanes: the web view draws, Rust computes on a worker pool, the GPU speeds up what Rust does ([lanes](lanes.md)).
- F3. Each kind of work is a port, with a facade over a cache, a CPU adapter and an optional GPU adapter.
- F4. The GPU is optional. With no GPU, or a job that does not fit, the CPU answers.
- F5. CI proves the frame rate and each adapter's budget.

## Code

1. Dependencies point inward: domain, then ports, then adapters, then one root per binary.
2. The domain does no I/O. Clock, randomness and ids are ports.
3. Every port has an in-memory adapter and a conformance testkit that every adapter runs.
4. Each port has its own error enum (`thiserror`). Libraries use no `anyhow`. Only tests and the root may panic.
5. CPU work never runs on an async thread. A caller can cancel every long job.
6. Every hot path has a benchmark with a budget.
7. Builders sit beside their facade. Only the root calls them. No global mutable state.
8. The root reads config once into a typed struct. Nothing else reads the environment.
9. Every port call opens a tracing span named `port.method`. Spans stay local; no timer exports them.
10. TypeScript draws event slices and forwards raw input, in every web app. Sign-in, API clients and business rules live in Rust, in wasm on the web.
11. Kotlin and Swift are thin platform adapters that Rust calls.
12. Generated contracts are the only types that cross a language. Nobody edits them by hand.
13. Generics, a closed enum or a cargo feature pick the adapter. No runtime registry.
14. `unsafe` lives only in named FFI adapter crates. Every other crate forbids it.
15. Split a file over 800 lines when you touch it, in the same pull request.
