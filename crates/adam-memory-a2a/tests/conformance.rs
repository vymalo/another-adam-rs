//! `A2aPass` against the conformance suite of `PromotionPass` (ADR 0096 slice P3): the same cases as
//! the built-in adapter, with a fake A2A delegate as the judge.

mod support;

use adam_memory::DynPromotionPass;
use adam_memory_testkit::{PassFixture, Script};

fn make(fixture: &PassFixture, script: &Script) -> DynPromotionPass {
    support::make(fixture, script)
}

adam_memory_testkit::promotion_pass_conformance!(
    crate::make,
    adam_memory_testkit::Deferral::Delegate(String::new())
);
