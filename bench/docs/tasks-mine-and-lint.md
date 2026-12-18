# Mine and lint own tasks

Part of the [tasks](tasks.md) guide.

**Mine.** `bench tasks mine` walks the first-parent history of `main` in each clone and keeps a commit that

* has one parent and a subject ending `(#N)` (a squashed pull request), and is not `docs`, `chore`, `ci`, `style`, `build`, `test`, `refactor` or a revert;
* touches a test file and a source file, by path (`tests/`, `testing/`, `*.test.ts`, `*_test.go`, `*_tests.rs`, `tests.rs`, ...);
* changes at most 400 non-test lines (added plus deleted; documentation and lockfiles not counted; a binary source file counts as over);
* changes no lockfile (exact names, a full list, any `*.lock`: a new dependency would need the network);
* has no hunk in test-only code. That is code under `#[cfg(...)]` with `test` as a token of the predicate (`all`, `any`, not under `not`), or a whole file under `#![cfg(test)]`.

It writes `$BENCH_HOME/tasks/own-candidates.json` (commit, base, hidden test files, a hint of the test command) and **never a statement**. You write it: [`bench/tasks/own/README.md`](../tasks/own/README.md).

**Lint.** `bench tasks lint` warns when an identifier (snake_case or camelCase) or a path that appears only in the gold change's added lines is in your statement. An `Interface` section is exempt: the names the tests call belong there.
