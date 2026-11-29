//! The promotion pass conformance cases against `BuiltinPass` (ADR 0096 slice P1): the built-in
//! adapter judged by a scripted reviewer, over in-process L1, evidence and lessons.

use std::sync::Arc;

use adam_memory::DynPromotionPass;
use adam_memory_testkit::{PassFixture, Script};

fn make(fixture: &PassFixture, script: &Script) -> DynPromotionPass {
    Arc::new(fixture.builtin(script))
}

adam_memory_testkit::promotion_pass_conformance!(crate::make);
