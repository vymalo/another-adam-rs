# The stronger tests (feature `stronger`) (6)

`stronger::mutants` holds the adapters the suites must reject (`MutantMemory`, `MutantSiMemory`, `MutantEvidence`, each over
an in-process reference with no bound of its own): `Mutation::AfterTheWrite` writes, then counts, and a write that went over
stays written; `Mutation::CheckThenWrite` counts, pauses, then writes. `tests/stronger_mutations.rs` runs the properties and
the races against them and asserts they fail (the properties catch the first; only the races catch the second).
`tests/stronger_properties.rs` and `tests/stronger_races.rs` run the suites against the in-process references.
