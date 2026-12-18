# Environment (3)

`cargo test -p adam-memory --test reviewer` runs
[`reviewer_conformance!`](../../adam-memory-testkit/README.md) against the test reviewers. The unit tests of
`reviewer.rs` prove that a rejected candidate never yields a draft, that an approved one's draft is recorded
as one active lesson (also after a retried pass), and the `ReviewError` class table.

`cargo test -p adam-memory --test pass` runs
[`promotion_pass_conformance!`](../../adam-memory-testkit/README.md) against `BuiltinPass` (a scripted reviewer over
in-process L1, evidence and lessons).

The unit tests cover the class table, the promotion id (normalisation, the audience, the hash), the marker, the address detector, the slug and the digest, and the Wilson bound and `WilsonLowerBound` against hand-computed values (5 of 5 is 0.5655, 6 of 6 is 0.6097, 10 of 10 is 0.7225, 8 of 10 is 0.4902 at z = 1.96; no success and no trial are 0).
