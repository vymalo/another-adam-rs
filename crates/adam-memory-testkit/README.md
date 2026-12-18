# adam-memory-testkit

The conformance suites of [`SiMemory`](../adam-memory/README.md), `Memory` and `Evidence`, as the macros `si_memory_conformance!`, `memory_conformance!` and `evidence_conformance!`. Also `promotion_conformance!` (the pure promotion rule), `promotion_pass_conformance!`, `reviewer_conformance!` with the test reviewers, and the doubles the suites must reject. Not published: it is test code.

ADR 0081 decisions 4, 5 and 10, slices M1 and M2a. A double that answers another scope, or writes twice for one key, fails the suite. The evidence suite is ADR 0093 slice S2, the promotion suite S3, the reviewer suite S4.

## Pages

- [Using it](docs/using.md): L1 and L2.
- [Evidence and availability](docs/evidence.md).
- [Plans](docs/plans.md): the fixtures the macros build.
- [Forgetting cases](docs/forgetting.md).
- [Promotion and reviewer suites](docs/promotion.md).
- [The pass suite](docs/pass-suite.md).
- [The stronger tests](docs/stronger.md) and [their races](docs/races.md).

Older sections (what each case proves, the doubles): [last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-memory-testkit/README.md).
