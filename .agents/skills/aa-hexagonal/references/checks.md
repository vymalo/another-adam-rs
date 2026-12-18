# The checks

Each rule fails a build, not a review (rule 15 only reports).

| Rule | Check |
|---|---|
| F1 | Headless browser test: p95 frame over 16.7 ms fails |
| F5, 6 | A benchmark per adapter; 20% slower than the last release fails |
| 1 | `scripts/rings.mjs` over `cargo metadata` |
| 2 | clippy `disallowed-methods`: `SystemTime::now`, `Instant::now`, `Uuid::new_v4`, `thread_rng`; rings: a domain crate has no async or I/O crate |
| 3 | A test per adapter crate calls `testkit::conformance` |
| 4 | clippy `unwrap_used`, `expect_used`, `panic` denied (`allow-*-in-tests`); a lib crate that depends on `anyhow` fails |
| 5 | Heavy crates (image, PDF, codecs) only in crates that depend on the pool; the testkit sends a cancelled job |
| 7 | grep: `static` with a lock or a cell outside the root; a `::builder(` call outside a root crate |
| 8 | clippy `disallowed-methods`: `std::env::var`, `var_os`, `vars`, allowed only in the root |
| 9 | The testkit records spans and fails on a call without `port.method` |
| 10 | Biome `noRestrictedGlobals` (`fetch`, `WebSocket`, `localStorage`, `indexedDB`) and `noRestrictedImports` (HTTP clients, parsers) |
| 11 | detekt `ForbiddenImport` (network, database); SwiftLint custom rule; an entry point Rust does not call fails |
| 12 | Regenerate, then `git diff --exit-code` |
| 13 | grep: `HashMap<String, Box<dyn` in a ports or facade crate fails |
| 14 | Workspace `unsafe_code = "forbid"`; xtask compares the crates that override it with a named list |
| 15 | xtask report of touched files over 800 lines; advisory, never fails |

A file lists every `#[allow]` of these lints; the check compares it with the code.

Biome and detekt options: *verified* 2026-12-18 (biomejs.dev, detekt.dev). SwiftLint: *unverified*.
