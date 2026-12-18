# adam-memory-testkit: the stronger tests

Feature `stronger` (off by default): the property and race suites of ADR 0095 slice T6, in `adam_memory_testkit::stronger`. Run `cargo xtask ci stronger --only memory` (or `redis`, `postgres`, `mongodb`).

| Port | Model | Property macro | Race macro |
|---|---|---|---|
| `Memory` (L2) | `stronger::lessons::Model` | `memory_properties!(make[, available])` | `memory_races!` |
| `SiMemory` (L1) | `stronger::problems::Model` | `si_memory_properties!` | `si_memory_races!` |
| `Evidence` | `stronger::evidence::Model` | `evidence_properties!` | `evidence_races!` |

`make` is what the port's conformance macro takes. The model is plain Rust written from the port's contract, **not** from an in-process adapter.

A property plays `ADAM_TEST_CASES` random sequences of `ADAM_TEST_MAX_OPS` operations against adapter and model and compares every answer and the final state. A failing sequence is shrunk and printed with its replay line: `ADAM_TEST_SEED=<seed> ADAM_TEST_CASES=1`. Bounds are small, so a sequence meets every limit.

A race case starts `ADAM_TEST_RACE_WORKERS` writers (32) behind a barrier on two handles of one store, for `ADAM_TEST_RACE_ROUNDS` rounds (20). Build each handle with fewer connections than workers. [The invariants](races.md).

## Mutants

`stronger::mutants` holds adapters the suites must reject: `Mutation::AfterTheWrite` (writes, then counts) and `CheckThenWrite` (counts, pauses, writes). `tests/stronger_mutations.rs` asserts both fail. Properties catch the first. Only races catch the second.
