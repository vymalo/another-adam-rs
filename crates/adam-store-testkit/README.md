# adam-store-testkit

The conformance suite every `adam_core::Store` must pass, plus two `Store` wrappers for tests: one injects faults, the
other counts calls and the state bytes that cross it.

The **testkit** of the store port in [`adam-core`](../adam-core/README.md). Adapter crates list it as a
dev-dependency and run the same cases, so "passes the testkit" means "behaves like every other store". It is used from
tests, not at run time. To add a backend, see [the testing guide](../../docs/how-to/testing/adding-a-backend.md).

One Cargo feature, `stronger`: the model and property suite (adds `proptest`).

| Variable | Sets |
|---|---|
| `ADAM_TEST_SEED`, `ADAM_TEST_CASES`, `ADAM_TEST_MAX_OPS` | the property suite |
| `ADAM_TEST_RACE_ROUNDS`, `ADAM_TEST_RACE_WORKERS` | the race load, and the six race cases of `store_conformance!` (`Load::smoke(n)`: `n` workers, one round when unset; ADR 0095 T7) |
| `ADAM_TEST_REQUIRE_DB=1` | a skipped suite fails (`adam_core::testing`) |

`store_properties!` also generates `store_agrees_with_the_model_on_a_body_collected_then_retried`: a `gc_body` naming a
generation other than the head's must leave the head's rows, so a resent append does not find them gone. It also
generates `store_agrees_with_the_model_on_a_pinned_adoption_after_a_lapsed_lease`: a pinned claim takes a run whose
owner's lease ran out, and the claimant becomes its owner.

`cargo xtask ci stronger` runs every store crate's stronger targets with one printed seed (`--quick`, `--full`,
`--only <adapter>`). `.github/workflows/stronger.yml` runs it on `main` and `fix/tests/**`.

## Pages

[Conformance cases](docs/cases.md) · [Claims and leases](docs/claims.md) · [Wire faults and kills](docs/faults.md) ·
[Wrappers](docs/wrappers.md)
