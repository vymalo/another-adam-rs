//! ADR 0095, slice T6: the stronger tests of the three memory ports (`Memory`, `SiMemory`, `Evidence`).
//!
//! The same shape as `adam-store-testkit`'s T1 and T2, behind the cargo feature `stronger`:
//!
//! * a pure **reference model** per port ([`lessons::Model`], [`problems::Model`], [`evidence::Model`]), written from
//!   the ports' documented contract and not from an adapter: an in-process reference is an adapter under test like
//!   the others;
//! * an **operation generator** per port (proptest strategies) and a runner that plays a seeded random sequence
//!   against the adapter and the model, compares every answer after every step and the whole state at the end, and
//!   shrinks a failing sequence. [`memory_properties!`](crate::memory_properties),
//!   [`si_memory_properties!`](crate::si_memory_properties) and
//!   [`evidence_properties!`](crate::evidence_properties) write the tests;
//! * **race** cases ([`races`]): the audience limit, the scope limit, the attempt limit and the idempotent writes,
//!   under [`Load::workers`](races::Load) writers (32 by default, more than a pool has connections), written by
//!   [`memory_races!`](crate::memory_races), [`si_memory_races!`](crate::si_memory_races) and
//!   [`evidence_races!`](crate::evidence_races).
//!
//! **Seeds.** A case is a pure function of its seed: `ADAM_TEST_SEED=<seed> ADAM_TEST_CASES=1` replays exactly the
//! case a failure printed (case 0's seed *is* `ADAM_TEST_SEED`). **Counts.** `ADAM_TEST_CASES` (default 32) and
//! `ADAM_TEST_MAX_OPS` (default 20), the knob of the store suites (`sh tools/stronger-tests.sh --quick|--full|--deep`);
//! the race load is `ADAM_TEST_RACE_WORKERS` (32) and `ADAM_TEST_RACE_ROUNDS` (20).

pub mod evidence;
pub mod lessons;
pub mod mutants;
pub mod problems;
pub mod races;
mod seeds;

pub use seeds::{Failure, fresh};
