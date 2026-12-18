# Testing: which suite owns which invariant

Part of [the stronger tests](the-stronger-tests.md). Each invariant is held twice, at two sizes, never a third time
(ADR 0095, slice T7).

| Suite | Runs | Holds |
|---|---|---|
| `store_conformance!` (and the memory and evidence macros) | every pull request, every adapter you write | the contract, one example per rule, a small race per concurrent rule (16 writers, or 8 or 4 workers, one round) |
| `store_races!`, `memory_races!`, `si_memory_races!`, `evidence_races!` | `stronger`: `main`, `fix/tests/**`, your machine | the same rules at `ADAM_TEST_RACE_WORKERS` workers (32) over `ADAM_TEST_RACE_ROUNDS` rounds, on two handles with fewer connections than workers |
| an adapter's own test (`tests/concurrency.rs` of PostgreSQL) | every pull request | what only that adapter has: its locks and SQL |

The conformance races take the same two knobs, so `--quick`, `--full` and `--deep` scale them too. A race that a
`stronger` case already holds at a larger size is not written again as an adapter test.
