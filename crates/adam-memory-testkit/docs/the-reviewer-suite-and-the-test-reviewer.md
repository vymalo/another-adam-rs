# The reviewer suite and the test reviewers

The expression may name items of the calling module (the macro writes `use super::*;` into its module). The
cases that build problems go through `InProcessSiMemory`, so the calling crate needs `tokio` with `macros` and
`rt-multi-thread` as a dev-dependency. The cases are also public functions in `promotion_cases` taking a
`Rule`, for a harness that does not use the macro. `record(..)`, `lesson(..)`, `promotion_now()` and
`days_ago(n)` build evidence records and lessons at a fixed "now" (day 100 after the epoch).

## The reviewer suite and the test reviewers

`ApproveAll`, `RejectAll` and `UnreachableReviewer` are **test-only** `Reviewer`s: each judges nothing and is never a
default (`ApproveAll::new(reason)` and `RejectAll::new(reason)` give a fixed reason; the unreachable one always
answers `ReviewError::Unavailable`, class `Transient`). `candidate()` is a candidate the reference rule makes.

`reviewer_conformance!` is worth having because every agent-backed reviewer must keep three promises a model will
not keep by accident. It takes a `fn() -> DynReviewer` and, optionally, a second one for the same adapter pointed at
nothing:
