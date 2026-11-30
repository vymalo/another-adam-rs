//! The urgency enums are closed on purpose (rule 3, ADR 0098): a `match` that leaves a variant
//! out, or hides it behind `_`, in a host must not compile when a variant is added. This is the
//! first half: a missing arm is an error (E0004).

use adam_model::{Fallback, Mechanism, Urgency};

fn urgency(u: Urgency) -> u8 {
    match u {
        Urgency::Interactive => 0,
        Urgency::Deferred => 1,
    }
}

fn mechanism(m: Mechanism) -> u8 {
    match m {
        Mechanism::Stream => 0,
        Mechanism::Background => 1,
        Mechanism::Tier => 2,
        Mechanism::OffPeak => 3,
    }
}

fn fallback(f: Fallback) -> u8 {
    match f {
        Fallback::Nearest => 0,
    }
}

fn main() {
    let _ = (urgency, mechanism, fallback);
}
