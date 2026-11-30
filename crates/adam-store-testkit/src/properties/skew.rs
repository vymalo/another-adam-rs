//! Clock skew (ADR 0095, T3a): workers whose `now` is ahead, behind, equal, or jumps back.
//!
//! The caller's clock is an argument of the store (0082): `claim_due`, `renew_lease` and `push_claim_due`
//! take `now`, so skew needs no seam. A [`Skew`] gives each of the three workers of a property
//! an offset from the model's instant; the model takes the instant as an argument too, so it says what
//! the store must answer for any set of clocks. The deterministic cases below put the two
//! facts the ADR names into words: a worker whose clock runs ahead takes a lease early and the store
//! still has **one owner row**; the earlier owner's next commit is refused by the version.

use std::time::Duration;

use adam_core::store::now;
use adam_core::time::Timestamp;
use adam_core::{ClaimScope, DynStore, NewRun, RunStatus, RunUpdate, StoreError};
use serde_json::json;
use uuid::Uuid;

use crate::model::Ms;

/// How far each worker's clock is from the model's, and when it changes.
#[derive(Clone, Debug)]
pub struct Skew {
    name: &'static str,
    offsets: [Ms; 3],
    /// From this step on, the offsets are the second set (a clock that jumps).
    jump: Option<(usize, [Ms; 3])>,
}

const TTL_MS: Ms = 60_000;
const HOUR_MS: Ms = 3_600_000;

impl Skew {
    /// The names of the profiles [`named`](Self::named) knows, in the order the suite runs them.
    pub const NAMES: [&'static str; 6] = [
        "equal",
        "ahead",
        "behind",
        "spread",
        "a_step_back_of_two_ttl",
        "a_jump_back_of_an_hour",
    ];

    /// All three clocks are the model's: the property as it was.
    pub const fn none() -> Self {
        Self {
            name: "equal",
            offsets: [0; 3],
            jump: None,
        }
    }

    /// A profile by name: `equal`; `ahead` (0, +2 ttl, +1 h); `behind` (0, -2 ttl, -1 h); `spread`
    /// (-1 h, 0, +1 h); `a_step_back_of_two_ttl` (every clock steps back two ttl at step 6);
    /// `a_jump_back_of_an_hour` (the second worker is an hour ahead until step 6, an hour behind after).
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "equal" => Self::none(),
            "ahead" => Self::new("ahead", [0, 2 * TTL_MS, HOUR_MS], None),
            "behind" => Self::new("behind", [0, -2 * TTL_MS, -HOUR_MS], None),
            "spread" => Self::new("spread", [-HOUR_MS, 0, HOUR_MS], None),
            "a_step_back_of_two_ttl" => Self::new(
                "a_step_back_of_two_ttl",
                [0; 3],
                Some((6, [-2 * TTL_MS; 3])),
            ),
            "a_jump_back_of_an_hour" => Self::new(
                "a_jump_back_of_an_hour",
                [0, HOUR_MS, 0],
                Some((6, [0, -HOUR_MS, 0])),
            ),
            _ => return None,
        })
    }

    const fn new(name: &'static str, offsets: [Ms; 3], jump: Option<(usize, [Ms; 3])>) -> Self {
        Self {
            name,
            offsets,
            jump,
        }
    }

    /// The profile's name, for the report.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The offset of worker `worker` (0 to 2) at operation `step`.
    pub(super) fn offset(&self, worker: usize, step: usize) -> Ms {
        match self.jump {
            Some((at, later)) if step >= at => later[worker],
            _ => self.offsets[worker],
        }
    }

    /// How far later the model's clock must start, so that a clock that runs behind it still reads
    /// an instant after every wall-clock stamp (the model's own premise, see its page).
    pub(super) fn model_ahead(&self) -> Ms {
        let behind = self
            .offsets
            .iter()
            .chain(self.jump.iter().flat_map(|(_, later)| later))
            .any(|o| *o < 0);
        if behind { 2 * HOUR_MS } else { 0 }
    }
}

fn at(t0: Timestamp, ms: Ms) -> Timestamp {
    Timestamp::from_millisecond(t0.0.as_millisecond() + ms).expect("an instant")
}

/// A worker whose clock is two ttl ahead takes a lease the owner still holds by its own clock:
/// the store keeps **one owner row**, the first owner's renewal is refused, and its next commit is
/// refused by the version, changing nothing.
pub async fn a_fast_clock_takes_a_lease_early_and_the_old_owner_is_refused(store: DynStore) {
    let agent = format!("skew-fast-{}", Uuid::new_v4());
    let agents = [agent.clone()];
    let ttl = Duration::from_secs(10);
    let t0 = now();
    let run = store
        .create_run(
            // Due two hours before t0, so that no clock of the case reads a time before it is due.
            NewRun::new(&agent, json!({"by": "creator"})).wake_at(at(t0, -2 * HOUR_MS)),
        )
        .await
        .expect("create");

    let a = store
        .claim_due(&agents, "worker-a", ClaimScope::Any, &[], t0, ttl, 10)
        .await
        .expect("claim by a");
    assert_eq!(a.len(), 1, "worker a takes the run");
    assert_eq!(a[0].until, at(t0, 10_000));
    assert_eq!(
        store.lease_until(run.id).await.expect("lease"),
        Some(at(t0, 10_000))
    );

    // By a's clock the lease has nine seconds left. By b's, which runs twenty seconds ahead, it ran out.
    let t_b = at(t0, 20_000);
    let early = store
        .claim_due(
            &agents,
            "worker-b",
            ClaimScope::Any,
            &[],
            at(t0, 1_000),
            ttl,
            10,
        )
        .await
        .expect("claim by a b whose clock is right");
    assert!(early.is_empty(), "a clock that is right does not take it");
    let b = store
        .claim_due(&agents, "worker-b", ClaimScope::Any, &[], t_b, ttl, 10)
        .await
        .expect("claim by a b whose clock is ahead");
    assert_eq!(
        b.len(),
        1,
        "a worker whose clock is ahead takes the lease early"
    );
    assert_eq!(b[0].worker, "worker-b");

    // One owner row: the lease is b's, in the header and in `lease_until`.
    let until_b = at(t_b, 10_000);
    assert_eq!(b[0].until, until_b);
    assert_eq!(
        store.lease_until(run.id).await.expect("lease"),
        Some(until_b),
        "one lease, b's"
    );
    let header = store
        .run_header(run.id)
        .await
        .expect("header")
        .expect("the run");
    assert_eq!(header.lease_until, Some(until_b));

    // a still thinks it holds it: its renewal is refused and changes nothing.
    let renewed = store
        .renew_lease(run.id, "worker-a", at(t0, 5_000), ttl)
        .await
        .expect("renew");
    assert!(!renewed, "the earlier owner no longer holds the lease");
    assert_eq!(
        store.lease_until(run.id).await.expect("lease"),
        Some(until_b),
        "a refused renewal changes nothing"
    );

    // b commits first; a's next commit, at the version it read, is refused by the version.
    let by_b = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({"by": "b"})),
        )
        .await
        .expect("b commits");
    let refused = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({"by": "a"})),
        )
        .await
        .expect_err("a's commit is refused");
    match refused {
        StoreError::Conflict {
            run: r,
            expected,
            actual,
        } => {
            assert_eq!((r, expected, actual), (run.id, run.version, by_b.version));
        }
        other => panic!("a stale commit is a Conflict, got {other:?}"),
    }
    let now_stored = store
        .load_run(run.id)
        .await
        .expect("load")
        .expect("the run");
    assert_eq!(
        now_stored.state,
        json!({"by": "b"}),
        "no lost write, a's write did not land"
    );
    assert_eq!(now_stored.version, by_b.version, "and no double apply");

    // A clock that runs behind takes nothing: the lease has not run out for it.
    let slow = store
        .claim_due(
            &agents,
            "worker-c",
            ClaimScope::Any,
            &[],
            at(t0, -3_600_000),
            ttl,
            10,
        )
        .await
        .expect("claim by a slow clock");
    assert!(
        slow.is_empty(),
        "a clock an hour behind sees every lease as live"
    );
    assert_eq!(
        store.lease_until(run.id).await.expect("lease"),
        Some(until_b)
    );
}

/// A worker whose clock jumps back shortens its own lease by renewing with the earlier instant,
/// and a worker whose clock is right then takes it. Still one owner row, and the worker that lost
/// it is refused by the version once the new owner has committed.
pub async fn a_clock_that_jumps_back_loses_the_lease_to_a_right_clock(store: DynStore) {
    let agent = format!("skew-jump-{}", Uuid::new_v4());
    let agents = [agent.clone()];
    let ttl = Duration::from_secs(10);
    let t0 = now();
    let run = store
        .create_run(
            // Due two hours before t0, so that no clock of the case reads a time before it is due.
            NewRun::new(&agent, json!({"by": "creator"})).wake_at(at(t0, -2 * HOUR_MS)),
        )
        .await
        .expect("create");

    let a = store
        .claim_due(&agents, "worker-a", ClaimScope::Any, &[], t0, ttl, 10)
        .await
        .expect("claim by a");
    assert_eq!(a.len(), 1);

    // a's clock jumps back an hour; a renews with it: the lease now ends an hour earlier than it did.
    let back = at(t0, -3_600_000);
    assert!(
        store
            .renew_lease(run.id, "worker-a", back, ttl)
            .await
            .expect("renew"),
        "a still holds the lease for its own clock"
    );
    let until = at(back, 10_000);
    assert_eq!(
        store.lease_until(run.id).await.expect("lease"),
        Some(until),
        "the renewal wrote a's earlier instant, and only one lease exists"
    );

    // b, whose clock is right, finds the lease run out and takes it.
    let b = store
        .claim_due(
            &agents,
            "worker-b",
            ClaimScope::Any,
            &[],
            at(t0, 1_000),
            ttl,
            10,
        )
        .await
        .expect("claim by b");
    assert_eq!(
        b.len(),
        1,
        "a right clock takes a lease that a jumped clock shortened"
    );
    assert_eq!(
        store.lease_until(run.id).await.expect("lease"),
        Some(at(t0, 11_000))
    );
    assert!(
        !store
            .renew_lease(run.id, "worker-a", back, ttl)
            .await
            .expect("renew"),
        "a no longer holds it"
    );

    // b commits, a is refused by the version.
    let by_b = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Parked, json!({"by": "b"})),
        )
        .await
        .expect("b commits");
    let refused = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Done, json!({"by": "a"})),
        )
        .await;
    assert!(
        matches!(refused, Err(StoreError::Conflict { actual, .. }) if actual == by_b.version),
        "the earlier owner's commit is refused by the version: {refused:?}"
    );
    let stored = store
        .load_run(run.id)
        .await
        .expect("load")
        .expect("the run");
    assert_eq!(
        (stored.status, stored.state, stored.version),
        (RunStatus::Parked, json!({"by": "b"}), by_b.version),
        "a refused write changes nothing"
    );
}
