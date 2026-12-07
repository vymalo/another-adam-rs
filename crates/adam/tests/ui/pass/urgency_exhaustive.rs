//! The other half of the closed urgency enums (ADR 0098): a host that names every variant, with
//! no `_` arm, compiles. `Urgency` and `Mechanism` carry no `#[non_exhaustive]`.

use adam_model::{Downgrade, Fallback, Mechanism, Retention, RetentionPolicy, Urgency};

fn urgency(u: Urgency) -> u8 {
    match u {
        Urgency::Interactive => 0,
        Urgency::Deferred => 1,
        Urgency::Bulk => 2,
    }
}

fn mechanism(m: Mechanism) -> Urgency {
    match m {
        Mechanism::Stream => Urgency::Interactive,
        Mechanism::Background | Mechanism::Tier | Mechanism::OffPeak => Urgency::Deferred,
        Mechanism::Batch => Urgency::Bulk,
    }
}

fn policies(f: Fallback, r: RetentionPolicy, d: Downgrade, k: Retention) -> u8 {
    let a = match f {
        Fallback::Nearest => 0,
        Fallback::Fail => 1,
    };
    let b = match r {
        RetentionPolicy::Allow => 0,
        RetentionPolicy::Forbid => 1,
    };
    let c = match d {
        Downgrade::Ceiling => 0,
        Downgrade::NotServed => 1,
        Downgrade::Retention => 2,
        Downgrade::NoCapacity => 3,
    };
    let e = match k {
        Retention::None => 0,
        Retention::Temporary => 1,
        Retention::Days(_) => 2,
    };
    a + b + c + e
}

fn main() {
    assert_eq!(urgency(Urgency::Bulk), 2);
    assert_eq!(mechanism(Mechanism::Batch), Urgency::Bulk);
    assert_eq!(
        policies(
            Fallback::Fail,
            RetentionPolicy::Forbid,
            Downgrade::Ceiling,
            Retention::None
        ),
        2
    );
}
