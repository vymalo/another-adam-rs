//! The person assertion of `identity/v1` (ADR 0064 of the orchestration layer, ADR 0072 of this
//! repository): who a message was sent for, as a short-lived signed statement the agent checks
//! against keys the orchestrator publishes.
//!
//! * [`verify`] checks one assertion: EdDSA only, the `typ` `person+jwt`, the signature against a
//!   [`KeySet`](adam_core::turn::KeySet), `iss` and `aud` exact, `exp` and `iat` within 30 seconds.
//! * [`KeyCache`] keeps the published keys for five minutes and asks for them again at most once
//!   in ten seconds. A set that cannot be had fails closed.
//! * [`PersonGate`] reads a message: the mode (`off`, `optional`, `required`), the checks above,
//!   `jti` equal to the message id and `thr` equal to the thread of the thread-tools grant. It
//!   returns the [`VerifiedPerson`], the facts the run keeps. The assertion itself is never kept.
//!
//! * [`PersonAccess`] asks, before a clone or a push, whether the person may read or write the
//!   repository: it leases the person's token ([`LeaseSource`]) and asks the host ([`RepoAccess`]).
//!
//! With the `testkit` feature, the `testkit` module holds a key source in memory, a clock a test
//! moves and a minter of assertions, for tests of a crate that builds on this one.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod access;
mod assertion;
mod gate;
mod keys;
#[cfg(feature = "testkit")]
pub mod testkit;

pub use access::{
    AccessRefusal, Lease, LeaseError, LeaseSource, MAX_HELD, Need, PersonAccess, RENEW_BEFORE,
    RepoAccess, RepoAccessError, Ticket,
};
pub use assertion::{
    AssertionError, Claims, Expect, GithubLink, Links, MAX_ASSERTION_BYTES, MAX_CLAIM_BYTES,
    PersonMemory, Project, ProjectMemory, ProjectRole, SKEW_SECS, TYP, verify,
};
pub use gate::{PersonGate, PersonMode, Presented, Refusal, VerifiedPerson};
pub use keys::{
    Clock, KEY_TTL, KeyCache, KeySource, KeySourceError, KeysUnavailable, MIN_REFRESH, SystemClock,
};
