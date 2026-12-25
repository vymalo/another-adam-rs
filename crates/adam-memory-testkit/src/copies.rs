//! The cases of [`si_memory_conformance!`](crate::si_memory_conformance) that need several copies of
//! one L1: `changes`, `apply` and a forget that reaches every copy (ADR 0107, slice M5).

use adam_memory::{
    AttemptId, Change, Cursor, DynSiMemory, MemoryError, Observation, Outcome, Problem, Scope,
    SiMemory, pull,
};

use crate::{Plan, SECRET, TOKEN, draft, repository_scope, scope};

/// Three separate copies: three folders, or three processes' memories.
pub type Copies = [DynSiMemory; 3];

/// The cases, as plain functions for harnesses that do not use the macro.
pub mod copy_cases {
    use super::*;

    const STALE: &str = "the lockfile is stale";
    const TAKEN: &str = "the port is taken";

    async fn write(copy: &DynSiMemory, scope: &Scope, root_cause: &str, id: &str) -> Problem {
        copy.record(scope, draft(root_cause, id))
            .await
            .expect("a valid attempt")
    }

    async fn stamp(copy: &DynSiMemory, scope: &Scope, id: &str, outcome: Outcome) -> Problem {
        copy.observe(
            scope,
            &AttemptId::new(id),
            Observation::new(outcome, "seen"),
        )
        .await
        .expect("the attempt is there")
    }

    async fn recall(copy: &DynSiMemory, scope: &Scope) -> Vec<Problem> {
        copy.recall(scope).await.expect("a readable memory")
    }

    /// Everything `from` knows, told to `to`.
    async fn tell(from: &DynSiMemory, to: &DynSiMemory, scope: &Scope) -> usize {
        let pulled = pull(from, to, scope, None).await.expect("a pull");
        assert_eq!(pulled.refused, 0, "a copy's own changes are never refused");
        pulled.applied
    }

    fn ids(problem: &Problem) -> Vec<&str> {
        problem.attempts.iter().map(|a| a.id.as_str()).collect()
    }

    /// The changes of a copy that holds one attempt, made from `id`'s draft.
    async fn told(copy: &DynSiMemory, scope: &Scope) -> Vec<Change> {
        copy.changes(scope, None).await.expect("changes").changes
    }

    /// Two copies that hear each other's changes recall the same: the attempts of both at one
    /// problem, with their outcomes, and the problems only one of them met.
    ///
    /// # Panics
    ///
    /// When the copies differ or an attempt is missing.
    pub async fn two_copies_converge([a, b, _]: Copies, _plan: Plan) {
        let sc = scope("copies");
        write(&a, &sc, STALE, "a1").await;
        write(&b, &sc, STALE, "b1").await;
        write(&b, &sc, TAKEN, "b2").await;
        tell(&a, &b, &sc).await;
        tell(&b, &a, &sc).await;
        stamp(&a, &sc, "a1", Outcome::Success).await;
        stamp(&b, &sc, "b1", Outcome::Failure).await;
        write(&a, &sc, STALE, "a2").await;
        tell(&a, &b, &sc).await;
        tell(&b, &a, &sc).await;
        let both = recall(&a, &sc).await;
        assert_eq!(both, recall(&b, &sc).await, "the copies converge");
        assert_eq!(both.len(), 2);
        let stale = both.iter().find(|p| p.root_cause == STALE).expect("held");
        assert_eq!(ids(stale), ["a1", "b1", "a2"], "oldest first");
        let outcome = |at: usize| stale.attempts[at].observed.as_ref().map(|o| o.outcome);
        assert_eq!(outcome(0), Some(Outcome::Success));
        assert_eq!(outcome(1), Some(Outcome::Failure));
        assert_eq!(outcome(2), None);
    }

    /// A forget on one copy takes a problem from another at once, whoever wrote its attempts, also
    /// when the other wrote more before it heard, and also when it reaches a copy before the
    /// problem does. Another problem stays.
    ///
    /// # Panics
    ///
    /// When a forgotten attempt is recalled.
    pub async fn a_forget_on_one_copy_hides_it_on_every_other([a, b, c]: Copies, _plan: Plan) {
        let sc = scope("copies-forget");
        write(&a, &sc, STALE, "a1").await;
        write(&a, &sc, TAKEN, "a2").await;
        tell(&a, &b, &sc).await;
        write(&b, &sc, STALE, "b1").await;
        write(&a, &sc, STALE, "a3").await;
        let before = told(&a, &sc).await;
        assert!(b.forget(&sc, STALE).await.expect("a forget"));
        assert_eq!(recall(&b, &sc).await.len(), 1, "gone where it was asked");
        tell(&b, &a, &sc).await;
        let held = recall(&a, &sc).await;
        assert_eq!(held.len(), 1, "gone from the other copy: {held:?}");
        assert_eq!(held[0].root_cause, TAKEN);
        let text = format!("{:?}", told(&a, &sc).await);
        assert!(!text.contains(STALE), "what is told names it no more");

        // The forget overtakes the problem.
        tell(&b, &c, &sc).await;
        for change in before {
            c.apply(&sc, change).await.expect("a valid change");
        }
        assert_eq!(recall(&c, &sc).await, recall(&a, &sc).await);
    }

    /// A copy that never held the problem can still forget it for the others, once.
    ///
    /// # Panics
    ///
    /// When the forget is lost, or a repeated one is a new change.
    pub async fn a_copy_forgets_what_it_never_held([a, b, _]: Copies, _plan: Plan) {
        let sc = scope("copies-forget-unheld");
        write(&a, &sc, STALE, "a1").await;
        assert!(!b.forget(&sc, STALE).await.expect("a forget"));
        assert!(!b.forget(&sc, STALE).await.expect("a second forget"));
        assert_eq!(told(&b, &sc).await.len(), 1);
        tell(&b, &a, &sc).await;
        assert!(recall(&a, &sc).await.is_empty());
        assert!(
            b.scopes().await.expect("scopes").is_empty(),
            "a tombstone is no problem"
        );
    }

    /// A problem recorded again after a forget is a new one in every copy, and the attempts from
    /// before stay gone.
    ///
    /// # Panics
    ///
    /// When the new attempt is lost or an old one comes back.
    pub async fn a_problem_recorded_after_a_forget_is_new_everywhere(
        [a, b, c]: Copies,
        _plan: Plan,
    ) {
        let sc = scope("copies-again");
        write(&a, &sc, STALE, "a1").await;
        let old = told(&a, &sc).await;
        tell(&a, &b, &sc).await;
        a.forget(&sc, STALE).await.expect("a forget");
        assert_eq!(ids(&write(&a, &sc, STALE, "a2").await), ["a2"]);
        // The new attempt alone, before the forget it follows, is proof of it.
        let again = told(&a, &sc).await;
        for change in again.into_iter().rev().chain(old) {
            for copy in [&b, &c] {
                copy.apply(&sc, change.clone()).await.expect("a change");
            }
        }
        for copy in [&a, &b, &c] {
            let held = recall(copy, &sc).await;
            assert_eq!(held.len(), 1);
            assert_eq!(ids(&held[0]), ["a2"]);
        }
        assert!(b.forget(&sc, STALE).await.expect("a second forget"));
        tell(&b, &a, &sc).await;
        assert!(recall(&a, &sc).await.is_empty(), "forgotten again");
    }

    /// Applying the same changes again changes nothing, and older ones do not undo newer ones.
    ///
    /// # Panics
    ///
    /// When a replayed change is taken.
    pub async fn replaying_changes_changes_nothing([a, b, _]: Copies, _plan: Plan) {
        let sc = scope("copies-replay");
        write(&a, &sc, STALE, "a1").await;
        write(&a, &sc, TAKEN, "a2").await;
        let first = told(&a, &sc).await;
        stamp(&a, &sc, "a1", Outcome::Success).await;
        a.forget(&sc, TAKEN).await.expect("a forget");
        let second = told(&a, &sc).await;
        for change in first.iter().chain(&second) {
            b.apply(&sc, change.clone()).await.expect("a change");
        }
        let held = recall(&b, &sc).await;
        assert_eq!(held, recall(&a, &sc).await);
        for change in first.iter().chain(&second) {
            let changed = b.apply(&sc, change.clone()).await.expect("a change");
            assert!(!changed, "{change:?} was taken twice");
        }
        assert_eq!(recall(&b, &sc).await, held);
        assert_eq!(told(&b, &sc).await.len(), 2, "nor is it told again");
    }

    /// `changes` tells what is new since the cursor, of the asked scope only, and everything to a
    /// reader whose cursor is another copy's.
    ///
    /// # Panics
    ///
    /// When a change is missing, repeated or of another scope.
    pub async fn changes_tell_what_is_new_since_the_cursor([a, b, _]: Copies, _plan: Plan) {
        let (sc, other) = (scope("copies-cursor"), scope("copies-cursor-other"));
        write(&a, &sc, STALE, "a1").await;
        write(&a, &other, "a problem of another scope", "x1").await;
        let all = a.changes(&sc, None).await.expect("changes");
        assert_eq!(all.changes.len(), 1, "one scope's: {:?}", all.changes);
        let since = |cursor: Cursor| {
            let (a, sc) = (a.clone(), sc.clone());
            async move { a.changes(&sc, Some(&cursor)).await.expect("changes") }
        };
        let none = since(all.next.clone()).await;
        assert!(none.changes.is_empty());
        assert_eq!(none.next, all.next, "nothing new moves nothing");

        write(&a, &sc, TAKEN, "a2").await;
        write(&b, &sc, STALE, "b1").await;
        tell(&b, &a, &sc).await;
        let new = since(none.next).await;
        assert_eq!(new.changes.len(), 2, "its own and the one it took");
        let last = since(new.next.clone()).await;
        assert!(last.changes.is_empty());
        stamp(&a, &sc, "a1", Outcome::Success).await;
        assert_eq!(since(new.next).await.changes.len(), 1, "a stamp is new");

        let foreign = b.changes(&sc, None).await.expect("changes").next;
        assert_eq!(since(foreign).await.changes.len(), 3, "everything");
    }

    /// Copies that never meet converge through one in between, and a change that comes back to
    /// its copy is no news there.
    ///
    /// # Panics
    ///
    /// When the far copies differ, or the changes go round for ever.
    pub async fn a_copy_in_between_carries_the_changes([a, hub, b]: Copies, _plan: Plan) {
        let sc = scope("copies-hub");
        write(&a, &sc, STALE, "a1").await;
        write(&b, &sc, TAKEN, "b1").await;
        write(&a, &sc, "a third problem", "a2").await;
        for _ in 0..2 {
            for (from, to) in [(&a, &hub), (&b, &hub), (&hub, &a), (&hub, &b)] {
                tell(from, to, &sc).await;
            }
        }
        b.forget(&sc, STALE).await.expect("a forget");
        for (from, to) in [(&b, &hub), (&hub, &a)] {
            tell(from, to, &sc).await;
        }
        let held = recall(&a, &sc).await;
        assert_eq!(held.len(), 2);
        assert_eq!(held, recall(&b, &sc).await);
        assert_eq!(held, recall(&hub, &sc).await);
        for (from, to) in [(&a, &hub), (&hub, &b), (&b, &hub), (&hub, &a)] {
            assert_eq!(tell(from, to, &sc).await, 0, "all is known");
        }
    }

    /// Only the copy that recorded an attempt stamps it, and nobody else can rewrite it: a change
    /// that names this copy as its origin is not taken.
    ///
    /// # Panics
    ///
    /// When another copy's word changes an attempt.
    pub async fn only_its_own_copy_writes_an_attempt([a, b, _]: Copies, _plan: Plan) {
        let sc = scope("copies-origin");
        write(&a, &sc, STALE, "a1").await;
        tell(&a, &b, &sc).await;
        let refused = b
            .observe(
                &sc,
                &AttemptId::new("a1"),
                Observation::new(Outcome::Failure, "seen"),
            )
            .await;
        assert!(matches!(refused, Err(MemoryError::AttemptNotFound(_))));

        let mut change = told(&a, &sc).await.remove(0);
        if let Change::Problem {
            version, problem, ..
        } = &mut change
        {
            *version += 1_000_000;
            "rewritten".clone_into(&mut problem.attempts[0].remedy);
        }
        assert!(!a.apply(&sc, change).await.expect("a change"));
        assert_eq!(
            recall(&a, &sc).await[0].attempts[0].remedy,
            "restart the worker"
        );
    }

    /// What another copy tells is checked as a record is: a secret, an address in an agent's scope
    /// and a text over the bound are refused and leave nothing, and a scrubbed text is stored
    /// scrubbed.
    ///
    /// # Panics
    ///
    /// When a change gets around a check.
    pub async fn a_change_is_checked_like_a_record([a, b, c]: Copies, plan: Plan) {
        let sc = scope("copies-checked");
        write(&a, &sc, STALE, "a1").await;
        let good = told(&a, &sc).await.remove(0);
        let with = |text: String| {
            let mut change = good.clone();
            if let Change::Problem { problem, .. } = &mut change {
                problem.attempts[0].remedy = text;
            }
            change
        };
        let long = "x".repeat(plan.settings.limits.field_bytes + 1);
        for bad in [format!("use {SECRET}"), "edit /etc/hosts".to_owned(), long] {
            assert!(b.apply(&sc, with(bad)).await.is_err());
        }
        let mut twice = good.clone();
        let mut empty = good.clone();
        let mut renamed = good.clone();
        for (change, how) in [(&mut twice, 0), (&mut empty, 1), (&mut renamed, 2)] {
            if let Change::Problem {
                problem, origin, ..
            } = change
            {
                match how {
                    0 => problem.attempts.push(problem.attempts[0].clone()),
                    1 => problem.attempts.clear(),
                    _ => {
                        *origin = a_bad_origin();
                    }
                }
            }
        }
        for bad in [twice, empty, renamed] {
            let refused = b.apply(&sc, bad).await;
            assert!(matches!(refused, Err(MemoryError::BadChange { .. })));
        }
        assert!(recall(&b, &sc).await.is_empty());
        assert!(told(&b, &sc).await.is_empty(), "a refusal leaves nothing");

        assert!(
            b.apply(&sc, with(format!("restart{TOKEN}")))
                .await
                .expect("a scrubbed text")
        );
        assert_eq!(recall(&b, &sc).await[0].attempts[0].remedy, "restart");

        // An address is fine in a repository's scope, and a refused change does not stop a pull.
        let repo = repository_scope("copies-checked");
        let path = draft(TAKEN, "a2").remedy("edit src/lib.rs");
        a.record(&repo, path).await.expect("a repository's text");
        assert_eq!(tell(&a, &c, &repo).await, 1);
    }

    fn a_bad_origin() -> adam_memory::Origin {
        // As a carrier would read it: an id is only ever parsed.
        serde_json::from_value(serde_json::json!("../../elsewhere id")).expect("a string")
    }

    /// Each copy's own attempts have the bounds to themselves, and a recall serves no more than one
    /// copy may hold: the freshest.
    ///
    /// # Panics
    ///
    /// When another copy's problems use up this one's room, or a recall is over the bound.
    pub async fn the_bounds_hold_for_each_copy_and_for_a_recall([a, b, _]: Copies, plan: Plan) {
        let sc = scope("copies-bounds");
        let limits = plan.settings.limits;
        for at in 0..limits.problems_per_scope {
            write(
                &a,
                &sc,
                &format!("problem {at} of the first"),
                &format!("a{at}"),
            )
            .await;
        }
        tell(&a, &b, &sc).await;
        for at in 0..limits.attempts_per_problem {
            write(&b, &sc, "problem 0 of the first", &format!("b{at}")).await;
        }
        let held = recall(&b, &sc).await;
        assert_eq!(held.len(), limits.problems_per_scope);
        let last = write(&b, &sc, "a problem of the second", "b-last").await;
        let held = recall(&b, &sc).await;
        assert_eq!(
            held.len(),
            limits.problems_per_scope,
            "no more than one holds"
        );
        assert_eq!(held[0], last, "the freshest first");
        let mixed = held
            .iter()
            .find(|p| p.root_cause == "problem 0 of the first")
            .expect("fresh");
        assert_eq!(mixed.attempts.len(), limits.attempts_per_problem);
        assert!(!ids(mixed).contains(&"a0"), "the oldest attempt gives way");
    }

    /// Whatever three copies write, stamp, forget and tell each other, in any order, they agree
    /// once each has heard all.
    ///
    /// # Panics
    ///
    /// When the copies differ at the end.
    pub async fn any_order_of_work_converges(copies: Copies, _plan: Plan) {
        for seed in 0..8_u64 {
            let sc = scope(&format!("copies-random-{seed}"));
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut pick = |below: u64| {
                // xorshift64: enough to shuffle, and the same on every run.
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                usize::try_from((state >> 16) % below).expect("small")
            };
            let mut cursors: [[Option<Cursor>; 3]; 3] = Default::default();
            for step in 0..40 {
                let at = pick(3);
                let root = [STALE, TAKEN, "the disk is full"][pick(3)];
                match pick(8) {
                    0..=2 => {
                        write(&copies[at], &sc, root, &format!("{at}-{step}")).await;
                    }
                    3 => {
                        let id = AttemptId::new(format!("{at}-{}", pick(40)));
                        // Most ids are not there; the ones that are get their stamp.
                        let _ = copies[at]
                            .observe(&sc, &id, Observation::new(Outcome::Success, "seen"))
                            .await;
                    }
                    4 => {
                        copies[at].forget(&sc, root).await.expect("a forget");
                    }
                    _ => {
                        let from = (at + 1 + pick(2)) % 3;
                        let since = cursors[at][from].take().filter(|_| pick(4) > 0);
                        let pulled = pull(&copies[from], &copies[at], &sc, since.as_ref())
                            .await
                            .expect("a pull");
                        cursors[at][from] = Some(pulled.next);
                    }
                }
            }
            for _ in 0..2 {
                for (to, from) in [(0, 1), (0, 2), (1, 0), (2, 0)] {
                    let since = cursors[to][from].take();
                    let pulled = pull(&copies[from], &copies[to], &sc, since.as_ref())
                        .await
                        .expect("a pull");
                    cursors[to][from] = Some(pulled.next);
                }
            }
            let held = recall(&copies[0], &sc).await;
            assert_eq!(held, recall(&copies[1], &sc).await, "seed {seed}");
            assert_eq!(held, recall(&copies[2], &sc).await, "seed {seed}");
        }
    }
}
